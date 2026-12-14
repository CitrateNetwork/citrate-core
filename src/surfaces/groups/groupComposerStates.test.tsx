// 0.6.2 L4-WP22a: the group composer and the thread say what is true.
//
// A member's words stay in the box until the relay took the message, and stay there with the
// reason when it did not. A refused message is not shown as sent and is not kept on this device.
// The thread says "loading" while the sealed history is read, says when a group did not open, and
// the composer says when the relay link is down. Nothing one member typed is left for the next.
// Long messages, code blocks and late-growing content keep the 0.6.2 follow.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { GroupChat, HISTORY_LOADING, notOpened, notSent, replyNotSent } from "./GroupChat";
import { relayComposerNote, type RelayLink } from "./relayState";
import type { RoundsToday } from "./RoundCards";
import type { DisclosureScan } from "./groupHermes";
import { bridge } from "../../bridge";
import { freshState, type AppState } from "../../shell/state";
import { eraseAllGroupHistory, groupsSlice, reloadMessages, selectGroup, sendMessageTo } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";
import type { HistoryMsg } from "../../bridge/lanes/l4";

const scanMock = vi.hoisted(() => ({ fn: null as null | ((t: string) => Promise<DisclosureScan>) }));
vi.mock("../../privacy/disclosureScan", () => ({
  SCAN_NEEDS_DESKTOP: "the private-information check runs only in the desktop app",
  scanForDisclosure: (t: string) => (scanMock.fn ? scanMock.fn(t) : Promise.reject(new Error("no scanner in this test"))),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const ROSTER: GroupMember[] = [
  { address: DANA, role: "owner" },
  { address: ME, role: "admin" },
];
const GROUP: Group = { id: "g-states", name: "Orchard Lab", owner: DANA, kind: "forum", members: ROSTER };
const OTHER: Group = { id: "g-pier", name: "Pier Street", owner: DANA, kind: "forum", members: ROSTER };
const TODAY: RoundsToday = { kind: "not-live", detail: "Both ledgers are deployed, no rounds." };
const PANE_PX = 600;

let host: HTMLDivElement;
let root: Root;
let append: ReturnType<typeof vi.spyOn>;

const store = (): Store =>
  ({ toast: vi.fn(), go: vi.fn(), identity: () => ({ wallet: "", name: "Me" }), refreshPeople: async () => {} }) as unknown as Store;
const state = (over: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), commsAddr: ME, ...over });
const msg = (id: string, sender: string, body: string, ts: number, groupId = GROUP.id): GroupMessage => ({ id, groupId, sender, body, ts });

const EMPTY = { groups: [] as Group[], selectedId: null, roster: [] as GroupMember[], messages: [] as GroupMessage[], history: {}, names: {}, error: null, sending: false, historyNote: null, historyLoaded: {}, historyLoading: {}, openError: {}, legacyImport: "done" as const };

function seed(messages: GroupMessage[] = [], groups: Group[] = [GROUP]) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue(groups);
  groupsSlice.set({ ...EMPTY, groups, selectedId: GROUP.id, roster: ROSTER, messages, history: { [GROUP.id]: messages }, historyLoaded: Object.fromEntries(groups.map((g) => [g.id, true])) });
}

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  scanMock.fn = async (t) => ({ scanner: "citrate-pii-scan/1", passed: true, found: [], redacted: t, coverage: "Checked." });
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(ROSTER);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "relayStatus").mockResolvedValue("connected");
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.social, "ingestBinding").mockResolvedValue(false);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([]);
  vi.spyOn(bridge.invites, "requests").mockResolvedValue([]);
  vi.spyOn(bridge.contracts, "codeSize").mockResolvedValue(100);
  vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
  append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  groupsSlice.set({ ...EMPTY });
});

