// =====================================================================
// citrate-core — Connections (CX redesign, Pass 1) · new top-level surface
//
// Everything the node + agent can reach, in one place — built 1:1 from design/CitrateCore.dc.html.
// Five sections, each honest about its backing (Rule 1):
//   • Social identity (X / LinkedIn / Discord) — WIRED via bridge.social (ADR-2026-08-30):
//     loopback-PKCE OAuth ownership proof → keyring-sealed token → wallet-signed IdentityBinding via
//     the ceremony (Rule 3: the wallet signs). CONNECT-S3 repositions it to its REAL job — a verified
//     handle is your FACE to people you share a group with, and the reachability for invite-by-@handle.
//     It is NOT a friend/follower import (X/Discord OAuth doesn't expose that) and the copy says so.
//   • Accounts and services — L6-WP20c: the one list of every connection, from core's
//     `connectors_list` (marketplace/ConnectedTab.tsx): GitHub, Notion, Google Drive, Sheets and
//     Calendar (native OAuth), and the working-set MCP servers (Notion, Linear, Asana, HubSpot,
//     Slack, GitHub). Each row signs in and disconnects through core, and says "Connected" only
//     when the agent can use it; otherwise it says what is missing. No row is built here.
//     The member's own servers are added in the one editor, Hermes › Controls › MCP.
//   • Foundational models — routes to the real Models + Settings surfaces (no duplicate wiring).
//   • SaaS tools — Gmail is a disabled row that says so until L6-WP15 (it waits on Google's
//     review of the mail scope). Slack and Linear are rows of the list above.
//   • Webhooks — L6-WP17: endpoints saved by core with keychain signing secrets
//     (marketplace/WebhooksSection.tsx).
//
// The companion runbook (docs/CONNECTIONS_RUNBOOK.md) is the buildable checklist for turning every
// "pending backend" row here into a real connection.
// =====================================================================
import { useEffect, useState } from "react";
import { SurfaceProps } from "./shared";
import { bridge } from "../bridge";
import type { LinkedIdentity, SocialNetwork, SocialVisibility } from "../bridge/domains";
import { ConnectedTab } from "./marketplace/ConnectedTab";
import { WebhooksSection } from "./marketplace/WebhooksSection";
import { flag } from "../shell/flags";

// CONNECT-S3 — subcopy states the REAL payoff of linking a network: it becomes your face to people
// you share a group with, and the channel people use to invite you by @handle. Not a friend import.
const SOCIALS: { id: SocialNetwork; name: string; glyph: string; sub: string }[] = [
  { id: "x", name: "X", glyph: "X", sub: "your @handle becomes your face in groups · invite-by-@handle" },
  { id: "linkedin", name: "LinkedIn", glyph: "in", sub: "professional face in groups · verified you own it" },
  { id: "discord", name: "Discord", glyph: "DC", sub: "username as your face in groups · invite-by-@handle" },
];

// L6-WP16b: LinkedIn links through the identity relay with a signed assertion (core
// lanes/l6/social_assertion.rs), which ships behind the connections v2 flag; off, its row says so.
const relayOff = (id: SocialNetwork) => id === "linkedin" && !flag("CONNECTIONS_V2");

// L6-WP20c: Slack and Linear are rows of the one list (core offers their MCP servers for sign-in).
// Gmail stays an honest placeholder until L6-WP15.
const SAAS: { id: string; name: string; scope: string }[] = [
  { id: "gmail", name: "Gmail", scope: "read + draft (never send without approval)" },
];

// A section of the screen. Declared at module scope on purpose: a component declared inside
// `Connections` would be a new component on every render, and React would then unmount and
// remount everything under it (the connections list would re-read and drop an open confirmation).
function Section({ title, flag, children }: { title: string; flag?: string; children: React.ReactNode }) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <span className="eyebrow">{title}</span>
        {flag && (
          <span className="mono" style={{ fontSize: 9, letterSpacing: ".1em", textTransform: "uppercase", padding: "2px 8px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", background: "var(--warn-bg)" }}>
            {flag}
          </span>
        )}
      </div>
      {children}
    </div>
  );
}

