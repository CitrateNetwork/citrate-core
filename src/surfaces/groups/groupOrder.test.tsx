// L4-WP02 (AR-E5.1, F-14, D12): Groups › Chat reads newest first. The composer is at the top, the
// newest message directly below it, older messages follow downwards 50 at a time with "Load older
// messages" at the bottom, and a member reading older messages is never moved by a new one.
//
// Data source (Rule 7): the shipped `groupsSlice` retained history fed by `bridge.groups.messages`
// (comms-member-daemon `groups_messages`); spied here as in groupChat.test.tsx.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { GroupChat } from "./GroupChat";
import { type RoundsToday } from "./RoundCards";
import { bridge } from "../../bridge";
import { encodeReply, messageRef } from "./groupEnvelope";
import { freshState } from "../../shell/state";
import { groupsSlice, reloadMessages } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";

// L4-WP11: a message whose rendering throws (the marker below) must stay inside its boundary.
vi.mock("../../components/Markdown", async (orig) => {
  const real = await orig<typeof import("../../components/Markdown")>();
  return {
    ...real,
    Markdown: (p: { text: string; linkPolicy?: "default" | "group" }) => {
      if (p.text.includes("RENDER-THROWS")) throw new Error("render failed");
      return <real.Markdown {...p} />;
    },
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const ROSTER: GroupMember[] = [
  { address: DANA, role: "owner" },
  { address: ME, role: "admin" },
];
const GROUP: Group = { id: "g-order", name: "Orchard Lab", owner: DANA, kind: "forum", members: ROSTER };
const TODAY: RoundsToday = { kind: "not-live", detail: "Both ledgers are deployed, no rounds." };
const ITEM_PX = 100;

let host: HTMLDivElement;
let root: Root;

const store = (): Store =>
  ({ toast: vi.fn(), go: vi.fn(), identity: () => ({ wallet: "", name: "Me" }), refreshPeople: async () => {} }) as unknown as Store;
const msg = (id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId: GROUP.id, sender, body, ts });
const many = (n: number) => Array.from({ length: n }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1));

function seed(messages: GroupMessage[]) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(ROSTER);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id, roster: ROSTER, messages, history: { [GROUP.id]: messages }, names: {}, error: null, sending: false });
}

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.social, "ingestBinding").mockResolvedValue(false);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([]);
  vi.spyOn(bridge.invites, "requests").mockResolvedValue([]);
  vi.spyOn(bridge.contracts, "codeSize").mockResolvedValue(100);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host, { onCaughtError: () => {} });
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
  groupsSlice.set({ groups: [], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null });
});

async function render() {
  await act(async () => root.render(<GroupChat store={store()} s={{ ...freshState("p1"), commsAddr: ME }} view="groups" rounds={TODAY} />));
}
const btn = (label: string | RegExp) =>
  [...host.querySelectorAll("button")].find((b) => (typeof label === "string" ? b.textContent === label : label.test(b.textContent ?? ""))) as HTMLButtonElement | undefined;
const thread = () => host.querySelector("[data-testid=group-thread]") as HTMLElement;
const composer = () => host.querySelector(".grp-composer") as HTMLElement;
const shownTexts = () =>
  [...host.querySelectorAll("[data-testid=group-message] .grp-msg-body")].map((b) => {
    const c = b.cloneNode(true) as HTMLElement;
    c.querySelectorAll(".grp-msg-meta, .grp-inline, .grp-replies").forEach((e) => e.remove());
    return (c.textContent ?? "").trim();
  });
const arrive = async (m: GroupMessage) => {
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([m]);
  await act(async () => reloadMessages(GROUP.id));
};

/** jsdom has no layout: give the thread a height of ITEM_PX per message and a settable scrollTop. */
function layout(el: HTMLElement) {
  let top = 0;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => el.querySelectorAll("[data-testid=group-message]").length * ITEM_PX });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => 600 });
  Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
  const scrollTo = vi.fn((o: ScrollToOptions) => {
    top = o.top ?? top;
  });
  (el as unknown as { scrollTo: typeof scrollTo }).scrollTo = scrollTo;
  const readAt = async (px: number) => {
    top = px;
    await act(async () => el.dispatchEvent(new Event("scroll")));
  };
  return { scrollTo, readAt, top: () => top };
}

