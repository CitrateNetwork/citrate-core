// L3-WP15e (L8-WP18b's seam request): L3 registers L8's Train together round ping with the inbox.
// The source itself is L8's and is tested there (src/fl/trainTogetherPings.test.ts); this file
// covers what registering it adds: it starts with the other sources, its item passes the inbox's
// own checks, and it stays inbox only.
//
// Quiet hours: core owns them (src-tauri/src/lanes/l3/notify.rs holds back or queues an OS post
// inside the member's quiet hours). The webview's OS router is the only path from an inbox item
// to an OS post, and it posts the waiting set and node alerts only. A round ping is a "done" item,
// so it never becomes an OS post at any hour: there is nothing for quiet hours to hold back, and
// nothing that could get around them.
//
// Data sources (Rule 7): the registered source's own reads (bridge.flRounds.overview, this
// computer's consent file; bridge.trainTogether.roundDetail, the chain record), faked here in
// their shape; the OS path is bridge.notify, spied.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RoundDetail } from "../bridge/lanes/l8";
import type { FlOverview } from "../bridge/domains/flRounds";

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

type Frl = RoundDetail["frl"];
const entry = { roundId: "r1", title: "Lab notes", kind: "open" as const, groupHash: null, baseModelSha256: "a", startAdapterSha256: "b", dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: "0x" + "39".repeat(32), ordinal: 1, configHash: "c", terms: null };
const committed: Frl = { status: "committed", block: 10, deadlineBlock: 3610 };
const accepted: Frl = { status: "accepted", block: 3700, recordDigest: "0x" + "ee".repeat(32) };

/** The app's own wiring: the registered sources started by the inbox, the OS router over it. */
async function app() {
  const { bridge } = await import("../bridge");
  let frl: Frl = committed;
  vi.spyOn(bridge.flRounds, "overview").mockImplementation(async () => ({ consentedRounds: ["r1"], consentError: null }) as unknown as FlOverview);
  vi.spyOn(bridge.trainTogether, "roundDetail").mockImplementation(async () => ({ entry, coordinator: { unknown: "x" }, frl, mine: [], listed: true }) as RoundDetail);
  // The sources this test is not about read nothing here.
  vi.spyOn(bridge.services, "onAlert").mockRejectedValue(new Error("unavailable"));
  const post = vi.spyOn(bridge.notify, "post").mockResolvedValue({ kind: "shown" });
  const waiting = vi.spyOn(bridge.notify, "waiting").mockResolvedValue(null as never);
  await import("./sources");
  const { startInbox, inboxItems, registeredInboxSources } = await import("./inboxSlice");
  const { startOsRouter } = await import("./osRouter");
  const { PING_POLL_MS } = await import("../fl/trainTogetherPings");
  return { post, waiting, startInbox, startOsRouter, inboxItems, registeredInboxSources, PING_POLL_MS, accept: () => (frl = accepted) };
}

describe("Train together round ping, registered with the inbox (L3-WP15e)", () => {
  it("registered_after_the_other_sources", async () => {
    const a = await app();
    expect(a.registeredInboxSources().map((s) => s.id)).toEqual(["approvals", "node", "setup", "agent", "mentions", "train-together", "agent-sessions", "agent-cards"]);
  });

  it("an_accepted_round_reaches_the_inbox_through_the_registered_source", async () => {
    const a = await app();
    a.startInbox();
    await vi.advanceTimersByTimeAsync(0); // the first read is the baseline: committed
    expect(a.inboxItems().filter((i) => i.sourceId === "train-together")).toEqual([]);
    a.accept();
    await vi.advanceTimersByTimeAsync(a.PING_POLL_MS);
    const mine = a.inboxItems().filter((i) => i.sourceId === "train-together");
    expect(mine).toHaveLength(1);
    expect(mine[0]).toMatchObject({ id: "train-together:r1:accepted", kind: "done", sticky: false, route: "groups/train", title: "Round accepted: Lab notes" });
  });

  it("quiet_hours_hold: a round ping is inbox only and never becomes an OS post", async () => {
    const a = await app();
    const stop = a.startOsRouter();
    a.startInbox();
    await vi.advanceTimersByTimeAsync(0);
    a.accept();
    await vi.advanceTimersByTimeAsync(a.PING_POLL_MS);
    expect(a.inboxItems().some((i) => i.id === "train-together:r1:accepted")).toBe(true);
    // Nothing was posted to the OS for it, so core's quiet hours have nothing to hold back.
    expect(a.post).not.toHaveBeenCalled();
    // And it is not in the waiting set core coalesces into one notification.
    for (const call of a.waiting.mock.calls) expect(call[0]).toEqual([]);
    stop();
  });
});