async function render(over: Partial<AppState> = {}) {
  await act(async () => root.render(<GroupChat store={store()} s={state(over)} view="groups" rounds={TODAY} />));
}
const box = () => host.querySelector("#grp-msg") as HTMLTextAreaElement;
const btn = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement | undefined;
const byId = (id: string) => host.querySelector(`[data-testid=${id}]`) as HTMLElement | null;
const shown = () => [...host.querySelectorAll("[data-testid=group-message]")].map((m) => m.textContent ?? "");
const sealed = () => append.mock.calls.flatMap((c) => (c[1] as HistoryMsg[]).map((m) => m.body));
const setValue = async (el: HTMLTextAreaElement | HTMLInputElement, v: string) => {
  const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, v);
  await act(async () => el.dispatchEvent(new Event("input", { bubbles: true })));
};
const key = async (el: HTMLElement, k: string) => {
  await act(async () => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true })));
};
/** A send the test finishes by hand. */
function heldSend() {
  let take: () => void = () => {};
  let refuse: (e: Error) => void = () => {};
  const send = vi.spyOn(bridge.groups, "send").mockImplementation(
    () =>
      new Promise<void>((ok, no) => {
        take = ok;
        refuse = no;
      }),
  );
  return { send, take: () => take(), refuse: (reason: string) => refuse(new Error(reason)) };
}

