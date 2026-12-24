// =====================================================================
// citrate-core — Groups › Chat (0.5.4 FL design, board 02)
//
// Three columns: your groups (create, join, search, pending invites), the selected group's thread,
// and the group's details (your role, members and presence, cluster, rounds). Alerts is the same
// board with the alerts list in the middle. The thread renders plain messages, replies in threads,
// Hermes answers with their disclosure line and what Hermes read, and round cards rendered by core.
//
// Hermes answers only when a member mentions it, on that member's own device, from the group's
// context alone (groupHermes.ts). Round cards never offer joining: today the round ledgers are
// deployed and hold no rounds, so a draft reads "Group rounds not live yet".
//
// Data sources (Rule 7):
//   groups, roster, messages   comms-member-daemon (MLS) via shell/slices/groups
//   message times              the message's sentAt / receivedAt from groups_messages (groupTimes.ts)
//   presence                   cluster daemon `cluster_devices` / `cluster_status` (live), else "—"
//   epoch                      not reported by the comms daemon this app runs: "—" with that reason
//   Hermes                     the local model (`ai_chat_local`), group context only
//   thread order (0.6.2)       the same retained history, newest at the bottom above the composer
//                              (groupThreadView.ts); the follow is components/chatLayoutFollow.tsx
//   pins (L4-WP10)             `cpin1` / `cpins1` control messages from senders whose current
//                              roster role is owner or admin (groupPins.ts)
//   rounds                     address book + eth_getCode through fl/groupRoundsLedger.ts
//   invites                    invites.rs (HaveAnInvite, InvitePanel)
// The relay only ever sees ciphertext; roles are checked by every member.
// =====================================================================
import { flag } from "../../shell/flags";
import { OrchardGroupMenu } from "../../components/OrchardGroupMenu";
import { OrchardRail } from "../../components/OrchardRail";
import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { SurfaceProps } from "../shared";
import { bridge } from "../../bridge";
import { Markdown } from "../../components/Markdown";
import { OrchardPicture, PicturePicker, MemberPictures } from "../../components/OrchardPicture";
import { pictureKey } from "../../shell/orchardPreferences";
import { MessageBoundary } from "../../components/MessageBoundary";
import type { ClusterMemberDevices, ClusterStatus, IncomingRequest, ResolvedIdentity } from "../../bridge/domains";
import type { ExportedBinding } from "../../bridge/domains";
import { ingestControlMessages } from "./commsLinkMessages";
import { ingestDeviceLinkMessages, isDeviceLinkMessage } from "../../fleet/deviceLinkShare";
import { HaveAnInvite } from "../HaveAnInvite";
import { RelayStatusChip } from "../RelayStatusChip";
import { groupsSlice, groupHistoryOpen, refreshGroups, selectGroup, sendMessageTo, groupLabel, mySendAddress, plainText } from "../../shell/slices/groups";
import { useGroupPoll } from "./useGroupPoll";
import { encodeReply, lastLine, messageRef, roleOf, threadModel, type ThreadItem } from "./groupEnvelope";
import { itemKey, olderFloor, oldestFirst, pageFrom } from "./groupThreadView";
import { JumpToLatest, newMessagesLabel, useStickToBottom } from "../../components/chatLayoutFollow";
import { answerInGroup, isOwnAnswer, mentionsHermes, NOT_READ, ownAnswers, rememberOwnAnswer, type GroupContext, type SendDecision, type SendPreview } from "./groupHermes";
import { GroupSendCard } from "./GroupSendCard";
import { scanForDisclosure } from "../../privacy/disclosureScan";
import { canInvite, myRoleIn, presenceOf, roleWord } from "./memberRoles";
import { liveRoundsFor, roundsLine, RoundDraftCard, RoundEventCard, ROUNDS_NOT_LIVE, useRoundsToday, type RoundsToday } from "./RoundCards";
import { flJoinAvailable, JOIN_NEXT_UPDATE } from "../../fl/joinAvailability";
import { groupAlerts, type GroupAlert } from "./groupAlerts";
import { timeLabel } from "./groupTimes";
import { displayNameOf, nameAssertions } from "./groupNames";
import { applyPins, canPin, encodePinsSnapshot, planPin, planUnpin } from "./groupPins";
import { GroupPinsStrip } from "./GroupPinsStrip";
import { CreateGroupSheet, JoinInviteSheet, KINDS, ShareFileSheet, type SharePreset } from "./GroupSheets";
import { groupActivitySessionEpoch, setGroupActivityIdentity } from "./groupActivity";
import { HicBadge } from "../../fl/primitives";
import { handOffDraft } from "./roundDraftLink";
import "./groups.css";

/** Renders `render()` as its own component, so a throw inside it reaches the MessageBoundary. */
function Deferred({ render }: { render: () => ReactNode }) {
  return <>{render()}</>;
}

/** The quiet action icon (14 px): a reply arrow. Decorative; the button carries the name. */
const ReplyIcon = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" focusable="false">
    <path d="M6 3 2 7l4 4M2.5 7H10a4 4 0 0 1 4 4v1" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

/** The quiet action icon (14 px): a pin. Decorative; the button carries the name. */
const PinIcon = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" focusable="false">
    <path d="M10 2 14 6l-2.5.8L9 9.3l.5 3.2L8 14l-2.6-3.4L2 13l2.4-3.4L1 7l1.5-1.5 3.2.5L8.2 3.5 9 1z" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
  </svg>
);

/** The longest a re-broadcast waits after the roster grows (a random share of it, so the owner and
 *  admins online do not all send at once). */
export const PIN_REBROADCAST_MAX_MS = 30_000;

