//! The authorization code flow for a remote MCP server (L6-WP06 step 3): PKCE S256 (discovery
//! already refused a server that does not advertise it), a fresh `state`, the client's exact
//! registered redirect, the RFC 8707 `resource` on both the authorization and the token request,
//! the RFC 9207 `iss` check on the callback, and a token sealed bound to that resource.

use super::discovery::Discovered;
use super::http::{self, McpHttp, Request};
use super::registration::{self, Choice, Client};
use super::store::{self, ClientRef, TokenRecord};
use super::{oauth_error_code, McpAuthError};
use crate::connections::oauth_client::relay::{RelayOp, RelayTransport};
use crate::connections::{ct_eq, now_unix, pct, random_state, ConnError, Pkce};
use crate::custody::CustodyVault;
use crate::secret::SecretString;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// One authorization in flight. `Debug` shows no secret.
pub(crate) struct AuthRequest {
    pub url: String,
    pub state: String,
    verifier: Zeroizing<String>,
    pub client: Client,
    pub discovered: Discovered,
    /// How this provider joins scopes, in the request and in the token answer: a space (RFC 6749
    /// section 3.3) unless the provider matrix row says otherwise (Slack: a comma).
    pub scope_sep: &'static str,
}

impl std::fmt::Debug for AuthRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthRequest")
            .field("client", &self.client)
            .field("resource", &self.discovered.resource_id)
            .finish()
    }
}

impl AuthRequest {
    /// The PKCE verifier, for tests that check the challenge derivation.
    #[cfg(test)]
    pub(crate) fn verifier(&self) -> &str {
        &self.verifier
    }
}

/// Build the authorization request: fresh state and PKCE pair, the client's exact redirect,
/// `resource` and the selected scopes.
pub(crate) fn begin(discovered: Discovered, client: Client) -> AuthRequest {
    let state = random_state();
    let pkce = Pkce::new();
    let mut q: Vec<(&str, String)> = vec![
        ("response_type", "code".into()),
        ("client_id", client.client_id().into()),
        ("redirect_uri", client.redirect_uri().into()),
        ("state", state.clone()),
        ("code_challenge", pkce.challenge.clone()),
        ("code_challenge_method", "S256".into()),
        ("resource", discovered.resource_id.clone()),
    ];
    // A fixed client row may name narrower scopes and the provider's separator (Slack).
    let row_scopes = match &client {
        Client::Relay { .. } => {
            registration::fixed_for(&discovered.auth_server.issuer, &discovered.resource)
                .and_then(|row| row.scopes)
        }
        _ => None,
    };
    let mut discovered = discovered;
    let scope_sep = match row_scopes {
        Some((scopes, sep)) => {
            discovered.scopes = scopes.iter().map(|s| s.to_string()).collect();
            sep
        }
        None => " ",
    };
    if !discovered.scopes.is_empty() {
        q.push(("scope", discovered.scopes.join(scope_sep)));
    }
    let query = q
        .iter()
        .map(|(k, v)| format!("{}={}", pct(k), pct(v)))
        .collect::<Vec<_>>()
        .join("&");
    let base = discovered.auth_server.authorization_endpoint.as_str();
    let join = if base.contains('?') { '&' } else { '?' };
    AuthRequest {
        url: format!("{base}{join}{query}"),
        state,
        verifier: pkce.verifier,
        client,
        discovered,
        scope_sep,
    }
}

/// What came back on the loopback. It has no `Debug`: the code is a bearer secret until
/// exchanged.
pub(crate) struct Callback {
    pub code: Option<Zeroizing<String>>,
    /// `None` when absent or repeated: a repeated `state` binds the callback to no request.
    pub state: Option<String>,
    pub iss: Option<String>,
    pub error: Option<String>,
    /// The callback carries both outcomes (a `code` and an `error`), or repeats `iss`, `code` or
    /// `error`: it is refused by [`check_callback`] before any token request.
    ambiguous: bool,
}