describe("0.6.2 L4-WP22a: a draft is the member's until the relay took it", () => {
  it("a_draft_stays_in_the_box_until_the_relay_took_the_message", async () => {
    seed();
    const h = heldSend();
    await render();
    await setValue(box(), "see you at four");
    const going = act(async () => btn("Send")!.click());
    await act(async () => {});
    // On its way: the words are still the member's, and the button says what is happening.
    expect(h.send).toHaveBeenCalledWith(GROUP.id, "see you at four");
    expect(box().value).toBe("see you at four");
    expect(btn("Sending")?.disabled).toBe(true);
    await act(async () => h.take());
    await going;
    expect(box().value).toBe("");
    expect(byId("group-send-error")).toBeNull();
    expect(shown().some((t) => t.includes("see you at four"))).toBe(true);
  });

  it("a_refused_send_keeps_the_draft_and_says_why_next_to_the_composer", async () => {
    seed();
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await render();
    await setValue(box(), "see you at four");
    await act(async () => btn("Send")!.click());
    expect(box().value).toBe("see you at four");
    const note = byId("group-send-error")!;
    expect(note.getAttribute("role")).toBe("alert");
    expect(note.textContent).toContain(notSent("relay unavailable"));
    expect(notSent("relay unavailable")).toBe("Not sent: relay unavailable. Your message is still in the box.");
    // The reason sits with the composer, after the thread and before the box.
    const column = host.querySelector(".grp-composer")!.parentElement!;
    expect(column.contains(note)).toBe(true);
    expect(note.compareDocumentPosition(host.querySelector(".grp-composer")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // And it is said once, not a second time over the group list.
    expect([...host.querySelectorAll("[role=alert]")].filter((a) => (a.textContent ?? "").includes("relay unavailable"))).toHaveLength(1);
    expect(btn("Send")?.disabled).toBe(false);
  });

  it("a_refused_message_is_not_shown_as_sent_and_is_not_kept_on_this_device", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await render();
    await setValue(box(), "this never left");
    await act(async () => btn("Send")!.click());
    expect(shown().some((t) => t.includes("this never left"))).toBe(false);
    expect(groupsSlice.get().history[GROUP.id].map((m) => m.body)).toEqual(["hello"]);
    expect(sealed()).toEqual([]);
  });

  it("a_message_the_relay_took_is_kept_on_this_device_once", async () => {
    seed();
    vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await sendMessageTo(GROUP.id, "kept");
    await act(async () => {});
    expect(sealed()).toEqual(["kept"]);
    expect(groupsSlice.get().history[GROUP.id].map((m) => m.body)).toEqual(["kept"]);
  });

  it("a_retry_after_a_refusal_sends_the_same_words_and_clears_the_reason", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockRejectedValueOnce(new Error("relay unavailable")).mockResolvedValue();
    await render();
    await setValue(box(), "see you at four");
    await act(async () => btn("Send")!.click());
    expect(byId("group-send-error")).not.toBeNull();
    await act(async () => btn("Send")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenLastCalledWith(GROUP.id, "see you at four");
    expect(byId("group-send-error")).toBeNull();
    expect(box().value).toBe("");
    expect(shown().filter((t) => t.includes("see you at four"))).toHaveLength(1);
  });

  it("a_second_enter_while_sending_sends_once", async () => {
    seed();
    const h = heldSend();
    await render();
    await setValue(box(), "only once");
    await key(box(), "Enter");
    await key(box(), "Enter");
    await key(box(), "Enter");
    expect(h.send).toHaveBeenCalledTimes(1);
    await act(async () => h.take());
    expect(box().value).toBe("");
  });

  it("words_typed_while_a_message_is_on_its_way_are_kept", async () => {
    seed();
    const h = heldSend();
    await render();
    await setValue(box(), "first");
    await key(box(), "Enter");
    await setValue(box(), "first and then more");
    await act(async () => h.take());
    expect(box().value).toBe("and then more");
  });

  it("a_draft_belongs_to_its_group", async () => {
    seed([], [GROUP, OTHER]);
    await render();
    await setValue(box(), "half a thought for Orchard");
    await act(async () => groupsSlice.set({ selectedId: OTHER.id, messages: [] }));
    expect(box().value).toBe("");
    await setValue(box(), "for the pier");
    await act(async () => groupsSlice.set({ selectedId: GROUP.id, messages: [] }));
    expect(box().value).toBe("half a thought for Orchard");
  });

  it("a_reason_shown_for_one_group_is_not_shown_in_another", async () => {
    seed([], [GROUP, OTHER]);
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await render();
    await setValue(box(), "for Orchard");
    await act(async () => btn("Send")!.click());
    expect(byId("group-send-error")).not.toBeNull();
    await act(async () => groupsSlice.set({ selectedId: OTHER.id, messages: [] }));
    expect(byId("group-send-error")).toBeNull();
  });
});

describe("0.6.2 L4-WP22a: a reply is the member's until the relay took it", () => {
  const openReply = async () => {
    const reply = host.querySelector("button[title=Reply]") as HTMLButtonElement;
    await act(async () => reply.click());
    return { reply, input: host.querySelector("input[placeholder='Reply in thread']") as HTMLInputElement };
  };

  it("the_reply_box_takes_focus_and_escape_closes_it_back_to_reply", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    await render();
    const { reply, input } = await openReply();
    expect(reply.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(input);
    await setValue(input, "half a reply");
    await key(input, "Escape");
    expect(host.querySelector("input[placeholder='Reply in thread']")).toBeNull();
    expect(document.activeElement).toBe(reply);
    expect(reply.getAttribute("aria-expanded")).toBe("false");
  });

  it("a_refused_reply_keeps_the_reply_and_says_why", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await render();
    const { input } = await openReply();
    await setValue(input, "yes, Thursday");
    await key(input, "Enter");
    const still = host.querySelector("input[placeholder='Reply in thread']") as HTMLInputElement;
    expect(still.value).toBe("yes, Thursday");
    const note = byId("group-reply-error")!;
    expect(note.getAttribute("role")).toBe("alert");
    expect(note.textContent).toBe(replyNotSent("relay unavailable"));
    expect(host.textContent).not.toContain("1 reply");
    expect(sealed()).toEqual([]);
  });

  it("a_reply_the_relay_took_closes_the_box_and_shows_in_the_fold", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const { reply, input } = await openReply();
    await setValue(input, "yes, Thursday");
    await key(input, "Enter");
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.querySelector("input[placeholder='Reply in thread']")).toBeNull();
    expect(byId("group-reply-error")).toBeNull();
    expect(host.textContent).toContain("yes, Thursday");
    expect(document.activeElement).toBe(reply);
  });
});

