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
import { OPEN_NEXT_UPDATE } from "../../fl/joinAvailability";
import { encodeHermes, legacyMessageRef, messageRef, decodeHermes, encodeReply } from "./groupEnvelope";
import { UNKNOWN_INVITE } from "./GroupSheets";
import { rememberOwnAnswer } from "./groupHermes";
import { bridge } from "../../bridge";
import * as flags from "../../shell/flags";
import { resetLocalPictures, pictureKey, setLocalPicture } from "../../shell/orchardPreferences";
import { freshState, type AppState } from "../../shell/state";
import { invalidateGroupActivitySession } from "./groupActivity";
import { clearGroupSessionView, groupsSlice, reloadMessages } from "../../shell/slices/groups";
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

it("shows a private group picture in the list without renaming the group or decorating an agent seat", async () => {
  const originalFlag = flags.flag;
  vi.spyOn(flags, "flag").mockImplementation((id) => id === "ORCHARD_UI" || originalFlag(id));
  const seat = "0x" + "a".repeat(40);
  seed([], [...ROSTER, { address: seat, role: "agent" }]);
  await render({ signedIn: true, authSub: "viewer" });
  const list = board().querySelector('aside[aria-label="Your groups"]')!;
  const details = list.querySelectorAll("details");
  const picker = [...details].find((d) => d.querySelector("summary")?.textContent === "Local group picture")!;
  await act(async () => {
    picker.parentElement!.querySelector("summary")!.click();
    picker.open = true;
    picker.dispatchEvent(new Event("toggle"));
  });
  expect(list.querySelector('option[value="' + seat + '"]')).toBeNull();
  expect(picker.querySelectorAll("button[aria-pressed]")).toHaveLength(6);
  act(() => picker.querySelector<HTMLButtonElement>('button[aria-label="Orange grove"]')!.click());
  expect(list.querySelector('nav button[aria-current="page"] img')?.getAttribute("src")).toBe("/orchard/scenes/1.svg");
  expect(picker.textContent).toContain("Restore original");
  const data = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  vi.spyOn(bridge.acp, "avatarRead").mockResolvedValue(data);
  await act(async () => { setLocalPicture(pictureKey("viewer", ["group", GROUP.id]), `file:${"a".repeat(64)}`); });
  const current = list.querySelector('nav button[aria-current="page"]')!;
  expect(current.querySelector("img")?.getAttribute("src")).toBe(data);
  expect(current.textContent).toContain(GROUP.name);
  expect(groupsSlice.get().groups[0]).toEqual(GROUP);
  act(() => resetLocalPictures());
});

it("changes only the local roster member's decoration, keeping address, role and message intact", async () => {
  const originalFlag = flags.flag;
  vi.spyOn(flags, "flag").mockImplementation((id) => id === "ORCHARD_UI" || originalFlag(id));
  const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
  seed([{ id: "one", groupId: GROUP.id, sender: DANA, body: "Harvest", ts: 1 }]);
  await render({ signedIn: true, authSub: "viewer" });
  const message = () => board().querySelector('[data-testid="group-message"]')!;
  const before = message().querySelector(".grp-msg-body")!.textContent;
  const member = board().querySelector<HTMLSelectElement>('aside[aria-label="Your groups"] select')!;
  act(() => {
    member.value = DANA;
    member.dispatchEvent(new Event("change", { bubbles: true }));
  });
  act(() => board().querySelector<HTMLButtonElement>('[aria-label="Local member picture"] button[aria-label="ellis"]')!.click());
  expect(message().querySelector("img")?.getAttribute("src")).toBe("/orchard/people/ellis.svg");
  expect(message().querySelector("b")?.title).toBe(DANA);
  expect(message().querySelector(".grp-msg-body")!.textContent).toEqual(before);
  expect(groupsSlice.get().roster).toEqual(ROSTER);
  expect(groupsSlice.get().messages[0].body).toBe("Harvest");
  expect(send).not.toHaveBeenCalled();
  await render({ signedIn: true, authSub: "another-viewer" });
  expect(message().querySelector("img")).toBeNull();
  await render({ signedIn: true, authSub: "viewer" });
  expect(message().querySelector("img")).not.toBeNull();
  act(() => groupsSlice.set({ roster: ROSTER.filter((row) => row.address !== DANA) }));
  expect(message().querySelector("img")).toBeNull();
  act(() => resetLocalPictures());
});

