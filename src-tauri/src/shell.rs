//! citrate-core — open an external federation link in the system browser.
//!
//! Wires the previously-dead Commissary / tutorial / explorer "open ↗" links. The
//! URL is opened in the OS default browser (tauri-plugin-opener, same path as
//! `kyc_start`); the destination RP (Atlas, CitrateScan, …) runs its own OIDC
//! login. A real signed-in handoff (shared-authority SSO so the user arrives
//! already authenticated) is a later work-order item (WO-6) — this command only
//! carries the URL, no token.
//!
//! SAFETY: only `https://` URLs are opened. We never hand an arbitrary scheme to
//! the opener (no `file:`/`javascript:`/custom-scheme), so a malformed or hostile
//! catalog entry cannot drive the opener into a non-web target.

fn external_https(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    trimmed.starts_with("https://").then_some(trimmed)
}

/// Open an HTTPS link. Keep the platform launcher off the UI thread even
/// when a desktop helper takes time to start or cannot find a handler.
#[tauri::command]
pub async fn open_external(app: tauri::AppHandle, url: String) -> std::result::Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let target = external_https(&url)
        .ok_or_else(|| "open_external: only https URLs may be opened".to_string())?
        .to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        app.opener()
            .open_url(target, None::<&str>)
            .map_err(|_| "open_external: could not open the URL".to_string())
    })
    .await
    .map_err(|_| "open_external: could not open the URL".to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_https_is_accepted_by_the_guard() {
        let ok = |u: &str| super::external_https(u).is_some();
        assert!(ok("https://explorer.citrate.ai/tx/0xabc"));
        assert!(ok("  https://docs.citrate.ai/tutorials/x  "));
        assert!(!ok("http://explorer.citrate.ai"), "plain http rejected");
        assert!(!ok("file:///etc/passwd"), "file scheme rejected");
        assert!(!ok("javascript:alert(1)"), "javascript scheme rejected");
        assert!(!ok("citrate-core://x"), "custom scheme rejected");
    }
}
