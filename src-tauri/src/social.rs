//! Social identity — OAuth link + wallet-signed verification (Connections · social discovery).
//! Privacy model: ADR-2026-08-30.
//!
//! LINK (public-client PKCE, no secret): OAuth ownership proof → the access token is used once to
//! read the handle and then dropped (nothing reads it later, so it is not kept) → a DEVICE-LOCAL,
//! private, UNVERIFIED record. VERIFY (D3): the wallet signs an `IdentityBinding`
//! challenge {network, handle, address, nonce} through the Signature Ceremony (Rule 3 — the vault
//! key signs at `ceremony.approve`, nothing here); the resulting EIP-191 signature IS by the wallet
//! address by construction, so recording it flips `verified` and gives group members something they
//! can independently check. The OAuth token NEVER crosses the invoke boundary; the binding signature
//! is device-local (shared server-blind to groups is a follow-up).
use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::ceremony::{CeremonyView, IntentKind, SignatureIntent};
use crate::connections::{
    capture_loopback_query, capture_public_pkce, random_state, ConnError, OAUTH_REDIRECT_URI,
};
use crate::lanes::l6::social_assertion;
use crate::oidc::HttpClient;
use crate::secret::SecretString;

use crate::rpc::CITRATE_CHAIN_ID as CHAIN_ID;

/// A network's OAuth endpoints + PUBLIC client id (safe to embed — no secret).
struct NetCfg {
    authorize: &'static str,
    token: &'static str,
    userinfo: &'static str,
    scope: &'static str,
    client_id: &'static str,
}