describe("L4-WP02: newest at the top, composer at the top", () => {
  it("composer_precedes_thread_in_dom", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    await render();
    expect(composer().contains(host.querySelector("#grp-msg"))).toBe(true);
    expect(composer().compareDocumentPosition(thread()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(thread().contains(composer())).toBe(false);
    expect(thread().parentElement).toBe(composer().parentElement);
  });

  it("newest_message_first_after_composer", async () => {
    seed([msg("1", DANA, "first", 1), msg("2", DANA, "second", 2), msg("3", DANA, "third", 3)]);
    await render();
    expect(shownTexts()).toEqual(["third", "second", "first"]);
    // The first message in the thread is the newest, and nothing but the composer area is above it.
    const firstMsg = thread().querySelector("[data-testid=group-message]") as HTMLElement;
    expect(firstMsg.textContent).toContain("third");
    expect(composer().compareDocumentPosition(firstMsg) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await arrive(msg("4", DANA, "fourth", 4));
    expect(shownTexts()).toEqual(["fourth", "third", "second", "first"]);
  });

  it("load_older_reveals_next_page", async () => {
    seed(many(120));
    await render();
    expect(shownTexts()).toHaveLength(50);
    expect(shownTexts()[0]).toBe("m120");
    const more = btn("Load older messages")!;
    expect(more).toBeTruthy();
    // The button is at the bottom of the list, after the oldest shown message.
    const msgs = thread().querySelectorAll("[data-testid=group-message]");
    expect(msgs[msgs.length - 1].compareDocumentPosition(more) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await act(async () => more.click());
    expect(shownTexts()).toHaveLength(100);
    expect(shownTexts()[99]).toBe("m21");
    await act(async () => btn("Load older messages")!.click());
    expect(shownTexts()).toHaveLength(120);
    expect(shownTexts()[119]).toBe("m1");
    expect(btn("Load older messages")).toBeUndefined();
  });

  it("new_message_while_reading_older_shows_pill_not_jump", async () => {
    seed(many(60));
    await render();
    const l = layout(thread());
    await l.readAt(1200);
    await arrive(msg("61", DANA, "m61", 61));
    // The reader's place keeps: the new message is above, the scroll position grows by its height,
    // and the message they were reading did not drop off the page.
    expect(l.top()).toBe(1200 + ITEM_PX);
    expect(l.scrollTo).not.toHaveBeenCalled();
    expect(shownTexts()).toHaveLength(51);
    expect(shownTexts()[0]).toBe("m61");
    expect(btn("1 new message")).toBeTruthy();
    await arrive(msg("62", DANA, "m62", 62));
    expect(l.top()).toBe(1200 + 2 * ITEM_PX);
    expect(btn("2 new messages")).toBeTruthy();
    // Back at the top the pill goes away.
    await l.readAt(0);
    expect(btn(/new message/)).toBeUndefined();
  });

  it("at_the_top_a_new_message_shows_in_place_without_a_pill", async () => {
    seed(many(3));
    await render();
    const l = layout(thread());
    await arrive(msg("4", DANA, "m4", 4));
    expect(shownTexts()[0]).toBe("m4");
    expect(btn(/new message/)).toBeUndefined();
    expect(l.top()).toBe(0);
  });

  it("your_own_message_while_reading_older_brings_the_view_to_the_top", async () => {
    seed(many(60));
    await render();
    const l = layout(thread());
    await l.readAt(1200);
    await arrive(msg("61", ME, "mine", 61));
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 0, behavior: "smooth" });
    expect(btn(/new message/)).toBeUndefined();
    expect(shownTexts()[0]).toBe("mine");
  });

  it("the_same_words_posted_twice_still_keep_the_readers_place", async () => {
    seed([...many(59), msg("60", DANA, "ok", 60)]);
    await render();
    const l = layout(thread());
    await l.readAt(1200);
    await arrive(msg("61", DANA, "ok", 61));
    expect(l.top()).toBe(1200 + ITEM_PX);
    expect(btn("1 new message")).toBeTruthy();
  });

  it("switching_groups_opens_the_next_group_at_the_top", async () => {
    const OTHER: Group = { ...GROUP, id: "g-other", name: "Second Lab" };
    const others = Array.from({ length: 70 }, (_, i) => ({ ...msg("o" + (i + 1), DANA, "o" + (i + 1), i + 1), groupId: OTHER.id }));
    seed(many(60));
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP, OTHER]);
    groupsSlice.set({ groups: [GROUP, OTHER], history: { [GROUP.id]: many(60), [OTHER.id]: others } });
    await render();
    const l = layout(thread());
    await l.readAt(1200);
    await arrive(msg("61", DANA, "m61", 61));
    expect(btn("1 new message")).toBeTruthy();
    await act(async () => groupsSlice.set({ selectedId: OTHER.id, messages: others }));
    expect(l.top()).toBe(0);
    expect(btn(/new message/)).toBeUndefined();
    expect(shownTexts()).toHaveLength(50);
    expect(shownTexts()[0]).toBe("o70");
    // Following again: the next message in the new group shows in place, with no pill.
    await act(async () => groupsSlice.set({ messages: [...others, { ...msg("o71", DANA, "o71", 71), groupId: OTHER.id }] }));
    expect(shownTexts()[0]).toBe("o71");
    expect(btn(/new message/)).toBeUndefined();
  });

  it("pill_scrolls_to_top_smooth_or_instant_under_reduced_motion", async () => {
    seed(many(60));
    await render();
    const l = layout(thread());
    await l.readAt(900);
    await arrive(msg("61", DANA, "m61", 61));
    await act(async () => btn("1 new message")!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 0, behavior: "smooth" });
    expect(btn(/new message/)).toBeUndefined();
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    await l.readAt(900);
    await arrive(msg("62", DANA, "m62", 62));
    await act(async () => btn("1 new message")!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 0, behavior: "auto" });
  });

  it("aria_status_announces_new_message_once", async () => {
    seed(many(80));
    await render();
    const status = host.querySelector("[data-testid=group-new-message-status]") as HTMLElement;
    expect(status.getAttribute("role")).toBe("status");
    expect(host.querySelectorAll("[data-testid=group-new-message-status]")).toHaveLength(1);
    // Opening the group announces nothing; the list itself is not a live region (it reorders).
    expect(status.textContent).toBe("");
    expect(thread().hasAttribute("aria-live")).toBe(false);
    // Loading older messages is not news.
    await act(async () => btn("Load older messages")!.click());
    expect(status.textContent).toBe("");
    await arrive(msg("81", DANA, "m81", 81));
    expect(status.textContent).toBe("New message from 0x2222…2222");
    // A later render with nothing new says nothing new.
    await render();
    expect(status.textContent).toBe("New message from 0x2222…2222");
    // Your own message is not announced back to you.
    await arrive(msg("82", ME, "mine", 82));
    expect(status.textContent).toBe("");
  });
});

