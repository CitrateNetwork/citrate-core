//! L0-WP09 (planset v060, L0_INTEGRATION_SEAMS 5): the sign-off record check that gates a
//! feature flag, generalized from V60 MESH-2's CL-S4 check (`cluster_mesh.rs`) with its logic
//! unchanged. A flag whose row in `release/flags.json` says `"signoff": "required"` may be `true`
//! only when its record `release/signoffs/<id>.json` VERIFIES: the owner's and the security
//! lead's EIP-191 signatures recover to the keys registered for those roles in
//! `release/signoffs/signers.json`, and the packet copy committed beside the record
//! (`<id>_SIGNOFF_PACKET.md`) hashes to the signed sha256.
//!
//! **Beta single signer** (owner decision 2026-12-12, ADR-2026-12-13-l0-wp09w): until the
//! federation audit, a record for one of [`BETA_SINGLE_SIGNER_IDS`] (`ACP_CHAT`,
//! `HERMES_NODE_WRITE_TOOLS`; owner decision 2026-12-13) that carries `"beta_single_signer": true`
//! may have one person sign
//! both roles (the same registered key and the same GitHub handle). Both signatures are still
//! required, each over its own role's message. Without that field the two roles must be different
//! people, as before. The verifier logs every record that uses the exception; the audit reverts it.
//!
//! It is a build gate: only tests read it. A record for a security-sensitive item holds only a hash
//! of the reviewed packet, never the findings.

use serde::Deserialize;

/// Who may sign each role, repo-relative. Set by the owner; a role missing here means no record
/// can verify.
pub(crate) const SIGNERS: &str = "release/signoffs/signers.json";

/// The roles that must both sign, each by a different person (unless the record is a
/// [`Record::beta_single_signer`] record).
const ROLES: [&str; 2] = ["owner", "security-lead"];

/// One sign-off: its id (the record's `wp`, the record file's stem) and the repo the reviewed
/// packet lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spec {
    pub id: String,
    pub packet_repo: String,
}

/// Where a sign-off's packet lives when it is not citrate-core. Pinned here, not in
/// `release/flags.json`, so a table edit cannot move a packet to another repo (CL-S4 is
/// V60 MESH-2's cross-machine transport review, kept in citrate-cluster).
const PACKET_REPOS: [(&str, &str); 1] = [("CL-S4", "CitrateNetwork/citrate-cluster")];
const DEFAULT_PACKET_REPO: &str = "CitrateNetwork/citrate-core";

/// The repo sign-off `id`'s packet must live in.
pub(crate) fn packet_repo(id: &str) -> &'static str {
    PACKET_REPOS
        .iter()
        .find(|(k, _)| *k == id)
        .map_or(DEFAULT_PACKET_REPO, |(_, repo)| *repo)
}

/// The sign-off `id`, which a `required` row of `release/flags.json` must name.
pub(crate) fn spec(id: &str) -> Result<Spec, String> {
    let table = crate::flags::load()?;
    table
        .flags
        .iter()
        .filter_map(crate::flags::Row::signoff_id)
        .find(|s| s == id)
        .map(|id| Spec {
            packet_repo: packet_repo(&id).to_string(),
            id,
        })
        .ok_or_else(|| format!("release/flags.json names no sign-off {id}"))
}

/// The record of sign-off `id`, repo-relative.
pub(crate) fn record_path(id: &str) -> String {
    format!("release/signoffs/{id}.json")
}

/// The exact packet the signers reviewed, committed beside the record, repo-relative.
pub(crate) fn packet_path(id: &str) -> String {
    format!("release/signoffs/{id}_SIGNOFF_PACKET.md")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub wp: String,
    pub packet: Packet,
    pub signers: Vec<Signer>,
    /// Owner decision 2026-12-12 (beta, until the audit): one person may sign both roles. Absent
    /// means `false`: the owner and the security lead must be different people and keys.
    #[serde(default)]
    pub beta_single_signer: bool,
}

