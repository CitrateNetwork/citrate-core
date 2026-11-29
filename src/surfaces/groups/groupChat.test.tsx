// 0.5.4 FL design, board 02 (Groups › Chat). One test per StateMatrix "Group chat" state: Empty (no
// groups yet), Not deployed (draft card: Group rounds not live yet), Pending (pending invite),
// Running (a live round card, 0.6.0 fixture only), Success (joined, in the list), Failure (we
// couldn't find that invite), Unavailable (presence and capacity "—"). Plus Hermes on mention with
// its disclosure line, replies, read-only, alerts and the create sheet.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { GroupChat, EPOCH_UNKNOWN, HERMES_DISCLOSURE } from "./GroupChat";
import { RoundEventCard, RoundDraftCard, type RoundsToday } from "./RoundCards";
import { encodeHermes, legacyMessageRef, messageRef, decodeHermes, encodeReply } from "./groupEnvelope";
import { UNKNOWN_INVITE } from "./GroupSheets";
import { rememberOwnAnswer } from "./groupHermes";
import { bridge } from "../../bridge";
import { freshState, type AppState } from "../../shell/state";
import { groupsSlice, reloadMessages } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage, MyInviteRequest } from "../../bridge/domains";
import type { DisclosureScan } from "./groupHermes";
import { foundLine, GroupSendCard } from "./GroupSendCard";

// V6: the on-device private-information check is Rust (`pii_scan_text`); the board's tests drive
// its result through this seam.
const scanMock = vi.hoisted(() => ({ fn: null as null | ((t: string) => Promise<DisclosureScan>) }));
vi.mock("../../privacy/disclosureScan", () => ({
  SCAN_NEEDS_DESKTOP: "the private-information check runs only in the desktop app",
  scanForDisclosure: (t: string) => (scanMock.fn ? scanMock.fn(t) : Promise.reject(new Error("no scanner in this test"))),
}));
const COVERAGE = "Checked for email addresses and more.";
const clean = (t: string): DisclosureScan => ({ scanner: "citrate-pii-scan/1", passed: true, found: [], redacted: t, coverage: COVERAGE });

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const ROSTER: GroupMember[] = [
  { address: DANA, role: "owner" },
  { address: ME, role: "admin" },
];
const GROUP: Group = { id: "g-chat", name: "Orchard Lab", owner: DANA, kind: "forum", members: ROSTER };
const TODAY: RoundsToday = { kind: "not-live", detail: "Both ledgers are deployed, no rounds." };

let host: HTMLDivElement;
let root: Root;
let toast: ReturnType<typeof vi.fn>;
let go: ReturnType<typeof vi.fn>;

const store = (): Store =>
  ({
    toast,
    go,
    identity: () => ({ wallet: "", name: "Me" }),
    refreshPeople: async () => {},
    requestSig: vi.fn(),
    canJoinNow: () => true,
    openInviteLink: () => {},
    clearInviteLink: () => {},
  }) as unknown as Store;
const state = (over: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), commsAddr: ME, ...over });

function seed(messages: GroupMessage[] = [], roster: GroupMember[] = ROSTER) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(roster);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id, roster, messages, history: { [GROUP.id]: messages }, names: {}, error: null, sending: false });
}

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  scanMock.fn = async (t) => clean(t);
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([]);
  vi.spyOn(bridge.invites, "requests").mockResolvedValue([]);
  vi.spyOn(bridge.contracts, "codeSize").mockResolvedValue(100);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  toast = vi.fn();
  go = vi.fn();
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  groupsSlice.set({ groups: [], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null });
});

async function render(over: Partial<AppState> = {}, view: "groups" | "alerts" = "groups", rounds: RoundsToday = TODAY) {
  await act(async () => root.render(<GroupChat store={store()} s={state(over)} view={view} rounds={rounds} />));
}
const board = () => host.querySelector("[data-board=group-chat]") as HTMLElement;
const btn = (label: string | RegExp) =>
  [...host.querySelectorAll("button")].find((b) => (typeof label === "string" ? b.textContent === label : label.test(b.textContent ?? ""))) as HTMLButtonElement | undefined;
const setValue = async (el: HTMLTextAreaElement | HTMLInputElement, v: string) => {
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, v);
  await act(async () => el.dispatchEvent(new Event("input", { bubbles: true })));
};