fn net_cfg(network: &str) -> Option<NetCfg> {
    match network {
        "discord" => Some(NetCfg {
            authorize: "https://discord.com/oauth2/authorize",
            token: "https://discord.com/api/oauth2/token",
            userinfo: "https://discord.com/api/users/@me",
            scope: "identify",
            // PUBLIC client id (safe to commit). Requires the Discord app's PUBLIC_OAUTH2_CLIENT
            // flag so the token exchange omits the secret when a PKCE code_verifier is supplied.
            client_id: "1543454988540444742",
        }),
        "x" => Some(NetCfg {
            authorize: "https://x.com/i/oauth2/authorize",
            token: "https://api.twitter.com/2/oauth2/token",
            userinfo: "https://api.twitter.com/2/users/me",
            scope: "users.read tweet.read",
            // PUBLIC client id (safe to commit). The X app must be a "Native App / public client"
            // so the PKCE token exchange needs no secret.
            client_id: "MlItYlVLZHFZTkVHMWptZ1QyQV86MTpjaQ",
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Storage: device-local link records (on-disk) + the wire shape (no signature)
// ---------------------------------------------------------------------------

/// The wallet-signed proof that binds a handle to an address (ADR D3). Device-local; shareable to
/// groups later (server-blind). The signature is by the wallet address by construction.
#[derive(Serialize, Deserialize, Clone)]
struct Binding {
    address: String,
    nonce: String,
    /// `0x`-prefixed EIP-191 signature over the binding message.
    signature: String,
    bound_at: u64,
}

/// The on-disk record (carries the binding). Never crosses the bridge as-is.
#[derive(Serialize, Deserialize, Clone)]
struct StoredLink {
    network: String,
    handle: String,
    visibility: String, // "private" | "groups"
    linked_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<Binding>,
    /// #61 — whether this verified link is currently published to the opt-in find-via-X directory
    /// (`auth.citrate.ai/directory`). Separate, MORE public opt-in than `visibility` (which is
    /// group-scoped). Set true after a successful `directory_publish_approve`; false after revoke.
    #[serde(default)]
    directory_published: bool,
}

/// The claim-free record crossing the invoke boundary — `verified` is derived; NO signature.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinkedIdentity {
    pub network: String,
    pub handle: String,
    pub verified: bool,
    pub visibility: String,
    pub linked_at: u64,
    /// #61 — published to the opt-in find-via-X directory (drives the publish toggle state).
    pub directory_published: bool,
}

impl From<&StoredLink> for LinkedIdentity {
    fn from(s: &StoredLink) -> Self {
        LinkedIdentity {
            network: s.network.clone(),
            handle: s.handle.clone(),
            verified: s.binding.is_some(),
            visibility: s.visibility.clone(),
            linked_at: s.linked_at,
            directory_published: s.directory_published,
        }
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn store_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("social");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("links.json"))
}

fn load_links(app: &tauri::AppHandle) -> Vec<StoredLink> {
    match store_path(app).ok().and_then(|p| std::fs::read(p).ok()) {
        Some(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        None => Vec::new(),
    }
}

fn save_links(app: &tauri::AppHandle, links: &[StoredLink]) -> Result<(), String> {
    let p = store_path(app)?;
    let bytes = serde_json::to_vec_pretty(links).map_err(|e| e.to_string())?;
    std::fs::write(p, bytes).map_err(|e| e.to_string())
}

/// The vault slot earlier builds sealed the OAuth token in. Nothing writes it now; disconnect still
/// clears it so a token kept by an earlier build is removed, and the invoke path keeps the
/// `social.` namespace reserved so the webview cannot plant one.
pub(crate) fn keyring_slot(network: &str) -> String {
    format!("social.{network}")
}

// --- foreign bindings (ADR D1): verified bindings received from group members, server-blind ---

/// A verified binding shared to us by a peer over the ciphertext-only relay. Held after we recover
/// its signature to the claimed address (so a peer can't assert a handle they don't control).
#[derive(Serialize, Deserialize, Clone)]
struct ForeignBinding {
    network: String,
    handle: String,
    address: String,
    seen_at: u64,
}

/// The shareable payload (rides a group message; the relay only sees ciphertext). It carries exactly
/// what a receiver needs to reconstruct the signed message and recover the signer — no token.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExportedBinding {
    pub network: String,
    pub handle: String,
    pub address: String,
    pub nonce: String,
    pub signature: String,
}

fn foreign_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("social");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("foreign.json"))
}

fn load_foreign(app: &tauri::AppHandle) -> Vec<ForeignBinding> {
    match foreign_path(app).ok().and_then(|p| std::fs::read(p).ok()) {
        Some(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        None => Vec::new(),
    }
}

fn save_foreign(app: &tauri::AppHandle, v: &[ForeignBinding]) -> Result<(), String> {
    let p = foreign_path(app)?;
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    std::fs::write(p, bytes).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// LINK flow (public-client OAuth PKCE)
// ---------------------------------------------------------------------------

fn authorize_url(cfg: &NetCfg, state: &str, challenge: &str) -> String {
    let enc = |s: &str| -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() };
    format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        cfg.authorize,
        enc(cfg.client_id),
        enc(OAUTH_REDIRECT_URI),
        enc(cfg.scope),
        enc(state),
        enc(challenge),
    )
}

/// The provider's token response: only the access token is read (for the profile request).
#[derive(Deserialize, Debug)]
struct TokenResp {
    access_token: SecretString,
}

#[derive(Deserialize)]
struct DiscordUser {
    #[serde(default)]
    username: String,
    #[serde(default)]
    global_name: Option<String>,
}

/// X `/2/users/me` → `{ "data": { "username": "...", ... } }`.
#[derive(Deserialize)]
struct XUser {
    data: XUserData,
}
#[derive(Deserialize)]
struct XUserData {
    #[serde(default)]
    username: String,
}

fn fetch_handle(
    http: &impl HttpClient,
    network: &str,
    cfg: &NetCfg,
    token: &str,
) -> Result<String, String> {
    let body = http
        .get(cfg.userinfo, Some(token))
        .map_err(|_| "could not read your profile from the provider".to_string())?;
    let handle = match network {
        "x" => {
            let u: XUser = serde_json::from_str(&body)
                .map_err(|_| "profile response was unparsable".to_string())?;
            u.data.username
        }
        // discord (and default): flat shape, prefer the display global_name.
        _ => {
            let u: DiscordUser = serde_json::from_str(&body)
                .map_err(|_| "profile response was unparsable".to_string())?;
            u.global_name
                .filter(|s| !s.is_empty())
                .unwrap_or(u.username)
        }
    };
    if handle.is_empty() {
        return Err("the provider returned no handle".to_string());
    }
    Ok(handle)
}

/// L6-WP16b: networks with no public PKCE client, linked through the identity relay, which
/// returns a signed social assertion instead of a code (`lanes/l6/social_assertion.rs`).
fn links_via_relay(network: &str) -> bool {
    network == "linkedin"
}

/// The relay link is part of connections v2 (`connections::oauth_client::CONNECTIONS_V2`): off,
/// it refuses before any browser or network call.
fn relay_link_gate(network: &str, enabled: bool) -> Result<(), String> {
    if enabled {
        Ok(())
    } else {
        Err(format!("{network} linking is not turned on in this build"))
    }
}

/// Opens a URL in the system browser.
fn browser_opener(app: &tauri::AppHandle) -> impl Fn(&str) -> std::result::Result<(), ConnError> {
    let app_open = app.clone();
    move |u: &str| {
        use tauri_plugin_opener::OpenerExt;
        app_open
            .opener()
            .open_url(u.to_string(), None::<&str>)
            .map_err(|_| ConnError::Network)
    }
}

/// L6-WP16b: the LinkedIn link. The browser goes through the relay to LinkedIn and back to the
/// loopback with a signed assertion; the handle is recorded only when the assertion verifies
/// against the authority's JWKS for this link's `state`. No LinkedIn token reaches the desktop.
fn do_link_relay(app: &tauri::AppHandle, network: &str) -> Result<LinkedIdentity, String> {
    relay_link_gate(
        network,
        crate::connections::oauth_client::connections_v2_enabled(),
    )?;
    // CONSUMER-VERIFIERS: no pinned identity ML-DSA-65 key, no link (checked before the browser).
    let pins = social_assertion::build_pins()?;
    let http = crate::oidc::UreqClient;
    let (state, pairs) =
        capture_loopback_query(social_assertion::relay_start_url, browser_opener(app))
            .map_err(|e| e.to_string())?;
    let jwks = http
        .get(social_assertion::JWKS_URL, None)
        .map_err(|_| "could not read the Citrate identity key set".to_string())?;
    let handle = social_assertion::handle_from_callback(&pairs, &jwks, &pins, &state, now_unix())?;
    record_link(app, network, handle)
}

fn do_link(app: &tauri::AppHandle, network: &str) -> Result<LinkedIdentity, String> {
    if links_via_relay(network) {
        return do_link_relay(app, network);
    }
    let cfg =
        net_cfg(network).ok_or_else(|| format!("{network} isn't configured for linking yet"))?;
    let http = crate::oidc::UreqClient;

    let (code, verifier) = capture_public_pkce(
        |state, challenge| authorize_url(&cfg, state, challenge),
        browser_opener(app),
    )
    .map_err(|e| e.to_string())?;

    // Public client: send the verifier, NO client_secret.
    let form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("client_id", cfg.client_id),
        ("code", &code),
        ("redirect_uri", OAUTH_REDIRECT_URI),
        ("code_verifier", verifier.as_str()),
    ];
    // The body holds the token: keep it in a wiping buffer.
    let body =
        zeroize::Zeroizing::new(http.post_form(cfg.token, &form).map_err(|_| {
            "the provider rejected the sign-in (token exchange failed)".to_string()
        })?);
    let tok: TokenResp =
        serde_json::from_str(&body).map_err(|_| "the token response was unparsable".to_string())?;

    let handle = fetch_handle(&http, network, &cfg, tok.access_token.expose())?;
    record_link(app, network, handle)
}

/// Records a new link as private and unverified, replacing any earlier link for `network`.
fn record_link(
    app: &tauri::AppHandle,
    network: &str,
    handle: String,
) -> Result<LinkedIdentity, String> {
    let linked_at = now_unix();
    let mut links = load_links(app);
    links.retain(|l| l.network != network);
    let stored = StoredLink {
        network: network.to_string(),
        handle,
        visibility: "private".to_string(),
        linked_at,
        binding: None,
        directory_published: false,
    };
    let li = LinkedIdentity::from(&stored);
    links.push(stored);
    save_links(app, &links)?;
    Ok(li)
}