/// Owner decision 2026-12-13 (on #1735): the only sign-offs the beta single-signer exception
/// applies to. Every other sign-off (TRANSPORT_SIGNED_OFF, PQC_CLAIMS_ALLOWED, the mesh sign-off
/// CL-S4, and any later one) keeps the two-person rule even when its record carries the field.
pub(crate) const BETA_SINGLE_SIGNER_IDS: [&str; 2] = ["ACP_CHAT", "HERMES_NODE_WRITE_TOOLS"];

/// Whether record `r` of sign-off `id` may have one person sign both roles: it carries
/// `beta_single_signer: true` AND `id` is on [`BETA_SINGLE_SIGNER_IDS`].
pub(crate) fn beta_single_signer_applies(id: &str, r: &Record) -> bool {
    r.beta_single_signer && BETA_SINGLE_SIGNER_IDS.contains(&id)
}

/// The notice [`verify`] logs for a record that used the beta single-signer exception.
pub(crate) fn beta_single_signer_notice(id: &str, github: &str) -> String {
    format!(
        "sign-off {id}: one signer ({github}) signed both the owner and security-lead roles under \
         the beta single-signer exception (owner decision 2026-12-12); the audit reverts it"
    )
}

/// `release/signoffs/signers.json`: exactly one address per role.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    owner: String,
    #[serde(rename = "security-lead")]
    security_lead: String,
}

impl Registry {
    fn address(&self, role: &str) -> &str {
        if role == "owner" {
            &self.owner
        } else {
            &self.security_lead
        }
    }
}

/// The packet that was reviewed, pinned to a commit and a digest of the file at that commit.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Packet {
    pub repo: String,
    pub path: String,
    pub rev: String,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Signer {
    pub role: String,
    pub github: String,
    pub date: String,
    /// EIP-191 signature (65 bytes, hex) over [`signing_message`] by the role's registered key.
    pub sig: String,
}

/// What a signer signs: the sign-off id, the role, the person, the date and the pinned packet, one
/// field per line so no field can run into another.
pub(crate) fn signing_message(
    id: &str,
    role: &str,
    github: &str,
    date: &str,
    packet: &serde_json::Value,
) -> String {
    let f = |k: &str| packet[k].as_str().unwrap_or_default().to_string();
    format!(
        "citrate-core {id} sign-off v1\nrole: {role}\ngithub: {github}\ndate: {date}\nrepo: {}\npath: {}\nrev: {}\nsha256: {}",
        f("repo"),
        f("path"),
        f("rev"),
        f("sha256")
    )
}

/// Full check: [`validate`], then the committed packet copy hashes to `packet.sha256`, the
/// registry names a different address for each role, and each role's signature over
/// [`signing_message`] recovers to that role's registered address.
pub(crate) fn verify(spec: &Spec, text: &str, packet: &[u8], registry: &str) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let r = validate(spec, text)?;
    if hex::encode(Sha256::digest(packet)) != r.packet.sha256.to_ascii_lowercase() {
        return Err("the committed packet does not match the signed sha256".into());
    }
    // A struct, not a map: serde refuses a repeated key ("duplicate field") and, with
    // deny_unknown_fields, any role other than the two (review P3 on #631).
    let reg: Registry =
        serde_json::from_str(registry).map_err(|e| format!("signers registry: {e}"))?;
    let canon = |a: &str| a.trim().trim_start_matches("0x").to_ascii_lowercase();
    let packet_json = serde_json::json!({
        "repo": r.packet.repo, "path": r.packet.path,
        "rev": r.packet.rev, "sha256": r.packet.sha256,
    });
    let mut seen: Vec<String> = Vec::new();
    for role in ROLES {
        let want = canon(reg.address(role));
        if seen.contains(&want) && !beta_single_signer_applies(&spec.id, &r) {
            return Err("the owner and the security lead must be different keys".into());
        }
        seen.push(want.clone());
        let s = r
            .signers
            .iter()
            .find(|s| s.role == role)
            .ok_or_else(|| format!("no {role} signature"))?;
        let msg = signing_message(&spec.id, role, &s.github, &s.date, &packet_json);
        if crate::device_link::recover_eip191(&msg, &s.sig).as_deref() != Some(want.as_str()) {
            return Err(format!(
                "the {role} signature is not by the registered {role} key"
            ));
        }
    }
    if beta_single_signer_applies(&spec.id, &r) && single_signer(&r, &seen) {
        let who = r.signers.first().map_or("", |s| s.github.trim());
        eprintln!("{}", beta_single_signer_notice(&spec.id, who));
    }
    Ok(())
}

