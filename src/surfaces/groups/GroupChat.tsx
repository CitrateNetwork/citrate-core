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
//   unread (0.6.2)             the slice's `unread`: messages from other members that arrived in
//                              this session (the open group's 4 s read, the other groups' 20 s
//                              read) and were not read yet; memory only
//   composer states (0.6.2)    the send's own result (a draft stays until the relay took the
//                              message, and comes with the reason when it did not), the relay link
//                              from the comms daemon (relayState.ts), and the slice's historyLoading
//                              and openError
// The relay only ever sees ciphertext; roles are checked by every member.
// =====================================================================
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { SurfaceProps } from "../shared";
import { bridge } from "../../bridge";
import { Markdown } from "../../components/Markdown";
import { MessageBoundary } from "../../components/MessageBoundary";
import type { ClusterMemberDevices, ClusterStatus, IncomingRequest, ResolvedIdentity } from "../../bridge/domains";
import type { ExportedBinding } from "../../bridge/domains";
import { ingestControlMessages } from "./commsLinkMessages";
import { ingestDeviceLinkMessages, isDeviceLinkMessage } from "../../fleet/deviceLinkShare";
import { HaveAnInvite } from "../HaveAnInvite";
import { RelayStatusChip } from "../RelayStatusChip";
import { groupsSlice, refreshGroups, selectGroup, reloadMessages, sendMessageTo, groupLabel, mySendAddress, plainText, drainInBackground, markGroupRead, unreadCount } from "../../shell/slices/groups";
import { encodeReply, lastLine, messageRef, roleOf, threadModel, type ThreadItem } from "./groupEnvelope";
import { itemKey, olderFloor, oldestFirst, pageFrom } from "./groupThreadView";
import { JumpToLatest, newMessagesLabel, useStickToBottom } from "../../components/chatLayoutFollow";
import { answerInGroup, isOwnAnswer, mentionsHermes, NOT_READ, ownAnswers, rememberOwnAnswer, type GroupContext, type SendDecision, type SendPreview } from "./groupHermes";
import { GroupSendCard } from "./GroupSendCard";
import { scanForDisclosure } from "../../privacy/disclosureScan";
import { myRoleIn, presenceOf, roleWord } from "./memberRoles";
import { liveRoundsFor, roundsLine, RoundDraftCard, RoundEventCard, ROUNDS_NOT_LIVE, useRoundsToday, type RoundsToday } from "./RoundCards";
import { flJoinAvailable, JOIN_NEXT_UPDATE } from "../../fl/joinAvailability";
import { groupAlerts, type GroupAlert } from "./groupAlerts";
import { timeLabel } from "./groupTimes";
import { displayNameOf, nameAssertions } from "./groupNames";
import { applyPins, canPin, encodePinsSnapshot, planPin, planUnpin } from "./groupPins";
import { GroupPinsStrip } from "./GroupPinsStrip";
import { CreateGroupSheet, JoinInviteSheet, KINDS, ShareFileSheet, type SharePreset } from "./GroupSheets";
import { setGroupActivityIdentity } from "./groupActivity";
import { relayComposerNote, useRelayLink } from "./relayState";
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
/** While a selected group's sealed history is being read (instead of the empty note). */
export const HISTORY_LOADING = "Reading this group's history on this device.";
/** A send the relay did not take: the reason, and where the member's words are. */
export const notSent = (reason: string): string => `Not sent: ${reason}. Your message is still in the box.`;
export const replyNotSent = (reason: string): string => `Reply not sent: ${reason}. Your reply is still in the box.`;
/** L4-WP22b: the other groups' mailboxes are read this often while the Groups board is open. */
export const BACKGROUND_DRAIN_MS = 20_000;
/** The most a group's unread count shows. */
export const UNREAD_SHOWN_CAP = 99;
export const unreadShown = (n: number): string => (n > UNREAD_SHOWN_CAP ? `${UNREAD_SHOWN_CAP}+` : String(n));
export const unreadLabel = (n: number): string => `${unreadShown(n)} unread ${n === 1 ? "message" : "messages"}`;
/** The line in the thread above the first message that arrived since the member last read it. */
export const NEW_SINCE_LINE = "New since you last read this group";
export const notOpened = (reason: string): string => `This group could not be opened: ${reason}.`;