// ---------------------------------------------------------------------------
// VERIFY flow (wallet-signed IdentityBinding via the ceremony) — mirrors wallet_link
// ---------------------------------------------------------------------------

/// One in-flight verification, held against its ceremony id.
#[derive(Clone)]
struct PendingBind {
    network: String,
    address: String,
    nonce: String,
}

/// Process-wide pending-verification table (bounded by open ceremonies).
#[derive(Default)]
pub struct SocialBindState {
    pending: Mutex<HashMap<String, PendingBind>>,
}

impl SocialBindState {
    pub fn new() -> Self {
        Self::default()
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingBind>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Managed Tauri state wrapper.
pub struct SocialBindManaged(pub SocialBindState);

pub fn build_social_bind_state() -> SocialBindManaged {
    SocialBindManaged(SocialBindState::new())
}

// ---------------------------------------------------------------------------
// #61 — self-published bindings directory (find-via-X). A deliberate, opt-in D-7 exception: only a
// VERIFIED link (which required the OAuth ownership proof) can be published, and publishing is a
// signed, human-approved action. The two proofs the authority checks are (1) the app's existing
// verified IdentityBinding (`ownership_proof`) and (2) a fresh, directory-scoped `sig` produced HERE
// via the SignatureCeremony (Rule 3). Squatting caveat (server can't verify handle OWNERSHIP, which is
// device-local by design) is accepted for v1 per owner 2026-09-12 — the app OAuth-gate + human-approved
// invites bound the blast radius to discovery/impersonation, not silent access.
// ---------------------------------------------------------------------------

/// One in-flight directory ceremony (publish or revoke), held against its ceremony id.
#[derive(Clone)]
struct PendingDirectory {
    network: String,
    handle: String,
    address: String,
    /// Present for a PUBLISH (the ownership proof + timestamp to POST on approve); None for a REVOKE.
    publish: Option<PendingPublish>,
}

#[derive(Clone)]
struct PendingPublish {
    bound_at: u64,
    ownership_nonce: String,
    ownership_sig: String,
}

#[derive(Default)]
pub struct DirectoryPendingState {
    pending: Mutex<HashMap<String, PendingDirectory>>,
}
impl DirectoryPendingState {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingDirectory>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Managed Tauri state wrapper for in-flight directory ceremonies.
pub struct DirectoryPendingManaged(pub DirectoryPendingState);

pub fn build_directory_pending_state() -> DirectoryPendingManaged {
    DirectoryPendingManaged(DirectoryPendingState::default())
}

/// The lower-cased, `@`-stripped handle key — the directory's uniqueness/lookup key. MUST match the
/// authority's `handleKeyOf` (citrate-identity directory.ts) byte-for-byte or a signature never matches.
fn handle_key(handle: &str) -> String {
    handle.trim_start_matches('@').to_lowercase()
}

/// The EXACT directory-scoped statement the wallet signs to PUBLISH. Ported byte-for-byte from the
/// authority's `buildDirectoryPublishStatement` — deterministic + case-folded so both sides derive the
/// identical string (lower-cased address, normalized handle key, integer bound_at).
fn directory_publish_statement(
    platform: &str,
    handle_key: &str,
    address: &str,
    bound_at: u64,
) -> String {
    format!(
        "citrate-directory-binding:v1:{platform}:{handle_key}:{}:{bound_at}",
        address.to_lowercase()
    )
}

/// The EXACT statement the wallet signs to REVOKE (no timestamp — re-revoking is idempotent). Ported
/// from the authority's `buildDirectoryRevokeStatement`.
fn directory_revoke_statement(platform: &str, handle_key: &str, address: &str) -> String {
    format!(
        "citrate-directory-revoke:v1:{platform}:{handle_key}:{}",
        address.to_lowercase()
    )
}

/// The `personal_sign` ceremony intent every social and directory signature uses. None of these
/// texts names a chain, so they are not network-bound; the wallet's network gate still refuses
/// them while no network is set (K6).
fn wallet_sign_intent(origin: String, text: &str) -> SignatureIntent {
    SignatureIntent {
        origin,
        kind: IntentKind::PersonalSign,
        chain_id: CHAIN_ID,
        raw: hex::encode(text.as_bytes()),
    }
}

/// The EIP-191 message the human sees + signs — plain, verbatim at the ceremony.
fn binding_message(network: &str, handle: &str, address: &str, nonce: &str) -> String {
    format!(
        "Citrate identity binding\nNetwork: {network}\nHandle: @{handle}\nAddress: {address}\nNonce: {nonce}\n\nSigning proves this wallet controls this social account. Shared only with your groups, never published."
    )
}

// ---------------------------------------------------------------------------
// Tauri command surface (I-2: none returns a token or a raw signature buffer)
// ---------------------------------------------------------------------------

/// `social_status` — the device-local linked identities (no token/signature; verified derived).
#[tauri::command]
pub async fn social_status(app_h: tauri::AppHandle) -> Result<Vec<LinkedIdentity>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || social_status_sync(app_h.clone())).await
}

/// Blocking body of [`social_status`]; reached only through [`crate::blocking::off_main`].
pub fn social_status_sync(app: tauri::AppHandle) -> Result<Vec<LinkedIdentity>, String> {
    Ok(load_links(&app).iter().map(LinkedIdentity::from).collect())
}

/// `social_start` — run the public-client OAuth link in the SYSTEM browser (async: the loopback
/// blocks off the main thread). Returns the unverified, private link; the token is not kept.
#[tauri::command]
pub async fn social_start(
    app: tauri::AppHandle,
    network: String,
) -> Result<LinkedIdentity, String> {
    do_link(&app, &network)
}

/// `social_set_visibility` — set a link's visibility (private | groups). Narrowing takes effect now.
#[tauri::command]
pub async fn social_set_visibility(
    app_h: tauri::AppHandle,
    network: String,
    visibility: String,
) -> Result<LinkedIdentity, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        social_set_visibility_sync(app_h.clone(), network, visibility)
    })
    .await
}