export function Connections({ store }: SurfaceProps) {
  const [links, setLinks] = useState<LinkedIdentity[]>([]);
  const [linkBusy, setLinkBusy] = useState<string | null>(null);

  const loadSocial = async () => {
    try {
      setLinks(await bridge.social.status());
    } catch {
      /* honest-empty: no links wired yet (Rule 1) */
    }
  };
  useEffect(() => {
    void loadSocial();
  }, []);

  // Social identity — wired to bridge.social (ADR-2026-08-30). start() runs the OAuth ownership
  // proof (desktop); the wallet-signed IdentityBinding that makes it "verified" is the follow-up
  // step. On the scaffold, start/setVisibility/disconnect report honest Unavailable ("pending
  // backend") — no fake link is ever shown.
  const linkOf = (network: SocialNetwork): LinkedIdentity | undefined => links.find((l) => l.network === network);
  const linkSocial = async (network: SocialNetwork) => {
    setLinkBusy(network);
    try {
      await bridge.social.start(network);
      await loadSocial();
      store.toast("Account linked — set its visibility, then verify it with your wallet signature.");
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    } finally {
      setLinkBusy(null);
    }
  };
  const setVis = async (network: SocialNetwork, visibility: SocialVisibility) => {
    try {
      await bridge.social.setVisibility(network, visibility);
      await loadSocial();
      // Widening to groups shares the verified binding to your groups (server-blind, ADR D1).
      if (visibility === "groups") void store.shareSocialBindings();
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    }
  };
  const unlink = async (network: SocialNetwork) => {
    try {
      await bridge.social.disconnect(network);
      await loadSocial();
      store.toast("Unlinked — the binding is dropped and group members are tombstoned.");
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    }
  };

  return (
    <div style={{ padding: "20px 26px 24px", display: "flex", flexDirection: "column", gap: 16, maxWidth: 880 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
        <span style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 24 }}>Connections</span>
        <span className="mono" style={{ marginLeft: "auto", fontSize: 10, letterSpacing: ".06em", color: "var(--tx-3)" }}>
          everything your agent can reach — connect once, approve every effect
        </span>
      </div>

      {/* ---- Social identity (CONNECT-S3 — wired to bridge.social; repositioned to face + reachability) ---- */}
      <Section title="Social identity">
        <p style={{ fontSize: 12.5, lineHeight: 1.65, color: "var(--tx-2)", margin: "-2px 0 2px" }}>
          Link an account to give yourself a <strong>face</strong>: a verified <span className="mono">@handle</span> that people
          you share a group with can recognize, and the channel they use to <strong>invite you by @handle</strong> instead of a raw address.
        </p>
        <p className="mono" style={{ fontSize: 10, color: "var(--tx-3)", margin: 0, lineHeight: 1.6 }}>
          this does <strong>not</strong> import your followers, friends, or contacts — X and Discord don't share those. Linking only proves the handle is yours.
        </p>
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          {SOCIALS.map((so) => {
            const link = linkOf(so.id);
            const busy = linkBusy === so.id;
            return (
              <div key={so.id} style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
                <span className="mono" style={{ width: 28, height: 28, borderRadius: "var(--r-1)", border: "1px solid var(--line-2)", display: "inline-flex", alignItems: "center", justifyContent: "center", fontSize: 10, fontWeight: 600, color: "var(--tx-2)", flexShrink: 0 }}>{so.glyph}</span>
                <span style={{ flex: 1, minWidth: 0 }}>
                  <span style={{ display: "flex", alignItems: "baseline", gap: 8, flexWrap: "wrap" }}>
                    <span style={{ fontSize: 13, fontWeight: 500 }}>{link ? "@" + link.handle : so.name}</span>
                    {link?.verified && <span className="mono" style={{ fontSize: 9, letterSpacing: ".06em", padding: "1px 7px", borderRadius: 999, border: "1px solid var(--ok)", color: "var(--ok)", background: "var(--ok-bg)" }}>verified · proof of ownership</span>}
                    {link && !link.verified && <span className="mono" style={{ fontSize: 9, color: "var(--warn)" }}>unverified — sign to verify</span>}
                  </span>
                  <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>{link ? so.name : relayOff(so.id) ? "links through auth.citrate.ai · not available in this build" : so.sub}</span>
                </span>
                {link ? (
                  <>
                    {!link.verified && (
                      <button className="btn btn-secondary btn-sm" onClick={() => void store.verifySocial(so.id, () => { void loadSocial(); void store.shareSocialBindings(); })} title="Sign a wallet challenge to prove you own this account">
                        Verify
                      </button>
                    )}
                    {(["private", "groups"] as const).map((v) => (
                      <button key={v} className={"btn btn-sm " + (link.visibility === v ? "btn-secondary" : "btn-ghost")} onClick={() => void setVis(so.id, v)} title={v === "groups" ? "visible to people who share a group with you" : "visible to no one"}>
                        {v === "groups" ? "Groups" : "Private"}
                      </button>
                    ))}
                    {/* #61 — opt-in find-via-X: publish a VERIFIED handle↔address binding so people can
                        find you by handle. Self-published + revocable; a signed, human-approved action.
                        Only x/discord are directory platforms. */}
                    {link.verified && so.id !== "linkedin" && (
                      <button
                        className={"btn btn-sm " + (link.directoryPublished ? "btn-secondary" : "btn-ghost")}
                        onClick={() => void store.setDirectoryPublish(so.id, !link.directoryPublished, () => void loadSocial())}
                        title={link.directoryPublished ? "In the find-via-X directory — click to remove" : "Publish so people can find you by this handle (opt-in, revocable)"}
                      >
                        {link.directoryPublished ? "In directory ✓" : "Find-via-X"}
                      </button>
                    )}
                    <button className="btn btn-ghost btn-sm" onClick={() => void unlink(so.id)} style={{ color: "var(--tx-3)" }}>Unlink</button>
                  </>
                ) : (
                  <button className="btn btn-ghost btn-sm" disabled={busy || relayOff(so.id)} onClick={() => void linkSocial(so.id)}>{busy ? "…" : "Link"}</button>
                )}
              </div>
            );
          })}
        </div>
        <p className="mono" style={{ fontSize: 10, color: "var(--tx-3)", margin: 0, lineHeight: 1.6 }}>
          opt-in · private by default · verified with your wallet signature · set a handle to <strong>Groups</strong> and it becomes your face in the People directory and the add-member picker · the address↔identity binding is device-local and shared only to your groups (server-blind), never published (ADR-2026-08-30)
        </p>
      </Section>

      {/* ---- Accounts and services (L6-WP20c: the one list, from core's connectors_list) ---- */}
      <Section title="Accounts and services">
        <p data-testid="connections-meaning" style={{ fontSize: 12.5, lineHeight: 1.65, color: "var(--tx-2)", margin: "-2px 0 2px" }}>
          A row says <strong>Connected</strong> only when your agent can use it. <strong>Signed in</strong> means the sign-in is saved on this
          computer and the row says what is still missing.
        </p>
        <ConnectedTab />
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          {/* Your own MCP servers are saved by the one editor in Hermes › Controls › MCP
              (McpServersPanel, mcp_server_save), so this row routes there instead of a second form. */}
          <div style={{ display: "flex", gap: 10, padding: "12px 16px", alignItems: "center" }}>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>Your own MCP servers</span>
              <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>
                a local command or an https endpoint, reviewed before it is saved on this computer
              </span>
            </span>
            <a href="#/settings/mcp" data-testid="mcp-add-server-link" onClick={(e) => { e.preventDefault(); store.go("settings/mcp"); }} className="mono" style={{ fontSize: 10.5, color: "var(--accent-text)", textDecoration: "none" }}>Add server in Hermes › Controls › MCP →</a>
          </div>
        </div>
        <p className="mono" style={{ fontSize: 10, color: "var(--tx-3)", margin: 0, lineHeight: 1.6 }}>
          sign-in runs in your browser with PKCE · tokens are sealed on this computer and never reach this window · your agent can use Google Sheets and Google Calendar today, through its chat tools · until Google verifies the app, only accounts on its test list can connect a Google service
        </p>
      </Section>

      {/* ---- Foundational models (routes to real surfaces) ---- */}
      <Section title="Foundational models">
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>Local model</span>
              <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>runs on your node · powers chat + your agent</span>
            </span>
            <a href="#/models" onClick={(e) => { e.preventDefault(); store.go("models"); }} className="mono" style={{ fontSize: 10.5, color: "var(--accent-text)", textDecoration: "none" }}>Manage in Models →</a>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px" }}>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>Cloud providers</span>
              <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>your own vendor key, kept in this computer's keychain. Models shows which vendors this build can use</span>
            </span>
            {/* Cloud vendor connections live in Hermes › Controls › Details › Models (D-11). */}
            <a href="#/settings/models" data-testid="cloud-providers-link" onClick={(e) => { e.preventDefault(); store.go("settings/models"); }} className="mono" style={{ fontSize: 10.5, color: "var(--accent-text)", textDecoration: "none" }}>Manage in Hermes › Controls › Details › Models →</a>
          </div>
        </div>
      </Section>

      {/* ---- SaaS tools (NOT WIRED: Gmail, until L6-WP15) ---- */}
      <Section title="SaaS tools" flag="pending backend">
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          {SAAS.map((sa) => (
            <div key={sa.id} style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px", borderBottom: "1px solid var(--line-1)" }}>
              <span style={{ flex: 1, minWidth: 0 }}>
                <span style={{ display: "block", fontSize: 13, fontWeight: 500 }}>{sa.name}</span>
                <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>{sa.scope}</span>
              </span>
              <span className="mono" data-testid={`saas-${sa.id}-unavailable`} style={{ fontSize: 10, color: "var(--tx-3)" }}>
                not available in this build
              </span>
              <button className="btn btn-ghost btn-sm" disabled aria-disabled="true" title={`${sa.name} has no connector in this build`}>
                Connect
              </button>
            </div>
          ))}
        </div>
      </Section>

      {/* ---- Webhooks (L6-WP17a: saved by core; delivery is WP17b) ---- */}
      <WebhooksSection store={store} />
    </div>
  );
}
