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
//   thread order (L4-WP02)     the same retained history, newest first (groupThreadView.ts)
//   pins (L4-WP10)             `cpin1` / `cpins1` control messages from senders whose current
//                              roster role is owner or admin (groupPins.ts)
//   rounds                     address book + eth_getCode through fl/groupRoundsLedger.ts
//   invites                    invites.rs (HaveAnInvite, InvitePanel)
// The relay only ever sees ciphertext; roles are checked by every member.
// =====================================================================
import { Component, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentPropsWithoutRef, type ReactNode } from "react";
import type { SurfaceProps } from "../shared";
import { bridge } from "../../bridge";
import { Markdown } from "../../components/Markdown";
import { MessageBoundary } from "../../components/MessageBoundary";
import type { ClusterMemberDevices, ClusterStatus, IncomingRequest, ResolvedIdentity } from "../../bridge/domains";
import { SOCIAL_BINDING_MSG_PREFIX } from "../../bridge/domains";
import { ingestDeviceLinkMessages, isDeviceLinkMessage } from "../../fleet/deviceLinkShare";
import { HaveAnInvite } from "../HaveAnInvite";
import { RelayStatusChip } from "../RelayStatusChip";
import { groupsSlice, refreshGroups, selectGroup, reloadMessages, sendMessageTo, groupLabel, mySendAddress, plainText } from "../../shell/slices/groups";
import { encodeReply, inThread, lastLine, messageRef, roleOf, threadModel, type ThreadItem } from "./groupEnvelope";
import { pageNewestFirst, THREAD_PAGE } from "./groupThreadView";
import { prefersReducedMotion, scrollToEdge, shouldFollowTop } from "../../components/chatLayout";
import { answerInGroup, isOwnAnswer, mentionsHermes, NOT_READ, ownAnswers, rememberOwnAnswer, type GroupContext, type SendDecision, type SendPreview } from "./groupHermes";
import { GroupSendCard } from "./GroupSendCard";
import { scanForDisclosure } from "../../privacy/disclosureScan";
import { myRoleIn, presenceOf, roleWord } from "./memberRoles";
import { liveRoundsFor, roundsLine, RoundDraftCard, RoundEventCard, ROUNDS_NOT_LIVE, useRoundsToday, type RoundsToday } from "./RoundCards";
import { groupAlerts, type GroupAlert } from "./groupAlerts";
import { timeLabel } from "./groupTimes";
import { displayNameOf, nameAssertions } from "./groupNames";
import { applyPins, canPin, encodePinsSnapshot, planPin, planUnpin } from "./groupPins";
import { GroupPinsStrip } from "./GroupPinsStrip";
import { CreateGroupSheet, JoinInviteSheet, KINDS, ShareFileSheet, type SharePreset } from "./GroupSheets";
import { setGroupActivityIdentity } from "./groupActivity";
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
const SCROLL_INTENT_MS = 300;
const PROGRAMMATIC_SCROLL_MS = 1_000;
const ARROW_SCROLL_PX = 40;
const MAX_RETAINED_MESSAGES = 500;
const isDetachIntentKey = (key: string, shift: boolean): boolean => key === "ArrowDown" || key === "PageDown" || key === "End" || (key === " " && !shift);
const isTowardNewestKey = (key: string, shift: boolean): boolean => key === "ArrowUp" || key === "PageUp" || key === "Home" || (key === " " && shift);
const keyboardScrollTop = (el: HTMLElement, key: string, shift: boolean): number | null => {
  const page = Math.max(1, Math.floor(el.clientHeight * 0.9));
  const max = Math.max(0, el.scrollHeight - el.clientHeight);
  let next: number;
  if (key === "ArrowUp") next = el.scrollTop - ARROW_SCROLL_PX;
  else if (key === "ArrowDown") next = el.scrollTop + ARROW_SCROLL_PX;
  else if (key === "PageUp" || (key === " " && shift)) next = el.scrollTop - page;
  else if (key === "PageDown" || (key === " " && !shift)) next = el.scrollTop + page;
  else if (key === "Home") next = 0;
  else if (key === "End") next = max;
  else return null;
  return Math.max(0, Math.min(max, next));
};
const messageIdentity = (m: { id: string; sender: string; body: string; ts: number }): string => m.id || `${m.sender}|${m.ts}|${m.body}`;
const mergeArrivalQueue = (current: string[], incoming: string[], visible: ReadonlySet<string>): string[] => {
  const seen = new Set<string>();
  const merged: string[] = [];
  for (const identity of [...current, ...incoming]) {
    if (!visible.has(identity) || seen.has(identity)) continue;
    seen.add(identity);
    merged.push(identity);
  }
  return merged.length > MAX_RETAINED_MESSAGES ? merged.slice(-MAX_RETAINED_MESSAGES) : merged;
};
const isNewestPrefix = (all: string[], arrivals: string[]): boolean => {
  if (arrivals.length === 0 || arrivals.length > all.length) return false;
  const arrived = new Set(arrivals);
  return all.slice(0, arrivals.length).every((identity) => arrived.has(identity));
};