/// Parse a callback target (`/oauth/callback?..`). The one parser for the MCP flow: the loopback
/// listener ([`await_callback`]) and the tests both go through it.
///
/// Each of `state`, `iss`, `code` and `error` may appear at most once, and `code` and `error`
/// never together (RFC 6749 sections 4.1.2 and 4.1.2.1 define them as two exclusive answers, each
/// parameter once). A repeated `state` leaves `state` unset (the callback is for no request); any
/// other repeat, or both outcomes, marks the callback ambiguous. Neither silently keeps one of
/// two values.
pub(crate) fn parse_callback(target: &str) -> Callback {
    let mut cb = Callback {
        code: None,
        state: None,
        iss: None,
        error: None,
        ambiguous: false,
    };
    let Ok(parsed) = url::Url::parse("http://127.0.0.1/").and_then(|b| b.join(target)) else {
        return cb;
    };
    let (mut n_code, mut n_state, mut n_iss, mut n_error) = (0u32, 0u32, 0u32, 0u32);
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => {
                n_code += 1;
                if !v.is_empty() {
                    cb.code = Some(Zeroizing::new(v.into_owned()));
                }
            }
            "state" => {
                n_state += 1;
                cb.state = Some(v.into_owned());
            }
            "iss" => {
                n_iss += 1;
                cb.iss = Some(v.into_owned());
            }
            "error" => {
                n_error += 1;
                cb.error = Some(v.into_owned());
            }
            _ => {}
        }
    }
    if n_state > 1 {
        cb.state = None;
    }
    cb.ambiguous = n_code > 1 || n_iss > 1 || n_error > 1 || (n_code > 0 && n_error > 0);
    cb
}

impl Callback {
    /// Whether this callback is for the flow whose `state` is `expected` (one `state`, equal in
    /// constant time). The listener answers anything else with a 400 and keeps waiting.
    pub(crate) fn is_for(&self, expected: &str) -> bool {
        self.state
            .as_deref()
            .is_some_and(|s| ct_eq(s.as_bytes(), expected.as_bytes()))
    }

    /// An unambiguous code answer (the listener shows "authorized" only for this).
    fn is_code(&self) -> bool {
        !self.ambiguous && self.error.is_none() && self.code.is_some()
    }
}

/// Whether the callback must carry the RFC 9207 `iss` for `req`.
///
/// Always when the server advertises it. Also for every CIMD or DCR client, advertised or not:
/// those clients share one loopback redirect across all issuers (the CIMD client id is the same
/// everywhere, and anyone can register a DCR client with that redirect), so a matching `state`
/// binds a callback to the pending request but not to its issuer. Without `iss`, a code another
/// authorization server issued could be sent, with the PKCE verifier, to this request's token
/// endpoint, which the metadata chose (the mix-up attack, RFC 9207 section 1). A fixed relay
/// client is exempt when its server does not advertise RFC 9207: its code goes only to the
/// relay's row for that provider, whose token endpoint is fixed in the relay, never to an
/// endpoint a metadata document named.
pub(crate) fn iss_required(req: &AuthRequest) -> bool {
    req.discovered.auth_server.iss_parameter_supported
        || !matches!(req.client, Client::Relay { .. })
}

/// Check a callback against its request, on both outcomes (a code or a provider error):
/// `state` (constant-time), then that the callback is unambiguous ([`parse_callback`]), then
/// `iss`, then the provider's error. `iss` must be present when
/// [`iss_required`]; whenever present it must equal the metadata `issuer` exactly (a callback
/// from another provider fails). Only `access_denied` is the member declining; any other error
/// becomes a fixed OAuth identifier ([`super::sanitize_code`]), never the text the server sent.
pub(crate) fn check_callback(
    req: &AuthRequest,
    cb: Callback,
) -> Result<Zeroizing<String>, McpAuthError> {
    match &cb.state {
        Some(s) if ct_eq(s.as_bytes(), req.state.as_bytes()) => {}
        _ => return Err(McpAuthError::StateMismatch),
    }
    if cb.ambiguous {
        return Err(McpAuthError::AmbiguousCallback);
    }
    let issuer = &req.discovered.auth_server.issuer;
    match cb.iss.as_deref() {
        Some(iss) if iss != issuer => return Err(McpAuthError::IssMismatch),
        None if iss_required(req) => return Err(McpAuthError::IssMismatch),
        _ => {}
    }
    if let Some(e) = cb.error.as_deref() {
        return Err(match super::sanitize_code(e) {
            "access_denied" => McpAuthError::Declined,
            code => McpAuthError::TokenRejected(code),
        });
    }
    cb.code.ok_or(McpAuthError::StateMismatch)
}