describe("Groups › Chat states (StateMatrix)", () => {
  it("advances the first create to Members exactly once when the new group becomes visible", async () => {
    vi.spyOn(bridge.groups, "list").mockResolvedValueOnce([]).mockResolvedValue([GROUP]);
    const create = vi.spyOn(bridge.groups, "create").mockResolvedValue(GROUP);
    vi.spyOn(bridge.groups, "roster").mockResolvedValue(ROSTER);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
    await render();
    await act(async () => btn("Create a group")!.click());
    const field = host.querySelector("#grp-name") as HTMLInputElement;
    await setValue(field, "Orchard Lab");
    await act(async () => {
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
    expect(create).toHaveBeenCalledTimes(1);
    expect(groupsSlice.get().selectedId).toBe(GROUP.id);
    expect(go).toHaveBeenCalledExactlyOnceWith("groups/members");
    expect(btn("Create and invite")).toBeUndefined();
  });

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
    const check = vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([r]);
    await render({ signedIn: false });
    expect(check).not.toHaveBeenCalled();
    expect(host.querySelector("[data-testid=invite-request]")).toBeNull();
    await render({ signedIn: true, authSub: "signed-in-member" });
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
    expect(sent).not.toMatch(/\u0001/);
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

  const preference = () => host.querySelector(".orchard-reply-preference input") as HTMLInputElement;
  it("keeps successive replies local until explicit review, and can return to strict mode", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValueOnce("First reply").mockResolvedValue("Next reply");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    expect(preference().checked).toBe(false);
    await act(async () => preference().click());
    await ask();
    expect(host.querySelector(".orchard-local-reply")?.textContent).toContain("First reply");
    expect(btn("Post to 1 member")).toBeUndefined();
    await ask();
    expect(host.querySelector(".orchard-local-reply")?.textContent).toContain("Next reply");
    expect(send).toHaveBeenCalledTimes(2);
    await act(async () => btn("Review to share")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    await act(async () => btn("Post to 1 member")!.click());
    expect(send).toHaveBeenCalledTimes(3);
    await act(async () => preference().click());
    await ask();
    expect(host.querySelector("[data-testid=group-send-card]")).not.toBeNull();
    expect(send).toHaveBeenCalledTimes(4);
  });

  it("never extends quiet replies across audiences or groups, and respects dismissal", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Draft");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await act(async () => preference().click());
    await ask();
    await act(async () => btn("Dismiss")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.querySelector(".orchard-local-reply")).toBeNull();
    await act(async () => groupsSlice.set({ roster: ROSTER.slice(1) }));
    expect(preference().checked).toBe(false);
    await act(async () => preference().click());
    const other = { ...GROUP, id: "new-group", name: "Another group" };
    await act(async () => groupsSlice.set({ groups: [GROUP, other], selectedId: other.id, messages: [] }));
    expect(preference().checked).toBe(false);
    await act(async () => groupsSlice.set({ selectedId: GROUP.id }));
    expect(preference().checked).toBe(false);
  });

  it("drops private replies on a switch so the next group can ask for a fresh review", async () => {
    seed();
    const other = { ...GROUP, id: "new-group", name: "Another group" };
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP, other]);
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValueOnce("First group only").mockResolvedValue("Fresh review");
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await act(async () => preference().click());
    await ask();
    expect(host.querySelector(".orchard-local-reply")?.textContent).toContain("First group only");
    await act(async () => groupsSlice.set({ groups: [GROUP, other], selectedId: other.id, messages: [], roster: ROSTER }));
    await ask();
    expect(host.textContent).not.toContain("First group only");
    expect(host.querySelector("[data-testid=group-send-card]")?.textContent).toContain("Fresh review");
    expect(send).toHaveBeenCalledTimes(2);
  });

  it("always shows the disclosure check when a quiet reply needs redaction", async () => {
    seed();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Address");
    scanMock.fn = async () => ({ scanner: "citrate-pii-scan/1", passed: false,
      found: [{ class: "email", label: "email address", count: 1 }], redacted: "Hidden", coverage: COVERAGE });
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    await act(async () => preference().click());
    await ask();
    expect(host.querySelector("[data-testid=group-send-scan]")).not.toBeNull();
    expect(host.querySelector(".orchard-local-reply")).toBeNull();
    expect(send).toHaveBeenCalledTimes(1);
  });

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
    seed([
      { id: "1", groupId: GROUP.id, sender: DANA, body: parent, ts: 1 },
      { id: "2", groupId: GROUP.id, sender: DANA, body: encodeReply(messageRef(GROUP.id, DANA, parent), "Mine is on battery most nights."), ts: 2 },
    ]);
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const toggle = btn("1 reply")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await act(async () => toggle.click());
    expect(host.textContent).toContain("Mine is on battery most nights.");
    // L4-WP02: a second reply lands after the first inside the fold (oldest first), even though
    // the thread itself reads newest first.
    await act(async () => {
      const later = { id: "3", groupId: GROUP.id, sender: ME, body: encodeReply(messageRef(GROUP.id, DANA, parent), "Mine too."), ts: 3 };
      groupsSlice.set({ messages: [...groupsSlice.get().messages, later] });
    });
    expect([...host.querySelectorAll("[aria-label=Replies] [role=listitem]")].map((r) => r.textContent)).toEqual(["0x2222…2222 Mine is on battery most nights.", "You Mine too."]);
    await act(async () => btn("Reply")!.click());
    await setValue(host.querySelector(`#reply-${messageRef(GROUP.id, DANA, parent)}`) as HTMLInputElement, "I can lend my desktop.");
    await act(async () => btn("Send reply")!.click());
    expect(send).toHaveBeenCalledWith(GROUP.id, encodeReply(messageRef(GROUP.id, DANA, parent), "I can lend my desktop."));
  });

  it("shows a confirmed reply to the second of two identical deliveries in the shared thread", async () => {
    const parent = "Can we try now?";
    seed(["1", "2"].map(id => ({ id, groupId: GROUP.id, sender: DANA, body: parent, ts: 1 })));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    const buttons = [...host.querySelectorAll("button")].filter(b => b.textContent === "Reply");
    expect(buttons).toHaveLength(2);
    await act(async () => buttons[1].click());
    const inputs = host.querySelectorAll<HTMLInputElement>('input[placeholder="Reply in thread"]');
    expect(inputs).toHaveLength(1);
    await setValue(inputs[0], "Ready for a round");
    await act(async () => btn("Send reply")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledWith(GROUP.id, encodeReply(messageRef(GROUP.id, DANA, parent), "Ready for a round"));
    expect([...host.querySelectorAll('[role="listitem"]')].some(row => row.textContent?.includes("Ready for a round"))).toBe(true);
    expect(btn("Hide replies")?.getAttribute("aria-expanded")).toBe("true");
    expect(host.querySelector('input[placeholder="Reply in thread"]')).toBeNull();
  });

  it("UI-01: a live guest role supersedes a cached admin role", async () => {
    seed([{ id: "a", groupId: GROUP.id, sender: DANA, body: "test", ts: 1 }],
      [{ address: DANA, role: "owner" }, { address: ME, role: "guest" }]);
    await render({ myGroups: [{ id: GROUP.id, name: "Orchard Lab", kind: "forum", myRole: "admin", iManage: true }] });
    expect(host.querySelector<HTMLTextAreaElement>("#grp-msg")?.disabled).toBe(true);
    expect(btn("Reply")).toBeUndefined();
    expect(btn("Pin")).toBeUndefined();
    await render({ myGroups: [{ id: GROUP.id, name: "Orchard Lab", kind: "forum", myRole: "admin", iManage: true }] }, "alerts");
    expect(bridge.invites.requests).not.toHaveBeenCalled();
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

  // Go-day (lead 2026-12-11): opening is an FL write. With rounds live, the draft offers "Review and
  // sign to open" only where this build can send it; on the shipped TOK1B profile it offers "Review
  // draft" and says opening arrives in the next update.
  it("live rounds: the draft offers signing only where this build can send the open", () => {
    const d = { title: "t", budgetSalt: 1, rateSalt: null, workers: null, deadline: null };
    const LIVE = { kind: "live" } as RoundsToday;
    const can = renderToStaticMarkup(<RoundDraftCard draft={d} rounds={LIVE} myRole="owner" verified onReview={() => {}} openAvailable />);
    expect(can).toContain("Review and sign to open");
    expect(can).not.toContain(OPEN_NEXT_UPDATE);
    const shipped = renderToStaticMarkup(<RoundDraftCard draft={d} rounds={LIVE} myRole="owner" verified onReview={() => {}} />);
    expect(shipped).not.toContain("Review and sign to open");
    expect(shipped).toContain("Review draft");
    expect(shipped).toContain(OPEN_NEXT_UPDATE);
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

describe("acknowledged group sends and session boundaries", () => {
  const composer = () => host.querySelector<HTMLTextAreaElement>("#grp-msg")!;
  const submit = async (v: string) => {
    await setValue(composer(), v);
    await act(async () => btn("Send")!.click());
  };
  const alice = { signedIn: true, authSub: "a" };
  const bob = { signedIn: true, authSub: "b" };

  it("keeps a refused message editable and out of history, then seals exactly one confirmed retry", async () => {
    seed();
    const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    const send = vi.spyOn(bridge.groups, "send").mockRejectedValueOnce(new Error("relay unavailable")).mockResolvedValue();
    await render();
    await submit("  Save this text  ");
    expect(composer().value).toBe("  Save this text  ");
    expect(groupsSlice.get().history[GROUP.id]).toEqual([]);
    expect(append).not.toHaveBeenCalled();
    expect(host.textContent).toContain("relay unavailable");
    await act(async () => btn("Send")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    expect(composer().value).toBe("");
    expect(groupsSlice.get().history[GROUP.id].map(m => m.body)).toEqual(["Save this text"]);
    expect(append).toHaveBeenCalledTimes(1);
  });

  it("does not echo or seal an unanswered send, duplicate it on Enter or clear newer input", async () => {
    seed();
    const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    let finish!: () => void;
    const send = vi.spyOn(bridge.groups, "send").mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    await render();
    await submit("First question");
    expect(groupsSlice.get().messages).toEqual([]);
    expect(append).not.toHaveBeenCalled();
    await setValue(composer(), "Second question");
    await act(async () => { composer().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); });
    expect(send).toHaveBeenCalledTimes(1);
    await act(async () => finish());
    expect(composer().value).toBe("Second question");
    expect(append).toHaveBeenCalledTimes(1);
  });

  it("retains a failed thread reply under its original parent until the retry succeeds", async () => {
    const parent = "One question";
    seed([{ id: "q", groupId: GROUP.id, sender: DANA, body: parent, ts: 1 }]);
    vi.spyOn(bridge.groups, "send").mockRejectedValueOnce(new Error("offline")).mockResolvedValue();
    await render();
    await act(async () => btn("Reply")!.click());
    const reply = () => host.querySelector<HTMLInputElement>('input[placeholder="Reply in thread"]');
    await setValue(reply()!, "My answer");
    await act(async () => btn("Send reply")!.click());
    expect(reply()?.value).toBe("My answer");
    expect(groupsSlice.get().messages.map(m => m.body)).toEqual([parent]);
    await act(async () => btn("Send reply")!.click());
    expect(reply()).toBeNull();
    expect(groupsSlice.get().messages[1].body).toEqual(encodeReply(messageRef(GROUP.id, DANA, parent), "My answer"));
  });

  it("keeps unsent text in its intended group and out of the next account", async () => {
    seed();
    const other = { ...GROUP, id: "other", name: "Other Lab" };
    vi.mocked(bridge.groups.list).mockResolvedValue([GROUP, other]);
    await render(alice);
    await setValue(composer(), "First group only");
    await act(async () => groupsSlice.set({ selectedId: other.id }));
    expect(composer().value).toBe("");
    await setValue(composer(), "Other group only");
    await act(async () => groupsSlice.set({ selectedId: GROUP.id }));
    expect(composer().value).toBe("First group only");
    await render(bob);
    expect(composer().value).toBe("");
  });

  it("never starts Hermes after the sender's session changes during a send", async () => {
    seed();
    let finish!: () => void;
    vi.spyOn(bridge.groups, "send").mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    const infer = vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("late");
    const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    await render(alice);
    await submit("@Hermes answer me");
    invalidateGroupActivitySession();
    await render(bob);
    await act(async () => finish());
    expect(infer).not.toHaveBeenCalled();
    expect(append).not.toHaveBeenCalled();
    expect(composer().value).toBe("");
  });

  it.each(["account switch", "unmount"])("stops a late local answer before scanning or review on %s", async change => {
    seed();
    vi.spyOn(bridge.groups, "send").mockResolvedValue();
    let finish!: (answer: string) => void;
    vi.spyOn(bridge.chat, "inferLocal").mockReturnValueOnce(new Promise<string>(resolve => { finish = resolve; }));
    const scan = vi.fn(async (text: string) => clean(text));
    scanMock.fn = scan;
    await render(alice);
    await submit("@Hermes help");
    if (change === "account switch") await render(bob);
    else await act(async () => root.render(null));
    await act(async () => finish("Previous member's answer"));
    expect(scan).not.toHaveBeenCalled();
    expect(host.querySelector("[data-testid=group-send-card]")).toBeNull();
  });

  it("never posts or marks a stale approved edit after the account changes during its final scan", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Original");
    await render(alice);
    await submit("@Hermes help");
    await act(async () => btn("Edit")!.click());
    await setValue(host.querySelector<HTMLTextAreaElement>("#grp-send-edit")!, "Changed");
    let finish!: () => void;
    scanMock.fn = text => new Promise(resolve => { finish = () => resolve(clean(text)); });
    await act(async () => btn("Post to 1 member")!.click());
    await render(bob);
    await act(async () => finish());
    expect(send).toHaveBeenCalledTimes(1);
    expect(localStorage.getItem("citrate.groups.hermesPosted.v1")).toBeNull();
  });

  it("does not mark a refused Hermes post as an answer sent by this device", async () => {
    seed();
    vi.spyOn(bridge.groups, "send").mockResolvedValueOnce().mockRejectedValueOnce(new Error("refused"));
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Draft answer");
    await render();
    await submit("@Hermes help");
    await act(async () => btn("Post to 1 member")!.click());
    expect(localStorage.getItem("citrate.groups.hermesPosted.v1")).toBeNull();
    expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["@Hermes help"]);
    expect(host.querySelector("[data-testid=group-hermes-reply]")).toBeNull();
  });
});

describe("confirmation boundaries for the active group", () => {
  it("does not allow resending confirmed text while the follow-up mailbox read is pending", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    await render();
    let finish!: (rows: GroupMessage[]) => void;
    vi.mocked(bridge.groups.messages).mockReturnValueOnce(new Promise<GroupMessage[]>(resolve => { finish = resolve; }));
    const input = host.querySelector<HTMLTextAreaElement>("#grp-msg")!;
    await setValue(input, "Once only");
    await act(async () => btn("Send")!.click());
    await act(async () => { input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); });
    await act(async () => finish([]));
    expect(send).toHaveBeenCalledTimes(1);
    expect(input.value).toBe("");
    expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["Once only"]);
  });

  it("keeps a newer reply edit open when the previous reply is accepted", async () => {
    seed([{ id: "q", groupId: GROUP.id, sender: DANA, body: "Question", ts: 1 }]);
    let finish!: () => void;
    vi.spyOn(bridge.groups, "send").mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
    await render();
    await act(async () => btn("Reply")!.click());
    const reply = () => host.querySelector<HTMLInputElement>('input[placeholder="Reply in thread"]')!;
    await setValue(reply(), "Sent reply");
    await act(async () => btn("Send reply")!.click());
    await setValue(reply(), "Newer draft");
    await act(async () => finish());
    expect(reply()?.value).toBe("Newer draft");
  });

  it("refuses a previously reviewed answer when the visible recipients have changed", async () => {
    seed();
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    vi.spyOn(bridge.chat, "inferLocal").mockResolvedValue("Only for the reviewed members");
    await render();
    await setValue(host.querySelector<HTMLTextAreaElement>("#grp-msg")!, "@Hermes help");
    await act(async () => btn("Send")!.click());
    await act(async () => groupsSlice.set({ roster: [...ROSTER, { address: "0x3333", role: "member" }] }));
    await act(async () => btn("Post to 1 member")!.click());
    expect(send).toHaveBeenCalledTimes(1);
    expect(host.textContent).toContain("review is no longer current");
  });
});