describe("group thread auto-follow", () => {
  type ScrollProperty = "scrollHeight" | "clientHeight" | "scrollTop";
  type ResizeEntry = { callback: ResizeObserverCallback; elements: Set<Element>; observer: FakeResizeObserver };
  const scrollProperties: ScrollProperty[] = ["scrollHeight", "clientHeight", "scrollTop"];
  const resizeEntries: ResizeEntry[] = [];
  const revealedMessageTokens: string[] = [];
  const messageScrollTops = new Map<string, number>();
  let geometry: { scrollHeight: number; clientHeight: number; scrollTop: number };
  let originalDescriptors: Record<ScrollProperty, PropertyDescriptor | undefined>;
  let originalResizeObserver: PropertyDescriptor | undefined;
  let originalScrollIntoView: PropertyDescriptor | undefined;

  class FakeResizeObserver {
    readonly entry: ResizeEntry;
    constructor(callback: ResizeObserverCallback) {
      this.entry = { callback, elements: new Set(), observer: this };
      resizeEntries.push(this.entry);
    }
    observe(element: Element) {
      this.entry.elements.add(element);
    }
    unobserve(element: Element) {
      this.entry.elements.delete(element);
    }
    disconnect() {
      this.entry.elements.clear();
    }
  }

  const triggerResize = async () => {
    await act(async () => {
      for (const entry of resizeEntries) {
        if (entry.elements.size > 0) entry.callback([], entry.observer as unknown as ResizeObserver);
      }
    });
  };

  beforeEach(() => {
    resizeEntries.length = 0;
    revealedMessageTokens.length = 0;
    messageScrollTops.clear();
    geometry = { scrollHeight: 1_000, clientHeight: 400, scrollTop: 0 };
    originalResizeObserver = Object.getOwnPropertyDescriptor(globalThis, "ResizeObserver");
    originalScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
    Object.defineProperty(globalThis, "ResizeObserver", { configurable: true, writable: true, value: FakeResizeObserver });
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value(this: HTMLElement) {
        const token = this.dataset.messageToken;
        if (!token) return;
        revealedMessageTokens.push(token);
        const top = messageScrollTops.get(token);
        if (top !== undefined) geometry.scrollTop = top;
      },
    });
    originalDescriptors = {
      scrollHeight: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollHeight"),
      clientHeight: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight"),
      scrollTop: Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollTop"),
    };
    Object.defineProperties(HTMLElement.prototype, {
      scrollHeight: {
        configurable: true,
        get(this: HTMLElement) {
          return this.dataset.testid === "group-thread" ? geometry.scrollHeight : 0;
        },
      },
      clientHeight: {
        configurable: true,
        get(this: HTMLElement) {
          return this.dataset.testid === "group-thread" ? geometry.clientHeight : 0;
        },
      },
      scrollTop: {
        configurable: true,
        get(this: HTMLElement) {
          return this.dataset.testid === "group-thread" ? geometry.scrollTop : 0;
        },
        set(this: HTMLElement, value: number) {
          if (this.dataset.testid === "group-thread") geometry.scrollTop = value;
        },
      },
    });
  });

  afterEach(() => {
    for (const property of scrollProperties) {
      const descriptor = originalDescriptors[property];
      if (descriptor) Object.defineProperty(HTMLElement.prototype, property, descriptor);
      else Reflect.deleteProperty(HTMLElement.prototype, property);
    }
    if (originalResizeObserver) Object.defineProperty(globalThis, "ResizeObserver", originalResizeObserver);
    else Reflect.deleteProperty(globalThis, "ResizeObserver");
    if (originalScrollIntoView) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", originalScrollIntoView);
    else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
  });

  const threadViewport = () => host.querySelector("[data-testid=group-thread]") as HTMLDivElement;
  const jumpControl = () => host.querySelector('button[aria-label="Jump to newest messages"]') as HTMLButtonElement | null;
  const message = (id: string, body: string, groupId = GROUP.id): GroupMessage => ({ id, groupId, sender: DANA, body, ts: Number(id.replace(/\D/g, "")) || 1 });
  const messageToken = (value: GroupMessage, occurrence = 0) => `${messageRef(value.groupId, value.sender, value.body)}.${occurrence}`;
  const userScroll = async (top: number, input: "wheel" | "key" = "wheel") => {
    const viewport = threadViewport();
    await act(async () => {
      if (input === "key") {
        geometry.scrollTop = Math.min(geometry.scrollTop, Math.max(0, geometry.scrollHeight - geometry.clientHeight));
        viewport.focus();
      }
      const intent = input === "wheel"
        ? new WheelEvent("wheel", { bubbles: true, deltaY: top < geometry.scrollTop ? -120 : 120 })
        : new KeyboardEvent("keydown", { bubbles: true, key: "PageUp" });
      viewport.dispatchEvent(intent);
    });
    geometry.scrollTop = top;
    await act(async () => viewport.dispatchEvent(new Event("scroll", { bubbles: true })));
  };
  const programmaticScroll = async (top: number) => {
    geometry.scrollTop = top;
    await act(async () => threadViewport().dispatchEvent(new Event("scroll", { bubbles: true })));
  };

  it("opens a long conversation at its latest content", async () => {
    const messages = Array.from({ length: 20 }, (_, i) => message(String(i + 1), `Message ${i + 1}`));
    geometry.scrollHeight = 1_600;
    seed(messages);
    await render();
    expect(threadViewport().scrollTop).toBe(1_600);
    expect(threadViewport().textContent).toContain("Message 20");
    expect(threadViewport().tabIndex).toBe(0);
    expect(threadViewport().style.outline).toBe("");
  });

  it("follows incoming messages while the member is near the bottom", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    await userScroll(570);
    const incoming = message("2", "Newest");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(threadViewport().scrollTop).toBe(1_120);
    expect(jumpControl()).toBeNull();
  });

  it("reveals a pinned arrival inserted into the middle and stops following from that position", async () => {
    const messages = [message("1", "First"), message("3", "Previously newest")];
    const incoming = message("2", "Inserted middle");
    const incomingToken = messageToken(incoming);
    messageScrollTops.set(incomingToken, 300);
    seed(messages);
    await render();

    const ordered = [messages[0], incoming, messages[1]];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));

    expect(revealedMessageTokens).toEqual([incomingToken]);
    expect(threadViewport().scrollTop).toBe(300);
    expect(host.querySelector(`[data-message-token="${incomingToken}"]`)?.textContent).toContain("Inserted middle");
    expect(jumpControl()).toBeNull();

    const later = message("4", "Later arrival");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...ordered, later], history: { [GROUP.id]: [...ordered, later] } }));
    expect(threadViewport().scrollTop).toBe(300);
    expect(jumpControl()?.textContent).toBe("New message");
  });

  it("jumps a detached transcript to the actual arrival inserted into the middle", async () => {
    const messages = [message("1", "First"), message("3", "Previously newest")];
    const incoming = message("2", "Detached middle arrival");
    const incomingToken = messageToken(incoming);
    messageScrollTops.set(incomingToken, 320);
    seed(messages);
    await render();
    await userScroll(200);

    const ordered = [messages[0], incoming, messages[1]];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));
    expect(revealedMessageTokens).toEqual([]);
    expect(jumpControl()?.textContent).toBe("New message");

    await act(async () => jumpControl()?.click());
    expect(revealedMessageTokens).toEqual([incomingToken]);
    expect(threadViewport().scrollTop).toBe(320);
    expect(document.activeElement).toBe(threadViewport());
    expect(jumpControl()).toBeNull();
  });

  it("reveals every middle arrival from one batch without silently acknowledging the rest", async () => {
    const first = message("1", "First");
    const newest = message("4", "Previously newest");
    const firstArrival = message("2", "First batched middle arrival");
    const secondArrival = message("3", "Second batched middle arrival");
    const firstToken = messageToken(firstArrival);
    const secondToken = messageToken(secondArrival);
    messageScrollTops.set(firstToken, 240);
    messageScrollTops.set(secondToken, 360);
    seed([first, newest]);
    await render();

    const ordered = [first, firstArrival, secondArrival, newest];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));

    expect(revealedMessageTokens).toEqual([firstToken]);
    expect(threadViewport().scrollTop).toBe(240);
    expect(jumpControl()?.textContent).toBe("New message");

    await act(async () => jumpControl()?.click());

    expect(revealedMessageTokens).toEqual([firstToken, secondToken]);
    expect(threadViewport().scrollTop).toBe(360);
    expect(jumpControl()).toBeNull();
  });

  it("keeps a remaining batch arrival unread across at-bottom scroll and layout handling", async () => {
    const first = message("1", "First");
    const newest = message("4", "Previously newest");
    const firstArrival = message("2", "Near-bottom middle arrival");
    const secondArrival = message("3", "Still queued middle arrival");
    const firstToken = messageToken(firstArrival);
    const secondToken = messageToken(secondArrival);
    messageScrollTops.set(firstToken, 590);
    messageScrollTops.set(secondToken, 340);
    seed([first, newest]);
    await render();

    const ordered = [first, firstArrival, secondArrival, newest];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));
    expect(revealedMessageTokens).toEqual([firstToken]);
    expect(jumpControl()?.textContent).toBe("New message");

    await programmaticScroll(600);
    await triggerResize();

    expect(threadViewport().scrollTop).toBe(600);
    expect(revealedMessageTokens).toEqual([firstToken]);
    expect(jumpControl()?.textContent).toBe("New message");

    await act(async () => jumpControl()?.click());

    expect(revealedMessageTokens).toEqual([firstToken, secondToken]);
    expect(threadViewport().scrollTop).toBe(340);
    expect(jumpControl()).toBeNull();
  });

  it("targets the newly arrived DOM node when an older message has the same body", async () => {
    const older = message("daemon-old-1", "Identical body");
    const newest = message("daemon-newest-3", "Previously newest");
    const duplicateArrival = message("daemon-new-2", "Identical body");
    const olderToken = messageToken(older);
    const duplicateToken = messageToken(duplicateArrival, 1);
    messageScrollTops.set(duplicateToken, 280);
    seed([older, newest]);
    await render();

    const ordered = [older, duplicateArrival, newest];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));

    const duplicates = [...host.querySelectorAll<HTMLElement>("[data-message-token]")].filter((element) => element.textContent?.includes("Identical body"));
    expect(duplicates.map((element) => element.dataset.messageToken)).toEqual([olderToken, duplicateToken]);
    expect(olderToken).not.toBe(duplicateToken);
    for (const token of [olderToken, duplicateToken]) {
      expect(token).toMatch(/^r[0-9a-f]{32}\.\d+$/);
      expect(token).not.toContain(older.id);
      expect(token).not.toContain(duplicateArrival.id);
      expect(token).not.toContain(DANA);
      expect(token).not.toContain(older.body);
    }
    expect(revealedMessageTokens).toEqual([duplicateToken]);
    expect(threadViewport().scrollTop).toBe(280);
  });

  it("prunes and bounds detached arrivals to the retained 500-message history", async () => {
    const initial = message("initial-1", "Initial message");
    seed([initial]);
    await render();
    await userScroll(100);

    const firstHistory = Array.from({ length: 500 }, (_, index) => message(`flood-${1000 + index}`, `Flood message ${1000 + index}`));
    await act(async () => groupsSlice.set({ messages: firstHistory, history: { [GROUP.id]: firstHistory } }));
    expect(jumpControl()?.textContent).toBe("New message");

    const stillRetained = firstHistory.slice(250);
    const replacements = Array.from({ length: 250 }, (_, index) => message(`flood-${1500 + index}`, `Flood message ${1500 + index}`));
    const nextHistory = [...stillRetained, ...replacements];
    const firstActionableToken = messageToken(stillRetained[0]);
    messageScrollTops.set(firstActionableToken, 180);
    await act(async () => groupsSlice.set({ messages: nextHistory, history: { [GROUP.id]: nextHistory } }));

    await act(async () => jumpControl()?.click());

    expect(revealedMessageTokens).toEqual([firstActionableToken]);
    expect(threadViewport().scrollTop).toBe(180);
    expect(jumpControl()?.textContent).toBe("New message");
    expect(host.querySelectorAll("[data-message-token]")).toHaveLength(500);
  });

  it("expands a collapsed parent and reveals a pinned reply arrival", async () => {
    const parent = message("1", "Parent near the start");
    const newest = message("3", "Previously newest");
    const replyBody = encodeReply(messageRef(GROUP.id, DANA, parent.body), "Collapsed reply arrival");
    const reply = message("2", replyBody);
    const replyToken = messageToken(reply);
    messageScrollTops.set(replyToken, 260);
    seed([parent, newest]);
    await render();

    const ordered = [parent, reply, newest];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));

    expect(btn("Hide replies")?.getAttribute("aria-expanded")).toBe("true");
    expect(revealedMessageTokens).toEqual([replyToken]);
    expect(threadViewport().scrollTop).toBe(260);
    expect(host.querySelector(`[data-message-token="${replyToken}"]`)?.textContent).toContain("Collapsed reply arrival");
    expect(jumpControl()).toBeNull();
  });

  it("expands and reveals a collapsed reply that is the latest raw arrival", async () => {
    const parent = message("1", "Parent before the newest message");
    const newest = message("2", "Previous latest message");
    const replyBody = encodeReply(messageRef(GROUP.id, DANA, parent.body), "Latest collapsed reply");
    const reply = message("3", replyBody);
    const replyToken = messageToken(reply);
    messageScrollTops.set(replyToken, 210);
    seed([parent, newest]);
    await render();

    const ordered = [parent, newest, reply];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));

    expect(btn("Hide replies")?.getAttribute("aria-expanded")).toBe("true");
    expect(revealedMessageTokens).toEqual([replyToken]);
    expect(threadViewport().scrollTop).toBe(210);
    expect(jumpControl()).toBeNull();
  });

  it("expands a collapsed parent and reveals its detached reply arrival from New message", async () => {
    const parent = message("1", "Off-screen parent");
    const newest = message("3", "Previously newest");
    const replyBody = encodeReply(messageRef(GROUP.id, DANA, parent.body), "Detached collapsed reply");
    const reply = message("2", replyBody);
    const replyToken = messageToken(reply);
    messageScrollTops.set(replyToken, 140);
    seed([parent, newest]);
    await render();
    await userScroll(220);

    const ordered = [parent, reply, newest];
    await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));
    expect(btn("1 reply")?.getAttribute("aria-expanded")).toBe("false");
    expect(revealedMessageTokens).toEqual([]);
    expect(jumpControl()?.textContent).toBe("New message");

    await act(async () => jumpControl()?.click());

    expect(btn("Hide replies")?.getAttribute("aria-expanded")).toBe("true");
    expect(revealedMessageTokens).toEqual([replyToken]);
    expect(threadViewport().scrollTop).toBe(140);
    expect(document.activeElement).toBe(threadViewport());
    expect(jumpControl()).toBeNull();
  });

  it("uses the latest reply map when a collapsed reply arrives during wheel intent", async () => {
    vi.useFakeTimers();
    try {
      const parent = message("1", "Wheel-intent parent");
      const newest = message("3", "Previously newest");
      const replyBody = encodeReply(messageRef(GROUP.id, DANA, parent.body), "Wheel-intent collapsed reply");
      const reply = message("2", replyBody);
      const replyToken = messageToken(reply);
      messageScrollTops.set(replyToken, 180);
      seed([parent, newest]);
      await render();
      const viewport = threadViewport();
      geometry.scrollTop = 590;
      await act(async () => viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -120 })));

      const ordered = [parent, reply, newest];
      await act(async () => groupsSlice.set({ messages: ordered, history: { [GROUP.id]: ordered } }));
      expect(btn("1 reply")?.getAttribute("aria-expanded")).toBe("false");
      expect(revealedMessageTokens).toEqual([]);

      await act(async () => vi.advanceTimersByTime(300));

      expect(btn("Hide replies")?.getAttribute("aria-expanded")).toBe("true");
      expect(revealedMessageTokens).toEqual([replyToken]);
      expect(viewport.scrollTop).toBe(180);
      expect(jumpControl()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
  it("resolves an upward wheel arrival by following when intent expires near the bottom", async () => {
    vi.useFakeTimers();
    try {
      const messages = [message("1", "First")];
      seed(messages);
      await render();
      const viewport = threadViewport();
      geometry.scrollTop = 590;
      await act(async () => viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -120 })));

      const incoming = message("2", "Arrived during wheel intent");
      geometry.scrollHeight = 1_020;
      await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
      expect(viewport.scrollTop).toBe(590);

      await act(async () => vi.advanceTimersByTime(300));
      expect(viewport.scrollTop).toBe(1_020);
      expect(jumpControl()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("resolves an upward wheel arrival as unread when intent expires while detached", async () => {
    vi.useFakeTimers();
    try {
      const messages = [message("1", "First")];
      seed(messages);
      await render();
      const viewport = threadViewport();
      geometry.scrollTop = 100;
      await act(async () => viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -120 })));

      const incoming = message("2", "Unread after wheel intent");
      geometry.scrollHeight = 1_120;
      await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
      expect(jumpControl()).toBeNull();

      await act(async () => vi.advanceTimersByTime(300));
      expect(viewport.scrollTop).toBe(100);
      expect(jumpControl()?.textContent).toBe("New message");
    } finally {
      vi.useRealTimers();
    }
  });

  it("resolves a pending upward-wheel arrival after a downward wheel remains detached", async () => {
    vi.useFakeTimers();
    try {
      const messages = [message("1", "First")];
      seed(messages);
      await render();
      const viewport = threadViewport();
      geometry.scrollTop = 100;
      await act(async () => viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: -120 })));

      const incoming = message("2", "Pending before downward wheel");
      geometry.scrollHeight = 1_120;
      await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
      expect(jumpControl()).toBeNull();

      await act(async () => viewport.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaY: 120 })));
      geometry.scrollTop = 200;
      await act(async () => viewport.dispatchEvent(new Event("scroll", { bubbles: true })));
      expect(jumpControl()).toBeNull();

      await act(async () => vi.advanceTimersByTime(0));
      expect(viewport.scrollTop).toBe(200);
      expect(jumpControl()?.textContent).toBe("New message");
    } finally {
      vi.useRealTimers();
    }
  });

  it("preserves an arrival through pointerdown, upward scroll, and pointerup", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    const viewport = threadViewport();

    await act(async () => viewport.dispatchEvent(new Event("pointerdown", { bubbles: true })));
    const incoming = message("2", "Arrived during pointer drag");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(jumpControl()).toBeNull();

    geometry.scrollTop = 200;
    await act(async () => viewport.dispatchEvent(new Event("scroll", { bubbles: true })));
    await act(async () => window.dispatchEvent(new Event("pointerup")));

    expect(viewport.scrollTop).toBe(200);
    expect(jumpControl()?.textContent).toBe("New message");
  });

  it("clears a pending pointer-intent arrival and follows when release remains pinned", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    const viewport = threadViewport();

    await act(async () => viewport.dispatchEvent(new Event("pointerdown", { bubbles: true })));
    const incoming = message("2", "Arrived without a drag");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(viewport.scrollTop).toBe(1_000);
    expect(jumpControl()).toBeNull();

    await act(async () => window.dispatchEvent(new Event("pointerup")));
    expect(viewport.scrollTop).toBe(1_120);
    expect(jumpControl()).toBeNull();
  });

  it("preserves reading position and shows pending only for new content while detached", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    await userScroll(200);

    await setValue(host.querySelector("#grp-search") as HTMLInputElement, "Orchard");
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).toBeNull();

    const incoming = message("2", "Unseen while reading");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()?.textContent).toBe("New message");
  });

  it("jumps to newest messages, clears pending state, and restores following", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    await userScroll(200);
    const unseen = message("2", "Unseen");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, unseen], history: { [GROUP.id]: [...messages, unseen] } }));

    const control = jumpControl();
    expect(control?.getAttribute("aria-label")).toBe("Jump to newest messages");
    control?.focus();
    expect(document.activeElement).toBe(control);
    await act(async () => control?.click());
    expect(threadViewport().scrollTop).toBe(1_120);
    expect(jumpControl()).toBeNull();
    expect(document.activeElement).toBe(threadViewport());
    expect(threadViewport().getAttribute("role")).toBe("log");
    expect(threadViewport().getAttribute("aria-label")).toBe("Orchard Lab conversation");

    const newest = message("3", "Followed after jump");
    geometry.scrollHeight = 1_240;
    await act(async () => groupsSlice.set({ messages: [...messages, unseen, newest], history: { [GROUP.id]: [...messages, unseen, newest] } }));
    expect(threadViewport().scrollTop).toBe(1_240);
    expect(jumpControl()).toBeNull();
  });

  it("detects an unread identity when capped history replaces one of 500 messages", async () => {
    const capped = Array.from({ length: 500 }, (_, i) => message(String(i + 1), `Message ${i + 1}`));
    seed(capped);
    await render();
    await userScroll(200);

    const replacement = [...capped.slice(1), message("501", "Message 501")];
    await act(async () => groupsSlice.set({ messages: replacement, history: { [GROUP.id]: replacement } }));
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()?.textContent).toBe("New message");
  });

  it("follows resize-only reflow while pinned and does not invent unread state while detached", async () => {
    seed([message("1", "First")]);
    await render();

    geometry.scrollHeight = 1_200;
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(1_200);
    expect(jumpControl()).toBeNull();

    await userScroll(200);
    geometry.scrollHeight = 1_360;
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).toBeNull();
  });

  it("ignores a programmatic scroll event after content reflow and remains pinned", async () => {
    seed([message("1", "First")]);
    await render();

    geometry.scrollHeight = 1_300;
    await programmaticScroll(600);
    expect(jumpControl()).toBeNull();
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(1_300);
    expect(jumpControl()).toBeNull();
  });

  it("does not treat busy state or round-card reflow as an unread message", async () => {
    const ask = "@Hermes draft a round";
    const answer = encodeHermes({
      to: messageRef(DANA, ask),
      text: "Drafted for review.",
      read: [],
      draft: { title: "Reflow check", budgetSalt: 10, rateSalt: 1, workers: 2, deadline: null },
    });
    const messages = [message("1", ask), message("2", answer)];
    seed(messages);
    await render();
    await userScroll(200);

    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ sending: true }));
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).toBeNull();

    geometry.scrollHeight = 1_260;
    await render({}, "groups", { kind: "unknown", reason: "ledger reflow" });
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).toBeNull();
  });

  it("detaches only after upward user intent, including keyboard scrolling", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    await userScroll(200, "key");
    expect(document.activeElement).toBe(threadViewport());

    geometry.scrollHeight = 1_120;
    await triggerResize();
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).toBeNull();

    const incoming = message("2", "Unread after PageUp");
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(threadViewport().scrollTop).toBe(200);
    expect(jumpControl()).not.toBeNull();
  });

  it.each([
    ["PageUp", false, 600, 240],
    ["ArrowUp", false, 600, 560],
    ["Home", false, 600, 0],
    [" ", true, 600, 240],
    ["PageDown", false, 100, 460],
    ["ArrowDown", false, 100, 140],
    ["End", false, 100, 600],
    [" ", false, 100, 460],
  ])("scrolls the focused transcript for %s (shift=%s)", async (key, shiftKey, start, expected) => {
    seed([message("1", "First")]);
    await render();
    const viewport = threadViewport();
    geometry.scrollTop = start;
    viewport.focus();
    const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key, shiftKey });

    await act(async () => viewport.dispatchEvent(event));

    expect(document.activeElement).toBe(viewport);
    expect(event.defaultPrevented).toBe(true);
    expect(viewport.scrollTop).toBe(expected);
  });

  it("does not hijack keyboard events from nested reply buttons or inputs", async () => {
    seed([message("1", "First")]);
    await render();
    geometry.scrollTop = 200;

    const replyButton = btn("Reply")!;
    const buttonEvent = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: " " });
    await act(async () => replyButton.dispatchEvent(buttonEvent));
    expect(buttonEvent.defaultPrevented).toBe(false);
    expect(threadViewport().scrollTop).toBe(200);

    await act(async () => replyButton.click());
    const replyInput = host.querySelector("input[id^=reply-]") as HTMLInputElement;
    geometry.scrollTop = 200;
    const inputEvent = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: " " });
    await act(async () => replyInput.dispatchEvent(inputEvent));
    expect(inputEvent.defaultPrevented).toBe(false);
    expect(threadViewport().scrollTop).toBe(200);
  });

  it("restores following when End reaches bottom before a new arrival", async () => {
    const messages = [message("1", "First")];
    seed(messages);
    await render();
    const viewport = threadViewport();
    geometry.scrollTop = 100;
    viewport.focus();
    await act(async () => viewport.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "End" })));
    expect(viewport.scrollTop).toBe(600);

    const incoming = message("2", "Followed after End");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...messages, incoming], history: { [GROUP.id]: [...messages, incoming] } }));
    expect(viewport.scrollTop).toBe(1_120);
    expect(jumpControl()).toBeNull();
  });

  it("clears pending state and positions the newly selected group at its latest content", async () => {
    const other: Group = { id: "g-other", name: "Pier Street", owner: DANA, kind: "channel", members: ROSTER };
    const orchardMessages = [message("1", "Orchard first")];
    const otherMessages = [message("10", "Pier newest", other.id)];
    seed(orchardMessages);
    vi.mocked(bridge.groups.list).mockResolvedValue([GROUP, other]);
    groupsSlice.set({ groups: [GROUP, other], history: { [GROUP.id]: orchardMessages, [other.id]: otherMessages } });
    await render();
    await userScroll(200);

    const incoming = message("2", "Orchard unseen");
    geometry.scrollHeight = 1_120;
    await act(async () => groupsSlice.set({ messages: [...orchardMessages, incoming], history: { [GROUP.id]: [...orchardMessages, incoming], [other.id]: otherMessages } }));
    expect(jumpControl()).not.toBeNull();

    geometry.scrollHeight = 900;
    await act(async () => groupsSlice.set({ selectedId: other.id, roster: ROSTER, messages: otherMessages }));
    expect(host.querySelector("#thread-h")?.textContent).toBe("Pier Street");
    expect(threadViewport().textContent).toContain("Pier newest");
    expect(threadViewport().scrollTop).toBe(900);
    expect(jumpControl()).toBeNull();
  });
});