/// Wait on the loopback for this flow's callback. Every request is parsed by [`parse_callback`];
/// the first one carrying this flow's `state` ([`Callback::is_for`]) ends the wait and is handed
/// to [`check_callback`] whole (its `error`, `iss` and ambiguity kept). Anything else gets a 400
/// and the listener keeps waiting.
pub(in crate::connections) fn await_callback(
    listener: crate::connections::ConnectionListener,
    timeout: std::time::Duration,
    state: &str,
) -> Result<Callback, McpAuthError> {
    use crate::connections::CallbackPage;
    let classify = |target: &str| {
        let cb = parse_callback(target);
        if !cb.is_for(state) {
            return None;
        }
        let page = if cb.is_code() {
            CallbackPage::Authorized
        } else {
            CallbackPage::NotAuthorized
        };
        Some((cb, page))
    };
    match listener.wait_with(timeout, classify) {
        Ok(cb) => Ok(cb),
        Err(ConnError::Timeout) => Err(McpAuthError::Timeout),
        Err(ConnError::StateMismatch) => Err(McpAuthError::StateMismatch),
        Err(_) => Err(McpAuthError::Network),
    }
}

/// The trust policy for the URL handed to the system browser, enforced before it is opened:
/// https only, no user info or fragment, no `localhost`, an IP literal only when it is global
/// ([`http::check_url`], [`http::is_global_ip`]), and the origin must be the validated metadata
/// issuer's origin (scheme, host and effective port), or the authorize host the provider matrix
/// names for that issuer (`FixedClient::authorize_host`) on the issuer's scheme and port. A
/// different port on the issuer's host is another server and is refused. A metadata document
/// therefore cannot point the browser at an unrelated or internal origin by name or by address
/// literal.
///
/// Trust boundary: the system browser resolves the host name itself and follows the server's
/// redirects. Citrate Core does not see that DNS answer or those redirects, and does not apply
/// its public-address policy to the browser's connections (discovery applies it only to Core's
/// own metadata fetches). What this check guarantees is narrower: the only origins ever opened
/// are the validated issuer's own origin and the authorize host the provider matrix lists for
/// that issuer. Where the browser ends up from there (including a name that resolves to a
/// private address on the member's network) is decided by that issuer's DNS and the browser's
/// own TLS and network policy, as with any browser sign-in. Nothing the browser reaches is
/// trusted by Core: only the loopback callback is, and it is checked by [`check_callback`].
pub(crate) fn check_browser_url(req: &AuthRequest) -> Result<(), McpAuthError> {
    let u = url::Url::parse(&req.url).map_err(|_| McpAuthError::InsecureUrl)?;
    http::check_url(&u)?;
    let issuer = &req.discovered.auth_server.issuer;
    let iss = url::Url::parse(issuer).map_err(|_| McpAuthError::BadMetadata("issuer"))?;
    let issuer_host = iss
        .host_str()
        .map(str::to_ascii_lowercase)
        .ok_or(McpAuthError::BadMetadata("issuer"))?;
    let host = u
        .host_str()
        .map(str::to_ascii_lowercase)
        .ok_or(McpAuthError::InsecureUrl)?;
    let same_scheme_and_port = u.scheme() == iss.scheme()
        && u.port_or_known_default().is_some()
        && u.port_or_known_default() == iss.port_or_known_default();
    let listed = registration::fixed_for(issuer, &req.discovered.resource)
        .and_then(|row| row.authorize_host)
        .is_some_and(|h| h.eq_ignore_ascii_case(&host));
    if same_scheme_and_port && (host == issuer_host || listed) {
        Ok(())
    } else {
        Err(McpAuthError::BadMetadata("authorization_endpoint"))
    }
}

/// A token endpoint answer.
#[derive(Deserialize)]
pub(crate) struct Grant {
    pub access_token: SecretString,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<SecretString>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub scope: Option<String>,
    /// Tokens the same answer carried beside this grant's own (a Slack answer with a user token
    /// both at the top level and under `authed_user`, [`decode_grant_for`]). Never stored or
    /// sent as a bearer: a grant with any is refused, and [`exchange`] revokes them with it.
    #[serde(skip)]
    pub(crate) stray: Vec<SecretString>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("access_token", &"<redacted>")
            .field("expires_in", &self.expires_in)
            .field("stray", &self.stray.len())
            .finish()
    }
}

/// A Slack relay answer before it is a [`Grant`]. The relay's rebuilt body (citrate-identity
/// `docs/OAUTH_RELAY.md`, `src/oauth-relay/slack.ts`) carries the user token at the top level
/// (`oauth.v2.user.access`) or under `authed_user` (`oauth.v2.access`), with its own
/// `token_type`, `refresh_token`, `expires_in` and `scope`.
#[derive(Deserialize)]
struct SlackAnswer {
    #[serde(default)]
    access_token: Option<SecretString>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    refresh_token: Option<SecretString>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    authed_user: Option<SlackAuthedUser>,
}

#[derive(Deserialize)]
struct SlackAuthedUser {
    #[serde(default)]
    access_token: Option<SecretString>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    refresh_token: Option<SecretString>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
}

