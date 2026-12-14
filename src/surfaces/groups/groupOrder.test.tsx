// Groups › Chat order (L4-WP02; reversed in 0.6.2 by owner ask): the thread reads newest at the
// bottom with the composer under it. A group opens on its newest 50 messages at the bottom, "Load
// older messages" sits at the top, the view follows new messages while the member is near the
// bottom, a member reading older messages is never moved by a new one (they get "Jump to latest"
// with a count), and their own message always returns to the bottom. The follow itself is the
// shared hook (components/chatLayoutFollow.tsx, its own suite); this suite pins it on this surface.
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
import { encodePin, encodePinsSnapshot } from "./groupPins";
import { PINS_SNAPSHOT_PREFIX } from "../groupControlMessages";
import { freshState } from "../../shell/state";
import { groupsSlice, reloadMessages } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";
import { contrast, cssBlock, parseColor } from "../../a11y/contrastMath";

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
const PANE_PX = 600;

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
  const mailbox = vi.spyOn(bridge.groups, "messages").mockResolvedValue([m]);
  await act(async () => reloadMessages(GROUP.id));
  // A mailbox is drained by the read: the next one finds it empty. Left answering `m` for every
  // group, the component's own 4 s read would deliver it again, into whichever group is open by
  // then, and a test that takes longer than 4 s on a loaded host would see it there.
  mailbox.mockResolvedValue([]);
};

/** jsdom has no layout: give the thread a height of ITEM_PX per message, a 600 px pane and a
 *  settable scrollTop. `readAt` is the member scrolling there themselves. */
function layout(el: HTMLElement) {
  let top = 0;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => el.querySelectorAll("[data-testid=group-message]").length * ITEM_PX });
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
/** Render, lay the thread out, and render again so the open thread settles at its bottom. */
async function open() {
  await render();
  const l = layout(thread());
  await render();
  return l;
}
const jump = () => host.querySelector("[data-testid=group-jump-latest]") as HTMLButtonElement | null;