/// Blocking body of [`social_set_visibility`]; reached only through [`crate::blocking::off_main`].
pub fn social_set_visibility_sync(
    app: tauri::AppHandle,
    network: String,
    visibility: String,
) -> Result<LinkedIdentity, String> {
    if visibility != "private" && visibility != "groups" {
        return Err("visibility must be 'private' or 'groups'".to_string());
    }
    let mut links = load_links(&app);
    let out = {
        let link = links
            .iter_mut()
            .find(|l| l.network == network)
            .ok_or_else(|| format!("{network} is not linked"))?;
        link.visibility = visibility;
        LinkedIdentity::from(&*link)
    };
    save_links(&app, &links)?;
    Ok(out)
}

/// `social_disconnect` — forget a link: wipe the keyring token (best-effort) + drop the local record.
#[tauri::command]
pub async fn social_disconnect(app_h: tauri::AppHandle, network: String) -> Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        social_disconnect_sync(app_h.clone(), st1, network)
    })
    .await
}

/// Blocking body of [`social_disconnect`]; reached only through [`crate::blocking::off_main`].
pub fn social_disconnect_sync(
    app: tauri::AppHandle,
    custody: tauri::State<'_, crate::custody::CustodyState>,
    network: String,
) -> Result<(), String> {
    // Remove a token an earlier build sealed for this network (see `keyring_slot`).
    let _ = custody.0.clear_slot(&keyring_slot(&network));
    let mut links = load_links(&app);
    links.retain(|l| l.network != network);
    save_links(&app, &links)
}

/// `social_verify_request` — open a ceremony over the exact binding message the wallet will sign.
/// Returns the [`CeremonyView`] the approval UI renders — NEVER a signature (I-2). The address is
/// read first so a locked vault fails before a one-time nonce is minted.
#[tauri::command]
pub async fn social_verify_request(
    app_h: tauri::AppHandle,
    network: String,
) -> Result<CeremonyView, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<SocialBindManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st3 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        social_verify_request_sync(app_h.clone(), st1, st2, st3, network)
    })
    .await
}

/// Blocking body of [`social_verify_request`]; reached only through [`crate::blocking::off_main`].
pub fn social_verify_request_sync(
    app: tauri::AppHandle,
    bind: tauri::State<'_, SocialBindManaged>,
    custody: tauri::State<'_, crate::custody::CustodyState>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    network: String,
) -> Result<CeremonyView, String> {
    let handle = {
        let links = load_links(&app);
        let link = links
            .iter()
            .find(|l| l.network == network)
            .ok_or_else(|| format!("{network} is not linked"))?;
        if link.binding.is_some() {
            return Err(format!("{network} is already verified"));
        }
        link.handle.clone()
    };
    let info = crate::wallet::address(&custody.0).map_err(|e| e.to_string())?;
    let nonce = random_state();
    let message = binding_message(&network, &handle, &info.address, &nonce);
    let view = ceremony
        .0
        .request(wallet_sign_intent(format!("social:{network}"), &message));
    bind.0.lock().insert(
        view.id.clone(),
        PendingBind {
            network,
            address: info.address,
            nonce,
        },
    );
    Ok(view)
}

/// `social_verify_approve` — the human approved: sign the binding at the ceremony (the vault key
/// signs; Rule 3), record the `IdentityBinding`, and flip `verified`. Returns the updated link. The
/// signature is stored device-local, never returned as a raw buffer.
#[tauri::command]
pub async fn social_verify_approve(
    app_h: tauri::AppHandle,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<SocialBindManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st3 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        social_verify_approve_sync(app_h.clone(), st1, st2, st3, id, raw_ack)
    })
    .await
}

/// Blocking body of [`social_verify_approve`]; reached only through [`crate::blocking::off_main`].
pub fn social_verify_approve_sync(
    app: tauri::AppHandle,
    bind: tauri::State<'_, SocialBindManaged>,
    custody: tauri::State<'_, crate::custody::CustodyState>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    // Read (do not remove) so a raw-ack refusal can be retried with the ack.
    let pending = bind
        .0
        .lock()
        .get(&id)
        .cloned()
        .ok_or_else(|| "no pending verification for that request".to_string())?;
    let sig = ceremony
        .0
        .approve(&custody.0, &id, raw_ack)
        .map_err(|e| e.to_string())?;
    bind.0.lock().remove(&id);

    let mut links = load_links(&app);
    let out = {
        let link = links
            .iter_mut()
            .find(|l| l.network == pending.network)
            .ok_or_else(|| "the link was removed before verification completed".to_string())?;
        link.binding = Some(Binding {
            address: pending.address,
            nonce: pending.nonce,
            signature: format!("0x{}", sig.sig_hex),
            bound_at: now_unix(),
        });
        LinkedIdentity::from(&*link)
    };
    save_links(&app, &links)?;
    Ok(out)
}

/// `social_verify_forget` — drop a pending verification whose ceremony the human rejected.
#[tauri::command]
pub fn social_verify_forget(
    bind: tauri::State<'_, SocialBindManaged>,
    id: String,
) -> Result<(), String> {
    bind.0.lock().remove(&id);
    Ok(())
}

/// The face a viewer may see for an address — a verified, group-visible handle.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedIdentity {
    pub address: String,
    pub network: String,
    pub handle: String,
}

/// `social_resolve` — given member addresses, return the verified, group-visible handles this
/// device can resolve. TODAY that's the user's OWN binding(s); cross-member handles arrive when
/// bindings are shared server-blind to groups (ADR D1 — the follow-up). PRIVATE links never resolve
/// to anyone (D2), and only a verified binding (a wallet signature) ever produces a face (D3).
#[tauri::command]
pub async fn social_resolve(
    app_h: tauri::AppHandle,
    addresses: Vec<String>,
) -> Result<Vec<ResolvedIdentity>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || social_resolve_sync(app_h.clone(), addresses)).await
}