/// The fixed code a token answer is refused with when it carries tokens in two places, so which
/// one the grant is cannot be told ([`Grant::stray`]).
pub(crate) const AMBIGUOUS_GRANT: &str = "ambiguous_grant";

fn present(t: Option<SecretString>) -> Option<SecretString> {
    t.filter(|t| !t.is_blank())
}

impl SlackAnswer {
    /// The grant: the top-level token, or the `authed_user` one when the top level has none (its
    /// scope falls back to the top-level `scope`). Tokens in both places make every one of them
    /// stray on a grant built from the top level, so it is refused and revoked.
    fn into_grant(self) -> Option<Grant> {
        let user = self.authed_user;
        let top_access = present(self.access_token);
        let top_refresh = present(self.refresh_token);
        let (u_access, u_refresh, u_type, u_expires, u_scope) = match user {
            Some(u) => (
                present(u.access_token),
                present(u.refresh_token),
                u.token_type,
                u.expires_in,
                u.scope,
            ),
            None => (None, None, None, None, None),
        };
        if let Some(access_token) = top_access {
            let stray: Vec<SecretString> = u_access.into_iter().chain(u_refresh).collect();
            return Some(Grant {
                access_token,
                token_type: self.token_type,
                refresh_token: top_refresh,
                expires_in: self.expires_in,
                scope: self.scope,
                stray,
            });
        }
        let access_token = u_access?;
        Some(Grant {
            access_token,
            token_type: u_type,
            // A top-level refresh token beside an `authed_user` access token is not this grant's.
            stray: top_refresh.into_iter().collect(),
            refresh_token: u_refresh,
            expires_in: u_expires,
            scope: u_scope.or(self.scope),
        })
    }
}

/// The fixed code a successful token reply without an explicit Bearer `token_type` is refused
/// with ([`parse_grant`]).
pub(crate) const NOT_BEARER: &str = "token_type_not_bearer";

/// Parse a token endpoint reply: a non-2xx passes the server's OAuth `error` code through
/// (`invalid_grant` for an expired or replayed code); a 2xx must hold a non-empty access token
/// and an explicit `token_type` of `Bearer` (RFC 6749 section 5.1 makes `token_type` required;
/// RFC 6750 section 4 compares it ASCII case-insensitively, GitHub sends `bearer`). An absent,
/// null or other type is [`NOT_BEARER`]: the sealed record keeps no type, so only a confirmed
/// bearer token is ever stored and sent as `Authorization: Bearer`.
pub(crate) fn parse_grant(status: u16, body: &str) -> Result<Grant, McpAuthError> {
    let g = decode_grant(status, body)?;
    if !bearer_type(g.token_type.as_deref()) {
        return Err(McpAuthError::TokenRejected(NOT_BEARER));
    }
    Ok(g)
}

/// [`parse_grant`] for a reply to `client`: the same checks, with [`accepts_token_type`] in place
/// of the strict Bearer check.
pub(crate) fn parse_grant_for(
    client: &Client,
    status: u16,
    body: &str,
) -> Result<Grant, McpAuthError> {
    let g = decode_grant_for(client, status, body)?;
    if !g.stray.is_empty() {
        return Err(McpAuthError::TokenRejected(AMBIGUOUS_GRANT));
    }
    if !accepts_token_type(client, g.token_type.as_deref()) {
        return Err(McpAuthError::TokenRejected(NOT_BEARER));
    }
    Ok(g)
}

/// A token reply decoded, its `token_type` not yet checked: a non-2xx is the server's OAuth
/// `error` code; a 2xx must be JSON with a non-empty access token.
pub(crate) fn decode_grant(status: u16, body: &str) -> Result<Grant, McpAuthError> {
    if !(200..300).contains(&status) {
        return Err(McpAuthError::TokenRejected(oauth_error_code(body)));
    }
    let g: Grant = serde_json::from_str(body)
        .map_err(|_| McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR))?;
    if g.access_token.is_blank() {
        return Err(McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR));
    }
    Ok(g)
}

/// [`decode_grant`] for a reply to `client`: the Slack relay row also reads a token under
/// `authed_user` ([`SlackAnswer`]); every other client reads the RFC 6749 top-level fields only.
pub(crate) fn decode_grant_for(
    client: &Client,
    status: u16,
    body: &str,
) -> Result<Grant, McpAuthError> {
    if !is_slack_relay(client) || !(200..300).contains(&status) {
        return decode_grant(status, body);
    }
    let a: SlackAnswer = serde_json::from_str(body)
        .map_err(|_| McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR))?;
    a.into_grant()
        .ok_or(McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR))
}