describe("0.6.2 L4-WP22a: the thread says loading, could not open, and offline", () => {
  it("the_thread_says_loading_while_sealed_history_is_read_not_empty", async () => {
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
    let done: (p: { messages: HistoryMsg[]; more: boolean }) => void = () => {};
    vi.spyOn(bridge.conversations, "historyLoad").mockImplementation(() => new Promise((r) => (done = r)));
    groupsSlice.set({ ...EMPTY, groups: [GROUP] });
    await render();
    await act(async () => {
      void selectGroup(GROUP.id);
    });
    const thread = byId("group-thread")!;
    expect(byId("group-thread-loading")?.textContent).toBe(HISTORY_LOADING);
    expect(byId("group-thread-empty")).toBeNull();
    expect(thread.getAttribute("aria-busy")).toBe("true");
    await act(async () => done({ messages: [], more: false }));
    await act(async () => {});
    // Read, and there really is nothing: now it may say so.
    expect(byId("group-thread-loading")).toBeNull();
    expect(byId("group-thread-empty")?.textContent).toContain("Nothing here yet.");
    expect(byId("group-thread")!.hasAttribute("aria-busy")).toBe(false);
  });

  it("history_that_arrives_replaces_the_loading_line", async () => {
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
    let done: (p: { messages: HistoryMsg[]; more: boolean }) => void = () => {};
    vi.spyOn(bridge.conversations, "historyLoad").mockImplementation(() => new Promise((r) => (done = r)));
    groupsSlice.set({ ...EMPTY, groups: [GROUP] });
    await render();
    await act(async () => {
      void selectGroup(GROUP.id);
    });
    expect(byId("group-thread-loading")).not.toBeNull();
    await act(async () => done({ messages: [{ id: "s1", sender: DANA, body: "from last week", ts: 5, sentAt: null, receivedAt: 5 }], more: false }));
    await act(async () => {});
    expect(byId("group-thread-loading")).toBeNull();
    expect(shown().some((t) => t.includes("from last week"))).toBe(true);
  });

  it("an_erase_while_history_loads_does_not_leave_loading_on_screen", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockImplementation(() => new Promise(() => {}));
    vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    groupsSlice.set({ ...EMPTY, groups: [GROUP] });
    void selectGroup(GROUP.id);
    await act(async () => {});
    expect(groupsSlice.get().historyLoading[GROUP.id]).toBe(true);
    await eraseAllGroupHistory();
    expect(groupsSlice.get().historyLoading).toEqual({});
  });

  it("a_group_that_did_not_open_says_so_and_try_again_reads_it", async () => {
    seed();
    await render();
    const roster = vi.spyOn(bridge.groups, "roster").mockRejectedValueOnce(new Error("comms daemon is not running"));
    await act(async () => {
      await selectGroup(GROUP.id);
    });
    const note = byId("group-open-error")!;
    expect(note.getAttribute("role")).toBe("alert");
    expect(note.textContent).toContain(notOpened("comms daemon is not running"));
    // Not an empty room, and not said twice.
    expect(byId("group-thread-empty")).toBeNull();
    expect([...host.querySelectorAll("[role=alert]")].filter((a) => (a.textContent ?? "").includes("comms daemon is not running"))).toHaveLength(1);
    const again = [...note.querySelectorAll("button")].find((b) => b.textContent === "Try again")!;
    await act(async () => again.click());
    await act(async () => {});
    expect(roster).toHaveBeenCalledTimes(2);
    expect(byId("group-open-error")).toBeNull();
    expect(byId("group-thread-empty")).not.toBeNull();
  });

  it("messages_read_while_a_group_failed_to_open_are_kept", async () => {
    seed();
    vi.spyOn(bridge.groups, "roster").mockRejectedValueOnce(new Error("comms daemon is not running"));
    // The mailbox hands each message over once.
    vi.spyOn(bridge.groups, "messages").mockResolvedValueOnce([msg("d1", DANA, "read once from the mailbox", 9)]).mockResolvedValue([]);
    await selectGroup(GROUP.id);
    expect(groupsSlice.get().openError[GROUP.id]).toBe("comms daemon is not running");
    expect(groupsSlice.get().history[GROUP.id].map((m) => m.body)).toEqual(["read once from the mailbox"]);
    expect(sealed()).toEqual(["read once from the mailbox"]);
  });

  it("messages_read_for_a_group_the_member_already_left_are_kept", async () => {
    seed([], [GROUP, OTHER]);
    let hand: (m: GroupMessage[]) => void = () => {};
    vi.spyOn(bridge.groups, "messages").mockImplementation((gid) => (gid === GROUP.id ? new Promise((r) => (hand = r)) : Promise.resolve([])));
    const opening = selectGroup(GROUP.id);
    await selectGroup(OTHER.id);
    hand([msg("d1", DANA, "arrived after the member moved on", 9)]);
    await opening;
    expect(groupsSlice.get().selectedId).toBe(OTHER.id);
    expect(groupsSlice.get().messages).toEqual([]);
    expect(groupsSlice.get().history[GROUP.id].map((m) => m.body)).toEqual(["arrived after the member moved on"]);
    expect(sealed()).toEqual(["arrived after the member moved on"]);
  });

  it.each<[RelayLink, boolean]>([
    ["connected", false],
    ["local", false],
    ["idle", false],
    ["connecting", false],
    ["reconnecting", true],
    ["degraded", true],
    ["unknown", true],
  ])("the_composer_says_when_the_relay_link_is_%s", async (link, says) => {
    seed();
    vi.spyOn(bridge.groups, "relayStatus").mockResolvedValue(link);
    await render();
    await act(async () => {});
    const note = byId("group-relay-note");
    expect(relayComposerNote(link) !== null).toBe(says);
    expect(note?.textContent ?? null).toBe(relayComposerNote(link));
    if (says) expect(note!.dataset.relay).toBe(link);
    // It tells; it never stops the member from trying.
    expect(box().disabled).toBe(false);
  });

  it("a_relay_status_that_cannot_be_read_is_never_shown_as_connected", async () => {
    seed();
    vi.spyOn(bridge.groups, "relayStatus").mockRejectedValue(new Error("ipc closed"));
    await render();
    await act(async () => {});
    expect(byId("group-relay-note")?.textContent).toBe(relayComposerNote("unknown"));
    vi.spyOn(bridge.groups, "relayStatus").mockResolvedValue("something new");
    await act(async () => root.unmount());
    root = createRoot(host);
    await render();
    await act(async () => {});
    expect(byId("group-relay-note")?.dataset.relay).toBe("unknown");
  });

  it("the_new_copy_has_no_dash_and_promises_nothing", () => {
    const lines = [HISTORY_LOADING, notSent("x"), replyNotSent("x"), notOpened("x"), ...(["reconnecting", "degraded", "unknown"] as RelayLink[]).map((l) => relayComposerNote(l) ?? "")];
    for (const line of lines) {
      expect(line.length).toBeGreaterThan(0);
      expect(line.includes("—")).toBe(false);
      expect(line.includes("–")).toBe(false);
      expect(line.toLowerCase().includes("will be delivered")).toBe(false);
    }
  });
});

