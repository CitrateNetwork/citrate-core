//! Lane L4's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L4.
//!
//! A new L4 module is declared here (`pub(crate) mod <name>;`, file `lanes/l4/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l4::<name>`, for example from a command path in
//! `commands/l4.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

/// L4-WP03: group chat history sealed on this device (D16).
/// L4-WP08a: the wallet to group identity link (AR-E5.3).
pub(crate) mod comms_link;
/// L4-WP09: the group identity link anchored on AnchorRegistry (member choice, flag default off).
pub(crate) mod comms_link_anchor;
pub(crate) mod groups_history;
pub(crate) mod hooks;
/// L4-WP18a: media dropped, pasted or picked into a chat, sealed on this device (AR-E7.1).
pub(crate) mod media_intake;
/// L4-WP18d: media intake reads only a path the member picked or dropped.
pub(crate) mod media_paths;
