// D-12 — the invitee's side of the one invite flow, the SAME component on Groups and in onboarding:
// the "Have an invite?" field, the "Join <group>?" screen for a link (pasted or opened from another
// app), and the requests this device sent (waiting, you're in, declined, revoked, expired).
// Nothing joins from the link alone: Join sends a request, and the person who invited you approves it.
// Data sources (Rule 7): bridge.invites.preview / request / myRequests / dismiss → src-tauri/src/
// invites.rs (the link itself, the relay's claims inbox, and the group daemon's Welcome).
import { useGroupSession } from "./groups/useGroupSession";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { bridge } from "../bridge";
import type { InvitePreview, MyInviteRequest } from "../bridge/domains";
import type { AppState } from "../shell/state";
import type { Store } from "../shell/store";
import { reachedStep } from "../privacy/joinFunnel";
import { expiryText, isInviteLink, nativeInvite, shortAddress } from "./inviteLink";
import { localGroupLabel, readableGroupName, saveGroupLabel } from "../shell/groupLabels";
import { pictureKey } from "../shell/orchardPreferences";
import { groupLabel, groupsSlice, refreshGroups } from "../shell/slices/groups";

/** How often the requests this device sent are checked while this screen is open. */
export const REQUEST_CHECK_MS = 15_000;

const card = (tone: "accent" | "warn" | "ok" | "plain") => ({
  border: "1px solid " + (tone === "accent" ? "var(--accent)" : tone === "warn" ? "var(--warn)" : tone === "ok" ? "var(--ok)" : "var(--line-1)"),
  background: tone === "accent" ? "var(--accent-wash)" : tone === "warn" ? "var(--warn-bg)" : "var(--srf-1)",
  borderRadius: "var(--r-2)",
  padding: "12px 14px",
  overflowWrap: "anywhere" as const,
  display: "flex",
  flexDirection: "column" as const,
  gap: 8,
});
const row = { display: "flex", gap: 8, flexWrap: "wrap" as const, alignItems: "center" };
const small = { fontSize: 10.5, color: "var(--tx-3)", lineHeight: 1.5 };

function groupOf(name: string): string {
  return name || "the group";
}
/** The link's own words about who sent it (display only; nothing checks it). */
function fromLink(inviter: string): string {
  const sender = readableGroupName(inviter, "");
  return sender ? ` The link says it's from ${sender}.` : "";
}
function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e ?? "");
}

/** One request this device sent, as a card. `joinedName` is the group's name from this device's own
 *  group list once joined (the link's name is only what the link said). */
export function RequestCard({ r, onDismiss, joinedName }: { r: MyInviteRequest; onDismiss: () => void; joinedName?: string }) {
  const dismiss = (label: string) => (
    <button className="btn btn-ghost btn-sm" data-testid="invite-request-dismiss" onClick={onDismiss} style={{ color: "var(--tx-3)" }}>
      {label}
    </button>
  );
  const g = groupOf(readableGroupName(r.groupName, r.group));
  switch (r.state) {
    case "joined":
      return (
        <div style={card("ok")} data-testid="invite-request" data-state="joined">
          <span style={{ fontSize: 13 }}>You're in {joinedName || "the group"}.</span>
          <span style={row}>{dismiss("OK")}</span>
        </div>
      );
    case "declined":
      return (
        <div style={card("plain")} data-testid="invite-request" data-state="declined">
          <span style={{ fontSize: 13 }}>Your request to join {g} was declined.</span>
          <span style={row}>{dismiss("Dismiss")}</span>
        </div>
      );
    case "revoked":
      return (
        <div style={card("plain")} data-testid="invite-request" data-state="revoked">
          <span style={{ fontSize: 13 }}>This invite to {g} was cancelled. Ask for a new link if you still want to join.</span>
          <span style={row}>{dismiss("Dismiss")}</span>
        </div>
      );
    case "expired":
      return (
        <div style={card("plain")} data-testid="invite-request" data-state="expired">
          <span style={{ fontSize: 13 }}>Your invite to {g} expired before it was approved. Ask for a new link.</span>
          <span style={row}>{dismiss("Dismiss")}</span>
        </div>
      );
    default:
      return (
        <div style={card("accent")} data-testid="invite-request" data-state="waiting">
          <span style={{ fontSize: 13 }}>Waiting for your request to join {g} to be approved…</span>
          <span className="mono" style={small}>
            You're added once it's approved. If it's declined or the link is cancelled, you'll see it here.{fromLink(r.inviter)} · link {expiryText(r.expiresAt)}
          </span>
          {r.note && (
            <span className="mono" style={{ ...small, color: "var(--warn)" }} data-testid="invite-request-note">
              {r.note} We'll keep checking.
            </span>
          )}
          <span style={row}>{dismiss("Cancel request")}</span>
        </div>
      );
  }
}