describe("a group draft owns its pending send", () => {
  const target = async (reply: boolean) => {
    seed([{ id: "1", groupId: GROUP.id, sender: DANA, body: "Original post", ts: 1 }]);
    await render({ signedIn: true, authSub: "viewer" });
    if (reply) await act(async () => btn("Reply")!.click());
    const input = host.querySelector<HTMLInputElement | HTMLTextAreaElement>(reply ? 'input[placeholder="Reply in thread"]' : "#grp-msg")!;
    await setValue(input, "Only send this once");
    return { input, submit: () => btn(reply ? "Send reply" : "Send")! };
  };

  it.each(["message", "reply"])("a completed pin cannot unlock a pending %s, even for Enter", async kind => {
    let refuse!: (reason: Error) => void;
    const send = vi.spyOn(bridge.groups, "send")
      .mockReturnValueOnce(new Promise<void>((_, reject) => { refuse = reject; }))
      .mockResolvedValue();
    const { input, submit } = await target(kind === "reply");
    await act(async () => submit().click());
    await act(async () => btn("Pin")!.click());
    expect(send).toHaveBeenCalledTimes(2);
    expect(host.querySelector("[data-testid=group-pins]")).not.toBeNull();
    expect(submit().disabled).toBe(true);
    await act(async () => { input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })); });
    expect(send).toHaveBeenCalledTimes(2);
    await act(async () => refuse(new Error("relay unavailable")));
    expect(input.value).toBe("Only send this once");
    expect(submit().disabled).toBe(false);
    await act(async () => submit().click());
    expect(send).toHaveBeenCalledTimes(3);
    expect(send.mock.calls[2]).toEqual(send.mock.calls[0]);
  });

  it.each(["message", "reply"])("cancels a pending %s before dispatch when expiry closes the board", async kind => {
    // The expiry gate removes the board without erasing the member's retained group history.
    clearGroupSessionView();
    let finish!: (address: string) => void;
    vi.mocked(bridge.groups.selfAddress).mockReturnValueOnce(new Promise<string>(resolve => { finish = resolve; }));
    const send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
    const { submit } = await target(kind === "reply");
    await act(async () => submit().click());
    expect(bridge.groups.selfAddress).toHaveBeenCalledOnce();
    await act(async () => root.render(null));
    await act(async () => finish(ME));
    expect(send).not.toHaveBeenCalled();
    expect(groupsSlice.get().sending).toBe(false);
    expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["Original post"]);
  });
});