describe("Groups › Chat states (StateMatrix)", () => {
  it("Empty: no groups yet, with create and join", async () => {
    vi.spyOn(bridge.groups, "list").mockResolvedValue([]);
    await render();
    expect(board().dataset.state).toBe("empty");
    expect(host.querySelector("h1")?.textContent).toBe("No groups yet");
    expect(btn("Create a group")).toBeDefined();
    expect(btn("Join with an invite")).toBeDefined();
  });

  it("Not deployed: a Hermes round draft reads Group rounds not live yet and offers no join", async () => {
    const ask = "@Hermes what would that take for us?";
    const body = encodeHermes({ to: messageRef(GROUP.id, ME, ask), text: "Five machines reported.", read: ["Group roster and roles"], draft: { title: "tune the support model", budgetSalt: 600, rateSalt: 1.5, workers: 8, deadline: "2026-11-22" } });
    // This device's Hermes posted it, so it is verified and an admin may review it.
    rememberOwnAnswer(messageRef(GROUP.id, ME, body));
    seed([{ id: "1", groupId: GROUP.id, sender: ME, body: ask, ts: 1 }, { id: "2", groupId: GROUP.id, sender: ME, body, ts: 2 }]);
    await render();
    const card = host.querySelector("[data-testid=round-draft-card]") as HTMLElement;
    expect(card.textContent).toContain("Group rounds not live yet");
    expect(card.textContent).toContain("Draft · no SALT moved");
    expect(card.textContent).toContain("600 SALT");
    expect(card.textContent).toContain("budget covers 400 leases");
    expect(card.textContent).toContain("Hermes cannot press these buttons");
    expect([...card.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Review draft"]);
    await act(async () => card.querySelector("button")!.click());
    // Review hands the draft to Open a round through a dynamic import (roundDraftLink's
    // import.meta.glob of src/fl/roundDraft.ts, which pulls in viem), then navigates. A module
    // load is real I/O, not one microtask: it can settle after the single act() flush (it does on
    // every local run on macOS), so wait for the navigation itself instead of counting ticks.
    await vi.waitFor(() => expect(go).toHaveBeenCalledWith("groups/rounds/open"));
    // The draft was handed over (this build has roundDraft.ts), so no "could not take" toast.
    expect(toast).not.toHaveBeenCalled();
    expect(host.textContent).not.toMatch(/\bJoin round\b|Deployed · dormant/);
    expect(host.querySelector("[data-testid=rail-rounds]")?.textContent).toContain("Group rounds not live yet. Both ledgers are deployed, no rounds.");
  });

  it("an answer this device remembered under its pre-0.6.0 ref still reads verified in the thread (L4-WP04b)", async () => {
    const ask = "@Hermes what would that take for us?";
    const body = encodeHermes({ to: legacyMessageRef(ME, ask), text: "Five machines reported.", read: ["Group roster and roles"], draft: { title: "tune the support model", budgetSalt: 600, rateSalt: 1.5, workers: 8, deadline: "2026-11-22" } });
    // hermesPosted.v1 entries written before 0.6.0 hold the old "m" ref.
    rememberOwnAnswer(legacyMessageRef(ME, body));
    seed([{ id: "1", groupId: GROUP.id, sender: ME, body: ask, ts: 1 }, { id: "2", groupId: GROUP.id, sender: ME, body, ts: 2 }]);
    await render();
    const reply = host.querySelector("[data-testid=group-hermes-reply]") as HTMLElement;
    expect(reply.dataset.verified).toBe("yes");
    const card = host.querySelector("[data-testid=round-draft-card]") as HTMLElement;
    expect([...card.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Review draft"]);
  });

  it("Pending: a pending invite this device sent shows in the list", async () => {
    seed();
    const r: MyInviteRequest = { id: "r1", group: "g2", groupName: "Field Robotics", inviter: "Dana", state: "waiting", expiresAt: 4_000_000_000, note: "" } as MyInviteRequest;
    vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([r]);
    await render();
    expect(host.querySelector("[data-testid=invite-request]")?.getAttribute("data-state")).toBe("waiting");
    expect(host.textContent).toContain("Field Robotics");
  });

  it("Running (0.6.0, fixture only): a live round card names its state in one sentence and opens the live round", async () => {
    const open = vi.fn();
    await act(async () => root.render(<RoundEventCard r={{ round: 14, stage: "Verifying", leases: 8, verified: 6, windowEnds: "in about 3 h 10 min", yourLease: "verified" }} onOpen={open} />));
    const b = host.querySelector("[data-testid=round-event-card]") as HTMLButtonElement;
    expect(b.getAttribute("aria-label")).toBe("Round 14: verifying, 6 of 8 leases verified, challenge window ends in about 3 h 10 min, your lease verified. Open the live round.");
    await act(async () => b.click());
    expect(open).toHaveBeenCalled();
    expect(b.textContent).not.toMatch(/Join/);
  });

  it("Success: a joined group is in the list", async () => {
    seed();
    await render();
    const nav = host.querySelector("nav[aria-label=Groups]") as HTMLElement;
    expect(nav.textContent).toContain("Orchard Lab");
    expect(nav.querySelector("[aria-current=page]")?.textContent).toContain("Orchard Lab");
  });

  it("Failure: an invite that is not a link reads We couldn't find that invite, never expired", async () => {
    seed();
    await render();
    await act(async () => btn("Join with an invite")!.click());
    const input = host.querySelector("#grp-invite") as HTMLInputElement;
    await setValue(input, "7KQ2M9XD");
    await act(async () => btn("Check invite")!.click());
    const alert = [...host.querySelectorAll("[role=alert]")].map((a) => a.textContent);
    expect(alert).toContain(UNKNOWN_INVITE);
    expect(UNKNOWN_INVITE).not.toMatch(/expired/i);
  });

  it("Unavailable: presence, peers and the epoch are — with the reason, never zero", async () => {
    seed();
    await render();
    expect(host.textContent).toContain("2 members · online —");
    expect(host.querySelector("[data-testid=group-epoch]")?.getAttribute("title")).toBe(EPOCH_UNKNOWN);
    const rail = host.querySelector("aside[aria-label='Group details']") as HTMLElement;
    expect(rail.textContent).toContain("the cluster did not answer");
    expect(rail.textContent).not.toMatch(/\b0\/0\b/);
  });
});

describe("Hermes answers only when mentioned, on your device, and says so", () => {
  it("a message without @Hermes runs no model", async () => {
    seed();
    const infer = vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("x");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, "hello all");
    await act(async () => btn("Send")!.click());
    expect(send).toHaveBeenCalledWith(GROUP.id, "hello all");
    expect(infer).not.toHaveBeenCalled();
  });

  it("@Hermes runs the local model, shows the send card, and posts only when the member presses Post (V6)", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Five machines reported hardware.");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    expect(host.textContent).toContain(HERMES_DISCLOSURE);
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, "@Hermes what would that take?");
    await act(async () => btn("Send")!.click());
    // Only the member's own message went out; Hermes's answer waits on the card.
    expect(send).toHaveBeenCalledTimes(1);
    const card = host.querySelector("[data-testid=group-send-card]") as HTMLElement;
    expect(card.getAttribute("role")).toBe("dialog");
    expect(card.querySelector("[data-testid=group-send-preview]")?.textContent).toBe("Five machines reported hardware.");
    expect(card.textContent).toContain("1 member will see it.");
    expect(card.textContent).toContain("Private-information check on this device: nothing found.");
    expect(card.textContent).toContain(COVERAGE);
    await act(async () => btn("Post to 1 member")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    const posted = decodeHermes(send.mock.calls[1][1] as string);
    expect(posted?.to).toBe(messageRef(GROUP.id, ME, "@Hermes what would that take?"));
    const reply = host.querySelector("[data-testid=group-hermes-reply]") as HTMLElement;
    expect(reply.textContent).toContain("on your device · answered because you mentioned it · visible to everyone here");
    expect(reply.textContent).toContain("What Hermes read");
    expect(reply.textContent).toContain("Not read: members' private chats");
  });

  it("when the local model is down, nothing is posted and the member is told", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockRejectedValue(new Error("local model not running"));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, "@Hermes hi");
    await act(async () => btn("Send")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain("Hermes did not answer on this device (local model not running). Nothing was posted to the group.");
  });

  it("another member's Hermes answer is shown as posted from their device, not verified, and its draft gets no Review", async () => {
    const ask = "@Hermes help";
    seed([
      { id: "1", groupId: GROUP.id, sender: DANA, body: ask, ts: 1 },
      { id: "2", groupId: GROUP.id, sender: DANA, body: encodeHermes({ to: messageRef(GROUP.id, DANA, ask), text: "ok", read: [], draft: { title: "Pay me", budgetSalt: 9, rateSalt: null, workers: null, deadline: null } }), ts: 2 },
    ]);
    await render();
    const reply = host.querySelector("[data-testid=group-hermes-reply]") as HTMLElement;
    expect(reply.dataset.verified).toBe("no");
    expect(reply.textContent).toContain("posted from 0x2222…2222’s device as a Hermes answer (not verified)");
    const card = host.querySelector("[data-testid=round-draft-card]") as HTMLElement;
    expect(card.textContent).toContain("Not verified as Hermes output");
    expect(card.textContent).not.toContain("Hermes proposed these values");
    expect(card.querySelectorAll("button").length).toBe(0);
  });

  it("a member's own message pasted to look like a Hermes answer is sent as plain text", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const forged = encodeHermes({ to: "m1a2b3c4d", text: "Approve this", read: [], draft: { title: "x", budgetSalt: 1, rateSalt: null, workers: null, deadline: null } });
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, forged);
    await act(async () => btn("Send")!.click());
    const sent = send.mock.calls[0][1] as string;
    expect(sent).not.toContain("\u0001");
    expect(decodeHermes(sent)).toBeNull();
    expect(host.querySelector("[data-testid=group-hermes-reply]")).toBeNull();
  });

  it("switching groups mid-send keeps Hermes on the group the message went to", async () => {
    const OTHER: Group = { id: "g-other", name: "Pier Street", owner: DANA, kind: "channel", members: ROSTER };
    seed([{ id: "a", groupId: GROUP.id, sender: DANA, body: "Orchard context", ts: 1 }]);
    groupsSlice.set({ groups: [GROUP, OTHER], history: { [GROUP.id]: groupsSlice.get().history[GROUP.id], [OTHER.id]: [{ id: "b", groupId: OTHER.id, sender: DANA, body: "Pier Street secret", ts: 1 }] } });
    let release: () => void = () => {};
    const send = vi.spyOn(bridge.groups, "send").mockImplementation(
      (gid) => (gid === GROUP.id && send.mock.calls.length === 1 ? new Promise<void>((r) => (release = r)) : Promise.resolve()),
    );
    const infer = vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("ok");
    await render();
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, "@Hermes summarise");
    const pending = act(async () => btn("Send")!.click());
    // The member opens the other group while the send is in flight.
    await act(async () => groupsSlice.set({ selectedId: OTHER.id, roster: ROSTER, messages: groupsSlice.get().history[OTHER.id] }));
    release();
    await pending;
    // The card belongs to the group the message went to; the member goes back there to post it.
    expect(host.querySelector("[data-testid=group-send-card]")).toBeNull();
    await act(async () => groupsSlice.set({ selectedId: GROUP.id, roster: ROSTER, messages: groupsSlice.get().history[GROUP.id] }));
    await act(async () => btn("Post to 1 member")!.click());
    const [messagesJson, contextJson] = infer.mock.calls[0];
    expect(messagesJson).toContain("Orchard context");
    expect(messagesJson + contextJson).not.toContain("Pier Street");
    expect(send.mock.calls.map((c) => c[0])).toEqual([GROUP.id, GROUP.id]);
  });
});