type JoinPhase =
  | { kind: "checking" }
  | { kind: "error"; message: string }
  | { kind: "ready"; p: InvitePreview }
  | { kind: "sending"; p: InvitePreview }
  | { kind: "failed"; p: InvitePreview; message: string };

/** The "Join <group>?" screen for one link. */
export function JoinCard({
  link,
  canJoin,
  memberOf,
  viewer,
  onSent,
  onClose,
}: {
  link: string;
  canJoin: boolean;
  /** Group ids this member is already in. */
  memberOf: string[];
  viewer?: string | null;
  onSent: () => void;
  onClose: () => void;
}) {
  const current = useGroupSession(link);
  const sending = useRef(false);
  const [phase, setPhase] = useState<JoinPhase>({ kind: "checking" });
  useLayoutEffect(() => {
    let live = true;
    setPhase({ kind: "checking" });
    sending.current = false;
    void (async () => {
      try {
        const p = await bridge.invites.preview(nativeInvite(link));
        if (live && current()) setPhase({ kind: "ready", p });
      } catch (e) {
        if (live && current()) setPhase({ kind: "error", message: message(e) || "That invite link can't be used." });
      }
    })();
    return () => {
      live = false;
    };
  }, [link, current]);

  const close = (label: string) => (
    <button className="btn btn-ghost btn-sm" data-testid="invite-join-close" onClick={onClose} style={{ color: "var(--tx-3)" }}>
      {label}
    </button>
  );
  if (phase.kind === "checking") {
    return <div style={card("plain")} data-testid="invite-join" data-phase="checking"><span style={{ fontSize: 13 }}>Checking the invite…</span></div>;
  }
  if (phase.kind === "error") {
    return (
      <div style={card("warn")} data-testid="invite-join" data-phase="error">
        <span style={{ fontSize: 13, lineHeight: 1.5 }}>{phase.message}</span>
        <span style={row}>{close("Dismiss")}</span>
      </div>
    );
  }
  const p = phase.p;
  const suggested = readableGroupName(p.groupName, p.group);
  const g = groupOf(suggested);
  if (memberOf.includes(p.group)) {
    const groups = groupsSlice.get();
    const existing = groups.groups.find(item => item.id === p.group);
    return (
      <div style={card("plain")} data-testid="invite-join" data-phase="member">
        <span style={{ fontSize: 13 }}>You're already in {existing ? groupLabel(groups, existing, viewer) : "this group"}.
          <span className="mono" style={small} title={p.group}> Group ID {shortAddress(p.group)}</span></span>
        <span style={row}>{close("OK")}</span>
      </div>
    );
  }
  if (p.expired) {
    return (
      <div style={card("warn")} data-testid="invite-join" data-phase="expired">
        <span style={{ fontSize: 13 }}>This invite to {g} has expired. Ask for a new link.</span>
        <span style={row}>{close("Dismiss")}</span>
      </div>
    );
  }
  if (canJoin && p.requested) {
    return (
      <div style={card("plain")} data-testid="invite-join" data-phase="requested">
        <span style={{ fontSize: 13 }}>You already requested to join {g}. Check the request status before trying another link.</span>
        <span style={row}>{close("OK")}</span>
      </div>
    );
  }
  const join = async () => {
    if (!current() || !canJoin || sending.current) return;
    sending.current = true;
    setPhase({ kind: "sending", p });
    try {
      await bridge.invites.request(nativeInvite(link));
      if (current()) onSent();
    } catch (e) {
      if (current()) {
        sending.current = false;
        setPhase({ kind: "failed", p, message: message(e) });
      }
    }
  };
  return (
    <div style={card("accent")} data-testid="invite-join" data-phase={phase.kind}>
      <span style={{ fontSize: 14, fontWeight: 500 }}>This link invites you to {suggested || "a group"}.</span>
      <span className="mono" style={small} title={p.group}>Group ID {shortAddress(p.group)}</span>
      <span style={{ fontSize: 12.5, color: "var(--tx-2)", lineHeight: 1.55 }}>
        The group name and sender come from the link itself.{fromLink(p.inviter)} Joining sends a request; you're in once it's approved.
      </span>
      {phase.kind === "failed" && (
        <span role="alert" style={{ fontSize: 12, color: "var(--danger)", lineHeight: 1.5 }}>{phase.message}</span>
      )}
      {!canJoin && <span className="mono" style={small}>You can send the request once setup reaches the wallet step. Your invite stays here until then.</span>}
      <span style={row}>
        <button className="btn btn-primary btn-sm" data-testid="invite-join-send" disabled={!canJoin || phase.kind === "sending"} onClick={() => void join()}>
          {phase.kind === "sending" ? "Sending…" : phase.kind === "failed" ? "Try again" : "Join"}
        </button>
        {close("Cancel")}
        <span className="mono" style={small}>link {expiryText(p.expiresAt)}</span>
      </span>
    </div>
  );
}