/** A failure as a clause: its message without the full stop or space it ended on. */
function reasonOf(e: unknown): string {
  const raw = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  let end = raw.length;
  while (end > 0 && (raw[end - 1] === "." || raw[end - 1] === " " || raw[end - 1] === "\n")) end -= 1;
  return raw.slice(0, end);
}

type HermesRun =
  | { kind: "idle" }
  | { kind: "running"; groupId: string }
  | { kind: "review"; groupId: string; preview: SendPreview; decide: (d: SendDecision) => void }
  | { kind: "failed"; groupId: string; reason: string };

export interface GroupChatProps extends SurfaceProps {
  view?: "groups" | "alerts";
  /** Defaults to the shipped address book reading; tests pass a fixed reading. */
  rounds?: RoundsToday;
}

export function GroupChat(props: GroupChatProps) {
  const live = useRoundsToday();
  return <GroupChatBoard {...props} rounds={props.rounds ?? live} />;
}

function GroupChatBoard({ store, s, view = "groups", rounds }: GroupChatProps & { rounds: RoundsToday }) {
  const st = groupsSlice.use();
  const [query, setQuery] = useState("");
  const [sheet, setSheet] = useState<"" | "create" | "join" | "share">("");
  // L4-WP20: files dropped on the thread, and why a drop was not taken.
  const [preset, setPreset] = useState<SharePreset[]>([]);
  const [dropNote, setDropNote] = useState<string | null>(null);
  const threadRef = useRef<HTMLElement>(null);
  // L4-WP22a: a draft belongs to its group (switching groups never carries half a message into
  // another one) and stays until the relay took the message.
  const [boxText, setBoxText] = useState<Record<string, string>>({});
  const [sendError, setSendError] = useState<{ gid: string; reason: string } | null>(null);
  const sendingNow = useRef(false);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [replyTo, setReplyTo] = useState<string | null>(null);
  const [replyText, setReplyText] = useState("");
  const [replyError, setReplyError] = useState<{ to: string; reason: string } | null>(null);
  const replySending = useRef(false);
  const replyButtons = useRef(new Map<string, HTMLButtonElement>());
  const relay = useRelayLink();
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
  const lastNewest = useRef<{ gid: string | null; ref: string | null; ts: number } | null>(null);
  // L4-WP10: the message waiting for a free pin (the list is full), the roster last seen per group,
  // and the one pending re-broadcast.
  const [replacing, setReplacing] = useState<string | null>(null);
  const rosterSeen = useRef<{ gid: string; addrs: Set<string> } | null>(null);
  const rebroadcast = useRef<{ gid: string; timer: ReturnType<typeof setTimeout> } | null>(null);

  const selected = st.groups.find((g) => g.id === st.selectedId) ?? null;
  const draft = selected ? boxText[selected.id] ?? "" : "";
  const setDraftFor = (groupId: string, next: string | ((d: string) => string)) =>
    setBoxText((all) => ({ ...all, [groupId]: typeof next === "function" ? next(all[groupId] ?? "") : next }));
  const setDraft = (next: string | ((d: string) => string)) => {
    if (selected) setDraftFor(selected.id, next);
  };
  const myWallet = typeof store.identity === "function" ? store.identity().wallet : "";
  const me = (s.commsAddr || myWallet || s.walletAddr || "").toLowerCase();
  const navRole = selected ? s.myGroups.find((g) => g.id === selected.id)?.myRole : null;
  const myRole = selected ? myRoleIn(navRole, st.roster, selected.owner, me) : null;
  const readOnly = myRole === "guest";
  const myRoleNow = useRef(myRole);
  myRoleNow.current = myRole;
  const takeDrop = (files: SharePreset[]) => {
    if (!files.length || !selected) return;
    if (readOnly) {
      setDropNote("Read-only members cannot share files in this group.");
      return;
    }
    setDropNote(null);
    setPreset(files);
    setSheet("share");
  };

  // L4-WP20: mentions of me become activity events (groupActivity.ts): who "me" is.
  useEffect(() => {
    const face = faces[me];
    setGroupActivityIdentity({ me, handles: face ? [face.handle] : [] });
  }, [me, faces]);

  // L4-WP22a: what one member typed or was shown never carries over to another. When the signed-in
  // identity changes under a board that stays on screen, every draft, open reply, pending Hermes
  // answer and notice goes (the slice drops the thread itself, clearGroupSessionView).
  const who = s.authSub ?? null;
  const hermesNow = useRef(hermes);
  hermesNow.current = hermes;
  const whoSeen = useRef(who);
  const session = useRef(0);
  useEffect(() => {
    if (whoSeen.current === who) return;
    whoSeen.current = who;
    session.current += 1;
    // A send still on its way belongs to the session before; it does not hold this one's composer.
    sendingNow.current = false;
    replySending.current = false;
    setBoxText({});
    setSendError(null);
    setReplyTo(null);
    setReplyText("");
    setReplyError(null);
    setOpen({});
    setFloor(null);
    setNewSince(null);
    setBusyNote(null);
    setDropNote(null);
    setReplacing(null);
    hermesBusy.current = false;
    // An answer waiting on its card is not posted for someone else.
    const waiting = hermesNow.current;
    if (waiting.kind === "review") waiting.decide({ post: false });
    setHermes({ kind: "idle" });
  }, [who]);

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
          if (event.payload.type !== "drop") return;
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
    if (!st.selectedId && st.groups.length > 0) void selectGroup(st.groups[0].id);
  }, [st.selectedId, st.groups.length]);

  // While a group is open, drain its mailbox so other members' messages arrive. An unreachable relay
  // is an honest no-op, never a fabricated message.
  useEffect(() => {
    if (!selected) return;
    const id = selected.id;
    const t = setInterval(() => void reloadMessages(id), 4000);
    return () => clearInterval(t);
  }, [selected?.id]);

  // L4-WP22b: the other groups' mailboxes, one at a time and far less often than the open one, so
  // an unread count and a mention show without opening each group. The slice skips a group whose
  // sealed history cannot be read here (what a mailbox hands over must have somewhere to be kept).
  const otherIds = st.groups.filter((g) => g.id !== st.selectedId).map((g) => g.id).join("\u0000");
  useEffect(() => {
    if (!otherIds) return;
    const ids = otherIds.split("\u0000");
    let on = true;
    let sweeping = false;
    const sweep = async () => {
      if (sweeping) return;
      sweeping = true;
      try {
        for (const id of ids) {
          if (!on) return;
          await drainInBackground(id);
        }
      } finally {
        sweeping = false;
      }
    };
    const t = setInterval(() => void sweep(), BACKGROUND_DRAIN_MS);
    return () => {
      on = false;
      clearInterval(t);
    };
  }, [otherIds]);

  // Presence and the peer count come from the group's cluster. A failed read is "—" with its reason.
  useEffect(() => {
    if (!selected) return;
    let on = true;
    setDevices(null);
    setCluster(null);
    setDevicesWhy("Reading the group's cluster.");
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
    const addrs = Array.from(new Set([...st.roster.map((r) => r.address), ...st.messages.map((m) => m.sender)])).filter(Boolean);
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
  }, [st.roster, st.messages.length]);

  // Control messages: group identity links (L4-WP08, ingested first so a binding from a linked
  // group identity finds its link), verified social bindings (D1) and DeviceLink shares (HUP-S8.1).
  // Never shown.
  useEffect(() => {
    void ingestControlMessages(st.messages, {
      ingestLink: (sender, payload) => bridge.conversations.commsLinkIngest(sender, payload),
      ingestBinding: (sender, payload) => bridge.social.ingestBinding(sender, payload as ExportedBinding),
    });
    const shares = st.messages.filter((m) => isDeviceLinkMessage(m.body));
    if (shares.length) void ingestDeviceLinkMessages(shares, (sender, body) => bridge.cluster.deviceLinksIngest(sender, body));
  }, [st.messages]);

  // Alerts: waiting invite requests for the groups you manage (the relay's claims inbox).
  useEffect(() => {
    if (view !== "alerts") return;
    let on = true;
    const managed = s.myGroups.filter((g) => g.iManage);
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
  }, [view, s.myGroups]);

  // L4-WP07: names and nicknames (groupNames.ts): roster, then control messages, then handle, then
  // the short address.
  const assertions = useMemo(() => nameAssertions(st.messages, st.roster), [st.messages, st.roster]);
  const displayOf = (a: string) => displayNameOf(a, { roster: st.roster, assertions, faces, me });
  const nameOf = (a: string): string => displayOf(a).primary;
  const thread = useMemo(() => threadModel(st.messages), [st.messages]);
  const pins = useMemo(() => applyPins(st.messages, st.roster), [st.messages, st.roster]);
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
    const before = new Set((groupsSlice.get().history[gid] ?? st.messages).map((m) => m.id));
    const timer = setTimeout(() => {
      rebroadcast.current = null;
      const g = groupsSlice.get();
      if (g.selectedId !== gid || !canPin(myRoleNow.current)) return;
      const history = g.history[gid] ?? g.messages;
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
  // L4-WP22b: what was unread when this group was opened stays marked by a line in the thread
  // until the member opens another group; the count in the list clears once they are at the
  // newest message with the window in view.
  const [newSince, setNewSince] = useState<{ gid: string; ids: ReadonlySet<string> } | null>(null);
  useEffect(() => {
    const ids = gid ? groupsSlice.get().unread[gid] ?? [] : [];
    setNewSince(gid && ids.length > 0 ? { gid, ids: new Set(ids) } : null);
  }, [gid]);
  const unreadHere = gid ? unreadCount(st, gid) : 0;
  const [inView, setInView] = useState(() => typeof document === "undefined" || document.visibilityState !== "hidden");
  useEffect(() => {
    const see = () => setInView(document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", see);
    return () => document.removeEventListener("visibilitychange", see);
  }, []);
  useEffect(() => {
    if (gid && view === "groups" && unreadHere > 0 && stick.pinned && inView) markGroupRead(gid);
  }, [gid, view, unreadHere, stick.pinned, inView]);
  // The first shown message that was unread at open: the line goes above it.
  const newSinceKey = useMemo(() => {
    if (!newSince || newSince.gid !== gid) return null;
    const refs = new Set(st.messages.filter((m) => newSince.ids.has(m.id)).map((m) => messageRef(m.groupId, m.sender, m.body)));
    const first = page.items.find((t) => refs.has(t.ref));
    return first ? itemKey(first) : null;
  }, [newSince, gid, st.messages, page]);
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
    lastNewest.current = { gid, ref: newest?.ref ?? null, ts: newest?.ts ?? 0 };
    if (!last || last.gid !== gid) {
      setAnnounce("");
      return;
    }
    // A ref names sender and text, so the same words posted twice share one: the time tells them apart.
    if (!newest || (newest.ref === last.ref && newest.ts === last.ts)) return;
    let at = -1;
    if (last.ref !== null) for (let i = all.length - 1; i >= 0 && at < 0; i--) if (all[i].ref === last.ref && all[i].ts === last.ts) at = i;
    const fresh = at >= 0 ? all.slice(at + 1) : last.ref === null ? all : all.filter((t) => t.ts > last.ts);
    // Several items at once into an empty thread is its history loading, not news.
    if (last.ref === null && fresh.length > 1) return;
    const others = fresh.filter((t) => senderOf(t).toLowerCase() !== me);
    const latest = others[others.length - 1];
    setAnnounce(!latest ? "" : others.length > 1 ? newMessagesLabel(others.length) : `New message from ${latest.kind === "hermes" ? "Hermes" : nameOf(latest.sender)}`);
  }, [all, gid]);

  const gName = selected ? groupLabel(st, selected) : "";
  const kindLabel = selected ? KINDS.find((k) => k.id === selected.kind)?.label ?? selected.kind : "";
  const shownGroups = st.groups.filter((g) => !query.trim() || groupLabel(st, g).toLowerCase().includes(query.trim().toLowerCase()));
  const onlineCount = devices ? st.roster.filter((r) => presenceOf(r.address, devices, "").seen === "online").length : null;
  const live = selected ? liveRoundsFor(selected.id) : [];
  const drafts = thread.filter((t): t is Extract<ThreadItem, { kind: "hermes" }> => t.kind === "hermes" && !!t.draft);

  const send = async () => {
    // One send at a time: a second Enter while the first is on its way would post the text twice.
    if (!selected || readOnly || sendingNow.current) return;
    // What is sent is the typed text with control characters removed (the slice strips them too).
    const typed = draft;
    const text = plainText(typed).trim();
    if (!text) return;
    // Everything Hermes reads is taken now, for the group this message goes to: the member may
    // switch groups while the send and the model run, and the answer must stay in this group.
    const groupId = selected.id;
    const at = {
      groupName: gName,
      roster: st.roster,
      cluster: cluster ? { online: cluster.online, total: cluster.total } : null,
      rounds: roundsLine(rounds),
    };
    const mine = session.current;
    sendingNow.current = true;
    setSendError(null);
    // Your own message always returns the thread to the newest message.
    stick.jump();
    try {
      await sendMessageTo(groupId, text, { report: false });
    } catch (e) {
      // Nothing was cleared, so the member's words are still in the box; say why next to it.
      if (mine === session.current) setSendError({ gid: groupId, reason: reasonOf(e) });
      return;
    } finally {
      sendingNow.current = false;
    }
    if (mine !== session.current) return;
    // The relay took it: only now does the draft go. Words typed while it was on its way stay.
    setDraftFor(groupId, (d) => (d === typed ? "" : d.startsWith(typed) ? d.slice(typed.length).trimStart() : d));
    if (!mentionsHermes(text)) return;
    if (hermesBusy.current) {
      setBusyNote("Hermes is still on your last question, so it did not answer this one. Ask again once that answer is posted or dismissed.");
      return;
    }
    hermesBusy.current = true;
    setBusyNote(null);
    try {
      await runHermes(groupId, text, at);
    } finally {
      if (mine === session.current) hermesBusy.current = false;
    }
  };

  const runHermes = async (groupId: string, text: string, at: Omit<GroupContext, "messages" | "asker">) => {
    const mine = session.current;
    const asker = await mySendAddress();
    if (mine !== session.current) return;
    const c: GroupContext = { ...at, messages: groupsSlice.get().history[groupId] ?? [], asker };
    setHermes({ kind: "running", groupId });
    const out = await answerInGroup(groupId, messageRef(groupId, asker, text), c, {
      inferLocal: (m, ctx) => bridge.chat.inferLocal(m, ctx),
      scan: scanForDisclosure,
      // V6: the send card. The answer waits here until the member decides; nothing is posted first.
      confirm: (preview) =>
        new Promise<SendDecision>((resolve) => {
          setHermes({
            kind: "review",
            groupId,
            preview,
            decide: (d) => {
              setHermes({ kind: "running", groupId });
              resolve(d);
            },
          });
        }),
      send: async (gid, body) => {
        rememberOwnAnswer(messageRef(gid, asker, body));
        setOwn(ownAnswers());
        await sendMessageTo(gid, body, { structured: true });
      },
    });
    // The identity changed while Hermes ran: its outcome belongs to nobody on screen now.
    if (mine !== session.current) return;
    if (out.kind === "posted") setHermes({ kind: "idle" });
    else if (out.kind === "held") setHermes(out.reason === "you chose not to post it" ? { kind: "idle" } : { kind: "failed", groupId, reason: `Hermes's answer was not posted: ${out.reason}.` });
    else if (out.kind === "no-answer") setHermes({ kind: "failed", groupId, reason: `Hermes did not answer on this device (${out.reason}). Nothing was posted to the group.` });
    else setHermes({ kind: "failed", groupId, reason: `Hermes answered, but the answer was not sent to the group (${out.reason}).` });
  };

  const sendReply = async (to: string) => {
    if (!selected || readOnly || replySending.current) return;
    const text = replyText.trim();
    if (!text) return;
    const mine = session.current;
    replySending.current = true;
    setReplyError(null);
    setOpen((o) => ({ ...o, [to]: true }));
    try {
      await sendMessageTo(selected.id, encodeReply(to, text), { structured: true, report: false });
    } catch (e) {
      // The reply stays in its box with the reason under it; nothing is shown as sent.
      if (mine === session.current) setReplyError({ to, reason: reasonOf(e) });
      return;
    } finally {
      replySending.current = false;
    }
    if (mine !== session.current) return;
    setReplyText("");
    setReplyTo(null);
    replyButtons.current.get(to)?.focus();
  };
  const closeReply = (to: string) => {
    setReplyTo(null);
    setReplyText("");
    setReplyError(null);
    // Focus goes back to the control that opened the box, never to the page.
    replyButtons.current.get(to)?.focus();
  };

  const openAlert = (a: GroupAlert) => {
    void selectGroup(a.groupId);
    store.go(a.route);
  };

  const alerts =
    view === "alerts"
      ? groupAlerts({
          groups: st.groups.map((g) => ({ id: g.id, name: groupLabel(st, g) })),
          history: st.history,
          roles: Object.fromEntries(s.myGroups.map((g) => [g.id, g.myRole])),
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
              <button
                className="grp-act"
                title="Reply"
                aria-expanded={replyTo === item.ref}
                ref={(el) => {
                  if (el) replyButtons.current.set(item.ref, el);
                  else replyButtons.current.delete(item.ref);
                }}
                onClick={() => {
                  setReplyTo(replyTo === item.ref ? null : item.ref);
                  setReplyText("");
                  setReplyError(null);
                }}
              >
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
              <span key={r.ref} role="listitem" style={{ fontSize: 12.5 }}>
                <b style={{ fontWeight: 500 }}>{nameOf(r.sender)}</b> {r.text}
              </span>
            ))}
          </div>
        )}
        {replyTo === item.ref && (
          <span className="grp-inline" style={{ marginTop: 4 }}>
            <label className="sr-only" htmlFor={"reply-" + item.ref}>Reply in thread</label>
            <input
              id={"reply-" + item.ref}
              className="input"
              style={{ flex: 1, minWidth: 180 }}
              placeholder="Reply in thread"
              // The member pressed Reply to type here.
              autoFocus
              value={replyText}
              onChange={(e) => setReplyText(e.target.value)}
              onKeyDown={(e) => {
                // Enter that confirms an IME candidate is not a send; Escape closes the box.
                if (e.key === "Enter" && !e.nativeEvent.isComposing) void sendReply(item.ref);
                else if (e.key === "Escape") {
                  e.stopPropagation();
                  closeReply(item.ref);
                }
              }}
            />
            <button className="btn btn-sm btn-primary" disabled={!replyText.trim() || st.sending} onClick={() => void sendReply(item.ref)}>Send reply</button>
            <button className="btn btn-sm btn-ghost" onClick={() => closeReply(item.ref)}>Cancel</button>
          </span>
        )}
        {replyTo === item.ref && replyError && replyError.to === item.ref && (
          <span role="alert" className="grp-alert" data-testid="group-reply-error">{replyNotSent(replyError.reason)}</span>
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
        <article key={item.ref} className="grp-msg" aria-label={verified ? "Hermes reply in group" : "Message posted as a Hermes answer, not verified"} data-testid="group-hermes-reply" data-verified={verified ? "yes" : "no"}>
          <span className="grp-avatar grp-avatar-agent" aria-hidden="true">H</span>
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
                  void handOffDraft(d, gid, gName).then((handed) => {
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
    const isAgent = roleOf(st.roster, item.sender) === "agent";
    return (
      <div key={item.ref} className="grp-msg" data-testid="group-message">
        <span className={"grp-avatar" + (isAgent ? " grp-avatar-agent" : "")} aria-hidden="true">{initials(nameOf(item.sender).replace(/^@/, ""))}</span>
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

  // L4-WP22a: what the thread and the composer say when there is nothing, or something went wrong.
  const openErr = selected ? st.openError[selected.id] ?? null : null;
  const historyLoading = selected ? !!st.historyLoading[selected.id] : false;
  const sendErr = selected && sendError && sendError.gid === selected.id ? sendError.reason : null;
  const relayNote = relayComposerNote(relay);
  const hermesStatus = selected ? hermes.kind !== "idle" && (hermes.groupId === selected.id || (busyNote && hermes.kind !== "failed")) : false;

  const noGroups = st.groups.length === 0;
  const state = view === "alerts" ? "alerts" : noGroups ? "empty" : selected ? "thread" : "loading";

  return (
    <div className="grp-page grp-cols-3" data-board="group-chat" data-state={state}>
      <aside className="grp-col grp-list-col" aria-label="Your groups">
        <span className="grp-inline">
          <button className="btn btn-primary btn-sm" onClick={() => setSheet("create")}>Create a group</button>
          <button className="btn btn-sm" onClick={() => setSheet("join")}>Join with an invite</button>
        </span>
        <RelayStatusChip />
        <label className="sr-only" htmlFor="grp-search">Search groups</label>
        <input id="grp-search" className="input" placeholder="Search groups" value={query} onChange={(e) => setQuery(e.target.value)} />
        <HaveAnInvite store={store} s={s} memberOf={st.groups.map((g) => g.id)} pasteField={false} />
        <nav aria-label="Groups">
          {shownGroups.map((g) => {
            const name = groupLabel(st, g);
            const cur = g.id === st.selectedId && view === "groups";
            const last = lastLine(st.history[g.id] ?? []);
            const unreadN = unreadCount(st, g.id);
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
                <span className="grp-avatar" aria-hidden="true">{initials(name)}</span>
                <span className="grp-stack" style={{ flex: 1 }}>
                  <span style={{ fontSize: 13, fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{name}</span>
                  {last && <span className="grp-faint" style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{last}</span>}
                </span>
                {unreadN > 0 && !(cur && stick.pinned && inView) && (
                  // The count for the eye, the sentence for a screen reader (it is part of the
                  // button's name).
                  <span className="grp-unread" data-testid="group-unread" data-group={g.id}>
                    <span aria-hidden="true">{unreadShown(unreadN)}</span>
                    <span className="sr-only">{unreadLabel(unreadN)}</span>
                  </span>
                )}
              </button>
            );
          })}
        </nav>
        {noGroups && <p className="grp-note">Groups you create or join show here. Reach stays in your groups.</p>}
        {st.error && st.error !== openErr && <div role="alert" className="grp-alert">{st.error}</div>}
        {st.historyNote && <p className="grp-note" data-testid="group-history-note">{st.historyNote}</p>}
      </aside>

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
            <div className="grp-thread-scroll" ref={threadScrollRef} tabIndex={0} role="region" aria-label={"Messages in " + gName} aria-busy={historyLoading && thread.length === 0 ? "true" : undefined} data-testid="group-thread">
              {page.more && (
                <button className="btn btn-sm grp-load-older" data-chat-anchor-skip="" onClick={loadOlder}>
                  Load older messages
                </button>
              )}
              {live.map((r) => (
                <RoundEventCard key={r.round} r={r} onOpen={() => store.go("groups/rounds/live")} />
              ))}
              {thread.length === 0 ? (
                historyLoading ? (
                  // The sealed history is still being read: not an empty room yet.
                  <p className="grp-note" data-testid="group-thread-loading" style={{ margin: "auto", textAlign: "center", maxWidth: 360 }}>
                    {HISTORY_LOADING}
                  </p>
                ) : openErr ? null : (
                  <p className="grp-note" data-testid="group-thread-empty" style={{ margin: "auto", textAlign: "center", maxWidth: 360 }}>
                    Nothing here yet. Messages reach every member of this group, and nobody outside it.
                  </p>
                )
              ) : (
                page.items.flatMap((item) => {
                  const row = (
                    <MessageBoundary key={item.ref} raw={item.text}>
                      <Deferred render={() => renderItem(item)} />
                    </MessageBoundary>
                  );
                  if (itemKey(item) !== newSinceKey) return [row];
                  return [
                    <div key="new-since" className="grp-new-since" role="separator" aria-label={NEW_SINCE_LINE} data-testid="group-new-since">
                      <span aria-hidden="true">{NEW_SINCE_LINE}</span>
                    </div>,
                    row,
                  ];
                })
              )}
            </div>
            <JumpToLatest show={!stick.pinned} unseen={stick.unseen} onJump={stick.jump} testId="group-jump-latest" />
            <div className="sr-only" role="status" data-testid="group-new-message-status">{announce}</div>
            {dropNote && <p role="status" className="grp-note" data-testid="group-drop-note" style={{ padding: "0 22px" }}>{dropNote}</p>}
            {hermesStatus || openErr || sendErr || relayNote ? (
              <div className="grp-thread-status">
                {openErr && (
                  <div role="alert" className="grp-alert" data-testid="group-open-error">
                    {notOpened(reasonOf(openErr))}{" "}
                    <button className="btn btn-ghost btn-sm" onClick={() => void selectGroup(selected.id)}>Try again</button>
                  </div>
                )}
                {relayNote && <div className="grp-faint" data-testid="group-relay-note" data-relay={relay ?? undefined}>{relayNote}</div>}
                {sendErr && (
                  <div role="alert" className="grp-alert" data-testid="group-send-error">
                    {notSent(sendErr)}{" "}
                    <button className="btn btn-ghost btn-sm" onClick={() => setSendError(null)}>Dismiss</button>
                  </div>
                )}
                {hermes.kind === "running" && hermes.groupId === selected.id && <div role="status" className="grp-typing">Hermes is answering on your device.</div>}
                {busyNote && hermes.kind !== "failed" && <div role="status" className="grp-faint">{busyNote}</div>}
                {hermes.kind === "review" && hermes.groupId === selected.id && <GroupSendCard preview={hermes.preview} onDecide={hermes.decide} />}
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
                <button className="btn btn-ghost btn-sm" aria-label="Share a file" title="Share a file" disabled={readOnly} onClick={() => setSheet("share")}>File</button>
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
                  onChange={(e) => setDraft(e.target.value)}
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
                    if (!mentionsHermes(draft)) setDraft((d) => (d ? d.replace(/\s*$/, " ") : "") + "@Hermes ");
                    composer.current?.focus();
                  }}
                >
                  @Hermes
                </button>
                <button className="btn btn-primary btn-sm" disabled={readOnly || st.sending || !draft.trim()} onClick={() => void send()}>{st.sending && draft.trim() ? "Sending" : "Send"}</button>
              </div>
              <span className="grp-faint">{HERMES_DISCLOSURE}</span>
            </div>
          </main>

          <aside className="grp-col grp-rail" aria-label="Group details">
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
                <span key={d.ref} className="fl-card-2 grp-pad" style={{ fontSize: 12.5 }}>
                  {d.draft!.title} <span className="grp-faint">Draft</span>
                </span>
              ))}
              {rounds.kind === "not-live" && <span className="grp-note">{ROUNDS_NOT_LIVE}. {rounds.detail}</span>}
              {rounds.kind === "unknown" && <span className="grp-note">Rounds: — The round ledger read failed ({rounds.reason}).</span>}
              {rounds.kind === "reading" && <span className="grp-note">Reading the round ledgers.</span>}
              {rounds.kind === "live" && live.length === 0 && <span className="grp-note">No round in this group right now.</span>}
              {rounds.kind === "live" && !flJoinAvailable() && <span className="grp-note" data-testid="rail-join-next-update">{JOIN_NEXT_UPDATE}.</span>}
            </section>
          </aside>
        </>
      )}

      {sheet === "create" && <CreateGroupSheet store={store} onClose={() => setSheet("")} />}
      {sheet === "join" && <JoinInviteSheet store={store} memberOf={st.groups.map((g) => g.id)} onClose={() => setSheet("")} />}
      {sheet === "share" && selected && <ShareFileSheet store={store} groupId={selected.id} preset={preset} onClose={() => { setSheet(""); setPreset([]); }} />}
    </div>
  );
}