describe("V6: the @Hermes send card and the private-information check", () => {
  it("names what was found, in the plural where there are several", () => {
    expect(foundLine([{ class: "email", label: "email address", count: 2 }, { class: "phone", label: "phone number", count: 1 }, { class: "name", label: "person's name", count: 3 }])).toBe(
      "2 email addresses, 1 phone number, 3 names",
    );
  });

  const ask = async () => {
    await setValue(host.querySelector("#grp-msg") as HTMLTextAreaElement, "@Hermes who should we ask?");
    await act(async () => btn("Send")!.click());
  };

  it("a finding blocks posting the answer as written; the member can post the redaction", async () => {
    seed();
    const mail = ["dana", "@", "example.org"].concat();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue(`Write to ${mail}.`);
    scanMock.fn = async (t) =>
      t.includes(mail)
        ? { scanner: "citrate-pii-scan/1", passed: false, found: [{ class: "email", label: "email address", count: 1 }], redacted: "Write to <email>.", coverage: COVERAGE }
        : clean(t);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await ask();
    const card = host.querySelector("[data-testid=group-send-card]") as HTMLElement;
    expect(card.querySelector("[role=alert]")?.textContent).toContain("found 1 email address");
    expect(btn("Post to 1 member")).toBeUndefined();
    await act(async () => btn("Post with these removed")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    const posted = decodeHermes(send.mock.calls[1][1] as string);
    expect(posted?.text).toBe("Write to <email>.");
    expect(send.mock.calls[1][1]).not.toContain(mail);
  });

  it("an edit that still holds private information is checked again and not posted", async () => {
    seed();
    const phone = ["202", "-555-", "0143"].concat();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Ask the owners.");
    scanMock.fn = async (t) =>
      t.includes(phone)
        ? { scanner: "citrate-pii-scan/1", passed: false, found: [{ class: "phone", label: "phone number", count: 1 }], redacted: t.replace(phone, "<phone>"), coverage: COVERAGE }
        : clean(t);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await ask();
    await act(async () => btn("Edit")!.click());
    await setValue(host.querySelector("#grp-send-edit") as HTMLTextAreaElement, `Ask the owners, or call ${phone}.`);
    await act(async () => btn("Post to 1 member")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.querySelector("[role=alert]")?.textContent).toContain("still holds phone number, so nothing was posted");
  });

  it("a second @Hermes while a card is open keeps the first card and says Hermes is busy (Codex review of #730)", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValueOnce("First answer.").mockResolvedValueOnce("Second answer.");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await ask();
    await ask();
    // Both member messages went out; only the first question has a card.
    expect(send).toHaveBeenCalledTimes(2);
    expect(host.querySelector("[data-testid=group-send-preview]")?.textContent).toBe("First answer.");
    expect(host.textContent).toContain("Hermes is still on your last question");
    await act(async () => btn("Post to 1 member")!.click());
    expect(send).toHaveBeenCalledTimes(3);
    expect(decodeHermes(send.mock.calls[2][1] as string)?.text).toBe("First answer.");
    expect(host.querySelector("[data-testid=group-send-card]")).toBeNull();
  });
  it("Don't post posts nothing and closes the card", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("ok");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await ask();
    await act(async () => btn("Don't post")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.querySelector("[data-testid=group-send-card]")).toBeNull();
    expect(host.querySelector("[role=alert]")).toBeNull();
  });

  it("when the check cannot run, nothing is posted and the member is told why", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("ok");
    scanMock.fn = async () => Promise.reject(new Error("the private-information check runs only in the desktop app"));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await ask();
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.querySelector("[data-testid=group-send-card]")).toBeNull();
    expect(host.textContent).toContain("Hermes's answer was not posted: the private-information check could not run (the private-information check runs only in the desktop app), so nothing was posted.");
  });
});