/** The paste field: "Have an invite?" → paste the link → the Join screen. */
export function InvitePasteField({ onOpen }: { onOpen: (link: string) => void }) {
  const [open, setOpen] = useState(false);
  const [bad, setBad] = useState(false);
  const ref = useRef<HTMLInputElement>(null);
  const submit = () => {
    const v = ref.current?.value.trim() ?? "";
    if (!v) return;
    if (!isInviteLink(v)) {
      setBad(true);
      return;
    }
    setBad(false);
    if (ref.current) ref.current.value = "";
    setOpen(false);
    onOpen(v);
  };
  if (!open) {
    return (
      <button className="btn btn-ghost btn-sm" data-testid="invite-paste-open" onClick={() => setOpen(true)} style={{ alignSelf: "flex-start" }}>
        Have an invite?
      </button>
    );
  }
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }} data-testid="invite-paste">
      <span style={row}>
        <input ref={ref} className="input mono" data-testid="invite-paste-input" placeholder="Paste the invite link (citrate://invite?…)" style={{ flex: 1, minWidth: 220 }} onKeyDown={(e) => e.key === "Enter" && submit()} />
        <button className="btn btn-secondary btn-sm" data-testid="invite-paste-submit" onClick={submit}>Open</button>
        <button className="btn btn-ghost btn-sm" onClick={() => { setOpen(false); setBad(false); }} style={{ color: "var(--tx-3)" }}>Close</button>
      </span>
      {bad && <span role="alert" style={{ fontSize: 11.5, color: "var(--danger)" }}>That isn't an invite link. It starts with citrate://invite?</span>}
      <span className="mono" style={small}>you'll see which group it's for before anything is sent</span>
    </div>
  );
}

/**
 * The whole invitee side, shared by Groups and onboarding. `memberOf` is the group ids this member
 * is already in; `onJoined` runs when a request was approved and the join finished.
 */
