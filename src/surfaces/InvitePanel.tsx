// D-12 — the inviter's side of the one invite flow (a group owner or admin, in Groups › People):
// one [Invite someone] button that makes a link and copies it, and one Pending list with each open
// link (expiry, [Revoke]) and each incoming request (who, [Approve], [Decline]). Approve adds them
// through the normal AddMember / Welcome path. Nobody joins from the link alone.
// Data sources (Rule 7): bridge.invites.create / list / revoke / requests / approve / decline →
// src-tauri/src/invites.rs (this device's invites/pending.json and the relay's claims inbox).
import { useGroupSession } from "./groups/useGroupSession";
import { useEffect, useLayoutEffect, useState, useRef } from "react";
import { bridge } from "../bridge";
import type { HeldCheck, IncomingRequest, InviteView } from "../bridge/domains";
import type { Store } from "../shell/store";
import { compactInvite, expiryText, shortAddress } from "./inviteLink";

/** How often waiting requests are checked while the panel is open. */
export const REQUESTS_POLL_MS = 15_000;

/** The member-facing words for the outcome of a decline or revoke. */
export function declinedToast(notified: boolean): string {
  return notified
    ? "Declined. They'll see it in their app."
    : "Declined. Their app couldn't be told right now; their request shows as not approved once the link expires.";
}
export function revokedToast(notified: boolean): string {
  return notified
    ? "Invite revoked. It can't be used to join any more."
    : "Invite revoked. It can't be used to join any more. Anyone waiting on it couldn't be told right now; their request shows as not approved once the link expires.";
}

/** The member-facing words for a Check again on a held approval. */
export function checkedToast(r: HeldCheck): string {
  switch (r) {
    case "added":
      return "They're in the group. The invite is used up.";
    case "released":
      return "They aren't in the group, so the invite is open again. Approve their request again if you still want them in.";
    case "expired":
      return "They aren't in the group and the link has expired, so the invite is closed.";
    default:
      return "Nothing was waiting on this invite.";
  }
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e ?? "");
}