it("UI-01: a mismatched retained row cannot appear in the thread or the group preview", async () => {
  seed([
    { id: "a", groupId: GROUP.id, sender: DANA, body: "alpha-marker", ts: 1 },
    { id: "b", groupId: "other", sender: DANA, body: "foreign-marker", ts: 2 },
  ]);
  await render();
  expect(host.textContent).toContain("alpha-marker");
  expect(host.textContent).not.toContain("foreign-marker");
});

it("UI-01: switching between populated threads removes every previous message, even repeated text", async () => {
  const other = { ...GROUP, id: "g-beta", name: "Beta" };
  const alpha = Array.from({ length: 7 }, (_, i) => ({
    id: "delivery-" + i, groupId: GROUP.id, sender: DANA, body: "alpha-marker", ts: 1,
  }));
  const beta = { ...alpha[0], groupId: other.id, body: "beta-marker" };
  seed(alpha);
  vi.mocked(bridge.groups.list).mockResolvedValue([GROUP, other]);
  groupsSlice.set({ groups: [GROUP, other], history: { [GROUP.id]: alpha, [other.id]: [beta] } });
  await render();
  const visible = () => [...host.querySelectorAll('[data-testid=group-thread] [data-testid=group-message]')];
  expect(visible()).toHaveLength(7);
  const editors = () => host.querySelectorAll('input[placeholder="Reply in thread"]');
  await act(async () => btn("Reply")!.click());
  expect(editors()).toHaveLength(1);
  for (let i = 0; i < 3; ++i) {
    await act(async () => btn(/Beta/)!.click());
    expect(editors()).toHaveLength(0);
    expect(groupsSlice.get().messages).toEqual([beta]);
    expect(visible().map(el => el.textContent?.includes("alpha-marker"))).toEqual([false]);
    expect(visible()[0].textContent).toContain("beta-marker");
    await act(async () => btn(/Orchard Lab/)!.click());
    expect(visible()).toHaveLength(7);
    expect(visible().some(el => el.textContent?.includes("beta-marker"))).toBe(false);
  }
});