export function HaveAnInvite({
  store,
  s,
  memberOf = [],
  onJoined,
  pasteField = true,
  joinSheetOpen = false,
}: {
  store: Store;
  s: AppState;
  memberOf?: string[];
  onJoined?: () => void;
  /** Show the "Have an invite?" field. Groups › Chat opens its Join sheet instead (same JoinCard). */
  pasteField?: boolean;
  /** The separate Groups dialog also submits requests. Recheck when it closes. */
  joinSheetOpen?: boolean;
}) {
  const viewer = s.signedIn ? s.authSub : null;
  const current = useGroupSession(s.signedIn ? "member:" + (viewer ?? "") : null);
  const [requests, setRequests] = useState<MyInviteRequest[]>([]);
  // Joined requests are gone from Rust once the join finished; keep their card until dismissed.
  const [joined, setJoined] = useState<MyInviteRequest[]>([]);
  const groups = groupsSlice.use();
  const [checkError, setCheckError] = useState(false);
  const polling = useMemo(() => ({ reading: false, queued: false, dismissed: new Set<string>() }), [current]);
  const onJoinedRef = useRef(onJoined);
  onJoinedRef.current = onJoined;

  const check = async () => {
    // This native read can finish an approved join. Before sign-in the only
    // invite data shown is a preview of the link opened during onboarding.
    if (!s.signedIn || !current()) return;
    // The native read consumes approvals. Serialize it and queue one follow-up
    // when a request was sent while another read was already running.
    if (polling.reading) {
      polling.queued = true;
      return;
    }
    polling.reading = true;
    try {
      do {
        polling.queued = false;
        polling.dismissed.clear();
        const all = await bridge.invites.myRequests();
        if (!current()) return;
        setCheckError(false);
        const done = all.filter(r => r.state === "joined");
        if (done.length) {
          reachedStep("join_group");
          setJoined(previous => [...new Map([...previous, ...done].map(r => [r.id, r])).values()]);
          const refreshed = await refreshGroups();
          if (!current()) return;
          if (refreshed) {
            void store.refreshPeople();
            onJoinedRef.current?.();
          }
        }
        setRequests(all.filter(r => r.state !== "joined" && !polling.dismissed.has(r.id)));
      } while (polling.queued && current());
    } catch {
      if (current()) setCheckError(true);
    } finally {
      polling.reading = false;
    }
  };
  const waiting = s.signedIn && (checkError || requests.some((r) => r.state === "waiting"));
  useLayoutEffect(() => {
    setJoined([]);
    setRequests([]);
    setCheckError(false);
  }, [current]);
  useEffect(() => {
    if (s.signedIn && !joinSheetOpen) void check();
  }, [current, joinSheetOpen, s.signedIn]);
  useEffect(() => {
    if (!waiting) return;
    const t = setInterval(() => void check(), REQUEST_CHECK_MS);
    return () => clearInterval(t);
  }, [waiting, current]);

  const dismiss = async (r: MyInviteRequest) => {
    if (!s.signedIn || !current()) return;
    if (r.state === "joined") {
      setJoined((j) => j.filter((x) => x.id !== r.id));
      return;
    }
    try {
      await bridge.invites.dismiss(r.id);
      if (!current()) return;
      polling.dismissed.add(r.id);
      setRequests((all) => all.filter((x) => x.id !== r.id));
    } catch (e) {
      if (current()) store.toast("Couldn't remove that request: " + message(e));
    }
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }} data-testid="have-an-invite">
      {s.signedIn && checkError && <span role="alert" style={small}>Couldn't check your invites. We'll try again shortly.</span>}
      {s.signedIn && [...joined, ...requests].map(r => {
        const group = r.state === "joined" ? groups.groups.find(g => g.id === r.group) : null;
        const suggestion = group && !readableGroupName(group.name, group.id) && !groups.names[group.id]
          && !localGroupLabel(viewer, group.id) ? readableGroupName(r.groupName, group.id) : "";
        return (
          <div key={r.id + r.state}>
            <span className="mono" style={small} title={r.group}>Group ID {shortAddress(r.group)}</span>
            <RequestCard r={r} joinedName={group ? groupLabel(groups, group, viewer) : undefined} onDismiss={() => void dismiss(r)} />
            {group && viewer && suggestion && pictureKey(viewer, ["group", group.id]) && (
              <button className="btn btn-sm" data-testid="invite-save-label" onClick={() => {
                if (!current() || !groupsSlice.get().groups.some(g => g.id === group.id)) return;
                if (saveGroupLabel(viewer, group.id, suggestion)) {
                  void dismiss(r);
                  void refreshGroups();
                } else store.toast("Couldn't save the local group label.");
              }}>
                Use “{suggestion}” from the link as my label on this device
              </button>
            )}
          </div>
        );
      })}
      {s.inviteLink ? (
        <JoinCard
          key={s.inviteLink}
          link={s.inviteLink}
          canJoin={s.signedIn && store.canJoinNow()}
          memberOf={memberOf}
          viewer={viewer}
          onSent={() => {
            store.clearInviteLink();
            void check();
          }}
          onClose={() => store.clearInviteLink()}
        />
      ) : pasteField ? (
        <InvitePasteField onOpen={(link) => store.openInviteLink(link)} />
      ) : null}
    </div>
  );
}