const initials = (s: string): string => (s.replace(/^[@"]|^0x/, "").slice(0, 2) || "··").toUpperCase();

/** Why the epoch shows "—". */
export const EPOCH_UNKNOWN = "The comms daemon this app runs does not report the MLS epoch yet.";
/** The line under the composer. */
export const HERMES_DISCLOSURE = "@Hermes runs on your device. You see its answer, checked for private information, before you post it to everyone in this group.";

type HermesRun =
  | { kind: "idle" }
  | { kind: "running"; groupId: string }
  | { kind: "review"; groupId: string; privateAudience: string | null; preview: SendPreview; decide: (d: SendDecision) => void }
  | { kind: "failed"; groupId: string; reason: string };

export interface GroupChatProps extends SurfaceProps {
  view?: "groups" | "alerts";
  /** Defaults to the shipped address book reading; tests pass a fixed reading. */
  rounds?: RoundsToday;
}

export function GroupChat(props: GroupChatProps) {
  const live = useRoundsToday();
  // A different account must never inherit the previous composer's text or a Post button.
  const session = JSON.stringify([props.s.signedIn, props.s.authSub, groupActivitySessionEpoch()]);
  return <GroupChatBoard key={session} {...props} rounds={props.rounds ?? live} />;
}

function GroupChatBoard({ store, s, view = "groups", rounds }: GroupChatProps & { rounds: RoundsToday }) {
  const st = groupsSlice.use();
  const [query, setQuery] = useState("");
  const [sheet, setSheet] = useState<"" | "create" | "join" | "share">("");
  // L4-WP20: files dropped on the thread, and why a drop was not taken.
  const [share, setShare] = useState<{ groupId: string; files: SharePreset[] } | null>(null);
  const [dropNote, setDropNote] = useState<string | null>(null);
  const threadRef = useRef<HTMLElement>(null);
  // Plaintext drafts stay in this board's memory, separate for each group and
  // reply target. The entry identity also distinguishes an edit back to the same text.
  const [{ entries, replyTo }, setDrafts] = useState(() => ({
    entries: new Map<string, { text: string }>(),
    replyTo: null as string | null,
  }));
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const mainKey = JSON.stringify([st.selectedId]);
  const replyKey = JSON.stringify([st.selectedId, replyTo]);
  const draft = entries.get(mainKey)?.text ?? "";
  const replyText = entries.get(replyKey)?.text ?? "";
  const editDraft = (key: string, text: string) => setDrafts(previous => {
    const next = new Map(previous.entries);
    if (text) next.set(key, { text });
    else next.delete(key);
    return { ...previous, entries: next };
  });
  const clearSentDraft = (key: string, to?: string) => setDrafts(previous => {
    if (previous.entries.get(key) !== entries.get(key)) return previous;
    const next = new Map(previous.entries);
    next.delete(key);
    return { entries: next, replyTo: previous.replyTo === to ? null : previous.replyTo };
  });
  const session = useRef(groupActivitySessionEpoch()).current;
  const mounted = useRef(true);
  // Pin writes, rebroadcasts and approved answers also change the slice's sending
  // flag. Only this draft's own send may release its synchronous Enter/click lock.
  const pendingDrafts = useRef(new Set<string>());
  const [locked, setLocked] = useState<ReadonlySet<string>>(() => new Set());
  const pendingReview = useRef<((decision: SendDecision) => void) | null>(null);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      pendingDrafts.current.clear();
      pendingReview.current?.({ post: false });
      pendingReview.current = null;
    };
  }, []);
  const current = () => mounted.current && session === groupActivitySessionEpoch() && groupHistoryOpen();
  const [hermes, setHermes] = useState<HermesRun>({ kind: "idle" });
  // One Hermes answer at a time (Codex review of #730): a second @Hermes while one is running or
  // on its card is sent as a message, but does not replace the pending card.
  const hermesBusy = useRef(false);
  const [busyNote, setBusyNote] = useState<string | null>(null);
  const [own, setOwn] = useState<Set<string>>(() => ownAnswers());
  const [faces, setFaces] = useState<Record<string, ResolvedIdentity>>({});
  const [devices, setDevices] = useState<ClusterMemberDevices[] | null>(null);
  const [devicesWhy, setDevicesWhy] = useState("Reading the group's cluster.");
  const [cluster, setCluster] = useState<ClusterStatus | null>(null);
  const [requests, setRequests] = useState<Record<string, IncomingRequest[]>>({});
  const composer = useRef<HTMLTextAreaElement>(null);
  // 0.6.2: the thread reads newest at the bottom. `floor` names the oldest item shown in a group
  // (the page grows from there and never slides); `announce` is the one polite line. Following,
  // the reader's place and "Jump to latest" are the shared chat follow (chatLayoutFollow.tsx).
  const [floor, setFloor] = useState<{ gid: string; key: string } | null>(null);
  const [announce, setAnnounce] = useState("");
  const lastNewest = useRef<{ gid: string | null; key: string | null; ts: number } | null>(null);
  // L4-WP10: the message waiting for a free pin (the list is full), the roster last seen per group,
  // and the one pending re-broadcast.
  const [replacing, setReplacing] = useState<string | null>(null);
  const rosterSeen = useRef<{ gid: string; addrs: Set<string> } | null>(null);
  const rebroadcast = useRef<{ gid: string; timer: ReturnType<typeof setTimeout> } | null>(null);

  const viewer = s.signedIn ? s.authSub : null;
  const selected = st.groups.find((g) => g.id === st.selectedId) ?? null;
  const messages = useMemo(
    () => st.messages.filter(m => m.groupId === st.selectedId),
    [st.messages, st.selectedId],
  );
  const groupPicture = selected && view === "groups" ? pictureKey(viewer, ["group", selected.id]) : null;
  const myWallet = typeof store.identity === "function" ? store.identity().wallet : "";
  const me = (s.commsAddr || myWallet || s.walletAddr || "").toLowerCase();
  const navRole = selected ? s.myGroups.find((g) => g.id === selected.id)?.myRole : null;
  // The navigator can lag a live promotion or demotion.
  const myRole = selected
    ? st.roster.length ? myRoleIn(null, st.roster, "", me) : myRoleIn(navRole, [], selected.owner, me)
    : null;
  const readOnly = myRole === "guest";
  // Quiet replies change how a clean answer is shown, never who can post.
  // A change of account, group or audience ends the preference synchronously.
  const audienceKey = JSON.stringify([viewer, selected?.id, me, myRole,
    st.roster.map(r => [r.address.toLowerCase(), r.role]).sort()]);
  const [quietFor, setQuietFor] = useState<string | null>(null);
  const quiet = flag("ORCHARD_UI") && !readOnly && !!selected && quietFor === audienceKey;
  const localReply = hermes.kind === "review" && !!hermes.privateAudience && hermes.privateAudience === audienceKey;
  useLayoutEffect(() => {
    if (quietFor && !quiet) setQuietFor(null);
    // A private draft must neither migrate to a changed audience nor keep
    // the next group's questions waiting, including during late inference.
    if (hermes.kind === "review" && hermes.privateAudience && !localReply) hermes.decide({ post: false });
  }, [quietFor, quiet, localReply, hermes]);
  const myRoleNow = useRef(myRole);
  myRoleNow.current = myRole;
  const takeDrop = (files: SharePreset[]) => {
    if (!files.length || !selected || !current() || groupsSlice.get().selectedId !== selected.id) return;
    if (readOnly) {
      setDropNote("Read-only members cannot share files in this group.");
      return;
    }
    setDropNote(null);
    setShare({ groupId: selected.id, files });
    setSheet("share");
  };

  // L4-WP20: mentions of me become activity events (groupActivity.ts): who "me" is.
  useEffect(() => {
    const face = faces[me];
    setGroupActivityIdentity({ me, handles: face ? [face.handle] : [] });
  }, [me, faces]);

  // L4-WP20: on the desktop the webview's drag and drop event carries the file paths. While the
  // share sheet is open it takes drops itself; otherwise a drop on the window opens it prefilled.
  useEffect(() => {
    if (bridge.mode !== "tauri" || sheet === "share" || !selected) return;
    let un: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const u = await getCurrentWebview().onDragDropEvent((event) => {
          if (cancelled || event.payload.type !== "drop") return;
          // The event is window wide: only a drop over the thread opens this group's sheet.
          const el = threadRef.current;
          const at = event.payload.position;
          if (el && at) {
            const r = el.getBoundingClientRect();
            const x = at.x / (window.devicePixelRatio || 1);
            const y = at.y / (window.devicePixelRatio || 1);
            if (x < r.left || x > r.right || y < r.top || y > r.bottom) return;
          }
          takeDrop(event.payload.paths.map((p) => ({ name: p.split(/[\\/]/).pop() || p, path: p })));
        });
        if (cancelled) u();
        else un = u;
      } catch {
        /* drag and drop unavailable: the File button still opens the sheet */
      }
    })();
    return () => {
      cancelled = true;
      if (un) un();
    };
  }, [sheet, selected?.id, readOnly]);

  useEffect(() => {
    void refreshGroups();
    void store.refreshPeople();
  }, []);

  // Open on a group: the selected one, else the first you are in.
  useEffect(() => {
    // Creation selects its own result. Auto-selecting the first row while its
    // list refresh commits would cancel the transition to Members.
    if (!st.creating && !st.selectedId && st.groups.length > 0) void selectGroup(st.groups[0].id);
  }, [st.creating, st.selectedId, st.groups.length]);

  useGroupPoll(store, selected?.id);

  // Clear previous-audience context before paint. A pending drop must never
  // turn into a share sheet addressed to the next group.
  useLayoutEffect(() => {
    setDropNote(null);
    setShare(null);
    setSheet(value => value === "share" ? "" : value);
    let on = true;
    setDevices(null);
    setCluster(null);
    setDevicesWhy("Reading the group's cluster.");
    if (!selected) return;
    bridge.cluster
      .devices(selected.id)
      .then((d) => on && setDevices(d))
      .catch((e) => on && setDevicesWhy("The group's cluster did not answer: " + (e instanceof Error ? e.message : String(e))));
    bridge.cluster
      .status(selected.id)
      .then((c) => on && setCluster(c))
      .catch(() => {
        /* the rail shows "—" */
      });
    return () => {
      on = false;
    };
  }, [selected?.id]);

  // Verified faces for the addresses on screen; the short address otherwise.
  useEffect(() => {
    const addrs = Array.from(new Set([...st.roster.map((r) => r.address), ...messages.map((m) => m.sender)])).filter(Boolean);
    if (!addrs.length) return;
    let on = true;
    bridge.social
      .resolve(addrs)
      .then((res) => {
        if (!on) return;
        const m: Record<string, ResolvedIdentity> = {};
        for (const r of res) m[r.address.toLowerCase()] = r;
        setFaces(m);
      })
      .catch(() => {
        /* no faces resolved */
      });
    return () => {
      on = false;
    };
  }, [st.roster, messages.length]);

  // Control messages: group identity links (L4-WP08, ingested first so a binding from a linked
  // group identity finds its link), verified social bindings (D1) and DeviceLink shares (HUP-S8.1).
  // Never shown.
  useEffect(() => {
    void ingestControlMessages(messages, {
      ingestLink: (sender, payload) => bridge.conversations.commsLinkIngest(sender, payload),
      ingestUnlink: (sender, payload) => bridge.conversations.commsUnlinkIngest(sender, payload),
      ingestBinding: (sender, payload) => bridge.social.ingestBinding(sender, payload as ExportedBinding),
    });
    const shares = messages.filter((m) => isDeviceLinkMessage(m.body));
    if (shares.length) void ingestDeviceLinkMessages(shares, (sender, body) => bridge.cluster.deviceLinksIngest(sender, body));
  }, [messages]);

  const alertRoles = useMemo(() => {
    const roles = Object.fromEntries(s.myGroups.map(g => [g.id, g.myRole]));
    if (selected) roles[selected.id] = myRole;
    return roles;
  }, [s.myGroups, selected?.id, myRole]);

  // Alerts: waiting invite requests for the groups you manage (the relay's claims inbox).
  useEffect(() => {
    if (view !== "alerts") return;
    let on = true;
    const managed = st.groups.filter(g => canInvite(alertRoles[g.id]));
    void Promise.all(
      managed.map((g) =>
        bridge.invites
          .requests(g.id)
          .then((r) => [g.id, r] as const)
          .catch(() => [g.id, [] as IncomingRequest[]] as const),
      ),
    ).then((pairs) => on && setRequests(Object.fromEntries(pairs)));
    return () => {
      on = false;
    };
  }, [view, st.groups, alertRoles]);

  // L4-WP07: names and nicknames (groupNames.ts): roster, then control messages, then handle, then
  // the short address.
  const assertions = useMemo(() => nameAssertions(messages, st.roster), [messages, st.roster]);
  const displayOf = (a: string) => displayNameOf(a, { roster: st.roster, assertions, faces, me });
  const nameOf = (a: string): string => displayOf(a).primary;
  const thread = useMemo(() => threadModel(messages), [messages]);
  const pins = useMemo(() => applyPins(messages, st.roster), [messages, st.roster]);
  const iPin = canPin(myRole);
  const pinnerOf = (a: string) => {
    const r = roleOf(st.roster, a);
    return r ? `${nameOf(a)} (${roleWord(r)})` : nameOf(a);
  };

  // L4-WP10: when the roster grows (an address not seen before in this group), an owner or admin
  // device waits a random 0 to 30 s and re-broadcasts the pins as a snapshot, unless another owner
  // or admin's snapshot of the current version arrived MEANWHILE. An older snapshot does not count:
  // a member who just joined cannot read what was sent before they joined (MLS), so each wave of
  // joiners gets one snapshot per version, and growth during the wait joins the pending one.
  useEffect(() => {
    if (!selected || st.roster.length === 0) return;
    const gid = selected.id;
    const addrs = new Set(st.roster.map((r) => r.address.toLowerCase()));
    const prev = rosterSeen.current;
    rosterSeen.current = { gid, addrs };
    if (!prev || prev.gid !== gid) return;
    if (![...addrs].some((a) => !prev.addrs.has(a)) || !canPin(myRoleNow.current) || rebroadcast.current) return;
    const before = new Set((groupsSlice.get().history[gid] ?? messages).filter(m => m.groupId === gid).map(m => m.id));
    const timer = setTimeout(() => {
      rebroadcast.current = null;
      const g = groupsSlice.get();
      if (g.selectedId !== gid || !canPin(myRoleNow.current)) return;
      const history = (g.history[gid] ?? g.messages).filter(m => m.groupId === gid);
      const now = applyPins(history, g.roster);
      if (now.pins.length === 0) return;
      const meanwhile = applyPins(history.filter((m) => !before.has(m.id)), g.roster);
      if (meanwhile.snapV >= now.v) return;
      void sendMessageTo(gid, encodePinsSnapshot(now.v, now.pins), { structured: true }).catch(() => {});
    }, Math.floor(Math.random() * PIN_REBROADCAST_MAX_MS));
    rebroadcast.current = { gid, timer };
  }, [st.roster, selected?.id]);

  // A pending re-broadcast belongs to its group: switching group or leaving the board cancels it.
  useEffect(
    () => () => {
      if (rebroadcast.current) clearTimeout(rebroadcast.current.timer);
      rebroadcast.current = null;
      setReplacing(null);
    },
    [selected?.id],
  );

  const sendPinBodies = async (bodies: string[]) => {
    if (!selected) return;
    const gid = selected.id;
    // In order, stopping at the first refusal (the slice shows it): a replace never pins without
    // the unpin before it.
    for (const b of bodies) {
      try {
        await sendMessageTo(gid, b, { structured: true });
      } catch {
        return;
      }
    }
  };
  const togglePin = (ref: string) => {
    if (!iPin) return;
    const unpin = planUnpin(pins, ref);
    if (unpin.length) return void sendPinBodies(unpin);
    const plan = planPin(pins, ref);
    if (plan.kind === "full") setReplacing(ref);
    else if (plan.kind === "send") void sendPinBodies(plan.bodies);
  };
  const replacePin = (old: string) => {
    const want = replacing;
    setReplacing(null);
    if (!want || !iPin) return;
    const plan = planPin(pins, want, old);
    if (plan.kind === "send") void sendPinBodies(plan.bodies);
    // The pins changed while the member chose: ask again against the list as it is now.
    else if (plan.kind === "full") setReplacing(want);
  };
  const gid = selected?.id ?? null;
  const all = useMemo(() => oldestFirst(thread), [thread]);
  const page = useMemo(() => pageFrom(all, floor && floor.gid === gid ? floor.key : null), [all, floor, gid]);
  const senderOf = (t: ThreadItem) => (t.kind === "hermes" ? t.device : t.sender);
  const pageKeys = useMemo(() => page.items.map(itemKey), [page]);
  const ownKeys = useMemo(() => new Set(page.items.filter((t) => senderOf(t).toLowerCase() === me).map(itemKey)), [page, me]);
  const stick = useStickToBottom({
    conversation: gid,
    ids: pageKeys,
    isOwn: (k) => ownKeys.has(k),
    // After "Jump to latest" focus goes to the composer; a read-only member's goes to the thread.
    focusAfterJump: () => (readOnly ? null : composer.current),
  });
  const scrollEl = useRef<HTMLDivElement | null>(null);
  const stickRef = stick.ref;
  const threadScrollRef = useCallback(
    (el: HTMLDivElement | null) => {
      scrollEl.current = el;
      stickRef(el);
    },
    [stickRef],
  );

  // The page of a group starts at the oldest item shown when it opened and grows from there: an
  // arrival adds at the bottom and nothing leaves at the top, so a reader's place never shifts.
  useLayoutEffect(() => {
    if (!gid || all.length === 0 || (floor && floor.gid === gid)) return;
    setFloor({ gid, key: itemKey(all[page.start]) });
  }, [gid, all, floor, page.start]);
  const loadOlder = () => {
    const key = gid ? olderFloor(all, page) : null;
    if (!gid || !key) return;
    setFloor({ gid, key });
    // The button goes away with the last page: keep keyboard focus in the thread, not on the page.
    if (key === itemKey(all[0])) scrollEl.current?.focus({ preventScroll: true });
  };

  // One polite line when the newest item changes: who it is from, or how many arrived. Opening a
  // group, loading its history and the member's own message announce nothing.
  useLayoutEffect(() => {
    const newest = all[all.length - 1] ?? null;
    const last = lastNewest.current;
    const key = newest && itemKey(newest);
    lastNewest.current = { gid, key, ts: newest?.ts ?? 0 };
    if (!last || last.gid !== gid) {
      setAnnounce("");
      return;
    }
    if (!newest || key === last.key) return;
    let at = -1;
    if (last.key !== null) at = all.findIndex(t => itemKey(t) === last.key);
    const fresh = at >= 0 ? all.slice(at + 1) : last.key === null ? all : all.filter((t) => t.ts > last.ts);
    // Several items at once into an empty thread is its history loading, not news.
    if (last.key === null && fresh.length > 1) return;
    const others = fresh.filter((t) => senderOf(t).toLowerCase() !== me);
    const latest = others[others.length - 1];
    setAnnounce(!latest ? "" : others.length > 1 ? newMessagesLabel(others.length) : `New message from ${latest.kind === "hermes" ? "Hermes" : nameOf(latest.sender)}`);
  }, [all, gid]);

  const gName = selected ? groupLabel(st, selected, viewer) : "";
  const kindLabel = selected ? KINDS.find((k) => k.id === selected.kind)?.label ?? selected.kind : "";
  const shownGroups = st.groups.filter((g) => !query.trim() || groupLabel(st, g, viewer).toLowerCase().includes(query.trim().toLowerCase()));
  const onlineCount = devices ? st.roster.filter((r) => presenceOf(r.address, devices, "").seen === "online").length : null;
  const live = selected ? liveRoundsFor(selected.id) : [];
  const drafts = thread.filter((t): t is Extract<ThreadItem, { kind: "hermes" }> => t.kind === "hermes" && !!t.draft);

  const postDraft = async (key: string, groupId: string, body: string, to?: ThreadItem) => {
    const pending = pendingDrafts.current;
    if (pending.has(key) || groupsSlice.get().sending) return false;
    pending.add(key);
    setLocked(new Set(pending));
    try {
      await sendMessageTo(groupId, body, {
        structured: to !== undefined,
        canPost: current,
        onConfirmed: () => {
          if (!current()) return;
          clearSentDraft(key, to && itemKey(to));
          if (to !== undefined) setOpen(o => ({ ...o, [to.ref]: true }));
        },
      });
      return current();
    } catch {
      return false;
    } finally {
      if (pending.delete(key) && mounted.current) setLocked(new Set(pending));
    }
  };

  const send = async () => {
    if (!selected || readOnly || locked.has(mainKey) || groupsSlice.get().sending) return;
    // What is sent is the typed text with control characters removed (the slice strips them too).
    const text = plainText(draft).trim();
    if (!text) return;
    // Everything Hermes reads is taken now, for the group this message goes to: the member may
    // switch groups while the send and the model run, and the answer must stay in this group.
    const groupId = selected.id;
    const at = {
      groupName: groupLabel(st, selected),
      roster: st.roster,
      cluster: cluster ? { online: cluster.online, total: cluster.total } : null,
      rounds: roundsLine(rounds),
    };
    // Your own message always returns the thread to the newest message.
    stick.jump();
    // A new question replaces only an unshared quiet answer. Never dismiss
    // a review, an edited answer, a sensitive result or a training proposal.
    if (quiet && localReply && mentionsHermes(text)) hermes.decide({ post: false });
    if (!await postDraft(mainKey, groupId, text) || !current() || !mentionsHermes(text)) return;
    if (hermesBusy.current) {
      setBusyNote("Hermes is still on your last question, so it did not answer this one. Ask again once that answer is posted or dismissed.");
      return;
    }
    hermesBusy.current = true;
    setBusyNote(null);
    try {
      await runHermes(groupId, text, at);
    } finally {
      hermesBusy.current = false;
    }
  };

  const runHermes = async (groupId: string, text: string, at: Omit<GroupContext, "messages" | "asker">) => {
    const asker = await mySendAddress();
    if (!current()) return;
    const c: GroupContext = { ...at, messages: groupsSlice.get().history[groupId] ?? [], asker };
    setHermes({ kind: "running", groupId });
    const out = await answerInGroup(groupId, messageRef(groupId, asker, text), c, {
      inferLocal: (m, ctx) => bridge.chat.inferLocal(m, ctx),
      scan: async body => {
        if (!current()) throw new Error("The group session changed.");
        return scanForDisclosure(body);
      },
      // V6: the send card. The answer waits here until the member decides; nothing is posted first.
      confirm: (preview) =>
        new Promise<SendDecision>((resolve) => {
          if (!current()) return resolve({ post: false });
          pendingReview.current = resolve;
          setHermes({
            kind: "review",
            privateAudience: quiet && preview.scan.passed && !preview.draft && preview.recipients !== null ? audienceKey : null,
            groupId,
            preview,
            decide: (d) => {
              if (pendingReview.current !== resolve) return;
              pendingReview.current = null;
              if (!current()) return resolve({ post: false });
              setHermes({ kind: "running", groupId });
              resolve(d);
            },
          });
        }),
      send: async (gid, body) => {
        // A card reviewed for one audience cannot authorize a changed group roster.
        const audience = (rows: GroupContext["roster"]) => JSON.stringify(rows.map(r => r.address.toLowerCase()).sort());
        const canPost = () => {
          const now = groupsSlice.get();
          return current() && now.selectedId === gid && now.groups.some(g => g.id === gid)
            && myRoleNow.current !== "guest" && audience(now.roster) === audience(at.roster);
        };
        if (!canPost()) throw new Error("The group review is no longer current.");
        await sendMessageTo(gid, body, {
          structured: true, canPost,
          onConfirmed: () => {
            if (!current()) return;
            rememberOwnAnswer(messageRef(gid, asker, body));
            setOwn(ownAnswers());
          },
        });
      },
    });
    if (!current()) return;
    if (out.kind === "posted") setHermes({ kind: "idle" });
    else if (out.kind === "held") setHermes(out.reason === "you chose not to post it" ? { kind: "idle" } : { kind: "failed", groupId, reason: `Hermes's answer was not posted: ${out.reason}.` });
    else if (out.kind === "no-answer") setHermes({ kind: "failed", groupId, reason: `Hermes did not answer on this device (${out.reason}). Nothing was posted to the group.` });
    else setHermes({ kind: "failed", groupId, reason: `Hermes answered, but the answer was not sent to the group (${out.reason}).` });
  };

  const sendReply = async (item: ThreadItem) => {
    if (!selected || readOnly || groupsSlice.get().sending || replyTo !== itemKey(item)) return;
    const text = plainText(replyText).trim();
    if (!text) return;
    await postDraft(replyKey, selected.id, encodeReply(item.ref, text), item);
  };

  const openAlert = (a: GroupAlert) => {
    void selectGroup(a.groupId);
    store.go(a.route);
  };

  const alerts =
    view === "alerts"
      ? groupAlerts({
          groups: st.groups.map((g) => ({ id: g.id, name: groupLabel(st, g, viewer) })),
          history: st.history,
          roles: alertRoles,
          requests,
          me,
          ownAnswers: own,
        })
      : [];

  // L4-WP04: the message's time, with whose clock it is in the tooltip. Nothing when it has none.
  const timeChip = (item: ThreadItem, from: string) => {
    const label = timeLabel(item, from.toLowerCase() === me, Date.now());
    if (!label) return null;
    return (
      <time className="grp-faint" title={label.title}>
        {label.text}
      </time>
    );
  };

  const roleChip = (addr: string) => {
    const r = roleOf(st.roster, addr);
    return r ? <span className="fl-chip">{roleWord(r)}</span> : null;
  };

  const pinnedRefs = new Set(pins.pins.map((p) => p.ref));
  const renderReplies = (item: ThreadItem) => {
    const n = item.replies.length;
    const key = itemKey(item);
    // Replies share a group-scoped content reference. Editors stay per delivery.
    const shown = open[item.ref];
    return (
      <>
        <span className="grp-inline">
          {n > 0 && (
            <button className="grp-reply-count" aria-expanded={shown ? "true" : "false"} onClick={() => setOpen((o) => ({ ...o, [item.ref]: !shown }))}>
              {shown ? "Hide replies" : `${n} ${n === 1 ? "reply" : "replies"}`}
            </button>
          )}
          {!readOnly && (
            <span className="grp-actions">
              <button className="grp-act" title="Reply" onClick={() => setDrafts(prev => ({ ...prev, replyTo: prev.replyTo === key ? null : key }))}>
                <ReplyIcon />
                <span className="sr-only">Reply</span>
              </button>
              {iPin && (
                <button className="grp-act" title={pinnedRefs.has(item.ref) ? "Unpin" : "Pin"} aria-pressed={pinnedRefs.has(item.ref)} onClick={() => togglePin(item.ref)}>
                  <PinIcon />
                  <span className="sr-only">{pinnedRefs.has(item.ref) ? "Unpin" : "Pin"}</span>
                </button>
              )}
            </span>
          )}
        </span>
        {shown && n > 0 && (
          <div className="grp-replies" role="list" aria-label="Replies">
            {item.replies.map((r) => (
              <span key={r.deliveryId} role="listitem" style={{ fontSize: 12.5 }}>
                <b style={{ fontWeight: 500 }}>{nameOf(r.sender)}</b> {r.text}
              </span>
            ))}
          </div>
        )}
        {replyTo === key && (
          <span className="grp-inline" style={{ marginTop: 4 }}>
            <label className="sr-only" htmlFor={"reply-" + item.ref}>Reply in thread</label>
            <input id={"reply-" + item.ref} className="input" style={{ flex: 1, minWidth: 180 }} placeholder="Reply in thread" value={replyText} onChange={(e) => editDraft(replyKey, e.target.value)} onKeyDown={(e) => e.key === "Enter" && !e.nativeEvent.isComposing && void sendReply(item)} />
            <button className="btn btn-sm btn-primary" disabled={st.sending || locked.has(replyKey) || !replyText.trim()} onClick={() => void sendReply(item)}>Send reply</button>
          </span>
        )}
      </>
    );
  };

  const renderItem = (item: ThreadItem) => {
    if (item.kind === "hermes") {
      const asker = nameOf(item.device);
      // Verified only for an answer this device posted itself; anything else is a message that
      // claims to be a Hermes answer, attributed to the member whose device sent it.
      const verified = asker === "You" && isOwnAnswer(own, item);
      return (
        <article className="grp-msg" aria-label={verified ? "Hermes reply in group" : "Message posted as a Hermes answer, not verified"} data-testid="group-hermes-reply" data-verified={verified ? "yes" : "no"}>
          <span className="grp-avatar grp-avatar-agent" aria-hidden="true">
            {flag("ORCHARD_UI") && verified ? <OrchardPicture scope={pictureKey(viewer, ["agent", "hermes"])} size={26}>
              <img src="/orchard/fruit/lemon.svg" alt="" width={26} height={26} />
            </OrchardPicture> : "H"}
          </span>
          <div className="grp-msg-body">
            <div className="grp-msg-meta">
              <b style={{ fontWeight: 500 }}>Hermes</b>
              {timeChip(item, item.device)}
              {verified ? (
                <span className="grp-faint">on your device · answered because you mentioned it · visible to everyone here</span>
              ) : (
                <span className="grp-faint">posted from {asker === "You" ? "your" : `${asker}’s`} device as a Hermes answer (not verified) · visible to everyone here</span>
              )}
            </div>
            <Markdown text={item.text} linkPolicy="group" />
            <details className="grp-details">
              <summary>{verified ? "What Hermes read" : "What the message says Hermes read"} ({item.read.length})</summary>
              <ul className="grp-note" style={{ margin: "4px 0", paddingLeft: 18 }}>
                {item.read.map((r) => <li key={r}>{r}</li>)}
              </ul>
              <p className="grp-note">{NOT_READ}</p>
            </details>
            {item.draft && (
              <RoundDraftCard
                draft={item.draft}
                rounds={rounds}
                myRole={myRole}
                verified={verified}
                onReview={() => {
                  const d = item.draft!;
                  const gid = selected!.id;
                  void handOffDraft(d, gid, groupLabel(st, selected!)).then((handed) => {
                    if (!handed) store.toast("Open a round could not take the draft in this build; enter its values there.");
                    store.go("groups/rounds/open");
                  });
                }}
              />
            )}
            {renderReplies(item)}
          </div>
        </article>
      );
    }
    const role = roleOf(st.roster, item.sender);
    const isAgent = role === "agent";
    const portrait = role && !isAgent && selected ? pictureKey(viewer, ["member", selected.id, item.sender]) : null;
    return (
      <div className="grp-msg" data-testid="group-message">
        <span className={"grp-avatar" + (isAgent ? " grp-avatar-agent" : "")} aria-hidden="true">
          <OrchardPicture scope={portrait} size={26}>{initials(nameOf(item.sender).replace(/^@/, ""))}</OrchardPicture>
        </span>
        <div className="grp-msg-body">
          <div className="grp-msg-meta">
            <b style={{ fontWeight: 500 }} title={item.sender}>{nameOf(item.sender)}</b>
            {roleChip(item.sender)}
            {displayOf(item.sender).sub && <span className="grp-faint">{displayOf(item.sender).sub}</span>}
            {timeChip(item, item.sender)}
          </div>
          <Markdown text={item.text} linkPolicy="group" />
          {renderReplies(item)}
        </div>
      </div>
    );
  };

  const noGroups = st.groups.length === 0;
  const state = view === "alerts" ? "alerts" : noGroups ? "empty" : selected ? "thread" : "loading";

  return (
    <div className="grp-page grp-cols-3" data-board="group-chat" data-state={state}>
      <OrchardGroupMenu>
        <span className="grp-inline">
          <button className="btn btn-primary btn-sm" onClick={() => setSheet("create")}>Create a group</button>
          <button className="btn btn-sm" onClick={() => setSheet("join")}>Join with an invite</button>
        </span>
        <RelayStatusChip />
        <label className="sr-only" htmlFor="grp-search">Search groups</label>
        <input id="grp-search" className="input" placeholder="Search groups" value={query} onChange={(e) => setQuery(e.target.value)} />
        <HaveAnInvite store={store} s={s} memberOf={st.groups.map((g) => g.id)} pasteField={false} joinSheetOpen={sheet === "join"} />
        {selected && groupPicture && (
          <details key={groupPicture} style={{ fontSize: 12, color: "var(--tx-2)", overflowWrap: "anywhere" }}>
            <summary style={{ cursor: "pointer" }}>Pictures for {gName}</summary>
            <PicturePicker scope={groupPicture} label="Local group picture" />
            <MemberPictures viewer={viewer} group={selected.id} roster={st.roster} nameOf={nameOf} />
          </details>
        )}
        <nav aria-label="Groups">
          {shownGroups.map((g) => {
            const name = groupLabel(st, g, viewer);
            const cur = g.id === st.selectedId && view === "groups";
            const last = lastLine(st.history[g.id]?.filter(m => m.groupId === g.id) ?? []);
            return (
              <button
                key={g.id}
                className="grp-group-btn"
                aria-current={cur ? "page" : undefined}
                onClick={() => {
                  void selectGroup(g.id);
                  if (view !== "groups") store.go("groups/chat");
                }}
              >
                <span className="grp-avatar" aria-hidden="true">
                  <OrchardPicture scope={pictureKey(viewer, ["group", g.id])} size={26}>{initials(name)}</OrchardPicture>
                </span>
                <span className="grp-stack" style={{ flex: 1 }}>
                  <span style={{ fontSize: 13, fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{name}</span>
                  {last && <span className="grp-faint" style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{last}</span>}
                </span>
              </button>
            );
          })}
        </nav>
        {noGroups && <p className="grp-note">Groups you create or join show here. Reach stays in your groups.</p>}
        {st.error && <div role="alert" className="grp-alert">{st.error}</div>}
        {st.historyNote && <p className="grp-note" data-testid="group-history-note">{st.historyNote}</p>}
      </OrchardGroupMenu>

      {view === "alerts" ? (
        <main className="grp-col" aria-labelledby="alerts-h">
          <h1 id="alerts-h" className="grp-h1">Alerts</h1>
          {alerts.length === 0 ? (
            <p className="grp-note" data-testid="alerts-empty">Nothing needs you right now. Round drafts waiting for review, Hermes answers to your messages and invite requests show here.</p>
          ) : (
            <ul className="grp-list" aria-label="Alerts">
              {alerts.map((a) => (
                <li key={a.key}>
                  <button className="fl-card grp-pad" style={{ width: "100%", textAlign: "left", cursor: "pointer", color: "var(--tx-1)", flexDirection: "row", alignItems: "center", gap: 10 }} onClick={() => openAlert(a)} data-alert={a.kind}>
                    {a.tag === "HIC-1" ? <HicBadge level="HIC-1" /> : <span className="fl-chip">{a.tag}</span>}
                    <span style={{ flex: 1, fontSize: 13 }}>{a.text}</span>
                    <span className="grp-faint">{a.route === "groups/members" ? "Members" : "Chat"}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
          <p className="grp-note">An alert opens the screen where you act. Notifications point here. They never carry an approve button.</p>
        </main>
      ) : noGroups ? (
        <main className="grp-col lattice-dots" aria-labelledby="empty-h" style={{ justifyContent: "center", alignItems: "flex-start", gridColumn: "2 / -1" }}>
          {flag("ORCHARD_UI") && <img src="/orchard/scenes/2.svg" alt="" className="orchard-chat-cover" />}
          <h1 id="empty-h" className="grp-h1" style={{ fontSize: 30 }}>No groups yet</h1>
          <p className="grp-muted" style={{ maxWidth: 520, fontSize: 14, lineHeight: 1.6, margin: 0 }}>
            A group is an encrypted space for the people you train with. Groups link machines into a cluster and open rounds together. Roles are checked by every member, and the relay only ever sees ciphertext.
          </p>
          <span className="grp-inline">
            <button className="btn btn-primary btn-lg" onClick={() => setSheet("create")}>Create a group</button>
            <button className="btn btn-lg" onClick={() => setSheet("join")}>Join with an invite</button>
          </span>
        </main>
      ) : !selected ? (
        <main className="grp-col" aria-busy="true" style={{ gridColumn: "2 / -1" }}>
          <p className="grp-note">Opening your group.</p>
        </main>
      ) : (
        <>
          <main
            ref={threadRef}
            className="grp-thread"
            aria-labelledby="thread-h"
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              // On the desktop the webview's drag and drop event takes the drop (it has the paths).
              if (bridge.mode === "tauri") return;
              const files = Array.from(e.dataTransfer?.files ?? []).map((f) => ({ name: f.name, path: null }));
              takeDrop(files);
            }}
          >
            <div className="grp-thread-head">
              {flag("ORCHARD_UI") && s.sidebarCollapsed &&
                <button type="button" className="btn btn-sm" onClick={() => store.toggleSidebar()}>Show groups</button>}
              <h1 id="thread-h" className="grp-h1" style={{ fontSize: 20 }}>{gName}</h1>
              <span className="fl-chip">{kindLabel}</span>
              <span className="fl-chip" title={EPOCH_UNKNOWN} data-testid="group-epoch">
                Encrypted · epoch —<span className="sr-only"> ({EPOCH_UNKNOWN})</span>
              </span>
              <span className="grp-spacer" />
              <button className="btn btn-ghost btn-sm" onClick={() => store.go("groups/members")} title={devices ? "Presence from the group's cluster" : devicesWhy}>
                {st.roster.length} {st.roster.length === 1 ? "member" : "members"} · {onlineCount === null ? "online —" : `${onlineCount} online`}
              </button>
            </div>
            <GroupPinsStrip
              pins={pins.pins}
              pinnerOf={pinnerOf}
              nameOf={nameOf}
              canEdit={iPin}
              replacing={replacing}
              onUnpin={(ref) => void sendPinBodies(planUnpin(pins, ref))}
              onReplace={replacePin}
              onCancelReplace={() => setReplacing(null)}
            />
            <div className="grp-thread-scroll" ref={threadScrollRef} tabIndex={0} role="region" aria-label={"Messages in " + gName} data-testid="group-thread">
              {page.more && (
                <button className="btn btn-sm grp-load-older" data-chat-anchor-skip="" onClick={loadOlder}>
                  Load older messages
                </button>
              )}
              {live.map((r) => (
                <RoundEventCard key={r.round} r={r} onOpen={() => store.go("groups/rounds/live")} />
              ))}
              {thread.length === 0 ? (
                <p className="grp-note" style={{ margin: "auto", textAlign: "center", maxWidth: 360 }}>
                  Nothing here yet. Messages reach every member of this group, and nobody outside it.
                </p>
              ) : (
                <Fragment key={selected.id}>
                  {page.items.map((item) => (
                    <MessageBoundary key={itemKey(item)} raw={item.text}>
                      <Deferred render={() => renderItem(item)} />
                    </MessageBoundary>
                  ))}
                </Fragment>
              )}
            </div>
            <JumpToLatest show={!stick.pinned} unseen={stick.unseen} onJump={stick.jump} testId="group-jump-latest" />
            <div className="sr-only" role="status" data-testid="group-new-message-status">{announce}</div>
            {dropNote && <p role="status" className="grp-note" data-testid="group-drop-note" style={{ padding: "0 22px" }}>{dropNote}</p>}
            {hermes.kind !== "idle" && (hermes.groupId === selected.id || (busyNote && hermes.kind !== "failed")) ? (
              <div className="grp-thread-status">
                {hermes.kind === "running" && hermes.groupId === selected.id && <div role="status" className="grp-typing">Hermes is answering on your device.</div>}
                {busyNote && hermes.kind !== "failed" && <div role="status" className="grp-faint">{busyNote}</div>}
                {hermes.kind === "review" && hermes.groupId === selected.id && (
                  quiet && localReply ? <section className="orchard-local-reply" aria-label="Private Hermes reply">
                    <strong>Hermes · Only you can see this reply</strong>
                    <p>{hermes.preview.text}</p>
                    <span className="grp-inline">
                      <button className="btn btn-sm" onClick={() => setHermes({ ...hermes, privateAudience: null })}>Review to share</button>
                      <button className="btn btn-ghost btn-sm" onClick={() => hermes.decide({ post: false })}>Dismiss</button>
                    </span>
                  </section> : <GroupSendCard preview={hermes.preview} onDecide={hermes.decide} />
                )}
                {hermes.kind === "failed" && hermes.groupId === selected.id && (
                  <div role="alert" className="grp-alert">
                    {hermes.reason}{" "}
                    <button className="btn btn-ghost btn-sm" onClick={() => setHermes({ kind: "idle" })}>Dismiss</button>
                  </div>
                )}
              </div>
            ) : null}
            <div className="grp-composer">
              <div className="grp-inline" style={{ flexWrap: "nowrap", alignItems: "flex-end" }}>
                <button className="btn btn-ghost btn-sm" aria-label="Share a file" title="Share a file" disabled={readOnly} onClick={() => { setShare({ groupId: selected.id, files: [] }); setSheet("share"); }}>File</button>
                <label className="sr-only" htmlFor="grp-msg">Message {gName}</label>
                <textarea
                  id="grp-msg"
                  ref={composer}
                  className="input"
                  rows={1}
                  style={{ flex: 1, minWidth: 0 }}
                  placeholder={readOnly ? "Read-only members cannot post here" : `Message ${gName}`}
                  disabled={readOnly}
                  value={draft}
                  onChange={(e) => editDraft(mainKey, e.target.value)}
                  onKeyDown={(e) => {
                    // Enter that confirms an IME candidate (Japanese, Chinese, Korean) is not a send.
                    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      void send();
                    }
                  }}
                />
                <button
                  className="btn btn-ghost btn-sm"
                  disabled={readOnly}
                  onClick={() => {
                    if (!mentionsHermes(draft)) editDraft(mainKey, (draft ? draft.replace(/\s*$/, " ") : "") + "@Hermes ");
                    composer.current?.focus();
                  }}
                >
                  @Hermes
                </button>
                <button className="btn btn-primary btn-sm" disabled={readOnly || st.sending || locked.has(mainKey) || !draft.trim()} onClick={() => void send()}>Send</button>
              </div>
              {flag("ORCHARD_UI") && !readOnly && <label className="orchard-reply-preference">
                <input type="checkbox" checked={quiet} onChange={e => setQuietFor(e.currentTarget.checked ? audienceKey : null)} />
                Keep Hermes replies private while I’m in this group
              </label>}
              <span className="grp-faint">{quiet
                ? "Your questions go to the group. Your next @Hermes question replaces the private reply. Review before sharing."
                : HERMES_DISCLOSURE}</span>
            </div>
          </main>

          <OrchardRail as="aside" label="Group details" edge="right" compactAt={1240} className="grp-col grp-rail" aria-label="Group details">
            <section className="grp-stack" style={{ gap: 6 }}>
              <span className="eyebrow">{gName}</span>
              <span className="grp-inline">
                <span className="grp-muted" style={{ fontSize: 12 }}>Your role</span>
                <span className="fl-chip fl-chip-ok">{myRole ? roleWord(myRole) : "—"}</span>
              </span>
            </section>
            <section className="grp-stack" style={{ gap: 6 }}>
              <span className="grp-inline">
                <span className="eyebrow">Members</span>
                <span className="grp-spacer" />
                <button className="btn btn-sm" onClick={() => store.go("groups/members")}>{myRole === "owner" || myRole === "admin" ? "Assign roles" : "View all"}</button>
              </span>
              <ul className="grp-list" aria-label="Members and presence">
                {st.roster.slice(0, 12).map((r) => {
                  const p = presenceOf(r.address, devices, devicesWhy);
                  return (
                    <li key={r.address} className="grp-list-row" style={{ fontSize: 12.5 }}>
                      <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: 999, background: p.seen === "online" ? "var(--ok)" : "var(--line-2)", flexShrink: 0 }} />
                      <span style={{ flex: 1, minWidth: 0 }} title={r.address}>{nameOf(r.address)}</span>
                      <span className="grp-faint" title={p.why ?? undefined}>{p.seen}</span>
                      <span className="fl-chip">{roleWord(r.role)}</span>
                    </li>
                  );
                })}
              </ul>
            </section>
            <section className="grp-stack" style={{ gap: 6 }}>
              <span className="eyebrow">Cluster</span>
              <div className="fl-card-2 grp-stats">
                <div>
                  <div className="grp-stat-v">{cluster ? `${cluster.online}/${cluster.total}` : "—"}</div>
                  <div className="grp-faint">{cluster ? "peers online / authorized" : "the cluster did not answer"}</div>
                </div>
                <div>
                  <div className="grp-stat-v">{cluster ? cluster.sharedFiles.length : "—"}</div>
                  <div className="grp-faint">shared files</div>
                </div>
              </div>
              <span>
                <button className="btn btn-ghost btn-sm" onClick={() => store.go("groups/cluster")}>Open the cluster map</button>
              </span>
            </section>
            <section className="grp-stack" style={{ gap: 6 }} data-testid="rail-rounds">
              <span className="eyebrow">Rounds</span>
              {live.map((r) => (
                <button key={r.round} className="fl-card-2 grp-pad" onClick={() => store.go("groups/rounds/live")} style={{ textAlign: "left", cursor: "pointer" }}>
                  Round {r.round} · {r.stage}
                </button>
              ))}
              {drafts.map((d) => (
                <span key={itemKey(d)} className="fl-card-2 grp-pad" style={{ fontSize: 12.5 }}>
                  {d.draft!.title} <span className="grp-faint">Draft</span>
                </span>
              ))}
              {rounds.kind === "not-live" && <span className="grp-note">{ROUNDS_NOT_LIVE}. {rounds.detail}</span>}
              {rounds.kind === "unknown" && <span className="grp-note">Rounds: — The round ledger read failed ({rounds.reason}).</span>}
              {rounds.kind === "reading" && <span className="grp-note">Reading the round ledgers.</span>}
              {rounds.kind === "live" && live.length === 0 && <span className="grp-note">No round in this group right now.</span>}
              {rounds.kind === "live" && !flJoinAvailable() && <span className="grp-note" data-testid="rail-join-next-update">{JOIN_NEXT_UPDATE}.</span>}
            </section>
          </OrchardRail>
        </>
      )}

      {sheet === "create" && <CreateGroupSheet store={store} onClose={() => setSheet("")} />}
      {sheet === "join" && <JoinInviteSheet store={store} viewer={viewer} memberOf={st.groups.map((g) => g.id)} onClose={() => setSheet("")} />}
      {sheet === "share" && selected && share?.groupId === selected.id && <ShareFileSheet store={store} groupId={selected.id} preset={share.files} onClose={() => { setSheet(""); setShare(null); }} />}
    </div>
  );
}