interface TranscriptAnchor {
  identity?: string;
  token?: string;
  offset?: number;
  height: number;
  top: number;
  transcriptKey: string;
}

const captureTranscriptAnchor = (
  viewport: HTMLElement,
  content: HTMLElement,
  identities: ReadonlyMap<string, string> | undefined,
  transcriptKey: string,
): TranscriptAnchor => {
  const viewportRect = viewport.getBoundingClientRect();
  const candidates = Array.from(content.querySelectorAll<HTMLElement>("[data-message-token]"));
  const withRects = candidates.map((element) => ({ element, rect: element.getBoundingClientRect() }));
  const anchored = withRects.find(({ rect }) => rect.top >= viewportRect.top && rect.top < viewportRect.bottom)
    ?? withRects.find(({ rect }) => rect.bottom > viewportRect.top && rect.top < viewportRect.bottom);
  const token = anchored?.element.dataset.messageToken;
  const identity = token ? identities?.get(token) : undefined;
  return {
    ...(anchored && token && identity ? {
      identity,
      token,
      offset: anchored.rect.top - viewportRect.top,
    } : {}),
    height: viewport.scrollHeight,
    top: viewport.scrollTop,
    transcriptKey,
  };
};

const restoredTranscriptTop = (
  viewport: HTMLElement,
  content: HTMLElement,
  anchor: TranscriptAnchor,
  tokenByIdentity: ReadonlyMap<string, string>,
): number => {
  const token = anchor.identity ? tokenByIdentity.get(anchor.identity) ?? anchor.token : anchor.token;
  const targets = Array.from(content.querySelectorAll<HTMLElement>("[data-message-token]"));
  const target = targets.find((candidate) => candidate.dataset.messageToken === token);
  const viewportRect = viewport.getBoundingClientRect();
  return target && anchor.offset !== undefined
    ? viewport.scrollTop + target.getBoundingClientRect().top - viewportRect.top - anchor.offset
    : anchor.top + viewport.scrollHeight - anchor.height;
};

interface TranscriptViewportProps {
  transcriptKey: string;
  messageIds: string[];
  identityByToken: ReadonlyMap<string, string>;
  tokenByIdentity: ReadonlyMap<string, string>;
  shouldPreserveArrival: (viewport: HTMLElement) => boolean;
  restoreScroll: (viewport: HTMLElement, nextTop: number) => void;
  onViewportElement: (element: HTMLElement | null) => void;
  onContentElement: (element: HTMLDivElement | null) => void;
  sectionProps: ComponentPropsWithoutRef<"section"> & { "data-testid"?: string };
  children: ReactNode;
}

class TranscriptViewport extends Component<TranscriptViewportProps, Record<string, never>, TranscriptAnchor | null> {
  private viewport: HTMLElement | null = null;
  private content: HTMLDivElement | null = null;

  private setViewport = (element: HTMLElement | null) => {
    this.viewport = element;
    this.props.onViewportElement(element);
  };

  private setContent = (element: HTMLDivElement | null) => {
    this.content = element;
    this.props.onContentElement(element);
  };

  getSnapshotBeforeUpdate(previous: Readonly<TranscriptViewportProps>): TranscriptAnchor | null {
    const viewport = this.viewport;
    const content = this.content;
    if (!viewport || !content || previous.transcriptKey !== this.props.transcriptKey) return null;
    const previousIds = new Set(previous.messageIds);
    if (!this.props.messageIds.some((identity) => !previousIds.has(identity))) return null;
    if (!this.props.shouldPreserveArrival(viewport)) return null;
    return captureTranscriptAnchor(viewport, content, previous.identityByToken, this.props.transcriptKey);
  }

  componentDidUpdate(
    _previous: Readonly<TranscriptViewportProps>,
    _previousState: Readonly<Record<string, never>>,
    snapshot?: TranscriptAnchor | null,
  ) {
    const viewport = this.viewport;
    const content = this.content;
    if (!snapshot || !viewport || !content || snapshot.transcriptKey !== this.props.transcriptKey) return;
    this.props.restoreScroll(viewport, restoredTranscriptTop(viewport, content, snapshot, this.props.tokenByIdentity));
  }

  render() {
    return (
      <section {...this.props.sectionProps} ref={this.setViewport}>
        <div ref={this.setContent} data-testid="group-thread-content" style={{ minHeight: "100%", display: "flex", flexDirection: "column", gap: 14 }}>
          {this.props.children}
        </div>
      </section>
    );
  }
}