export function InvitePanel({
  store,
  groupId,
  inviterName,
  groupName,
  onAdded,
}: {
  store: Store;
  groupId: string;
  /** How the invitee's screen names you ("" for none). */
  inviterName: string;
  groupName?: string;
  /** A request was approved (reload the roster). */
  onAdded?: () => void;
}) {
  const current = useGroupSession(groupId);
  const listRead = useRef(0);
  const [invites, setInvites] = useState<InviteView[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  const [requests, setRequests] = useState<IncomingRequest[]>([]);
  const [requestsError, setRequestsError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [manualCopy, setManualCopy] = useState<{ id: string; legacy: boolean } | null>(null);

  // Requests are actionable only against the matching open link on this
  // device. Read list and inbox as one generation across refreshes and writes.
  const writing = useRef(false);
  const [checking, setChecking] = useState(false);
  const refresh = async () => {
    if (!current()) return;
    const read = ++listRead.current;
    const fresh = () => current() && read === listRead.current;
    setChecking(true);
    try {
      const open = (await bridge.invites.list(groupId)).filter(inv =>
        inv.group === groupId && (inv.approving || inv.expiresAt * 1000 > Date.now()));
      if (!fresh()) return;
      setInvites(open);
      setManualCopy(prev => open.some(inv => inv.id === prev?.id && !inv.approving) ? prev : null);
      setListError(null);
      try {
        const rows = open.length ? await bridge.invites.requests(groupId) : [];
        if (!fresh()) return;
        const valid = new Map<string, IncomingRequest>();
        for (const r of rows) {
          if (r.group !== groupId || !open.some(inv => inv.id === r.inviteId)) continue;
          valid.set(r.inviteId + ":" + r.address, r);
        }
        setRequests([...valid.values()]);
        setRequestsError(null);
      } catch (e) {
        if (!fresh()) return;
        setRequests([]);
        setRequestsError(message(e) || "Couldn't check for requests.");
      }
    } catch (e) {
      if (!fresh()) return;
      setInvites([]);
      setRequests([]);
      setRequestsError(null);
      setListError(message(e) || "Couldn't read your invites.");
    } finally {
      if (fresh()) setChecking(false);
    }
  };
  useLayoutEffect(() => {
    setInvites([]);
    setRequests([]);
    setBusy(null);
    setLabel("");
    setManualCopy(null);
    setListError(null);
    setRequestsError(null);
    writing.current = false;
    void refresh();
  }, [current]);
  useEffect(() => {
    if (busy || checking) return;
    const t = setTimeout(() => void refresh(), REQUESTS_POLL_MS);
    return () => clearTimeout(t);
  }, [current, busy, checking, invites]);

  const begin = (id: string) => {
    if (!current() || writing.current || checking) return false;
    writing.current = true;
    setManualCopy(null);
    listRead.current++;
    setBusy(id);
    return true;
  };
  const finish = async () => {
    if (!current()) return;
    await refresh();
    if (!current()) return;
    writing.current = false;
    setBusy(null);
  };
  const actionable = (r: IncomingRequest) => !r.approving && r.group === groupId &&
    invites.some(inv => inv.id === r.inviteId && !inv.approving && inv.expiresAt * 1000 > Date.now());

  const copy = async (link: string) => {
    try {
      if (!current() || !navigator.clipboard) return false;
      await navigator.clipboard.writeText(link);
      return true;
    } catch {
      return false;
    }
  };
  // Some desktop webviews deny clipboard access. Show a selectable link only
  // after an explicit copy attempt on that invite, never on automatic creation.
  const copyPending = async (inv: InviteView, legacy = false) => {
    if (!current() || inv.group !== groupId || inv.approving) return;
    if (inv.expiresAt * 1000 <= Date.now()) {
      store.toast("This invite expired. Make a new link.");
      void refresh();
      return;
    }
    const copied = await copy(legacy ? inv.link : compactInvite(inv.link));
    if (!current() || writing.current) return;
    setManualCopy(copied ? null : { id: inv.id, legacy });
    store.toast(copied ? "Invite link copied." : "Select the link below and copy it manually.");
  };
  const invite = async () => {
    if (!begin("create")) return;
    try {
      const made = await bridge.invites.create(groupId, label.trim(), inviterName);
      if (!current() || made.group !== groupId) return;
      setLabel(value => value === label ? "" : value);
      const copied = await copy(compactInvite(made.link));
      if (!current()) return;
      store.toast(
        (copied ? "Invite link copied. " : "Invite link made; copy it from Pending. ") +
          "Send it to the person you're inviting. When they open it, their request shows up here for you to approve.",
      );
    } catch (e) {
      if (current()) store.toast("Couldn't make an invite: " + message(e));
    } finally {
      await finish();
    }
  };
  const revoke = async (inv: InviteView) => {
    if (inv.group !== groupId || !begin(inv.id)) return;
    try {
      const result = await bridge.invites.revoke(groupId, inv.id);
      if (current()) store.toast(revokedToast(result.notified));
    } catch (e) {
      if (current()) store.toast(message(e));
    } finally {
      await finish();
    }
  };
  const approve = async (r: IncomingRequest) => {
    if (!actionable(r) || !begin(r.inviteId + ":" + r.address)) return;
    try {
      await bridge.invites.approve(groupId, r.inviteId, r.address);
      if (!current()) return;
      store.toast(`Approved. ${shortAddress(r.address)} is added; their app finishes joining.`);
      onAdded?.();
    } catch (e) {
      if (current()) store.toast(message(e));
    } finally {
      await finish();
    }
  };
  /** Check again on a held invite: the roster settles it (added, open again, or closed). */
  const check = async (inv: InviteView) => {
    if (inv.group !== groupId || !begin(inv.id)) return;
    try {
      const r = await bridge.invites.check(groupId, inv.id);
      if (!current()) return;
      store.toast(checkedToast(r));
      if (r === "added") onAdded?.();
    } catch (e) {
      if (current()) store.toast(message(e));
    } finally {
      await finish();
    }
  };
  const decline = async (r: IncomingRequest) => {
    if (!actionable(r) || !begin(r.inviteId + ":" + r.address)) return;
    try {
      const result = await bridge.invites.decline(groupId, r.inviteId, r.address);
      if (current()) store.toast(declinedToast(result.notified));
    } catch (e) {
      if (current()) store.toast(message(e));
    } finally {
      await finish();
    }
  };

  const disabled = busy !== null || checking;
  const line = { display: "flex", flexWrap: "wrap" as const, alignItems: "center", gap: 6, padding: "8px 10px", borderTop: "1px solid var(--line-1)" };
  return (
    <div className="surface" style={{ display: "flex", flexDirection: "column" }} data-testid="invite-panel">
      <div style={{ ...line, borderTop: 0 }}>
        <span style={{ flex: "1 1 100%", minWidth: 0, overflowWrap: "anywhere" }}>
          <span style={{ display: "block", fontSize: 13.5, fontWeight: 500 }}>Invite someone new{groupName ? " to " + groupName : ""}</span>
          <span className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }} title={groupId}>Group ID {shortAddress(groupId)}</span>
          <span style={{ display: "block", fontSize: 12, color: "var(--tx-2)", lineHeight: 1.55, marginTop: 2 }}>
            Share the one-time link. Review requests here. For older versions, choose Copy for 0.6.8.
          </span>
        </span>
        <input className="input" data-testid="invite-label" value={label} maxLength={64} placeholder="Who's it for? (optional)" aria-label="Invite label" style={{ minWidth: 0, width: "100%" }} onChange={(e) => setLabel(e.target.value)} />
        <button className="btn btn-primary btn-sm" data-testid="invite-someone" disabled={disabled} onClick={() => void invite()}>
          {busy === "create" ? "Making…" : "Invite someone"}
        </button>
        <button className="btn btn-ghost btn-sm" data-testid="invite-refresh" disabled={disabled} onClick={() => void refresh()}>
          {checking ? "Checking…" : "Refresh"}
        </button>
      </div>
      {listError && (
        <div role="alert" style={{ ...line, fontSize: 12, color: "var(--danger)", lineHeight: 1.5 }} data-testid="invite-list-error">
          {listError}
        </div>
      )}
      {(invites.length > 0 || requests.length > 0) && (
        <div style={{ padding: "10px 16px 4px", fontSize: 11, letterSpacing: ".04em", textTransform: "uppercase", color: "var(--accent-text)", borderTop: "1px solid var(--line-1)" }}>
          Pending
        </div>
      )}
      {requests.map((r) => {
        const key = r.inviteId + ":" + r.address;
        const held = r.approving || !!invites.find(inv => inv.id === r.inviteId)?.approving;
        return (
          <div key={key} style={line} data-testid="invite-request-in">
            <span style={{ flex: "1 1 100%", minWidth: 0, overflowWrap: "anywhere" }}>
              <span style={{ fontSize: 12.5, fontWeight: 500 }}>A request to join from {shortAddress(r.address)}</span>
              <span className="mono" style={{ display: "block", fontSize: 9.5, color: "var(--tx-3)", wordBreak: "break-all" }}>{r.address}</span>
              <span style={{ display: "block", fontSize: 10.5, color: "var(--tx-3)", lineHeight: 1.5 }}>
                {held
                  ? "approval pending · use Check again on the invite"
                  : `asks to join through ${r.inviteLabel ? `“${r.inviteLabel}”` : "an invite link"} · confirm it's them before approving`}
              </span>
            </span>
            {!held && (
              <>
                <button className="btn btn-primary btn-sm" data-testid="invite-approve" disabled={disabled || !actionable(r)} onClick={() => void approve(r)}>Approve</button>
                <button className="btn btn-ghost btn-sm" data-testid="invite-decline" disabled={disabled || !actionable(r)} onClick={() => void decline(r)} style={{ color: "var(--tx-3)" }}>Decline</button>
              </>
            )}
          </div>
        );
      })}
      {requestsError && (
        <div role="alert" style={{ ...line, fontSize: 11.5, color: "var(--warn)", lineHeight: 1.5 }} data-testid="invite-requests-error">
          {requestsError}
        </div>
      )}
      {invites.map((inv) => (
        <div key={inv.id} style={line} data-testid="invite-open">
          <span style={{ flex: "1 1 100%", minWidth: 0, overflowWrap: "anywhere" }}>
            <span style={{ fontSize: 12.5 }}>{inv.label ? `Invite link for ${inv.label}` : "Invite link"}</span>
            <span className="mono" style={{ display: "block", fontSize: 9.5, color: "var(--tx-3)" }}>
              {inv.approving
                ? `adding ${shortAddress(inv.approving)} · not confirmed yet`
                : `one use · ${expiryText(inv.expiresAt)}`}
            </span>
          </span>
          {inv.approving ? (
            <>
              <button className="btn btn-secondary btn-sm" data-testid="invite-check" disabled={disabled} onClick={() => void check(inv)}>Check again</button>
              <button className="btn btn-ghost btn-sm" data-testid="invite-cancel" disabled={disabled} onClick={() => void revoke(inv)} style={{ color: "var(--tx-3)" }}>Cancel</button>
            </>
          ) : (
            <>
              <button className="btn btn-ghost btn-sm" disabled={disabled} data-testid="invite-copy" onClick={() => void copyPending(inv)}>Copy</button>
              {compactInvite(inv.link) !== inv.link && (
                <button className="btn btn-ghost btn-sm" data-testid="invite-copy-legacy" disabled={disabled} onClick={() => void copyPending(inv, true)}>Copy for 0.6.8</button>
              )}
              {manualCopy?.id === inv.id && (
                <input className="input mono" aria-label="Select and copy this private invite link"
                  autoFocus readOnly spellCheck={false} autoComplete="off" style={{ width: "100%", minWidth: 0 }}
                  value={manualCopy.legacy ? inv.link : compactInvite(inv.link)}
                  onFocus={e => e.target.select()} onBlur={() => setManualCopy(null)}
                  onKeyDown={e => { if (e.key === "Escape") setManualCopy(null); }} />
              )}
              <button className="btn btn-ghost btn-sm" data-testid="invite-revoke" disabled={disabled} onClick={() => void revoke(inv)} style={{ color: "var(--tx-3)" }}>Revoke</button>
            </>
          )}
        </div>
      ))}
    </div>
  );
}