fn is_slack_relay(client: &Client) -> bool {
    matches!(client, Client::Relay { provider, .. } if *provider == SLACK_USER_TOKEN_PROVIDER)
}

fn bearer_type(token_type: Option<&str>) -> bool {
    token_type.is_some_and(|t| t.eq_ignore_ascii_case("bearer"))
}

/// The fixed relay provider whose token answer is a Slack user token, `token_type` `user`
/// (citrate-identity `docs/OAUTH_RELAY.md`: the relay passes only Slack user tokens and refuses
/// any other type). Slack's MCP server takes that token as a Bearer.
const SLACK_USER_TOKEN_PROVIDER: &str = "slack";

/// Whether a token answer for `client` may be stored and sent as `Authorization: Bearer`: an
/// explicit `Bearer` (any case) for every client, and `user` only for the Slack relay row.
pub(crate) fn accepts_token_type(client: &Client, token_type: Option<&str>) -> bool {
    if bearer_type(token_type) {
        return true;
    }
    is_slack_relay(client) && token_type.is_some_and(|t| t.eq_ignore_ascii_case("user"))
}

/// The form fields every token request carries for `client` (client id and, for a confidential
/// DCR client using the form, its secret).
pub(crate) fn client_fields<'a>(client: &'a Client, form: &mut Vec<(&'static str, &'a str)>) {
    form.push(("client_id", client.client_id()));
    if let Client::Confidential {
        secret,
        basic: false,
        ..
    } = client
    {
        form.push(("client_secret", secret.expose()));
    }
}

/// Post a token-endpoint form (direct clients) and parse the grant for `client`.
pub(crate) fn post_token_form(
    net: &dyn McpHttp,
    token_endpoint: &url::Url,
    client: &Client,
    form: &[(&str, &str)],
) -> Result<Grant, McpAuthError> {
    let reply = send_token_form(net, token_endpoint, client, form)?;
    parse_grant_for(client, reply.status, &reply.body)
}

/// Post a token-endpoint form (direct clients); the reply is not parsed.
pub(crate) fn send_token_form(
    net: &dyn McpHttp,
    token_endpoint: &url::Url,
    client: &Client,
    form: &[(&str, &str)],
) -> Result<http::Reply, McpAuthError> {
    let basic = match client {
        Client::Confidential {
            client_id,
            secret,
            basic: true,
        } => Some((client_id.as_str(), secret.expose())),
        _ => None,
    };
    http::send(net, token_endpoint, Request::PostForm { form, basic })
}

/// Map a relay failure for an MCP flow.
///
/// The relay contract (citrate-identity `docs/OAUTH_RELAY.md`, [`RelayError`]) returns a
/// status and no body on a rejection, and does not carry the provider's OAuth `error`: the
/// relay's own error body can echo request fields, so it is never read. A rejected exchange is
/// therefore the fixed `relay_rejected`, also for an expired or replayed code on a fixed client.
/// Passing `invalid_grant` through needs the relay to return a recognized identifier and
/// `RelayError` to carry it; until then nothing more specific is claimed.
///
/// [`RelayError`]: crate::connections::oauth_client::relay::RelayError
pub(crate) fn relay_err(e: crate::connections::oauth_client::relay::RelayError) -> McpAuthError {
    match e.into_conn(ConnError::TokenExchange) {
        ConnError::NotSignedIn => McpAuthError::NotSignedIn,
        ConnError::RateLimited => McpAuthError::RateLimited,
        ConnError::NotConfigured => {
            McpAuthError::NotConfigured("the Citrate relay has no client for it")
        }
        ConnError::Network => McpAuthError::Network,
        _ => McpAuthError::TokenRejected("relay_rejected"),
    }
}

/// The relay token request: `{ code, code_verifier, redirect_uri, resource }`, borrowed.
#[derive(Serialize)]
struct RelayTokenRequest<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_uri: &'a str,
    resource: &'a str,
}

/// The relay revoke request: `{ token }` (the relay maps it to the provider's own field).
#[derive(Serialize)]
struct RelayRevokeRequest<'a> {
    token: &'a str,
}

/// The relay token body, serialized from borrowed fields into a presized zeroizing buffer
/// ([`http::json_zeroizing_str`]): the code and verifier are never copied into a plain string.
pub(crate) fn relay_token_body(
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
    resource: &str,
) -> Result<Zeroizing<String>, McpAuthError> {
    http::json_zeroizing_str(
        &RelayTokenRequest {
            code,
            code_verifier,
            redirect_uri,
            resource,
        },
        code.len() + code_verifier.len() + redirect_uri.len() + resource.len(),
    )
}

