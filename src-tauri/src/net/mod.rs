//! L7 networking (planset v060, lanes/L7_NETWORKING.md): many machines under one member.
//!
//! L7-WP01 freezes the lane's shared vocabulary here (section 3.2 and 3.3): which private link a
//! machine uses ([`link_security::LinkKind`]) and how far a link's protection goes
//! ([`link_security::LinkSecurity`]), plus the characterization suite that pins today's
//! networking behavior before any L7 work package changes it.
//!
//! The module is declared from `fleet.rs` (an L7 file) with `#[path]`, so it is `crate::fleet::net`
//! until L0's per-lane module tree (L0-WP04, `crate::lanes::l7`) gives it a lane home.
//!
//! - [`checklist`] (L7-WP08f): `net_link_checklist`, the one next step to link a second machine.
//! - [`cloudflare`] (L7-WP15): Cloudflare DNS records and Pages / Workers deploys planned for
//!   the agent, with L7's approval floor over L2's HIC engine (pure in part a).
//! - [`firewall`] (L7-WP04): which programs and ports the firewall must let in, read-only probe
//!   (`net_firewall_hints`).
//! - [`flags`] (L7-WP06): rollback flags in `<app data>/net/flags.json`
//!   (`net.tailscale.localapi=false` forces the Tailscale CLI path).
//! - [`fleet_sync`] (L7-WP07): tailnet peers matched to the member's linked machines; the
//!   per-group addresses the cluster daemon is asked to dial.
//! - [`link_choice`] (L7-WP08): the member's link choice, `net/link.json` (`net_choose_link`).
//! - [`link_security`] (L7-WP01): the link vocabulary; read by [`status`].
//! - [`machines`] (L7-WP08): the `net_machines` command, "Your machines".
//! - [`pq_pair`] (L7-WP12): the pairing exchange inside citrate-pqc's hybrid session, with the
//!   issuer's pairing key signing the transcript.
//! - [`mesh_addr`] (L7-WP07): a linked machine's PeerId from its DeviceLink, the per-group mesh
//!   port, the private-link dial address.
//! - [`private_links`] (L7-WP03): which addresses pairing may listen on (private links only).
//! - [`status`] (L7 section 3.1, 3.5): the `net_status` command and the `net://status-changed`
//!   watcher (started and stopped by `lanes/l7/hooks.rs`).
//! - [`warp`] (L7-WP17): Cloudflare WARP addresses told apart from tailnet ones.
//! - [`warp_cli`] (L7-WP17 part b): the WARP client's own answer, `warp-cli status` only (read-only).
//! - [`tailscale_local`] (L7-WP06): the read-only Tailscale LocalAPI client, asked first by
//!   `fleet_tailscale::detect_tailscale_via`.

pub(crate) mod checklist;
pub(crate) mod cloudflare;
pub(crate) mod firewall;
pub(crate) mod flags;
pub(crate) mod fleet_sync;
pub(crate) mod link_choice;
pub(crate) mod link_security;
pub(crate) mod machines;
pub(crate) mod mesh_addr;
pub(crate) mod pq_pair;
pub(crate) mod private_links;
pub(crate) mod status;
pub(crate) mod tailscale_local;
pub(crate) mod warp;
pub(crate) mod warp_cli;

#[cfg(test)]
mod characterization_tests;