// Each of these draws a page of 50 messages more than once; on a loaded runner that passes the
// default 5 s.
describe("0.6.2: newest at the bottom, composer at the bottom", { timeout: 30_000 }, () => {
  it("composer_follows_thread_in_dom", async () => {
    seed([msg("1", DANA, "hello", 1)]);
    await render();
    expect(composer().contains(host.querySelector("#grp-msg"))).toBe(true);
    expect(thread().compareDocumentPosition(composer()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(thread().contains(composer())).toBe(false);
    expect(thread().parentElement).toBe(composer().parentElement);
    // The composer is the last thing in the thread column: nothing sits under it.
    expect(composer().nextElementSibling).toBeNull();
  });

  it("newest_message_last_above_composer", async () => {
    seed([msg("1", DANA, "first", 1), msg("2", DANA, "second", 2), msg("3", DANA, "third", 3)]);
    await render();
    expect(shownTexts()).toEqual(["first", "second", "third"]);
    // The last message in the thread is the newest, and the composer comes after it.
    const all = thread().querySelectorAll("[data-testid=group-message]");
    const lastMsg = all[all.length - 1] as HTMLElement;
    expect(lastMsg.textContent).toContain("third");
    expect(lastMsg.compareDocumentPosition(composer()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await arrive(msg("4", DANA, "fourth", 4));
    expect(shownTexts()).toEqual(["first", "second", "third", "fourth"]);
  });

  it("opens_at_the_bottom_on_the_newest_page", async () => {
    seed(many(120));
    const l = await open();
    expect(shownTexts()).toHaveLength(50);
    expect(shownTexts()[49]).toBe("m120");
    expect(shownTexts()[0]).toBe("m71");
    expect(l.top()).toBe(50 * ITEM_PX);
    expect(jump()).toBeNull();
  });

  it("load_older_reveals_next_page_above_and_keeps_the_readers_place", async () => {
    seed(many(120));
    const l = await open();
    const more = btn("Load older messages")!;
    expect(more).toBeTruthy();
    // The button is at the top of the list, before the oldest shown message.
    const first = thread().querySelector("[data-testid=group-message]") as HTMLElement;
    expect(more.compareDocumentPosition(first) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // The member scrolls up to it and loads a page: what they were reading stays where it was.
    await l.readAt(0);
    l.scrollTo.mockClear();
    await act(async () => more.click());
    expect(shownTexts()).toHaveLength(100);
    expect(shownTexts()[0]).toBe("m21");
    expect(shownTexts()[99]).toBe("m120");
    expect(l.top()).toBe(50 * ITEM_PX);
    expect(l.scrollTo).not.toHaveBeenCalled();
    await act(async () => btn("Load older messages")!.click());
    expect(shownTexts()).toHaveLength(120);
    expect(shownTexts()[0]).toBe("m1");
    expect(l.top()).toBe(70 * ITEM_PX);
    expect(btn("Load older messages")).toBeUndefined();
  });

  it("new_message_while_reading_older_shows_jump_with_count_not_a_yank", async () => {
    seed(many(60));
    const l = await open();
    await l.readAt(1200);
    l.scrollTo.mockClear();
    await arrive(msg("61", DANA, "m61", 61));
    // The reader's place keeps: the new message is below, nothing left the page at the top, and
    // the scroll position did not move.
    expect(l.top()).toBe(1200);
    expect(l.scrollTo).not.toHaveBeenCalled();
    expect(shownTexts()).toHaveLength(51);
    expect(shownTexts()[0]).toBe("m11");
    expect(shownTexts()[50]).toBe("m61");
    expect(jump()!.textContent).toBe("1 new message");
    expect(jump()!.getAttribute("aria-label")).toBe("Jump to latest, 1 new message");
    expect((host.querySelector("[data-testid=group-new-message-status]") as HTMLElement).textContent).toBe("New message from 0x2222…2222");
    await arrive(msg("62", DANA, "m62", 62));
    expect(l.top()).toBe(1200);
    expect(shownTexts()[0]).toBe("m11");
    expect(jump()!.textContent).toBe("2 new messages");
    // Back at the bottom the control goes away.
    await l.readAt(52 * ITEM_PX - PANE_PX);
    expect(jump()).toBeNull();
  });

  it("near_the_bottom_a_new_message_is_followed_without_a_control", async () => {
    seed(many(30));
    const l = await open();
    expect(l.top()).toBe(3000);
    // Within 80 px of the bottom is still following.
    await l.readAt(3000 - PANE_PX - 60);
    await arrive(msg("31", DANA, "m31", 31));
    expect(shownTexts()[30]).toBe("m31");
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 3100, behavior: "smooth" });
    expect(jump()).toBeNull();
  });

  it("your_own_message_while_reading_older_brings_the_view_to_the_bottom", async () => {
    seed(many(60));
    const l = await open();
    // From 1200 px the new bottom is more than three panes away: the view lands there at once
    // (a long glide would show the control on its way down).
    await l.readAt(1200);
    await arrive(msg("61", ME, "mine", 61));
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 51 * ITEM_PX, behavior: "auto" });
    expect(l.top()).toBe(51 * ITEM_PX);
    expect(jump()).toBeNull();
    expect(shownTexts()[50]).toBe("mine");
    // From within three panes of the new bottom it glides.
    await l.readAt(52 * ITEM_PX - PANE_PX - 3 * PANE_PX);
    await arrive(msg("62", ME, "mine too", 62));
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 52 * ITEM_PX, behavior: "smooth" });
    expect(jump()).toBeNull();
  });

  it("sending_returns_to_the_bottom_at_once", async () => {
    seed(many(60));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    const l = await open();
    await l.readAt(1200);
    expect(jump()).not.toBeNull();
    const input = host.querySelector("#grp-msg") as HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, "on my way");
    await act(async () => input.dispatchEvent(new Event("input", { bubbles: true })));
    await act(async () => btn("Send")!.click());
    expect(send).toHaveBeenCalled();
    // At send time, before the echo arrives (far from the bottom, so it does not glide).
    expect(l.scrollTo).toHaveBeenCalledWith({ top: 50 * ITEM_PX, behavior: "auto" });
    expect(jump()).toBeNull();
    expect(l.top()).toBeGreaterThanOrEqual(50 * ITEM_PX);
  });

  it("the_same_words_posted_twice_still_keep_the_readers_place", async () => {
    seed([...many(59), msg("60", DANA, "ok", 60)]);
    const l = await open();
    await l.readAt(1200);
    await arrive(msg("61", DANA, "ok", 61));
    expect(l.top()).toBe(1200);
    expect(jump()!.textContent).toBe("1 new message");
  });

  it("switching_groups_opens_the_next_group_at_the_bottom", async () => {
    const OTHER: Group = { ...GROUP, id: "g-other", name: "Second Lab" };
    const others = Array.from({ length: 70 }, (_, i) => ({ ...msg("o" + (i + 1), DANA, "o" + (i + 1), i + 1), groupId: OTHER.id }));
    seed(many(60));
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP, OTHER]);
    groupsSlice.set({ groups: [GROUP, OTHER], history: { [GROUP.id]: many(60), [OTHER.id]: others } });
    const l = await open();
    await l.readAt(1200);
    await arrive(msg("61", DANA, "m61", 61));
    expect(jump()!.textContent).toBe("1 new message");
    await act(async () => groupsSlice.set({ selectedId: OTHER.id, messages: others }));
    expect(l.top()).toBe(50 * ITEM_PX);
    expect(jump()).toBeNull();
    expect(shownTexts()).toHaveLength(50);
    expect(shownTexts()[49]).toBe("o70");
    // Following again: the next message in the new group shows at the bottom, with no control.
    await act(async () => groupsSlice.set({ messages: [...others, { ...msg("o71", DANA, "o71", 71), groupId: OTHER.id }] }));
    expect(shownTexts()[50]).toBe("o71");
    expect(l.top()).toBe(51 * ITEM_PX);
    expect(jump()).toBeNull();
  });

  it("a_slow_run_of_the_switch_does_not_deliver_the_first_groups_message_into_the_second", { timeout: 120_000 }, async () => {
    // The same steps as the test above, with more than 4 s of wall clock between the arrival and
    // the switch (what a loaded host does on its own): the component's 4 s read runs in the second
    // group and must find nothing there that belongs to the first.
    const OTHER: Group = { ...GROUP, id: "g-other", name: "Second Lab" };
    const others = Array.from({ length: 70 }, (_, i) => ({ ...msg("o" + (i + 1), DANA, "o" + (i + 1), i + 1), groupId: OTHER.id }));
    seed(many(60));
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP, OTHER]);
    groupsSlice.set({ groups: [GROUP, OTHER], history: { [GROUP.id]: many(60), [OTHER.id]: others } });
    // Only the interval is faked: rendering and the follow keep their real clocks.
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const l = await open();
      await l.readAt(1200);
      await arrive(msg("61", DANA, "m61", 61));
      await act(async () => groupsSlice.set({ selectedId: OTHER.id, messages: others }));
      // Three of the component's reads go by in the second group.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(13_000);
      });
      expect(shownTexts()).toHaveLength(50);
      expect(shownTexts()[49]).toBe("o70");
      expect(shownTexts()).not.toContain("m61");
      await act(async () => groupsSlice.set({ messages: [...others, { ...msg("o71", DANA, "o71", 71), groupId: OTHER.id }] }));
      expect(shownTexts()[50]).toBe("o71");
      expect(l.top()).toBe(51 * ITEM_PX);
      expect(jump()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  // Draws 120 messages several times: give it room on a loaded runner.
  it("a_floor_that_left_the_window_keeps_the_page_the_reader_loaded", { timeout: 120_000 }, async () => {
    seed(many(120));
    const l = await open();
    // Load older twice: the whole 120 are shown and the floor is the oldest message.
    await l.readAt(0);
    await act(async () => btn("Load older messages")!.click());
    await l.readAt(0);
    await act(async () => btn("Load older messages")!.click());
    expect(shownTexts()).toHaveLength(120);
    expect(shownTexts()[0]).toBe("m1");
    await l.readAt(0);
    // A message arrives and the memory window drops its oldest item, which was the floor.
    const next = [...many(120).slice(1), msg("121", DANA, "m121", 121)];
    await act(async () => groupsSlice.set({ messages: next, history: { [GROUP.id]: next } }));
    // Not the newest 50: everything still in the window stays on screen above the reader.
    expect(shownTexts()).toHaveLength(120);
    expect(shownTexts()[0]).toBe("m2");
    expect(shownTexts()[119]).toBe("m121");
    // They are reading, so the arrival is counted on the control and nothing is followed.
    expect(jump()!.textContent).toBe("1 new message");
    expect(l.top()).toBe(0);
  });

  it("jump_scrolls_to_bottom_smooth_or_instant_under_reduced_motion", async () => {
    seed(many(60));
    const l = await open();
    // Two panes from the bottom: the jump glides.
    await l.readAt(50 * ITEM_PX - 3 * PANE_PX);
    await arrive(msg("61", DANA, "m61", 61));
    await act(async () => jump()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 51 * ITEM_PX, behavior: "smooth" });
    expect(jump()).toBeNull();
    // More than three panes away it is instant: a long glide past hundreds of messages helps nobody.
    await l.readAt(900);
    await act(async () => jump()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 51 * ITEM_PX, behavior: "auto" });
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(prefers-reduced-motion: reduce)" }));
    await l.readAt(51 * ITEM_PX - 3 * PANE_PX);
    await arrive(msg("62", DANA, "m62", 62));
    await act(async () => jump()!.click());
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 52 * ITEM_PX, behavior: "auto" });
  });

  it("jump_control_is_a_keyboard_reachable_button_outside_the_thread", async () => {
    seed(many(60));
    const l = await open();
    await l.readAt(900);
    const b = jump()!;
    expect(b.tagName).toBe("BUTTON");
    expect(b.getAttribute("tabindex")).toBeNull();
    expect(b.classList.contains("btn")).toBe(true);
    expect(thread().contains(b)).toBe(false);
    // Between the thread and the composer, so it is the next stop after the messages.
    expect(thread().compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(b.compareDocumentPosition(composer()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    b.focus();
    expect(document.activeElement).toBe(b);
    // The control unmounts: focus goes to the composer, never to the page.
    await act(async () => b.click());
    expect(document.activeElement).toBe(host.querySelector("#grp-msg"));
  });

  it("jump_by_a_read_only_member_moves_focus_to_the_thread", async () => {
    seed(many(60));
    groupsSlice.set({ roster: [{ address: DANA, role: "owner" }, { address: ME, role: "guest" }] });
    vi.spyOn(bridge.groups, "roster").mockResolvedValue([{ address: DANA, role: "owner" }, { address: ME, role: "guest" }]);
    const l = await open();
    await l.readAt(900);
    const b = jump()!;
    b.focus();
    await act(async () => b.click());
    expect((host.querySelector("#grp-msg") as HTMLTextAreaElement).disabled).toBe(true);
    expect(document.activeElement).toBe(thread());
  });

  it("scroll_region_is_focusable_and_named", async () => {
    seed(many(3));
    await render();
    const t = thread();
    expect(t.getAttribute("tabindex")).toBe("0");
    expect(t.getAttribute("role")).toBe("region");
    expect(t.getAttribute("aria-label")).toBe("Messages in Orchard Lab");
    // Its focus ring is drawn inside the pane, where the column does not clip it.
    const css = readFileSync(join(__dirname, "groups.css"), "utf8");
    // (Its colour and contrast: thread_focus_ring_meets_three_to_one_on_every_surface_in_both_registers.)
    expect(css).toContain(".grp-thread-scroll:focus-visible { outline: 2px solid var(--focus-color, var(--accent-deep)); outline-offset: -2px; }");
    // A short thread sits at the bottom, against the composer, without flex-end (which cannot be
    // scrolled back up in WebKit).
    expect(css).toMatch(/\.grp-thread-scroll > :first-child \{ margin-top: auto; \}/);
    expect(css.match(/\.grp-thread-scroll \{[^}]*\}/)?.[0] ?? "").not.toMatch(/justify-content/);
  });

  it("thread_focus_ring_meets_three_to_one_on_every_surface_in_both_registers", () => {
    const groupsCss = readFileSync(join(__dirname, "groups.css"), "utf8");
    const tokensCss = readFileSync(join(__dirname, "..", "..", "styles", "tokens.css"), "utf8");
    // The ring's colour, as written in the rule.
    const head = ".grp-thread-scroll:focus-visible {";
    const at = groupsCss.indexOf(head);
    expect(at).toBeGreaterThanOrEqual(0);
    const rule = groupsCss.slice(at + head.length, groupsCss.indexOf("}", at));
    const lead = "outline: 2px solid ";
    const from = rule.indexOf(lead);
    expect(from).toBeGreaterThanOrEqual(0);
    const written = rule.slice(from + lead.length, rule.indexOf(";", from)).trim();
    expect(written).toBe("var(--focus-color, var(--accent-deep))");
    // Resolve var(--name, fallback) against a register's tokens: the token when the register
    // defines it, else the fallback.
    const resolve = (value: string, tokens: Record<string, string>, depth = 0): string => {
      const v = value.trim();
      if (!v.startsWith("var(") || depth > 8) return v;
      const inner = v.slice(4, v.lastIndexOf(")"));
      const comma = inner.indexOf(",");
      const name = (comma < 0 ? inner : inner.slice(0, comma)).trim();
      const fallback = comma < 0 ? "" : inner.slice(comma + 1);
      const hit = tokens[name];
      if (hit !== undefined) return resolve(hit, tokens, depth + 1);
      expect(fallback, `${name} has no value and no fallback`).not.toBe("");
      return resolve(fallback, tokens, depth + 1);
    };
    const charter = cssBlock(tokensCss, ':root,\n[data-register="charter"]');
    const instrument = { ...charter, ...cssBlock(tokensCss, '[data-register="instrument"] {') };
    const NON_TEXT = 3; // WCAG 2.2 SC 1.4.11, a focus indicator against what it sits on
    const seen: Record<string, number> = {};
    for (const [register, tokens] of [["charter", charter], ["instrument", instrument]] as const) {
      const ring = parseColor(resolve(written, tokens));
      expect(ring[3], `${register}: the ring colour is opaque`).toBe(1);
      for (const srf of ["--srf-0", "--srf-1", "--srf-2"]) {
        const ratio = contrast(ring, parseColor(tokens[srf]));
        seen[`${register} ${srf}`] = Math.round(ratio * 100) / 100;
        expect(ratio, `${register}: ring ${resolve(written, tokens)} on ${srf} ${tokens[srf]}`).toBeGreaterThanOrEqual(NON_TEXT);
      }
    }
    // The measured ratios, so a token change that moves them is seen here.
    expect(seen["charter --srf-0"]).toBeCloseTo(4.02, 1);
    // What the rule must not go back to: the brand lime on the light surfaces is under 3:1.
    for (const srf of ["--srf-0", "--srf-1", "--srf-2"]) {
      expect(contrast(parseColor(charter["--accent"]), parseColor(charter[srf]))).toBeLessThan(NON_TEXT);
    }
  });

  it("history_load_is_not_news", async () => {
    seed([]);
    const l = await open();
    const status = host.querySelector("[data-testid=group-new-message-status]") as HTMLElement;
    const loaded = many(50);
    await act(async () => groupsSlice.set({ messages: loaded, history: { [GROUP.id]: loaded } }));
    expect(shownTexts()).toHaveLength(50);
    expect(status.textContent).toBe("");
    expect(jump()).toBeNull();
    expect(l.scrollTo).toHaveBeenLastCalledWith({ top: 50 * ITEM_PX, behavior: "auto" });
    // Older history that loads above a reader is not news either, and keeps their place.
    await l.readAt(1000);
    const older = Array.from({ length: 5 }, (_, i) => msg("old" + i, DANA, "old" + i, 0.1 * (i + 1)));
    await act(async () => groupsSlice.set({ messages: [...older, ...loaded], history: { [GROUP.id]: [...older, ...loaded] } }));
    expect(status.textContent).toBe("");
    expect(jump()!.textContent).toBe("Jump to latest");
  });

  it("ime_enter_does_not_send", async () => {
    seed(many(3));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const input = host.querySelector("#grp-msg") as HTMLTextAreaElement;
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(input, "こんにちは");
    await act(async () => input.dispatchEvent(new Event("input", { bubbles: true })));
    // Enter that confirms an IME candidate: nothing is sent and the text stays.
    await act(async () => input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, isComposing: true })));
    expect(send).not.toHaveBeenCalled();
    expect(input.value).toBe("こんにちは");
    await act(async () => input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })));
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("aria_status_announces_new_message_once", async () => {
    seed(many(80));
    await render();
    const status = host.querySelector("[data-testid=group-new-message-status]") as HTMLElement;
    expect(status.getAttribute("role")).toBe("status");
    expect(host.querySelectorAll("[data-testid=group-new-message-status]")).toHaveLength(1);
    // Opening the group announces nothing; the list itself is not a live region (the polite
    // status line speaks for it, once per arrival).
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

  it("copy_has_no_em_dash", async () => {
    seed(many(60));
    const l = await open();
    await l.readAt(900);
    await arrive(msg("61", DANA, "m61", 61));
    const b = jump()!;
    expect((b.textContent ?? "") + (b.getAttribute("aria-label") ?? "") + (btn("Load older messages")?.textContent ?? "")).not.toMatch(/[\u2013\u2014]/);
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
    expect(shownTexts()).toEqual(["before", "after"]);
  });

  it("group_link_shows_host", async () => {
    seed([msg("1", DANA, "[docs](https://evil.example/path)", 1)]);
    await render();
    const a = thread().querySelector("a") as HTMLAnchorElement;
    expect(a.textContent).toBe("docs (evil.example)");
    expect(a.getAttribute("href")).toBe("https://evil.example/path");
  });
});