/// The relay revoke body, built the same way as [`relay_token_body`].
pub(crate) fn relay_revoke_body(token: &str) -> Result<Zeroizing<String>, McpAuthError> {
    http::json_zeroizing_str(&RelayRevokeRequest { token }, token.len())
}

/// Exchange `code` with the request's verifier, the same redirect and the same resource. A 2xx
/// grant whose `token_type` cannot be used ([`accepts_token_type`]) is refused, and the tokens
/// it minted are revoked best effort ([`revoke_unused`]) since nothing will store them.
pub(crate) fn exchange(
    net: &dyn McpHttp,
    relay: Option<&dyn RelayTransport>,
    req: &AuthRequest,
    code: &str,
) -> Result<Grant, McpAuthError> {
    let grant = exchange_unchecked(net, relay, req, code)?;
    if !grant.stray.is_empty() {
        revoke_unused(net, relay, req, &grant);
        return Err(McpAuthError::TokenRejected(AMBIGUOUS_GRANT));
    }
    if !accepts_token_type(&req.client, grant.token_type.as_deref()) {
        revoke_unused(net, relay, req, &grant);
        return Err(McpAuthError::TokenRejected(NOT_BEARER));
    }
    Ok(grant)
}

/// The exchange request and a decoded 2xx answer, `token_type` unchecked.
fn exchange_unchecked(
    net: &dyn McpHttp,
    relay: Option<&dyn RelayTransport>,
    req: &AuthRequest,
    code: &str,
) -> Result<Grant, McpAuthError> {
    let resource = req.discovered.resource_id.as_str();
    let redirect = req.client.redirect_uri();
    if let Client::Relay { provider, .. } = &req.client {
        let relay = relay.ok_or(McpAuthError::NotSignedIn)?;
        let body = relay_token_body(code, req.verifier.as_str(), redirect, resource)?;
        let out = relay
            .post(provider, RelayOp::Token, &body)
            .map_err(relay_err)?;
        return decode_grant_for(&req.client, 200, &out);
    }
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect),
        ("code_verifier", req.verifier.as_str()),
        ("resource", resource),
    ];
    client_fields(&req.client, &mut form);
    let reply = send_token_form(
        net,
        &req.discovered.auth_server.token_endpoint,
        &req.client,
        &form,
    )?;
    decode_grant_for(&req.client, reply.status, &reply.body)
}

/// The outcome of a connect, free of any secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Connected {
    pub connector_id: String,
    pub resource: String,
    pub client_kind: &'static str,
    pub scope: Option<String>,
    /// Requested scopes the server did not grant (it may grant less, RFC 6749 section 3.3).
    pub missing_scopes: Vec<String>,
    /// Some requested scopes were not granted: the connector is "limited".
    pub limited: bool,
}

/// The scopes in a token answer's `scope`, split on the provider's delimiter `sep`: a space for
/// RFC 6749 (section 3.3; a comma is legal inside a scope token there, so `read,archive` is one
/// scope), a comma only where the provider matrix row says so (Slack).
pub(crate) fn split_scopes<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    if sep == " " {
        s.split_ascii_whitespace().collect()
    } else {
        s.split(sep)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect()
    }
}

/// The requested scopes missing from `grant`, or `None` when the server did not say (RFC 6749
/// section 5.1: an absent `scope` means the requested scope was granted).
pub(crate) fn missing_from(req: &AuthRequest, grant: &Grant) -> Option<Vec<String>> {
    let granted = split_scopes(grant.scope.as_deref()?, req.scope_sep);
    Some(
        req.discovered
            .scopes
            .iter()
            .filter(|s| !granted.contains(&s.as_str()))
            .cloned()
            .collect(),
    )
}

/// The scope to seal for `grant`: the server's `scope` when it sent one, else the scopes this
/// request asked for, joined with the provider's separator (RFC 6749 section 5.1: an omitted
/// `scope` means the requested scope was granted). The sealed scope is therefore always what was
/// granted, so a later refresh that answers with less can be compared against it. `None` only
/// when nothing was requested and the server named nothing.
pub(crate) fn granted_scope(req: &AuthRequest, grant: &Grant) -> Option<String> {
    grant.scope.clone().or_else(|| {
        (!req.discovered.scopes.is_empty()).then(|| req.discovered.scopes.join(req.scope_sep))
    })
}