/// Blocking body of [`social_resolve`]; reached only through [`crate::blocking::off_main`].
pub fn social_resolve_sync(
    app: tauri::AppHandle,
    addresses: Vec<String>,
) -> Result<Vec<ResolvedIdentity>, String> {
    // Own verified + group-visible bindings (self-resolution): verified only (D3), private never
    // resolves to others (D2).
    let own: Vec<Face> = load_links(&app)
        .iter()
        .filter_map(|l| {
            let b = l.binding.as_ref()?;
            (l.visibility == "groups").then(|| Face {
                address: b.address.clone(),
                network: l.network.clone(),
                handle: l.handle.clone(),
            })
        })
        .collect();
    // Foreign bindings shared to us by group members (already recover-verified on ingest, D1).
    let foreign: Vec<Face> = load_foreign(&app)
        .into_iter()
        .map(|f| Face {
            address: f.address,
            network: f.network,
            handle: f.handle,
        })
        .collect();
    // L4-WP08: a group identity resolves through a verified link; this device's own group
    // identity resolves to its own wallet once its own link is signed.
    let own_link = crate::lanes::l4::comms_link::own_link(&app);
    Ok(resolve_faces(&addresses, &own, &foreign, |c| {
        let c = crate::comms::canonical_address(c)?;
        match &own_link {
            Some((comms, wallet)) if *comms == c => Some(wallet.clone()),
            _ => crate::lanes::l4::comms_link::linked_wallet(&app, &c),
        }
    }))
}

/// A verified, group-visible face held on this device, keyed by its binding (wallet) address.
#[derive(Clone)]
struct Face {
    address: String,
    network: String,
    handle: String,
}

/// The faces for each asked address: those whose binding address is the asked address itself, or
/// the wallet a verified group identity link ties it to (`wallet_of`). Each comes back under the
/// address it was asked as. Matching is case-insensitive and exact; nothing else maps addresses.
fn resolve_faces(
    asked: &[String],
    own: &[Face],
    foreign: &[Face],
    wallet_of: impl Fn(&str) -> Option<String>,
) -> Vec<ResolvedIdentity> {
    let same = |a: &str, b: &str| {
        crate::comms::canonical_address(a).is_some()
            && crate::comms::canonical_address(a) == crate::comms::canonical_address(b)
    };
    let mut out = Vec::new();
    for a in asked {
        let linked = wallet_of(a);
        for f in own.iter().chain(foreign.iter()) {
            let direct = same(&f.address, a);
            let via_link = linked.as_deref().is_some_and(|w| same(&f.address, w));
            if direct || via_link {
                out.push(ResolvedIdentity {
                    address: if direct { f.address.clone() } else { a.clone() },
                    network: f.network.clone(),
                    handle: f.handle.clone(),
                });
            }
        }
    }
    out
}

/// Whether the relay `sender` may share a binding naming `binding_address`: the wallet itself, or a
/// group identity whose verified link (`wallet_of`) names that wallet (L4-WP08, D12).
fn sender_may_share(
    sender: &str,
    binding_address: &str,
    wallet_of: impl Fn(&str) -> Option<String>,
) -> bool {
    if sender.to_lowercase() == binding_address.to_lowercase() {
        return true;
    }
    let linked = wallet_of(sender);
    let wallet = crate::comms::canonical_address(binding_address);
    wallet.is_some() && linked.as_deref().and_then(crate::comms::canonical_address) == wallet
}

/// `social_export_binding` — the shareable payload for a verified, group-visible link (or null). The
/// caller rides it over the ciphertext-only group relay (server-blind); it carries no token.
#[tauri::command]
pub async fn social_export_binding(
    app_h: tauri::AppHandle,
    network: String,
) -> Result<Option<ExportedBinding>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || social_export_binding_sync(app_h.clone(), network)).await
}

/// Blocking body of [`social_export_binding`]; reached only through [`crate::blocking::off_main`].
pub fn social_export_binding_sync(
    app: tauri::AppHandle,
    network: String,
) -> Result<Option<ExportedBinding>, String> {
    let links = load_links(&app);
    Ok(links.iter().find_map(|l| {
        if l.network != network || l.visibility != "groups" {
            return None;
        }
        let b = l.binding.as_ref()?;
        Some(ExportedBinding {
            network: l.network.clone(),
            handle: l.handle.clone(),
            address: b.address.clone(),
            nonce: b.nonce.clone(),
            signature: b.signature.clone(),
        })
    }))
}

/// `social_ingest_binding` — accept a peer's binding received over the relay. VERIFIES before
/// trusting: the message `sender` must equal the claimed address AND the signature must recover to
/// it (recover_personal over the exact binding message). Only then is the face stored. Returns
/// whether it was accepted. This is the gate that stops anyone asserting a handle for an address
/// they don't control.
#[tauri::command]
pub async fn social_ingest_binding(
    app_h: tauri::AppHandle,
    sender: String,
    binding: ExportedBinding,
) -> Result<bool, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || social_ingest_binding_sync(app_h.clone(), sender, binding))
        .await
}

/// Blocking body of [`social_ingest_binding`]; reached only through [`crate::blocking::off_main`].
pub fn social_ingest_binding_sync(
    app: tauri::AppHandle,
    sender: String,
    binding: ExportedBinding,
) -> Result<bool, String> {
    // 1. the sharer must be the wallet the binding names, or a group identity a verified link
    //    ties to that wallet (L4-WP08; the relay attributes the message to `sender`).
    if !sender_may_share(&sender, &binding.address, |c| {
        crate::lanes::l4::comms_link::linked_wallet(&app, c)
    }) {
        return Ok(false);
    }
    // 2. the signature must recover to that address over the EXACT binding message (D3).
    let message = binding_message(
        &binding.network,
        &binding.handle,
        &binding.address,
        &binding.nonce,
    );
    let recovered = crate::wallet::recover_personal_hex(message.as_bytes(), &binding.signature)
        .map_err(|e| e.to_string())?;
    if recovered.to_lowercase() != binding.address.to_lowercase() {
        return Ok(false);
    }
    // 3. accepted — upsert the foreign face (keyed by address+network).
    let mut foreign = load_foreign(&app);
    foreign.retain(|f| {
        !(f.address.eq_ignore_ascii_case(&binding.address) && f.network == binding.network)
    });
    foreign.push(ForeignBinding {
        network: binding.network,
        handle: binding.handle,
        address: binding.address,
        seen_at: now_unix(),
    });
    save_foreign(&app, &foreign)?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// #61 — directory commands (opt-in find-via-X publish + lookup/search).
// ---------------------------------------------------------------------------

/// Load the verified binding for `network`, erroring if the link is missing or unverified. Only a
/// verified link can be published (this IS the app-side OAuth gate the directory relies on).
fn verified_binding(app: &tauri::AppHandle, network: &str) -> Result<(String, Binding), String> {
    let links = load_links(app);
    let link = links
        .iter()
        .find(|l| l.network == network)
        .ok_or_else(|| format!("{network} is not linked"))?;
    let binding = link
        .binding
        .clone()
        .ok_or_else(|| format!("{network} must be verified before you can publish it"))?;
    Ok((link.handle.clone(), binding))
}

/// `directory_publish_request` — open a ceremony over the directory-scoped PUBLISH statement the
/// wallet will sign (opt-in find-via-X). Returns the [`CeremonyView`]; signs nothing (I-2). Requires a
/// verified link (the OAuth ownership proof already happened); the ownership proof is reused as-is.
#[tauri::command]
pub async fn directory_publish_request(
    app_h: tauri::AppHandle,
    network: String,
) -> Result<CeremonyView, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<DirectoryPendingManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_publish_request_sync(app_h.clone(), st1, st2, network)
    })
    .await
}