describe("0.6.2 L4-WP22a: nothing one member typed is left for the next", () => {
  it("an_identity_change_clears_the_draft_the_reply_and_the_notices", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await render({ authSub: "sub-a" });
    await setValue(box(), "a private half sentence");
    await act(async () => btn("Send")!.click());
    await act(async () => (host.querySelector("button[title=Reply]") as HTMLButtonElement).click());
    await setValue(host.querySelector("input[placeholder='Reply in thread']") as HTMLInputElement, "half a reply");
    expect(byId("group-send-error")).not.toBeNull();
    // Signed out, or another member signed in, while the board stayed on screen.
    await render({ authSub: null });
    expect(box().value).toBe("");
    expect(byId("group-send-error")).toBeNull();
    expect(host.querySelector("input[placeholder='Reply in thread']")).toBeNull();
    await render({ authSub: "sub-b" });
    expect(box().value).toBe("");
    expect(host.innerHTML.includes("a private half sentence")).toBe(false);
    expect(host.innerHTML.includes("half a reply")).toBe(false);
  });

  it("an_identity_change_takes_down_a_hermes_answer_waiting_to_be_posted", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("An answer drawn from this member's context.");
    await render({ authSub: "sub-a" });
    await setValue(box(), "@Hermes what would that take?");
    await act(async () => btn("Send")!.click());
    await vi.waitFor(() => expect(byId("group-send-card")).not.toBeNull());
    await render({ authSub: "sub-b" });
    await act(async () => {});
    expect(byId("group-send-card")).toBeNull();
    expect(host.innerHTML.includes("An answer drawn from this member's context.")).toBe(false);
    // Only the member's own question ever went out; the answer was not posted for someone else.
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("the_same_identity_keeps_its_draft_across_renders", async () => {
    seed();
    await render({ authSub: "sub-a" });
    await setValue(box(), "still mine");
    await render({ authSub: "sub-a" });
    expect(box().value).toBe("still mine");
  });
});