/** Why the epoch shows "—". */
export const EPOCH_UNKNOWN = "The comms daemon this app runs does not report the MLS epoch yet.";
/** The line under the composer. */
export const HERMES_DISCLOSURE = "@Hermes runs on your device. You see its answer, checked for private information, before you post it to everyone in this group.";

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
  const [draft, setDraft] = useState("");
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [replyTo, setReplyTo] = useState<string | null>(null);
  const [replyText, setReplyText] = useState("");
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
  // L4-WP02 + #896: one newest-first, top-following transcript. Arrival identities stay internal;
  // the DOM receives only ref-derived opaque tokens.
  const [limit, setLimit] = useState(THREAD_PAGE);
  const [announce, setAnnounce] = useState("");
  const scrollRef = useRef<HTMLElement>(null);
  const threadContent = useRef<HTMLDivElement>(null);
  const followTop = useRef(true);
  const pointerHeld = useRef(false);
  const intentUntil = useRef(0);
  const programmaticScroll = useRef<{ until: number; from: number; target: number; last: number } | null>(null);
  const intentTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const pendingArrivals = useRef<string[]>([]);
  const unseenArrivals = useRef<string[]>([]);
  const deferredArrival = useRef<{ identity: string; smooth: boolean; groupId: string; view: "groups" | "alerts" } | null>(null);
  const followArrivalsLatest = useRef<(identities: string[]) => void>(() => {});
  const visibleMessageIdsLatest = useRef<ReadonlySet<string>>(new Set());
  const messageSnapshot = useRef<{
    element: HTMLElement;
    groupId: string;
    view: "groups" | "alerts";
    ids: Set<string>;
  } | null>(null);
  const pendingKeep = useRef<TranscriptAnchor | null>(null);
  const [newContentCount, setNewContentCount] = useState(0);
  const syncNewContentCount = useCallback(() => {
    setNewContentCount(unseenArrivals.current.length + (deferredArrival.current ? 1 : 0));
  }, []);
  const [, setArrivalRevision] = useState(0);
  // L4-WP10: the message waiting for a free pin (the list is full), the roster last seen per group,
  // and the one pending re-broadcast.
  const [replacing, setReplacing] = useState<string | null>(null);
  const rosterSeen = useRef<{ gid: string; addrs: Set<string> } | null>(null);
  const rebroadcast = useRef<{ gid: string; timer: ReturnType<typeof setTimeout> } | null>(null);

  const selected = st.groups.find((g) => g.id === st.selectedId) ?? null;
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

  // Control messages: verified social bindings (D1) and DeviceLink shares (HUP-S8.1). Never shown.
  useEffect(() => {
    const ctrl = st.messages.filter((m) => m.body.startsWith(SOCIAL_BINDING_MSG_PREFIX));
    for (const m of ctrl) {
      try {
        void bridge.social.ingestBinding(m.sender, JSON.parse(m.body.slice(SOCIAL_BINDING_MSG_PREFIX.length))).catch(() => {});
      } catch {
        /* a malformed control message is ignored */
      }
    }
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
  const visibleMessages = useMemo(() => st.messages.filter(inThread), [st.messages]);
  const visibleMessageIds = useMemo(() => visibleMessages.map(messageIdentity), [visibleMessages]);
  const visibleMessageIdSet = useMemo(() => new Set(visibleMessageIds), [visibleMessageIds]);
  const {
    renderedTokens,
    identityByRenderedItem,
    tokenByIdentity,
    identityByToken,
    replyParentByIdentity,
    topLevelIdentities,
    allTopLevelIdentities,
    topLevelIndexByIdentity,
  } = useMemo(() => {
    const identitiesByRef = new Map<string, string[]>();
    for (const message of visibleMessages) {
      const ref = messageRef(message.groupId, message.sender, message.body);
      const identities = identitiesByRef.get(ref);
      if (identities) identities.push(messageIdentity(message));
      else identitiesByRef.set(ref, [messageIdentity(message)]);
    }
    const occurrences = new Map<string, number>();
    const tokens = new Map<object, string>();
    const identitiesByObject = new Map<object, string>();
    const tokensByIdentity = new Map<string, string>();
    const parents = new Map<string, string>();
    const topLevel = new Set<string>();
    const assign = (value: object, ref: string, parentIdentity?: string) => {
      const occurrence = occurrences.get(ref) ?? 0;
      occurrences.set(ref, occurrence + 1);
      const identity = identitiesByRef.get(ref)?.[occurrence];
      if (!identity) return undefined;
      const token = `${ref}.${occurrence}`;
      tokens.set(value, token);
      identitiesByObject.set(value, identity);
      tokensByIdentity.set(identity, token);
      if (parentIdentity) parents.set(identity, parentIdentity);
      return identity;
    };
    for (const item of thread) {
      const identity = assign(item, item.ref);
      if (identity) topLevel.add(identity);
      for (const reply of item.replies) assign(reply, reply.ref, identity);
    }
    const newest = pageNewestFirst(thread, { limit: Math.max(1, thread.length) }).items;
    const ordered = newest.map((item) => identitiesByObject.get(item)).filter((identity): identity is string => !!identity);
    const indexes = new Map(ordered.map((identity, index) => [identity, index]));
    return {
      renderedTokens: tokens,
      identityByRenderedItem: identitiesByObject,
      tokenByIdentity: tokensByIdentity,
      identityByToken: new Map(Array.from(tokensByIdentity, ([identity, token]) => [token, identity])),
      replyParentByIdentity: parents,
      topLevelIdentities: topLevel,
      allTopLevelIdentities: ordered,
      topLevelIndexByIdentity: indexes,
    };
  }, [thread, visibleMessages]);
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
  const page = useMemo(() => pageNewestFirst(thread, { limit }), [thread, limit]);
  const selectedId = selected?.id ?? "";
  const transcriptKey = `${selectedId}\u0000${view}`;
  const captureViewportAnchor = useCallback((identities: ReadonlyMap<string, string> | undefined) => {
    const el = scrollRef.current;
    const content = threadContent.current;
    if (!el || !content || pendingKeep.current) return;
    pendingKeep.current = captureTranscriptAnchor(el, content, identities, transcriptKey);
  }, [transcriptKey]);
  const userScrollActive = useCallback(() => pointerHeld.current || Date.now() < intentUntil.current, []);
  const markProgrammaticScroll = useCallback((el: HTMLElement, target: number) => {
    programmaticScroll.current = { until: Date.now() + PROGRAMMATIC_SCROLL_MS, from: el.scrollTop, target, last: el.scrollTop };
  }, []);
  const restoreScroll = useCallback((el: HTMLElement, nextTop: number) => {
    if (el.scrollTop !== nextTop) markProgrammaticScroll(el, nextTop);
    el.scrollTop = nextTop;
  }, [markProgrammaticScroll]);
  const shouldPreserveArrival = useCallback((el: HTMLElement) => (
    !followTop.current || pointerHeld.current || Date.now() < intentUntil.current || !shouldFollowTop(el)
  ), []);
  const consumeProgrammaticScroll = useCallback((el: HTMLElement) => {
    const pending = programmaticScroll.current;
    if (!pending || Date.now() >= pending.until) {
      programmaticScroll.current = null;
      return false;
    }
    const current = el.scrollTop;
    const towardTarget = current === pending.target
      || (pending.target < pending.from && current < pending.last && current >= pending.target)
      || (pending.target > pending.from && current > pending.last && current <= pending.target);
    if (!towardTarget) {
      programmaticScroll.current = null;
      return false;
    }
    pending.last = current;
    if (current === pending.target) programmaticScroll.current = null;
    return true;
  }, []);
  const toTop = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (el.scrollTop !== 0) markProgrammaticScroll(el, 0);
    scrollToEdge(el, "top", { reduced: prefersReducedMotion() });
  }, [markProgrammaticScroll]);
  const revealMountedArrival = useCallback((identity: string, smooth = false): boolean => {
    const el = scrollRef.current;
    const content = threadContent.current;
    if (!el || !content) return false;
    const token = tokenByIdentity.get(identity);
    if (!token) return false;
    const targets = Array.from(content.querySelectorAll<HTMLElement>("[data-message-token]"));
    const target = targets.find((candidate) => candidate.dataset.messageToken === token);
    if (!target) return false;
    if (!replyParentByIdentity.has(identity) && allTopLevelIdentities[0] === identity) {
      followTop.current = true;
      toTop();
      return true;
    }
    if (typeof target.scrollIntoView !== "function") return false;
    const beforeViewportRect = el.getBoundingClientRect();
    const beforeTargetRect = target.getBoundingClientRect();
    const centeredTop = Math.max(0, el.scrollTop
      + beforeTargetRect.top + beforeTargetRect.height / 2
      - beforeViewportRect.top - beforeViewportRect.height / 2);
    if (centeredTop !== el.scrollTop) markProgrammaticScroll(el, centeredTop);
    target.scrollIntoView({ behavior: smooth && !prefersReducedMotion() ? "smooth" : "auto", block: "center" });
    const viewportRect = el.getBoundingClientRect();
    const targetRect = target.getBoundingClientRect();
    if (targetRect.top < viewportRect.top) {
      const nextTop = el.scrollTop - (viewportRect.top - targetRect.top);
      markProgrammaticScroll(el, nextTop);
      el.scrollTop = nextTop;
    } else if (targetRect.bottom > viewportRect.bottom) {
      const nextTop = el.scrollTop + targetRect.bottom - viewportRect.bottom;
      markProgrammaticScroll(el, nextTop);
      el.scrollTop = nextTop;
    }
    followTop.current = shouldFollowTop(el);
    return true;
  }, [allTopLevelIdentities, markProgrammaticScroll, replyParentByIdentity, toTop, tokenByIdentity]);
  const revealArrival = useCallback((identity: string, smooth = false): boolean => {
    if (revealMountedArrival(identity, smooth)) return true;
    const parent = replyParentByIdentity.get(identity);
    const index = parent ? topLevelIndexByIdentity.get(parent) : allTopLevelIdentities.indexOf(identity);
    if (index !== undefined && index >= 0) setLimit((current) => Math.max(current, index + 1));
    deferredArrival.current = { identity, smooth, groupId: selectedId, view };
    syncNewContentCount();
    followTop.current = false;
    if (parent) setOpen((current) => (current[parent] ? current : { ...current, [parent]: true }));
    return false;
  }, [allTopLevelIdentities, replyParentByIdentity, revealMountedArrival, selectedId, syncNewContentCount, topLevelIndexByIdentity, view]);
  const followArrivals = useCallback((identities: string[]) => {
    if (identities.length === 0) return;
    if (unseenArrivals.current.length > 0 || deferredArrival.current !== null) {
      unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, identities, visibleMessageIdSet);
      followTop.current = false;
      syncNewContentCount();
      return;
    }
    const purePrefix = isNewestPrefix(allTopLevelIdentities, identities) && identities.every((identity) => topLevelIdentities.has(identity));
    if (purePrefix) {
      syncNewContentCount();
      followTop.current = true;
      toTop();
      return;
    }
    const arrived = new Set(identities);
    const prefix = new Set<string>();
    for (const identity of allTopLevelIdentities) {
      if (!arrived.has(identity)) break;
      prefix.add(identity);
    }
    const target = identities.find((identity) => replyParentByIdentity.has(identity) || !prefix.has(identity)) ?? identities[0];
    const remaining = identities.filter((identity) => identity !== target);
    unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, remaining, visibleMessageIdSet);
    const revealed = revealArrival(target);
    const queueRemains = !revealed || unseenArrivals.current.length > 0;
    if (queueRemains) followTop.current = false;
    syncNewContentCount();
  }, [allTopLevelIdentities, replyParentByIdentity, revealArrival, syncNewContentCount, toTop, topLevelIdentities, visibleMessageIdSet]);
  useLayoutEffect(() => {
    visibleMessageIdsLatest.current = visibleMessageIdSet;
    followArrivalsLatest.current = followArrivals;
  }, [followArrivals, visibleMessageIdSet]);
  const clearIntentTimer = useCallback(() => {
    if (intentTimer.current !== null) clearTimeout(intentTimer.current);
    intentTimer.current = null;
  }, []);
  const clearIntent = useCallback(() => {
    clearIntentTimer();
    intentUntil.current = 0;
  }, [clearIntentTimer]);
  const resolveIntentExpiry = useCallback(() => {
    intentTimer.current = null;
    intentUntil.current = 0;
    const el = scrollRef.current;
    const targets = pendingArrivals.current;
    if (!el || pointerHeld.current || targets.length === 0) return;
    pendingArrivals.current = [];
    if (shouldFollowTop(el)) followArrivalsLatest.current(targets);
    else {
      followTop.current = false;
      unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, targets, visibleMessageIdsLatest.current);
      syncNewContentCount();
    }
  }, [syncNewContentCount]);
  const startIntent = useCallback(() => {
    clearIntentTimer();
    intentUntil.current = Date.now() + SCROLL_INTENT_MS;
    intentTimer.current = setTimeout(resolveIntentExpiry, SCROLL_INTENT_MS);
  }, [clearIntentTimer, resolveIntentExpiry]);
  const recordWheelIntent = useCallback(() => {
    startIntent();
  }, [startIntent]);
  const followToTop = useCallback(() => {
    if (unseenArrivals.current.length > 0 || deferredArrival.current !== null) {
      followTop.current = false;
      return;
    }
    if (!followTop.current || userScrollActive()) return;
    toTop();
  }, [toTop, userScrollActive]);
  const recordScroll = useCallback((el: HTMLElement, userIntent: boolean) => {
    const atTop = shouldFollowTop(el);
    if (unseenArrivals.current.length > 0 || deferredArrival.current !== null) {
      const queuedPrefix = deferredArrival.current === null
        && isNewestPrefix(allTopLevelIdentities, unseenArrivals.current)
        && unseenArrivals.current.every((identity) => topLevelIdentities.has(identity));
      if (userIntent && atTop && queuedPrefix) {
        followTop.current = true;
        clearIntent();
        pendingArrivals.current = [];
        unseenArrivals.current = [];
        syncNewContentCount();
        return;
      }
      followTop.current = false;
      if (pendingArrivals.current.length > 0) {
        unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, pendingArrivals.current, visibleMessageIdsLatest.current);
        pendingArrivals.current = [];
      }
      syncNewContentCount();
      return;
    }
    if (userIntent) {
      if (!atTop) {
        followTop.current = false;
        if (pendingArrivals.current.length > 0) {
          unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, pendingArrivals.current, visibleMessageIdsLatest.current);
          pendingArrivals.current = [];
          syncNewContentCount();
        }
      } else if (!pointerHeld.current) {
        followTop.current = true;
        clearIntent();
        pendingArrivals.current = [];
        unseenArrivals.current = [];
        syncNewContentCount();
      }
      return;
    }
    if (atTop) {
      followTop.current = true;
      clearIntent();
      pendingArrivals.current = [];
      unseenArrivals.current = [];
      syncNewContentCount();
    } else if (!followTop.current && pendingArrivals.current.length > 0) {
      unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, pendingArrivals.current, visibleMessageIdsLatest.current);
      pendingArrivals.current = [];
      syncNewContentCount();
    }
  }, [allTopLevelIdentities, clearIntent, syncNewContentCount, topLevelIdentities]);
  const growDetachedPage = useCallback((identities: string[]) => {
    const topLevelCount = identities.filter((identity) => topLevelIdentities.has(identity)).length;
    const nextLimit = Math.min(thread.length, limit + topLevelCount);
    if (!scrollRef.current || topLevelCount === 0 || nextLimit <= limit) return;
    captureViewportAnchor(identityByToken);
    setLimit(nextLimit);
  }, [captureViewportAnchor, identityByToken, limit, thread.length, topLevelIdentities]);

  useEffect(() => () => clearIntentTimer(), [clearIntentTimer]);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    const content = threadContent.current;
    const keep = pendingKeep.current;
    if (!el || !content || !keep) return;
    pendingKeep.current = null;
    if (keep.transcriptKey !== transcriptKey) return;
    restoreScroll(el, restoredTranscriptTop(el, content, keep, tokenByIdentity));
  });

  useLayoutEffect(() => {
    const deferred = deferredArrival.current;
    if (!deferred || deferred.groupId !== selectedId || deferred.view !== view) return;
    if (!revealMountedArrival(deferred.identity, deferred.smooth)) return;
    deferredArrival.current = null;
    const queueRemains = unseenArrivals.current.length > 0;
    if (queueRemains) followTop.current = false;
    syncNewContentCount();
  });

  useLayoutEffect(() => {
    const list = scrollRef.current;
    const content = threadContent.current;
    if (!list || !content || !selectedId || view !== "groups") return;
    followToTop();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => followToTop());
    observer.observe(list);
    observer.observe(content);
    return () => observer.disconnect();
  }, [followToTop, selectedId, view]);

  useLayoutEffect(() => {
    const release = () => {
      if (!pointerHeld.current) return;
      pointerHeld.current = false;
      clearIntent();
      const el = scrollRef.current;
      if (!el) return;
      if (pendingArrivals.current.length > 0 && followTop.current) {
        const targets = pendingArrivals.current;
        pendingArrivals.current = [];
        followArrivalsLatest.current(targets);
        return;
      }
      recordScroll(el, false);
    };
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", release);
    return () => {
      window.removeEventListener("pointerup", release);
      window.removeEventListener("pointercancel", release);
    };
  }, [clearIntent, recordScroll]);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || !selectedId) return;
    const previous = messageSnapshot.current;
    const opened = previous === null || previous.element !== el || previous.groupId !== selectedId || previous.view !== view;
    if (opened) {
      clearIntent();
      pointerHeld.current = false;
      followTop.current = true;
      pendingArrivals.current = [];
      unseenArrivals.current = [];
      deferredArrival.current = null;
      pendingKeep.current = null;
      setLimit(THREAD_PAGE);
      syncNewContentCount();
      setAnnounce("");
      if (el.scrollTop !== 0) markProgrammaticScroll(el, 0);
      el.scrollTop = 0;
    } else {
      pendingArrivals.current = mergeArrivalQueue([], pendingArrivals.current, visibleMessageIdSet);
      unseenArrivals.current = mergeArrivalQueue([], unseenArrivals.current, visibleMessageIdSet);
      syncNewContentCount();
      const added = visibleMessageIds.filter((identity) => !previous.ids.has(identity));
      if (added.length > 0) {
        const addedMessages = visibleMessages.filter((message) => added.includes(messageIdentity(message)));
        const others = addedMessages.filter((message) => message.sender.toLowerCase() !== me);
        setAnnounce(others.length === 0 ? "" : others.length > 1 ? `${others.length} new messages` : `New message from ${nameOf(others[0].sender)}`);
        if (others.length === 0) {
          pendingArrivals.current = [];
          unseenArrivals.current = [];
          deferredArrival.current = null;
          followTop.current = true;
          syncNewContentCount();
          toTop();
        } else if (!followTop.current || (!userScrollActive() && !shouldFollowTop(el))) {
          growDetachedPage(added);
          unseenArrivals.current = mergeArrivalQueue(unseenArrivals.current, added, visibleMessageIdSet);
          syncNewContentCount();
        } else if (userScrollActive()) {
          growDetachedPage(added);
          pendingArrivals.current = mergeArrivalQueue(pendingArrivals.current, added, visibleMessageIdSet);
          syncNewContentCount();
        } else followArrivalsLatest.current(added);
      } else followToTop();
    }
    messageSnapshot.current = {
      element: el,
      groupId: selectedId,
      view,
      ids: new Set(visibleMessageIds),
    };
  });

  const jumpToNewest = () => {
    const el = scrollRef.current;
    if (!el) return;
    clearIntent();
    pointerHeld.current = false;
    const actionable = mergeArrivalQueue([], unseenArrivals.current, visibleMessageIdsLatest.current);
    const newestPrefix = deferredArrival.current === null
      && isNewestPrefix(allTopLevelIdentities, actionable)
      && actionable.every((identity) => topLevelIdentities.has(identity));
    if (newestPrefix) {
      pendingArrivals.current = [];
      unseenArrivals.current = [];
      followTop.current = true;
      toTop();
      el.focus({ preventScroll: true });
      syncNewContentCount();
      setArrivalRevision((revision) => revision + 1);
      return;
    }
    const [target, ...remaining] = actionable;
    pendingArrivals.current = [];
    unseenArrivals.current = remaining;
    let revealed = true;
    if (target) revealed = revealArrival(target, true);
    else {
      followTop.current = true;
      toTop();
    }
    el.focus({ preventScroll: true });
    const queueRemains = !revealed || remaining.length > 0;
    if (queueRemains) followTop.current = false;
    syncNewContentCount();
    setArrivalRevision((revision) => revision + 1);
  };
  const gName = selected ? groupLabel(st, selected) : "";
  const kindLabel = selected ? KINDS.find((k) => k.id === selected.kind)?.label ?? selected.kind : "";
  const shownGroups = st.groups.filter((g) => !query.trim() || groupLabel(st, g).toLowerCase().includes(query.trim().toLowerCase()));
  const onlineCount = devices ? st.roster.filter((r) => presenceOf(r.address, devices, "").seen === "online").length : null;
  const live = selected ? liveRoundsFor(selected.id) : [];
  const drafts = thread.filter((t): t is Extract<ThreadItem, { kind: "hermes" }> => t.kind === "hermes" && !!t.draft);

  const send = async () => {
    if (!selected || readOnly) return;
    // What is sent is the typed text with control characters removed (the slice strips them too).
    const text = plainText(draft).trim();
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
    setDraft("");
    try {
      await sendMessageTo(groupId, text);
    } catch {
      return;
    }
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
      hermesBusy.current = false;
    }
  };

  const runHermes = async (groupId: string, text: string, at: Omit<GroupContext, "messages" | "asker">) => {
    const asker = await mySendAddress();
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
    if (out.kind === "posted") setHermes({ kind: "idle" });
    else if (out.kind === "held") setHermes(out.reason === "you chose not to post it" ? { kind: "idle" } : { kind: "failed", groupId, reason: `Hermes's answer was not posted: ${out.reason}.` });
    else if (out.kind === "no-answer") setHermes({ kind: "failed", groupId, reason: `Hermes did not answer on this device (${out.reason}). Nothing was posted to the group.` });
    else setHermes({ kind: "failed", groupId, reason: `Hermes answered, but the answer was not sent to the group (${out.reason}).` });
  };

  const sendReply = async (to: string, parentIdentity: string) => {
    if (!selected || readOnly) return;
    const text = replyText.trim();
    if (!text) return;
    setReplyText("");
    setReplyTo(null);
    setOpen((o) => ({ ...o, [parentIdentity]: true }));
    await sendMessageTo(selected.id, encodeReply(to, text), { structured: true }).catch(() => {});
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
    const parentIdentity = identityByRenderedItem.get(item);
    if (!parentIdentity) return null;
    const n = item.replies.length;
    const shown = open[parentIdentity];
    return (
      <>
        <span className="grp-inline">
          {n > 0 && (
            <button className="grp-reply-count" aria-expanded={shown ? "true" : "false"} onClick={() => setOpen((o) => ({ ...o, [parentIdentity]: !shown }))}>
              {shown ? "Hide replies" : `${n} ${n === 1 ? "reply" : "replies"}`}
            </button>
          )}
          {!readOnly && (
            <span className="grp-actions">
              <button className="grp-act" title="Reply" onClick={() => { setReplyTo(replyTo === parentIdentity ? null : parentIdentity); setReplyText(""); }}>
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
            {item.replies.map((r) => {
              const token = renderedTokens.get(r);
              if (!token) return null;
              return (
                <span key={token} role="listitem" data-message-token={token} style={{ fontSize: 12.5 }}>
                  <b style={{ fontWeight: 500 }}>{nameOf(r.sender)}</b> {r.text}
                </span>
              );
            })}
          </div>
        )}
        {replyTo === parentIdentity && (
          <span className="grp-inline" style={{ marginTop: 4 }}>
            <label className="sr-only" htmlFor={"reply-" + item.ref}>Reply in thread</label>
            <input id={"reply-" + item.ref} className="input" style={{ flex: 1, minWidth: 180 }} placeholder="Reply in thread" value={replyText} onChange={(e) => setReplyText(e.target.value)} onKeyDown={(e) => e.key === "Enter" && void sendReply(item.ref, parentIdentity)} />
            <button className="btn btn-sm btn-primary" disabled={!replyText.trim()} onClick={() => void sendReply(item.ref, parentIdentity)}>Send reply</button>
          </span>
        )}
      </>
    );
  };

  const renderItem = (item: ThreadItem) => {
    const token = renderedTokens.get(item);
    if (!token) return null;
    if (item.kind === "hermes") {
      const asker = nameOf(item.device);
      // Verified only for an answer this device posted itself; anything else is a message that
      // claims to be a Hermes answer, attributed to the member whose device sent it.
      const verified = asker === "You" && isOwnAnswer(own, item);
      return (
        <article key={token} className="grp-msg" aria-label={verified ? "Hermes reply in group" : "Message posted as a Hermes answer, not verified"} data-testid="group-hermes-reply" data-message-token={token} data-verified={verified ? "yes" : "no"}>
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
      <div key={token} className="grp-msg" data-testid="group-message" data-message-token={token}>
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
              </button>
            );
          })}
        </nav>
        {noGroups && <p className="grp-note">Groups you create or join show here. Reach stays in your groups.</p>}
        {st.error && <div role="alert" className="grp-alert">{st.error}</div>}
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
                    if (e.key === "Enter" && !e.shiftKey) {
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
                <button className="btn btn-primary btn-sm" disabled={readOnly || st.sending || !draft.trim()} onClick={() => void send()}>Send</button>
              </div>
              <span className="grp-faint">{HERMES_DISCLOSURE}</span>
            </div>
            <div className="sr-only" role="status" data-testid="group-new-message-status">{announce}</div>
            {dropNote && <p role="status" className="grp-note" data-testid="group-drop-note" style={{ padding: "0 22px" }}>{dropNote}</p>}
            {hermes.kind !== "idle" && (hermes.groupId === selected.id || (busyNote && hermes.kind !== "failed")) ? (
              <div className="grp-thread-status">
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
            <TranscriptViewport
              transcriptKey={transcriptKey}
              messageIds={visibleMessageIds}
              identityByToken={identityByToken}
              tokenByIdentity={tokenByIdentity}
              shouldPreserveArrival={shouldPreserveArrival}
              restoreScroll={restoreScroll}
              onViewportElement={(element) => {
                scrollRef.current = element;
              }}
              onContentElement={(element) => {
                threadContent.current = element;
              }}
              sectionProps={{
                className: "grp-thread-scroll",
                "aria-label": `${gName} conversation`,
                role: "log",
                tabIndex: 0,
                "data-testid": "group-thread",
                onScroll: (event) => {
                  const userIntent = userScrollActive();
                  if (userIntent) programmaticScroll.current = null;
                  recordScroll(event.currentTarget, userIntent || (!event.nativeEvent.bubbles && !consumeProgrammaticScroll(event.currentTarget)));
                },
                onWheel: (event) => {
                  if (event.deltaY !== 0) recordWheelIntent();
                },
                onKeyDown: (event) => {
                  if (event.target !== event.currentTarget) return;
                  const next = keyboardScrollTop(event.currentTarget, event.key, event.shiftKey);
                  if (next === null) return;
                  event.preventDefault();
                  if (isDetachIntentKey(event.key, event.shiftKey)) startIntent();
                  else if (isTowardNewestKey(event.key, event.shiftKey)) clearIntent();
                  event.currentTarget.scrollTop = next;
                  recordScroll(event.currentTarget, true);
                },
                onTouchStart: startIntent,
                onTouchMove: startIntent,
                onPointerDown: () => {
                  clearIntent();
                  pointerHeld.current = true;
                },
                style: { overscrollBehavior: "contain" },
              }}
            >
              {newContentCount > 0 && (
                <div
                  data-testid="group-new-message-overlay"
                  style={{ position: "sticky", top: 0, zIndex: 1, height: 0, marginBottom: -14, display: "flex", justifyContent: "center" }}
                >
                  <button
                    type="button"
                    className="btn btn-sm grp-new-pill"
                    style={{ position: "relative" }}
                    aria-label="Jump to newest messages"
                    onClick={jumpToNewest}
                  >
                    {newContentCount} new {newContentCount === 1 ? "message" : "messages"}
                  </button>
                </div>
              )}
              {live.map((r) => (
                <RoundEventCard key={r.round} r={r} onOpen={() => store.go("groups/rounds/live")} />
              ))}
              {thread.length === 0 ? (
                <p className="grp-note" style={{ margin: "auto", textAlign: "center", maxWidth: 360 }}>
                  Nothing here yet. Messages reach every member of this group, and nobody outside it.
                </p>
              ) : (
                page.items.map((item) => {
                  const token = renderedTokens.get(item);
                  return token ? (
                    <MessageBoundary key={token} raw={item.text}>
                      <Deferred render={() => renderItem(item)} />
                    </MessageBoundary>
                  ) : null;
                })
              )}
              {page.more && (
                <button className="btn btn-sm grp-load-older" onClick={() => setLimit((l) => l + THREAD_PAGE)}>
                  Load older messages
                </button>
              )}
            </TranscriptViewport>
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