/// Blocking body of [`directory_publish_request`]; reached only through [`crate::blocking::off_main`].
pub fn directory_publish_request_sync(
    app: tauri::AppHandle,
    dir: tauri::State<'_, DirectoryPendingManaged>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    network: String,
) -> Result<CeremonyView, String> {
    let (handle, binding) = verified_binding(&app, &network)?;
    let hk = handle_key(&handle);
    let bound_at = now_unix();
    let statement = directory_publish_statement(&network, &hk, &binding.address, bound_at);
    let view = ceremony.0.request(wallet_sign_intent(
        format!("directory:publish:{network}"),
        &statement,
    ));
    dir.0.lock().insert(
        view.id.clone(),
        PendingDirectory {
            network,
            handle,
            address: binding.address,
            publish: Some(PendingPublish {
                bound_at,
                ownership_nonce: binding.nonce,
                ownership_sig: binding.signature,
            }),
        },
    );
    Ok(view)
}

/// `directory_publish_approve` — the human approved: sign the directory statement at the ceremony,
/// then POST the binding (ownership proof + fresh sig) to the authority with the member's Bearer.
/// Marks the link published on success. Honest error on a rejected proof / stale write (Rule 1).
#[tauri::command]
pub async fn directory_publish_approve(
    app_h: tauri::AppHandle,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<DirectoryPendingManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st3 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st4 = tauri::Manager::try_state::<crate::oidc::AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_publish_approve_sync(app_h.clone(), st1, st2, st3, st4, id, raw_ack)
    })
    .await
}

/// Blocking body of [`directory_publish_approve`]; reached only through [`crate::blocking::off_main`].
pub fn directory_publish_approve_sync(
    app: tauri::AppHandle,
    dir: tauri::State<'_, DirectoryPendingManaged>,
    custody: tauri::State<'_, crate::custody::CustodyState>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    auth: tauri::State<'_, crate::oidc::AuthState>,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    let pending = dir
        .0
        .lock()
        .get(&id)
        .cloned()
        .ok_or_else(|| "no pending directory publish for that request".to_string())?;
    let publish = pending
        .publish
        .clone()
        .ok_or_else(|| "that request is a revoke, not a publish".to_string())?;
    let sig = ceremony
        .0
        .approve(&custody.0, &id, raw_ack)
        .map_err(|e| e.to_string())?;
    // Only drop the pending record once the sign succeeded (a raw-ack refusal can be retried).
    dir.0.lock().remove(&id);
    let sig_hex = format!("0x{}", sig.sig_hex);
    auth.0
        .directory_publish(
            &pending.network,
            &pending.handle,
            &pending.address,
            None,
            publish.bound_at,
            &publish.ownership_nonce,
            &publish.ownership_sig,
            &sig_hex,
        )
        .map_err(|e| e.to_string())?;
    let mut links = load_links(&app);
    let out = {
        let link = links
            .iter_mut()
            .find(|l| l.network == pending.network)
            .ok_or_else(|| "the link was removed before publishing completed".to_string())?;
        link.directory_published = true;
        LinkedIdentity::from(&*link)
    };
    save_links(&app, &links)?;
    Ok(out)
}

/// `directory_unpublish_request` — open a ceremony over the directory REVOKE statement (remove a
/// published binding). Returns the [`CeremonyView`]; signs nothing.
#[tauri::command]
pub async fn directory_unpublish_request(
    app_h: tauri::AppHandle,
    network: String,
) -> Result<CeremonyView, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<DirectoryPendingManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_unpublish_request_sync(app_h.clone(), st1, st2, network)
    })
    .await
}

/// Blocking body of [`directory_unpublish_request`]; reached only through [`crate::blocking::off_main`].
pub fn directory_unpublish_request_sync(
    app: tauri::AppHandle,
    dir: tauri::State<'_, DirectoryPendingManaged>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    network: String,
) -> Result<CeremonyView, String> {
    let (handle, binding) = verified_binding(&app, &network)?;
    let hk = handle_key(&handle);
    let statement = directory_revoke_statement(&network, &hk, &binding.address);
    let view = ceremony.0.request(wallet_sign_intent(
        format!("directory:revoke:{network}"),
        &statement,
    ));
    dir.0.lock().insert(
        view.id.clone(),
        PendingDirectory {
            network,
            handle,
            address: binding.address,
            publish: None,
        },
    );
    Ok(view)
}

/// `directory_unpublish_approve` — sign the revoke statement at the ceremony, tombstone the binding at
/// the authority, and mark the link unpublished. Honest error on a failed revoke.
#[tauri::command]
pub async fn directory_unpublish_approve(
    app_h: tauri::AppHandle,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<DirectoryPendingManaged>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st2 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st3 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st4 = tauri::Manager::try_state::<crate::oidc::AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_unpublish_approve_sync(app_h.clone(), st1, st2, st3, st4, id, raw_ack)
    })
    .await
}