describe("0.6.2 L4-WP22a: long messages, code and late growth keep the follow", { timeout: 30_000 }, () => {
  /** jsdom has no layout: the thread is as tall as the test says, in a 600 px pane. */
  function layout(el: HTMLElement, height: { px: number }) {
    let top = 0;
    Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => height.px });
    Object.defineProperty(el, "clientHeight", { configurable: true, get: () => PANE_PX });
    Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
    const scrollTo = vi.fn((o: ScrollToOptions) => {
      top = o.top ?? top;
    });
    (el as unknown as { scrollTo: typeof scrollTo }).scrollTo = scrollTo;
    const readAt = async (px: number) => {
      await act(async () => {
        el.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
        top = px;
        el.dispatchEvent(new Event("scroll"));
      });
    };
    return { scrollTo, readAt, top: () => top };
  }
  const arrive = async (m: GroupMessage) => {
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([m]);
    await act(async () => reloadMessages(GROUP.id));
  };
  const few = Array.from({ length: 20 }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1));
  const LONG = "word ".repeat(700).trim();
  const CODE = "Here is the script:\n\n```sh\n" + Array.from({ length: 120 }, (_, i) => `echo line ${i}`).join("\n") + "\n```";

  async function open(height: { px: number }) {
    seed(few);
    await render();
    const l = layout(byId("group-thread")!, height);
    await render();
    return l;
  }

  it("a_very_long_message_arriving_at_the_bottom_is_followed_to_its_end", async () => {
    const height = { px: 2000 };
    const l = await open(height);
    expect(l.top()).toBe(2000);
    height.px = 2000 + 4200;
    await arrive(msg("L", DANA, LONG, 100));
    expect(shown().some((t) => t.includes("word word word"))).toBe(true);
    // More than a pane away: it goes there at once, to the end of the message.
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 6200, behavior: "auto" });
    expect(byId("group-jump-latest")).toBeNull();
  });

  it("a_code_block_arriving_is_drawn_as_code_and_followed", async () => {
    const height = { px: 2000 };
    const l = await open(height);
    height.px = 2000 + 2600;
    await arrive(msg("C", DANA, CODE, 100));
    const pre = host.querySelector("[data-testid=group-thread] pre");
    expect(pre?.textContent).toContain("echo line 119");
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 4600, behavior: "auto" });
  });

  it("content_that_grows_after_it_was_drawn_keeps_a_following_member_at_the_bottom", async () => {
    const height = { px: 2000 };
    const l = await open(height);
    await arrive(msg("P", DANA, "a picture is coming", 100));
    l.scrollTo.mockClear();
    // Something inside a message finished loading and the thread is taller now.
    height.px = 2900;
    const inside = host.querySelector("[data-testid=group-message]") as HTMLElement;
    await act(async () => inside.dispatchEvent(new Event("load")));
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 2900, behavior: "auto" });
    expect(l.top()).toBe(2900);
  });

  it("a_long_message_arriving_while_reading_older_moves_nothing_and_is_counted", async () => {
    const height = { px: 2000 };
    const l = await open(height);
    await l.readAt(300);
    l.scrollTo.mockClear();
    height.px = 2000 + 4200;
    await arrive(msg("L", DANA, LONG, 100));
    expect(l.scrollTo).not.toHaveBeenCalled();
    expect(l.top()).toBe(300);
    expect(byId("group-jump-latest")?.textContent).toContain("1 new message");
  });

  it("a_refused_send_leaves_the_view_at_the_bottom_and_nothing_in_the_thread", async () => {
    const height = { px: 2000 };
    const l = await open(height);
    await l.readAt(300);
    l.scrollTo.mockClear();
    vi.spyOn(bridge.groups, "send").mockRejectedValue(new Error("relay unavailable"));
    await setValue(box(), "will not go");
    await act(async () => btn("Send")!.click());
    expect(byId("group-send-error")).not.toBeNull();
    // The refused echo came and went; the member asked to send, so the view is at the bottom, and
    // nothing is left behind in the thread.
    expect(shown().some((t) => t.includes("will not go"))).toBe(false);
    expect(l.top()).toBe(2000);
  });
});