describe("L4-WP07: names in the thread", () => {
  it("thread_shows_name_nick_and_who_set_it", async () => {
    // ROSTER: DANA owner, ME admin. Dana names herself; I (an admin) cannot nick the owner.
    seed([
      msg("1", DANA, "\u0001cname1:" + JSON.stringify({ name: "Dana" }), 1),
      msg("2", ME, "\u0001cnick1:" + JSON.stringify({ subject: DANA, nick: "Boss" }), 2),
      msg("3", DANA, "hello all", 3),
    ]);
    await render();
    const meta = host.querySelector("[data-testid=group-message] .grp-msg-meta") as HTMLElement;
    expect(meta.querySelector("b")?.textContent).toBe("Dana");
    // The full address is on hover; control messages never show.
    expect(meta.querySelector("b")?.getAttribute("title")).toBe(DANA);
    expect(shownTexts()).toEqual(["hello all"]);
  });
});

describe("L4-WP11: quiet reply actions, the message boundary, link honesty", () => {
  const sheet = () => readFileSync(join(__dirname, "groups.css"), "utf8");
  const parent = "Could we run a round this week?";
  const withReply = () => [msg("1", DANA, parent, 1), msg("2", DANA, encodeReply(messageRef(GROUP.id, DANA, parent), "Mine is free."), 2)];

  it("reply_action_hidden_until_hover_or_focus", async () => {
    seed(withReply());
    await render();
    const reply = btn("Reply")!;
    // An icon button in the message's quiet action group, named for screen readers.
    expect(reply.closest(".grp-actions")).not.toBeNull();
    expect(reply.querySelector("svg")?.getAttribute("width")).toBe("14");
    expect(reply.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    const css = sheet();
    expect(css).toMatch(/\.grp-actions \{[^}]*opacity: 0/);
    expect(css).toMatch(/\.grp-msg:hover \.grp-actions,\s*\.grp-msg:focus-within \.grp-actions \{[^}]*opacity: 1/);
    // Touch screens have no hover: the actions are always shown there.
    expect(css).toMatch(/@media \(hover: none\) \{\s*\.grp-actions \{[^}]*opacity: 1/);
  });

  it("reply_action_reachable_by_keyboard", async () => {
    seed(withReply());
    await render();
    const reply = btn("Reply")!;
    expect(reply.tagName).toBe("BUTTON");
    expect(reply.getAttribute("tabindex")).toBeNull();
    reply.focus();
    expect(document.activeElement).toBe(reply);
    // Hidden by opacity only, never removed from the tab order.
    const rule = sheet().match(/\.grp-actions \{[^}]*\}/)?.[0] ?? "";
    expect(rule).not.toMatch(/display: none|visibility: hidden/);
    await act(async () => reply.click());
    expect(host.querySelector(`#reply-${messageRef(GROUP.id, DANA, parent)}`)).not.toBeNull();
  });

  it("reply_count_visible_without_hover", async () => {
    seed(withReply());
    await render();
    const count = btn("1 reply")!;
    expect(count.classList.contains("grp-reply-count")).toBe(true);
    expect(count.closest(".grp-actions")).toBeNull();
    expect(sheet()).not.toMatch(/\.grp-reply-count \{[^}]*opacity: 0/);
  });

  it("throwing_message_contained_by_boundary", async () => {
    seed([msg("1", DANA, "before", 1), msg("2", DANA, "RENDER-THROWS here", 2), msg("3", DANA, "after", 3)]);
    await render();
    const box = host.querySelector("[data-testid=message-boundary]") as HTMLElement;
    expect(box.textContent).toContain("This message could not be shown. Its text is kept.");
    expect(shownTexts()).toEqual(["after", "before"]);
  });

  it("group_link_shows_host", async () => {
    seed([msg("1", DANA, "[docs](https://evil.example/path)", 1)]);
    await render();
    const a = thread().querySelector("a") as HTMLAnchorElement;
    expect(a.textContent).toBe("docs (evil.example)");
    expect(a.getAttribute("href")).toBe("https://evil.example/path");
  });
});

describe("L4-WP20: drop a file on a group", () => {
  const dropOn = async (el: HTMLElement, names: string[]) => {
    const ev = new Event("drop", { bubbles: true, cancelable: true });
    Object.defineProperty(ev, "dataTransfer", { value: { files: names.map((name) => ({ name })), types: ["Files"] } });
    await act(async () => el.dispatchEvent(ev));
    return ev;
  };

  it("drop_opens_share_sheet_prefilled", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    await render();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    const ev = await dropOn(thread(), ["plan.pdf"]);
    expect(ev.defaultPrevented).toBe(true);
    const sheet = host.querySelector("[data-testid=share-preset]") as HTMLElement;
    expect(sheet).not.toBeNull();
    expect(sheet.textContent).toContain("plan.pdf");
    // Nothing is sent or shared until the member confirms.
    expect(send).not.toHaveBeenCalled();
  });

  it("on_the_desktop_the_dom_drop_is_left_to_the_webview_event", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    const mode = vi.spyOn(bridge, "mode", "get").mockReturnValue("tauri" as never);
    await render();
    await dropOn(thread(), ["plan.pdf"]);
    // The desktop path comes from the webview event (with the file path); a DOM drop adds nothing.
    expect(host.querySelector("[data-testid=share-preset]")).toBeNull();
    mode.mockRestore();
  });

  it("read_only_member_drop_explains_cannot_share", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    groupsSlice.set({ roster: [{ address: DANA, role: "owner" }, { address: ME, role: "guest" }] });
    await render();
    await dropOn(thread(), ["plan.pdf"]);
    expect(host.querySelector("[data-testid=share-preset]")).toBeNull();
    expect(host.querySelector("[data-testid=group-drop-note]")?.textContent).toBe("Read-only members cannot share files in this group.");
  });
});