/// Blocking body of [`directory_unpublish_approve`]; reached only through [`crate::blocking::off_main`].
pub fn directory_unpublish_approve_sync(
    app: tauri::AppHandle,
    dir: tauri::State<'_, DirectoryPendingManaged>,
    custody: tauri::State<'_, crate::custody::CustodyState>,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    auth: tauri::State<'_, crate::oidc::AuthState>,
    id: String,
    raw_ack: bool,
) -> Result<LinkedIdentity, String> {
    let pending = dir
        .0
        .lock()
        .get(&id)
        .cloned()
        .ok_or_else(|| "no pending directory revoke for that request".to_string())?;
    if pending.publish.is_some() {
        return Err("that request is a publish, not a revoke".to_string());
    }
    let sig = ceremony
        .0
        .approve(&custody.0, &id, raw_ack)
        .map_err(|e| e.to_string())?;
    dir.0.lock().remove(&id);
    let sig_hex = format!("0x{}", sig.sig_hex);
    auth.0
        .directory_revoke(
            &pending.network,
            &pending.handle,
            &pending.address,
            &sig_hex,
        )
        .map_err(|e| e.to_string())?;
    let mut links = load_links(&app);
    let out = {
        let link = links
            .iter_mut()
            .find(|l| l.network == pending.network)
            .ok_or_else(|| "the link was removed before revoking completed".to_string())?;
        link.directory_published = false;
        LinkedIdentity::from(&*link)
    };
    save_links(&app, &links)?;
    Ok(out)
}

/// `directory_forget` — drop a pending directory ceremony the human rejected.
#[tauri::command]
pub fn directory_forget(
    dir: tauri::State<'_, DirectoryPendingManaged>,
    id: String,
) -> Result<(), String> {
    dir.0.lock().remove(&id);
    Ok(())
}

/// `directory_lookup` — resolve an EXACT social handle to a published address (find-via-X). `None`
/// when nobody opted in for that handle — never a guess (D-7). Bearer-gated in the authority.
#[tauri::command]
pub async fn directory_lookup(
    app_h: tauri::AppHandle,
    platform: String,
    handle: String,
) -> Result<Option<crate::oidc::DirectoryHit>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<crate::oidc::AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_lookup_sync(st0, platform, handle)
    })
    .await
}

/// Blocking body of [`directory_lookup`]; reached only through [`crate::blocking::off_main`].
pub fn directory_lookup_sync(
    auth: tauri::State<'_, crate::oidc::AuthState>,
    platform: String,
    handle: String,
) -> Result<Option<crate::oidc::DirectoryHit>, String> {
    auth.0
        .directory_lookup(&platform, handle.trim_start_matches('@'))
        .map_err(|e| e.to_string())
}

/// `directory_search` — typeahead over published handles (find-via-X). Honest-empty on no match.
#[tauri::command]
pub async fn directory_search(
    app_h: tauri::AppHandle,
    platform: String,
    query: String,
) -> Result<Vec<crate::oidc::DirectorySearchHit>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<crate::oidc::AuthState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        directory_search_sync(st0, platform, query)
    })
    .await
}