describe("L4-WP10: pins, owner or admin, at most 3, re-broadcast", () => {
  const MAYA = "0x5555555555555555555555555555555555555555";
  const BEN = "0x6666666666666666666666666666666666666666";
  const withRoster = (roster: GroupMember[], messages: GroupMessage[]) => {
    seed(messages);
    vi.spyOn(bridge.groups, "roster").mockResolvedValue(roster);
    groupsSlice.set({ roster, groups: [{ ...GROUP, members: roster }] });
  };
  const adminRoster = (myRole: GroupMember["role"]): GroupMember[] => [
    { address: DANA, role: "owner" },
    { address: ME, role: myRole },
    { address: MAYA, role: "admin", name: "Maya" },
  ];
  const posts = ["p1", "p2", "p3", "p4"].map((t, i) => msg("p" + i, DANA, t, i + 1));
  const ref = (t: string) => messageRef(GROUP.id, DANA, t);
  const threePins = ["p1", "p2", "p3"].map((t, i) => msg("pin" + i, MAYA, encodePin("pin", ref(t), i + 1), 10 + i));
  const strip = () => host.querySelector("[data-testid=group-pins]") as HTMLElement | null;
  const row = (text: string) => [...host.querySelectorAll("[data-testid=group-message]")].find((m) => m.querySelector(".grp-msg-body")?.textContent?.includes(text)) as HTMLElement;
  const sentBodies = (send: { mock: { calls: unknown[][] } }) => send.mock.calls.map((c) => c[1] as string);

  it("pins_strip_shows_count_of_three", async () => {
    withRoster(adminRoster("admin"), [...posts, ...threePins]);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const s = strip();
    expect(s).not.toBeNull();
    expect(s?.textContent).toContain("Pinned by admins · 3 of 3");
    expect(s?.textContent).toContain("p1");
    expect(s?.textContent).toContain("Maya (admin)");
    expect(host.textContent).toContain("Pinned messages are shown to everyone who joins later.");
    // Under the thread head, above the thread and the composer; the control messages never show as chat.
    const head = host.querySelector(".grp-thread-head") as HTMLElement;
    expect(head.compareDocumentPosition(s as HTMLElement) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect((s as HTMLElement).compareDocumentPosition(composer()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect((s as HTMLElement).compareDocumentPosition(thread()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(shownTexts()).toEqual(["p1", "p2", "p3", "p4"]);
    // The fourth pin asks which pin to replace and never holds more than 3.
    await act(async () => (row("p4").querySelector("button[title=Pin]") as HTMLButtonElement).click());
    expect(host.textContent).toContain("Which pin should this replace?");
    expect(send).not.toHaveBeenCalled();
    const replace = [...host.querySelectorAll("[data-testid=pin-replace] button")].find((b) => b.textContent?.includes("p1")) as HTMLButtonElement;
    await act(async () => replace.click());
    expect(sentBodies(send)).toEqual([encodePin("unpin", ref("p1"), 4), encodePin("pin", ref("p4"), 5)]);
    expect(strip()?.textContent).toContain("3 of 3");
    expect(strip()?.textContent).toContain("p4");
    expect(strip()?.textContent).not.toContain("p1");
  });

  it("pin_action_only_for_owner_admin", async () => {
    withRoster(adminRoster("admin"), [...posts]);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    expect(host.querySelectorAll("button[title=Pin]")).toHaveLength(4);
    await act(async () => (row("p2").querySelector("button[title=Pin]") as HTMLButtonElement).click());
    expect(sentBodies(send)).toEqual([encodePin("pin", ref("p2"), 1)]);
    expect(strip()?.textContent).toContain("1 of 3");
    // Pinned: the same place offers Unpin.
    await act(async () => (row("p2").querySelector("button[title=Unpin]") as HTMLButtonElement).click());
    expect(sentBodies(send)[1]).toBe(encodePin("unpin", ref("p2"), 2));
    expect(strip()).toBeNull();
    for (const role of ["member", "guest"] as const) {
      await act(async () => groupsSlice.set({ roster: adminRoster(role) }));
      expect(host.querySelectorAll("button[title=Pin], button[title=Unpin]")).toHaveLength(0);
    }
    // A member's pin changes nothing on anyone's screen.
    await act(async () => groupsSlice.set({ roster: [...adminRoster("member"), { address: BEN, role: "member" }], messages: [...posts, msg("x", BEN, encodePin("pin", ref("p1"), 9), 20)] }));
    expect(strip()).toBeNull();
  });

  it("rebroadcast_after_roster_grows_with_jitter_once_per_version", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    try {
      vi.spyOn(Math, "random").mockReturnValue(0.5);
      const roster: GroupMember[] = [
        { address: DANA, role: "owner" },
        { address: ME, role: "admin" },
      ];
      const history = [posts[0], msg("pin0", DANA, encodePin("pin", ref("p1"), 1), 10)];
      withRoster(roster, history);
      const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
      await render();
      const snapshots = () => sentBodies(send).filter((b) => b.startsWith(PINS_SNAPSHOT_PREFIX));
      const advance = async (ms: number) => act(async () => void vi.advanceTimersByTime(ms));
      // The first roster seen is the baseline: nothing is sent for it.
      await advance(31_000);
      expect(snapshots()).toEqual([]);
      // Ben joins: after the jitter (0.5 of 30 s), one snapshot with the pin's text and author.
      await act(async () => groupsSlice.set({ roster: [...roster, { address: BEN, role: "member" }] }));
      await advance(14_999);
      expect(snapshots()).toEqual([]);
      await advance(1);
      expect(snapshots()).toHaveLength(1);
      const body = JSON.parse(snapshots()[0].slice(PINS_SNAPSHOT_PREFIX.length)) as { v: number; pins: { ref: string; text: string; author: string; pinnedBy: string }[] };
      expect(body.v).toBe(1);
      expect(body.pins).toEqual([expect.objectContaining({ ref: ref("p1"), text: "p1", author: DANA, pinnedBy: DANA })]);
      // Two more joiners while one wait is pending: one more snapshot covers both. A member who just
      // joined cannot read the earlier snapshot (MLS), so the same version is sent again for them.
      const carl = "0x8888888888888888888888888888888888888888";
      await act(async () => groupsSlice.set({ roster: [...roster, { address: BEN, role: "member" }, { address: MAYA, role: "member" }] }));
      await advance(5_000);
      await act(async () => groupsSlice.set({ roster: [...roster, { address: BEN, role: "member" }, { address: MAYA, role: "member" }, { address: carl, role: "member" }] }));
      await advance(31_000);
      expect(snapshots()).toHaveLength(2);
      expect(JSON.parse(snapshots()[1].slice(PINS_SNAPSHOT_PREFIX.length)).v).toBe(1);
      // A new version, a new joiner, and another admin's snapshot of that version arrives first.
      const v2 = [...groupsSlice.get().messages, posts[1], msg("pin1", DANA, encodePin("pin", ref("p2"), 2), 20)];
      await act(async () => groupsSlice.set({ messages: v2, history: { [GROUP.id]: v2 } }));
      await act(async () => groupsSlice.set({ roster: [...roster, { address: BEN, role: "member" }, { address: MAYA, role: "member" }, { address: carl, role: "member" }, { address: "0x7777777777777777777777777777777777777777", role: "member" }] }));
      const theirs = [...v2, msg("snap", DANA, encodePinsSnapshot(2, ["p1", "p2"].map((t) => ({ ref: ref(t), text: t, author: DANA, pinnedBy: DANA, at: 1 }))), 30)];
      await act(async () => groupsSlice.set({ messages: theirs, history: { [GROUP.id]: theirs } }));
      await advance(31_000);
      expect(snapshots()).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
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