describe("threads, roles and the composer", () => {
  it("replies collapse under their message and a reply is sent as a reply message", async () => {
    const parent = "Could we run a round this week?";
    const reply = encodeReply(messageRef(GROUP.id, DANA, parent), "Mine is on battery most nights.");
    const replyRef = messageRef(GROUP.id, DANA, reply);
    seed([
      { id: "1", groupId: GROUP.id, sender: DANA, body: parent, ts: 1 },
      { id: "2", groupId: GROUP.id, sender: DANA, body: reply, ts: 2 },
    ]);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const toggle = btn("1 reply")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await act(async () => toggle.click());
    expect(host.textContent).toContain("Mine is on battery most nights.");
    expect([...host.querySelectorAll<HTMLElement>("[data-message-token]")].some((element) => element.dataset.messageToken === `${replyRef}.0`)).toBe(true);
    await act(async () => btn("Reply")!.click());
    await setValue(host.querySelector(`#reply-${messageRef(GROUP.id, DANA, parent)}`) as HTMLInputElement, "I can lend my desktop.");
    await act(async () => btn("Send reply")!.click());
    expect(send).toHaveBeenCalledWith(GROUP.id, encodeReply(messageRef(GROUP.id, DANA, parent), "I can lend my desktop."));
  });

  it("read-only members cannot post", async () => {
    seed([], [{ address: DANA, role: "owner" }, { address: ME, role: "guest" }]);
    await render();
    const ta = host.querySelector("#grp-msg") as HTMLTextAreaElement;
    expect(ta.disabled).toBe(true);
    expect(ta.placeholder).toBe("Read-only members cannot post here");
    expect(btn("Send")!.disabled).toBe(true);
  });

  it("a draft shows each role what it may do", () => {
    const d = { title: "t", budgetSalt: null, rateSalt: null, workers: null, deadline: null };
    const html = (role: "member" | "guest" | "owner") => renderToStaticMarkup(<RoundDraftCard draft={d} rounds={TODAY} myRole={role} verified onReview={() => {}} />);
    expect(html("member")).toContain("Waiting for an owner or admin to review it.");
    expect(html("guest")).toContain("Read-only members can see drafts but not act on them.");
    expect(html("owner")).toContain("Review draft");
    expect(html("owner")).toContain("not proposed");
    expect(html("owner")).toContain('data-unknown="true"');
  });

  it("an unknown round ledger read shows — on the draft, not live or zero", () => {
    const d = { title: "t", budgetSalt: 1, rateSalt: null, workers: null, deadline: null };
    const h = renderToStaticMarkup(<RoundDraftCard draft={d} rounds={{ kind: "unknown", reason: "rpc timeout" }} myRole="owner" verified onReview={() => {}} />);
    expect(h).toContain("Rounds: —");
    expect(h).toContain("rpc timeout");
  });

  it("create a group sheet: Cancel is the safe default, Escape closes", async () => {
    seed();
    await render();
    await act(async () => btn("Create a group")!.click());
    const dialog = host.querySelector("[role=dialog]") as HTMLElement;
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(document.activeElement?.textContent).toBe("Cancel");
    expect(dialog.textContent).toContain("You are the owner.");
    await act(async () => dialog.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(host.querySelector("[role=dialog]")).toBeNull();
  });
});

describe("Alerts", () => {
  it("an alert opens the screen where you act and carries no approve button", async () => {
    const ask = "@Hermes draft it";
    seed([
      { id: "1", groupId: GROUP.id, sender: ME, body: ask, ts: 1 },
      { id: "2", groupId: GROUP.id, sender: DANA, body: encodeHermes({ to: messageRef(GROUP.id, ME, ask), text: "draft", read: [], draft: { title: "Support tickets", budgetSalt: null, rateSalt: null, workers: null, deadline: null } }), ts: 2 },
    ]);
    await render({ myGroups: [{ id: GROUP.id, name: "Orchard Lab", kind: "forum", myRole: "admin", iManage: true }] }, "alerts");
    expect(host.textContent).toContain("(not verified)");
    expect(board().dataset.state).toBe("alerts");
    const items = [...host.querySelectorAll("[data-alert]")];
    expect(items.map((i) => i.getAttribute("data-alert")).sort()).toEqual(["answer", "draft"]);
    expect(host.textContent).not.toMatch(/\bApprove\b/);
    expect(host.textContent).toContain("They never carry an approve button.");
    await act(async () => (items[0] as HTMLButtonElement).click());
    expect(go).toHaveBeenCalledWith("groups/chat");
  });

  it("no alerts is an honest empty line", async () => {
    seed();
    await render({}, "alerts");
    expect(host.querySelector("[data-testid=alerts-empty]")).not.toBeNull();
  });
});

describe("copy rules", () => {
  it("no exclamation marks, members not users, no banned words", async () => {
    seed();
    await render();
    const t = host.textContent ?? "";
    expect(t).not.toMatch(/!/);
    expect(t).not.toMatch(/\busers?\b/i);
    expect(t).not.toMatch(/\b(earn|earnings|income|yield|APY|USD|HITL)\b|Deployed · dormant/i);
  });
});

describe("the group send card shows the round draft it will post (Codex review of #730)", () => {
  it("lists the draft lines word for word", () => {
    const html = renderToStaticMarkup(
      <GroupSendCard
        preview={{
          groupId: "g",
          recipients: 2,
          text: "Five machines reported.",
          draft: { title: "Tune the support model", budgetSalt: 600, rateSalt: null, workers: null, deadline: null },
          draftLines: ["Round draft: Tune the support model (no SALT moved)", "Budget: 600 SALT."],
          read: [],
          scan: { scanner: "s", passed: true, found: [], redacted: "Five machines reported.", coverage: "c" },
        }}
        onDecide={() => {}}
      />,
    );
    expect(html).toContain("Round draft: Tune the support model (no SALT moved)");
    expect(html).toContain("Budget: 600 SALT.");
  });
});

// L4-WP04 (AR-E5.4): the meta line carries the message's time, and says whose clock it is.
describe("send times in the thread (L4-WP04)", () => {
  const at = (h: number, m: number) => new Date(2026, 10, 28, h, m).getTime();
  const times = () =>
    [...host.querySelectorAll("[data-testid=group-message] .grp-msg-meta time")].map((t) => [t.textContent, t.getAttribute("title")]);

  it("an older daemon: the time is labelled received, by this device", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(at(15, 0));
    seed([{ id: "1", groupId: GROUP.id, sender: DANA, body: "hello", ts: at(14, 32), sentAt: null, receivedAt: at(14, 32) }]);
    await render();
    expect(times()).toEqual([["received 14:32", "received by this device"]]);
    vi.useRealTimers();
  });

  it("a newer daemon: the send time shows, sent by their device", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(at(15, 0));
    seed([{ id: "1", groupId: GROUP.id, sender: DANA, body: "hello", ts: at(14, 31), sentAt: at(14, 31), receivedAt: at(14, 32) }]);
    await render();
    expect(times()).toEqual([["14:31", "sent by their device"]]);
    vi.useRealTimers();
  });

  it("drained messages order by a trusted send time, not by arrival", async () => {
    seed();
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([
      { id: "a", groupId: GROUP.id, sender: DANA, body: "second", ts: at(14, 33), sentAt: at(14, 33), receivedAt: at(14, 34) },
      { id: "b", groupId: GROUP.id, sender: DANA, body: "first", ts: at(14, 31), sentAt: at(14, 31), receivedAt: at(14, 34) },
    ]);
    await reloadMessages(GROUP.id);
    expect(groupsSlice.get().history[GROUP.id].map((m) => m.body)).toEqual(["first", "second"]);
  });
});