/// Whether one person holds both roles: the same registered key or the same GitHub handle.
pub(crate) fn single_signer(r: &Record, keys: &[String]) -> bool {
    let same_key = keys.len() == 2 && keys[0] == keys[1];
    let handles: Vec<String> = r
        .signers
        .iter()
        .map(|s| s.github.trim().to_ascii_lowercase())
        .collect();
    same_key || (handles.len() == 2 && handles[0] == handles[1])
}

fn hex_of_len(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `YYYY-MM-DD` with a plausible month and day.
fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|p| p.parse::<u32>().ok());
    matches!(
        (num(0..4), num(5..7), num(8..10)),
        (Some(y), Some(m), Some(d)) if y >= 2026 && (1..=12).contains(&m) && (1..=31).contains(&d)
    )
}

/// The record's shape: it is for `spec.id`, pins a packet in `spec.packet_repo` by commit and
/// digest, and carries exactly one well-formed signature per role, by different people (or, for a
/// `beta_single_signer` record of an allowlisted sign-off, possibly the same person).
pub(crate) fn validate(spec: &Spec, text: &str) -> Result<Record, String> {
    let r: Record =
        serde_json::from_str(text).map_err(|e| format!("not a sign-off record: {e}"))?;
    if r.wp != spec.id {
        return Err(format!("record is for {}, not {}", r.wp, spec.id));
    }
    if r.packet.repo != spec.packet_repo || r.packet.path.trim().is_empty() {
        return Err(format!("the packet must be a file in {}", spec.packet_repo));
    }
    if !hex_of_len(&r.packet.rev, 40) {
        return Err("packet.rev must be a full commit id".into());
    }
    if !hex_of_len(&r.packet.sha256, 64) {
        return Err("packet.sha256 must be the file's SHA-256".into());
    }
    let mut people: Vec<String> = Vec::new();
    if r.signers.len() != ROLES.len() {
        return Err(format!(
            "the record must have exactly one signature per role ({})",
            ROLES.join(", ")
        ));
    }
    for role in ROLES {
        let s = r
            .signers
            .iter()
            .find(|s| s.role == role)
            .ok_or_else(|| format!("no {role} signature"))?;
        if s.github.trim().is_empty() || !is_date(&s.date) {
            return Err(format!(
                "the {role} signature needs a GitHub handle and a date"
            ));
        }
        if !hex_of_len(s.sig.trim_start_matches("0x"), 130) {
            return Err(format!("the {role} signature must be 65 bytes of hex"));
        }
        let who = s.github.trim().to_ascii_lowercase();
        if people.contains(&who) && !beta_single_signer_applies(&spec.id, &r) {
            return Err("the owner and the security lead must be different people".into());
        }
        people.push(who);
    }
    Ok(r)
}

/// The gate a flag passes: `on` needs a record that [`verify`]s against the committed packet and
/// the signer registry; `off` needs nothing, but a record that has landed early must still
/// [`validate`]. `read` returns a repo-relative file's bytes, or `None` when it is absent.
pub(crate) fn gate(
    spec: &Spec,
    on: bool,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<(), String> {
    let record = read(&record_path(&spec.id));
    if !on {
        return match record {
            Some(r) => validate(spec, &String::from_utf8_lossy(&r)).map(|_| ()),
            None => Ok(()),
        };
    }
    let need = |path: String| read(&path).ok_or_else(|| format!("{path} is missing"));
    let record = record.ok_or_else(|| format!("{} is missing", record_path(&spec.id)))?;
    let packet = need(packet_path(&spec.id))?;
    let signers = need(SIGNERS.to_string())?;
    verify(
        spec,
        &String::from_utf8_lossy(&record),
        &packet,
        &String::from_utf8_lossy(&signers),
    )
}