/// Best-effort revoke of a grant that will not be stored (none of the scopes were granted, or a
/// `token_type` that cannot be used):
/// the refresh token first, when there is one (RFC 7009 section 2.1: a server that supports
/// refresh token revocation should then drop the access tokens of that grant too), then the
/// access token. Each is a separate request with its `token_type_hint`; a fixed client revokes
/// through the relay, which takes `{ token }` only.
///
/// Limits: a server without a `revocation_endpoint` gets no request (the tokens lapse on their
/// own), a server that does not revoke access tokens (RFC 7009 makes that optional) keeps the
/// access token until it expires, and a failed revoke is not retried. Nothing is stored either
/// way.
fn revoke_unused(
    net: &dyn McpHttp,
    relay: Option<&dyn RelayTransport>,
    req: &AuthRequest,
    grant: &Grant,
) {
    revoke_grant(
        net,
        relay,
        &req.client,
        req.discovered.auth_server.revocation_endpoint.as_ref(),
        grant,
    );
}

/// A token reply for `client` that may be stored: [`parse_grant_for`], except that a 2xx grant
/// refused for its tokens (stray tokens, a `token_type` the client cannot use) is revoked first
/// ([`revoke_grant`]), since nothing will store it. The refresh path uses this.
pub(crate) fn parse_grant_or_revoke(
    net: &dyn McpHttp,
    relay: Option<&dyn RelayTransport>,
    client: &Client,
    revocation_endpoint: Option<&url::Url>,
    status: u16,
    body: &str,
) -> Result<Grant, McpAuthError> {
    let g = decode_grant_for(client, status, body)?;
    let refused = if !g.stray.is_empty() {
        Some(AMBIGUOUS_GRANT)
    } else if !accepts_token_type(client, g.token_type.as_deref()) {
        Some(NOT_BEARER)
    } else {
        None
    };
    match refused {
        Some(code) => {
            revoke_grant(net, relay, client, revocation_endpoint, &g);
            Err(McpAuthError::TokenRejected(code))
        }
        None => Ok(g),
    }
}

/// Revoke every token of `grant` best effort, as [`revoke_unused`] describes, for `client`.
fn revoke_grant(
    net: &dyn McpHttp,
    relay: Option<&dyn RelayTransport>,
    client: &Client,
    revocation_endpoint: Option<&url::Url>,
    grant: &Grant,
) {
    let mut tokens: Vec<(&str, &'static str)> = Vec::with_capacity(2);
    if let Some(rt) = grant.refresh_token.as_ref().filter(|t| !t.is_blank()) {
        tokens.push((rt.expose(), "refresh_token"));
    }
    tokens.push((grant.access_token.expose(), "access_token"));
    for t in &grant.stray {
        // A stray token's kind is not known; the relay takes `{ token }` only, and RFC 7009 makes
        // the hint optional (the server searches every kind).
        tokens.push((t.expose(), ""));
    }
    if let Client::Relay { provider, .. } = client {
        if let Some(relay) = relay {
            for (token, _) in &tokens {
                if let Ok(body) = relay_revoke_body(token) {
                    let _ = relay.post(provider, RelayOp::Revoke, &body);
                }
            }
        }
        return;
    }
    let Some(endpoint) = revocation_endpoint else {
        return;
    };
    let basic = match client {
        Client::Confidential {
            client_id,
            secret,
            basic: true,
        } => Some((client_id.as_str(), secret.expose())),
        _ => None,
    };
    for (token, hint) in tokens {
        let mut form: Vec<(&str, &str)> = vec![("token", token)];
        if !hint.is_empty() {
            form.push(("token_type_hint", hint));
        }
        client_fields(client, &mut form);
        let _ = http::send(net, endpoint, Request::PostForm { form: &form, basic });
    }
}

/// Seal `grant` for `connector_id`, bound to the request's resource and issuer. The write takes
/// the connector's lifecycle lock (`token_source::lifecycle_lock`).
pub(crate) fn seal_grant(
    vault: &CustodyVault,
    connector_id: &str,
    req: &AuthRequest,
    grant: Grant,
) -> Result<Connected, McpAuthError> {
    let now = now_unix();
    let auth = &req.discovered.auth_server;
    let missing_scopes = missing_from(req, &grant).unwrap_or_default();
    let scope = granted_scope(req, &grant);
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: connector_id.to_string(),
        resource: req.discovered.resource_id.clone(),
        issuer: auth.issuer.clone(),
        token_endpoint: auth.token_endpoint.as_str().to_string(),
        revocation_endpoint: auth
            .revocation_endpoint
            .as_ref()
            .map(|u| u.as_str().to_string()),
        client: ClientRef {
            kind: req.client.kind().to_string(),
            client_id: req.client.client_id().to_string(),
            provider: match &req.client {
                Client::Relay { provider, .. } => Some(provider.to_string()),
                _ => None,
            },
            redirect_uri: req.client.redirect_uri().to_string(),
        },
        access_token: grant.access_token,
        refresh_token: grant.refresh_token.filter(|t| !t.is_blank()),
        scope: scope.clone(),
        expires_at: grant.expires_in.map(|e| now.saturating_add(e)),
        connected_at: now,
        needs_refresh: false,
        missing_scopes: missing_scopes.clone(),
    };
    // Under the connector's lifecycle lock (shared with refresh and revoke): a refresh in flight
    // finishes first and then this record replaces its result, never the other way round.
    {
        let lock = super::token_source::lifecycle_lock(vault, connector_id);
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store::write(vault, &rec)?;
    }
    Ok(Connected {
        connector_id: connector_id.to_string(),
        resource: rec.resource.clone(),
        client_kind: req.client.kind(),
        scope,
        limited: !missing_scopes.is_empty(),
        missing_scopes,
    })
}