/// Blocking body of [`directory_search`]; reached only through [`crate::blocking::off_main`].
pub fn directory_search_sync(
    auth: tauri::State<'_, crate::oidc::AuthState>,
    platform: String,
    query: String,
) -> Result<Vec<crate::oidc::DirectorySearchHit>, String> {
    auth.0
        .directory_search(&platform, query.trim_start_matches('@'))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    /// The provider's token response never prints its token in `Debug`.
    #[test]
    fn token_response_debug_carries_no_token() {
        let tok: super::TokenResp =
            serde_json::from_str(r#"{"access_token":"FIXTURE-SOCIAL-VALUE","scope":"identify"}"#)
                .unwrap();
        let dbg = format!("{tok:?}");
        assert!(
            !dbg.contains("FIXTURE-SOCIAL-VALUE"),
            "token in Debug: {dbg}"
        );
    }

    use super::*;

    #[test]
    fn discord_is_configured_public_no_secret() {
        let cfg = net_cfg("discord").expect("discord configured");
        assert_eq!(cfg.client_id, "1543454988540444742");
        assert_eq!(cfg.scope, "identify");
        assert!(cfg.token.starts_with("https://"));
    }

    #[test]
    fn x_is_configured_public_no_secret() {
        let cfg = net_cfg("x").expect("x configured");
        assert_eq!(cfg.client_id, "MlItYlVLZHFZTkVHMWptZ1QyQV86MTpjaQ");
        assert!(cfg.scope.contains("users.read"));
        assert_eq!(cfg.userinfo, "https://api.twitter.com/2/users/me");
    }

    #[test]
    fn unknown_network_is_none() {
        assert!(net_cfg("myspace").is_none());
    }

    /// L6-WP16b: LinkedIn has no public PKCE client; it links through the identity relay and its
    /// signed assertion. X and Discord keep the PKCE path.
    #[test]
    fn linkedin_links_through_the_relay_not_pkce() {
        assert!(net_cfg("linkedin").is_none());
        assert!(links_via_relay("linkedin"));
        assert!(
            !links_via_relay("x") && !links_via_relay("discord") && !links_via_relay("myspace")
        );
    }

    /// The relay link is off in a build whose connections v2 flag is off, and says so.
    #[test]
    fn relay_link_off_names_the_reason() {
        let e = relay_link_gate("linkedin", false).unwrap_err();
        assert!(e.contains("not turned on in this build"), "{e}");
        assert!(relay_link_gate("linkedin", true).is_ok());
    }

    #[test]
    fn authorize_url_carries_pkce_and_loopback_no_secret() {
        let cfg = net_cfg("discord").unwrap();
        let u = authorize_url(&cfg, "st8", "chal");
        assert!(u.contains("response_type=code"));
        assert!(u.contains("code_challenge=chal"));
        assert!(u.contains("code_challenge_method=S256"));
        assert!(u.contains("client_id=1543454988540444742"));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8975%2Foauth%2Fcallback"));
        assert!(!u.to_lowercase().contains("client_secret"));
    }

    #[test]
    fn binding_message_names_all_fields() {
        let m = binding_message("discord", "dana", "0xabc", "n0nce");
        assert!(m.contains("Network: discord"));
        assert!(m.contains("Handle: @dana"));
        assert!(m.contains("Address: 0xabc"));
        assert!(m.contains("Nonce: n0nce"));
        assert!(m.contains("never published"));
    }

    #[test]
    fn verified_is_derived_from_binding_presence() {
        let mut s = StoredLink {
            network: "discord".into(),
            handle: "dana".into(),
            visibility: "private".into(),
            linked_at: 1,
            binding: None,
            directory_published: false,
        };
        assert!(!LinkedIdentity::from(&s).verified);
        assert!(!LinkedIdentity::from(&s).directory_published);
        s.binding = Some(Binding {
            address: "0xabc".into(),
            nonce: "n".into(),
            signature: "0xsig".into(),
            bound_at: 2,
        });
        assert!(LinkedIdentity::from(&s).verified);
    }

    /// #61 — the handle key is lower-cased + `@`-stripped, matching the authority's `handleKeyOf`.
    #[test]
    fn handle_key_matches_authority() {
        assert_eq!(handle_key("@Dana"), "dana");
        assert_eq!(handle_key("dana"), "dana");
        assert_eq!(handle_key("Dana_X.1"), "dana_x.1");
    }

    /// #61 — the directory-scoped statements MUST be byte-for-byte what citrate-identity's
    /// `buildDirectoryPublishStatement` / `buildDirectoryRevokeStatement` derive, or the signature the
    /// wallet produces never verifies server-side. Address is case-folded; publish carries `bound_at`.
    #[test]
    fn directory_statements_match_authority_format() {
        let addr = "0xABCdef0000000000000000000000000000000001";
        assert_eq!(
            directory_publish_statement("x", "dana", addr, 1_699_999_999),
            "citrate-directory-binding:v1:x:dana:0xabcdef0000000000000000000000000000000001:1699999999"
        );
        assert_eq!(
            directory_revoke_statement("discord", "dana", addr),
            "citrate-directory-revoke:v1:discord:dana:0xabcdef0000000000000000000000000000000001"
        );
    }

    // ---- K6: the network gate on the social and directory signatures ----

    #[derive(Default)]
    struct K6Keyring(std::sync::Mutex<HashMap<String, Vec<u8>>>);

    impl citrate_core_kit::custody::Keyring for K6Keyring {
        fn get(&self, a: &str) -> Result<Option<Vec<u8>>, citrate_core_kit::custody::CustodyError> {
            Ok(self.0.lock().unwrap().get(a).cloned())
        }
        fn set(&self, a: &str, s: &[u8]) -> Result<(), citrate_core_kit::custody::CustodyError> {
            self.0.lock().unwrap().insert(a.into(), s.to_vec());
            Ok(())
        }
        fn delete(&self, a: &str) -> Result<(), citrate_core_kit::custody::CustodyError> {
            self.0.lock().unwrap().remove(a);
            Ok(())
        }
    }

    fn k6_vault(tag: &str) -> (crate::custody::CustodyVault, std::path::PathBuf) {
        let p = std::env::temp_dir().join(format!(
            "citrate-core-social-k6-{tag}-{}.enc",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&p);
        let v = crate::custody::CustodyVault::new(Box::new(K6Keyring::default()), p.clone(), 0);
        v.init(&mut b"correct horse battery staple".to_vec())
            .expect("init");
        v.unlock(&mut b"correct horse battery staple".to_vec())
            .expect("unlock");
        crate::wallet::import(
            &v,
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
        )
        .expect("import");
        (v, p)
    }

    fn k6_gate(chain_id: Option<u64>) -> crate::rpc::ExpectedNetwork {
        crate::rpc::ExpectedNetwork {
            name: "k6-test".into(),
            chain_id,
            genesis_hash: chain_id.map(|_| {
                "0x1dcfc4909dd9fdcb0f03c823d627e4b2032cc86bef5fc4561030d6c64b9775f1".to_string()
            }),
        }
    }

    /// The social binding and the directory publish/revoke statements go through the same
    /// ceremony intent the commands build: refused with no network set, signed with one (they
    /// name no chain, so they are not network-bound).
    #[test]
    fn k6_social_and_directory_signatures_need_a_set_network() {
        let (v, p) = k6_vault("social");
        let addr = crate::wallet::address(&v).expect("address").address;
        let texts = [
            (
                "social:discord",
                binding_message("discord", "dana", &addr, "n1"),
            ),
            (
                "directory:publish:x",
                directory_publish_statement("x", "dana", &addr, 1_700_000_000),
            ),
            (
                "directory:revoke:x",
                directory_revoke_statement("x", "dana", &addr),
            ),
        ];
        let c = crate::ceremony::SignatureCeremony::new();
        for (origin, text) in &texts {
            let view = c.request(wallet_sign_intent(origin.to_string(), text));
            let r = crate::rpc::with_added_network_gate(k6_gate(None), || {
                c.approve(&v, &view.id, false)
            });
            match r {
                Err(e) => assert!(e.to_string().contains("no network set"), "{origin}: {e}"),
                Ok(_) => panic!("{origin}: signed with no network set"),
            }
            let view = c.request(wallet_sign_intent(origin.to_string(), text));
            let sig = crate::rpc::with_added_network_gate(k6_gate(Some(40204)), || {
                c.approve(&v, &view.id, false)
            })
            .expect("signed on a set network");
            let signer = citrate_core_kit::wallet::recover_personal_hex(
                text.as_bytes(),
                &format!("0x{}", sig.sig_hex),
            )
            .expect("recovers");
            assert!(signer.eq_ignore_ascii_case(&addr), "{origin}");
        }
        let _ = std::fs::remove_file(p);
    }
}

// 0.6.0 L4-WP01: characterization of resolve and ingest (test-only; see the file).
#[cfg(test)]
#[path = "lanes/l4/characterization/social_char_tests.rs"]
mod char_tests;

// L4-WP08b: comms senders and comms addresses through the group identity link.
#[cfg(test)]
#[path = "lanes/l4/social_link_tests.rs"]
mod link_tests;