/// Complete an authorization from a callback target: check it, exchange, seal.
pub(crate) fn complete(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    relay: Option<&dyn RelayTransport>,
    connector_id: &str,
    req: &AuthRequest,
    cb: Callback,
) -> Result<Connected, McpAuthError> {
    let code = check_callback(req, cb)?;
    let grant = exchange(net, relay, req, &code)?;
    // Lead decision 2026-11-28: a granted subset is stored as "limited"; none granted is refused
    // and the token revoked.
    let none_granted = !req.discovered.scopes.is_empty()
        && missing_from(req, &grant).is_some_and(|m| m.len() == req.discovered.scopes.len());
    if none_granted {
        revoke_unused(net, relay, req, &grant);
        return Err(McpAuthError::ScopesDenied);
    }
    seal_grant(vault, connector_id, req, grant)
}

/// Discovery and client selection for `endpoint`, refusing up front what could never complete:
/// a CIMD or DCR client always needs the callback `iss` ([`iss_required`]), so a server that does
/// not advertise RFC 9207 is `IssUnsupported` before any registration POST, listener or browser
/// (the member would otherwise consent and then always fail at the callback). A fixed relay
/// client is exempt, as in [`iss_required`].
pub(super) fn prepare(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    endpoint: &url::Url,
) -> Result<(Discovered, Client), McpAuthError> {
    let discovered = super::discovery::discover(net, endpoint, &registration::fixed_metadata)?;
    let meta = &discovered.auth_server;
    let fixed = matches!(
        registration::choose(meta, &discovered.resource)?,
        Choice::Fixed(_)
    );
    if !fixed && !meta.iss_parameter_supported {
        return Err(McpAuthError::IssUnsupported);
    }
    let client = registration::resolve(net, vault, meta, &discovered.resource)?;
    Ok((discovered, client))
}

/// The whole connect: flag, discovery, registration, browser, callback, exchange, seal.
/// Blocking; the caller runs it off the main thread.
pub(crate) fn connect(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    relay: Option<&dyn RelayTransport>,
    connector_id: &str,
    endpoint: &url::Url,
    open: impl Fn(&str) -> Result<(), McpAuthError>,
) -> Result<Connected, McpAuthError> {
    if !super::mcp_remote_auth_enabled() {
        return Err(McpAuthError::Disabled);
    }
    store::token_slot(connector_id)?;
    if !vault.is_unlocked() {
        return Err(McpAuthError::Vault);
    }
    let (discovered, client) = prepare(net, vault, endpoint)?;
    if matches!(client, Client::Relay { .. }) && relay.is_none() {
        return Err(McpAuthError::NotSignedIn);
    }
    let listener =
        crate::connections::ConnectionListener::bind().map_err(|_| McpAuthError::PortInUse)?;
    let req = begin(discovered, client);
    check_browser_url(&req)?;
    open(&req.url)?;
    let cb = await_callback(listener, crate::connections::CALLBACK_TIMEOUT, &req.state)?;
    let out = complete(net, vault, relay, connector_id, &req, cb);
    let line = match &out {
        Ok(c) => format!(
            "mcp_auth: {connector_id} connected via {}; token sealed",
            c.client_kind
        ),
        Err(e) => format!(
            "mcp_auth: {connector_id} connect via {:?} failed: {e}",
            req.client
        ),
    };
    eprintln!("{}", crate::secret_shapes::redact(&line));
    out
}
