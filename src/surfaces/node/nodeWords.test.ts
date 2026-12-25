// K3 (ported from #362, adapted to main): Node › Status words (UI truth contract §1 "Network and node"). Unknown is never zero, nothing
// not-live is shown as running, and the words are exactly the contract's.
import { describe, expect, it } from "vitest";
import { activationOffer, CRASH_LOOP_WORD, crashLoopWord, directPeers, heightLine, nodeWord, OPEN_FILES_GUIDANCE_OTHER, quorumTip, statusSentence, SYNC_AHEAD, SYNC_SPLIT, type NodeWordInput } from "./nodeWords";
import type { NodeCrashLoopView } from "../../bridge/domains";
import { canOfferActivation } from "../../shell/chainTruth";

const base: NodeWordInput = {
  node: "synced",
  blocked: null,
  compat: "compatible",
  localHeight: 510_030,
  publicHead: 510_032,
  publicHeadAgeMs: 2_000,
  publicHeadError: false,
  peers: 4,
  peersZeroForMs: 0,
  localStillForMs: 0,
  os: "macos",
};
const w = (p: Partial<NodeWordInput>) => nodeWord({ ...base, ...p }).word;

describe("node word (contract §1)", () => {
  it("Off when the process isn't running, Starting before its RPC answers", () => {
    expect(w({ node: "off", localHeight: 0 })).toBe("Off");
    expect(w({ node: "paused" })).toBe("Off");
    expect(w({ node: "prov", localHeight: 0 })).toBe("Starting");
    // A running supervisor whose RPC has not answered (height 0x0) is Starting, never block 0.
    expect(w({ node: "syncing", localHeight: 0 })).toBe("Starting");
  });

  it("Synced only within 5 blocks of the public head", () => {
    expect(w({ localHeight: 510_027, publicHead: 510_032 })).toBe("Synced");
    expect(w({ localHeight: 510_026, publicHead: 510_032 })).toBe("Syncing · 6 blocks behind");
    // The store's 'validating' (stake >= 32k) is not a node word: the node word is still Synced.
    expect(w({ node: "validating" })).toBe("Synced");
  });

  it("Syncing · N blocks behind uses read numbers", () => {
    expect(w({ node: "syncing", localHeight: 100_000, publicHead: 510_000 })).toBe("Syncing · 410,000 blocks behind");
  });

  it("Sync unknown · network head unavailable when the public head can't be read (contract v1.1 §1)", () => {
    const U = "Sync unknown · network head unavailable";
    expect(w({ publicHead: null, publicHeadAgeMs: null })).toBe(U);
    expect(w({ node: "syncing", localHeight: 100_000, publicHead: null, publicHeadAgeMs: null })).toBe(U);
    // 0x0 is the error value of eth_blockNumber, never a head.
    expect(w({ publicHead: 0 })).toBe(U);
    // An errored poll keeps wagmi's last data: it is not a current head.
    expect(w({ publicHeadError: true })).toBe(U);
    // A last good read older than 60 s is stale: never "Synced" against it.
    expect(w({ publicHeadAgeMs: 60_001 })).toBe(U);
    expect(w({ publicHeadAgeMs: 60_000 })).toBe("Synced");
    // A head read with no known age is not fresh either.
    expect(w({ publicHeadAgeMs: null })).toBe(U);
  });

  it("Sync stalled when the local height hasn't advanced for 60 s with peers > 0", () => {
    expect(w({ localStillForMs: 59_000 })).toBe("Synced");
    expect(w({ localStillForMs: 60_000 })).toBe("Sync stalled");
    expect(w({ node: "syncing", localHeight: 100_000, publicHead: 510_000, localStillForMs: 61_000 })).toBe("Sync stalled");
    // With no peers it is a connectivity problem, not a stall.
    expect(w({ peers: 0, peersZeroForMs: 61_000, localStillForMs: 61_000 })).toBe("No peers");
    // A frozen height also beats an unreadable head: the freeze is a local, fresh fact.
    expect(w({ publicHead: null, publicHeadAgeMs: null, localStillForMs: 61_000 })).toBe("Sync stalled");
  });

  it("Sync stalled from the store's 60 s freeze; No peers only after 60 s at zero", () => {
    expect(w({ node: "stalled" })).toBe("Sync stalled");
    expect(w({ peers: 0, peersZeroForMs: 59_000 })).toBe("Synced");
    expect(w({ peers: 0, peersZeroForMs: 60_000 })).toBe("No peers");
  });

  it("Update required wins over No peers when the genesis check fails", () => {
    expect(w({ compat: "retired", peers: 0, peersZeroForMs: 120_000 })).toBe("Update required");
    // K6: an incomplete network profile refuses node starts and signatures, so it is Update required too.
    expect(w({ compat: "unset" })).toBe("Update required");
    expect(nodeWord({ ...base, compat: "unset" }).why).toContain("network profile");
    // An unknown genesis check is not a failure.
    expect(w({ compat: "unknown" })).toBe("Synced");
  });

  it("Error for a failed supervisor or a refused start, with the holder named", () => {
    expect(w({ node: "error" })).toBe("Error");
    const blocked = nodeWord({ ...base, node: "off", blocked: "Another process (pid 4312) holds the chain database." });
    expect(blocked.word).toBe("Error");
    expect(blocked.why).toContain("pid 4312");
  });

  it("never uses a banned word", () => {
    const inputs: Partial<NodeWordInput>[] = [
      {},
      { node: "validating" },
      { node: "syncing", localHeight: 5 },
      { node: "stalled" },
      { compat: "retired" },
      { compat: "unset" },
      { node: "error" },
      { node: "off" },
    ];
    for (const p of inputs) {
      const r = nodeWord({ ...base, ...p });
      expect(r.word + " " + r.why).not.toMatch(/final|validating|producing|earning|%/i);
    }
  });
});

describe("sync truth (CORE-N4, core#589): a quorum of peers' tips, the node's own syncState", () => {
  const wedged = { state: "wedged", reason: "held on a dead branch", forkDepth: 5_120, appliedHeight: 509_000, highestSeen: 510_032 };

  it("the quorum tip is the highest height a strict majority of the reporting peers are at or above", () => {
    expect(quorumTip([])).toBeNull();
    expect(quorumTip([510_032])).toBeNull(); // one peer is not a quorum
    expect(quorumTip([510_032, 510_031])).toBe(510_031);
    expect(quorumTip([510_032, 510_031, 12])).toBe(510_031);
    expect(quorumTip([900_000, 510_032, 510_031, 510_030])).toBe(510_031); // one peer far ahead does not lead
    expect(quorumTip([510_032, 12, 11])).toBe(12); // the majority is behind: so is the network view
  });

  it("Synced needs every view it has: the public head AND the peers' quorum tip", () => {
    expect(w({ peerTips: [510_032, 510_031, 510_030] })).toBe("Synced");
    // The public head says Synced, but the peers' quorum is 2,000 ahead of it: not Synced, and not
    // "Syncing" either: the public RPC does not have those blocks (2026-11-17, a split).
    expect(w({ peerTips: [512_029, 512_030, 512_031] })).toBe(SYNC_SPLIT);
    // Peers alone decide when the public head can't be read.
    expect(w({ publicHead: null, publicHeadAgeMs: null, peerTips: [510_031, 510_032] })).toBe("Synced");
    expect(w({ publicHead: null, publicHeadAgeMs: null, peerTips: [510_031] })).toBe("Sync unknown · network head unavailable");
    // A peer list without heights (today's node: net_peerInfo has none) is the public head alone, as before.
    expect(w({ peerTips: null })).toBe("Synced");
    const why = nodeWord({ ...base, peerTips: [510_032, 510_031, 510_030] }).why;
    expect(why).toMatch(/3 peers/);
    expect(why).toMatch(/public RPC head/);
  });

  it("a node more than 5 blocks AHEAD of the network view is not Synced (core#589)", () => {
    expect(w({ localHeight: 510_037, publicHead: 510_032 })).toBe("Synced");
    expect(w({ localHeight: 510_038, publicHead: 510_032 })).toBe(SYNC_AHEAD);
    expect(w({ localHeight: 600_000, peerTips: [510_031, 510_032] })).toBe(SYNC_AHEAD);
    expect(nodeWord({ ...base, localHeight: 510_038 }).tone).not.toBe("ok");
  });

  it("Wedged from the node's own syncState, which beats every height comparison", () => {
    const r = nodeWord({ ...base, nodeSyncState: wedged });
    expect(r.word).toBe("Wedged · 5,120 blocks deep on a dead branch");
    expect(r.tone).toBe("bad");
    expect(r.why).toMatch(/syncState/);
    expect(r.why).toMatch(/held on a dead branch/);
    expect(nodeWord({ ...base, nodeSyncState: { ...wedged, forkDepth: null } }).word).toBe("Wedged · on a dead branch");
    // A synced or catching-up syncState changes nothing by itself; an absent one (older node) neither.
    expect(w({ nodeSyncState: { state: "synced", reason: null, forkDepth: null, appliedHeight: 510_030, highestSeen: 510_032 } })).toBe("Synced");
    expect(w({ nodeSyncState: null })).toBe("Synced");
    // The node's own highest-seen height is a view too: it says the network is ahead.
    // Above the public head it is not "Syncing · N behind" (the public head minus this node's
    // height is 2): it is the split word, never Synced.
    expect(w({ nodeSyncState: { state: "catching_up", reason: "behind", forkDepth: null, appliedHeight: 510_030, highestSeen: 520_030 } })).toBe(SYNC_SPLIT);
    // With no public head, the node's own highest-seen is still a view of the network ahead.
    expect(
      w({ publicHead: null, publicHeadAgeMs: null, peerTips: [520_030, 520_030], nodeSyncState: { state: "catching_up", reason: "behind", forkDepth: null, appliedHeight: 510_030, highestSeen: 520_030 } }),
    ).toBe("Syncing · 10,000 blocks behind");
    // Still a refused start or an unset network wins (the node is not ours to read then).
    expect(w({ nodeSyncState: wedged, compat: "unset" })).toBe("Update required");
  });
});

describe("views above a fresh public head (2026-11-17 fleet split)", () => {
  // Observed: local 223,744, rpc.citrate.ai 223,746, eth_syncing.highestBlock and 3 of 4 peers at
  // ~224,108: a heavier branch the public RPC cannot fetch. The word read "Syncing · 365 blocks
  // behind" with the why "the public head minus this node's height", which was 2.
  const split = { localHeight: 223_744, publicHead: 223_746, peerTips: [224_108, 224_108, 224_106, 223_746], nodeSyncState: { state: "catching_up", reason: "behind", forkDepth: null, appliedHeight: 223_744, highestSeen: 224_108 } };
  it("is the split word, not Syncing and not Synced, and names both heights", () => {
    const r = nodeWord({ ...base, ...split });
    expect(r.word).toBe(SYNC_SPLIT);
    expect(r.tone).toBe("warn");
    expect(r.why).toMatch(/2 blocks behind the public RPC head/);
    expect(r.why).toMatch(/362 blocks above the public RPC head/);
    expect(r.why).not.toMatch(/Applying blocks/);
  });
  it("a node ABOVE the public head, with the views, says how far above it is, never 'at the public RPC head'", () => {
    // The heavier side of the same split: local 224,108 with its peers, public RPC 223,746.
    const r = nodeWord({ ...base, ...split, localHeight: 224_108 });
    expect(r.word).toBe(SYNC_SPLIT);
    expect(r.why).toMatch(/This node is 362 blocks above the public RPC head/);
    expect(r.why).not.toMatch(/at the public RPC head/);
  });
  it("names several higher views with 'are', claims only what this build gates, and uses no em-dash", () => {
    const r = nodeWord({ ...base, ...split });
    expect(r.why).toMatch(/ and the highest network height this node has seen are 362 blocks above/);
    expect(r.why).not.toMatch(/block production/i);
    expect(r.why).not.toMatch(/\u2014/);
    const one = nodeWord({ ...base, ...split, peerTips: null });
    expect(one.why).toMatch(/the highest network height this node has seen is 362 blocks above/);
  });
  it("a node behind the public head itself is still Syncing, measured to the public head", () => {
    expect(w({ ...split, localHeight: 223_000 })).toBe("Syncing · 746 blocks behind");
  });
  it("a higher view within 5 of the public head is ordinary lag, not a split", () => {
    expect(w({ localHeight: 510_030, publicHead: 510_032, peerTips: [510_034, 510_035] })).toBe("Synced");
    // Within the band, every view still counts as before: 6 behind the quorum is Syncing, not split.
    expect(w({ localHeight: 510_030, publicHead: 510_032, peerTips: [510_036, 510_037] })).toBe("Syncing · 6 blocks behind");
  });
});

describe("status sentence and rows", () => {
  it("is the node word, plus the validator word only when it was read", () => {
    const n = nodeWord(base);
    expect(statusSentence(n, null)).toBe("Synced");
    expect(statusSentence(n, "Validator active")).toBe("Synced · Validator active");
  });

  it("direct peers are unknown while the node isn't answering, never 0", () => {
    expect(directPeers(false, 0, 0)).toBe("— · not read");
    expect(directPeers(true, 0, 0)).toBe("— · not read");
    expect(directPeers(true, 10, 1)).toBe("1 direct peer");
    expect(directPeers(true, 10, 3)).toBe("3 direct peers");
  });

  it("height is '—' before a reading and names the gap to the public head", () => {
    expect(heightLine(0, 510_000)).toBe("—");
    expect(heightLine(509_990, 510_000)).toBe("509,990 · 10 behind the public head");
    expect(heightLine(510_000, 510_000)).toBe("510,000 · at the public head");
    expect(heightLine(510_000, null)).toBe("510,000 (this node) · network head unavailable");
  });
});

describe("Activate validator offer (canOfferActivation, contract §1 Validators)", () => {
  const NONE = { isActive: false, status: 0, actEpoch: 0, currentEpoch: 40 };
  type In = Parameters<typeof activationOffer>[1];
  // A granted bond that reads not activated and still locked (MemberBond.activated() / isUnlocked()).
  const member = (over: Partial<In> = {}): In => ({
    node: "synced",
    bondedStake: 0,
    validatorActivation: NONE,
    hasGrant: true,
    bondActivated: false,
    bondUnlocked: false,
    activation: null,
    ...over,
  });
  it("offers only a locked, not activated, not staked bond on a Synced page", () => {
    expect(activationOffer("Synced", member())).toEqual({ offer: true, why: "" });
  });
  it("the activation read (#408) counts when the grant read hasn't landed", () => {
    const fromActivation = { bondActivated: false, bondUnlocked: false } as unknown as In["activation"];
    expect(activationOffer("Synced", member({ bondActivated: null, bondUnlocked: null, activation: fromActivation })).offer).toBe(true);
  });
  it("unread registry status or bond state: no Activate, '—' and the reason", () => {
    for (const s of [member({ validatorActivation: null, bondedStake: 32_000 }), member({ bondActivated: null }), member({ bondActivated: null, bondUnlocked: null })]) {
      const o = activationOffer("Synced", s);
      expect(o.offer).toBe(false);
      expect(o.why).toMatch(/^— · /);
    }
  });
  it("Exiting and Slashed say the word whatever the bond reads, and offer nothing", () => {
    for (const bond of [{ bondActivated: null }, { bondActivated: false, bondUnlocked: false }, { bondActivated: true }]) {
      expect(activationOffer("Synced", member({ validatorActivation: { ...NONE, status: 2 }, ...bond })).why).toMatch(/^Exiting · /);
      expect(activationOffer("Synced", member({ validatorActivation: { ...NONE, status: 3 }, ...bond })).why).toMatch(/^Slashed · /);
    }
  });
  it("an activated bond or a registered key never offers Activate (it would revert AlreadyActivated)", () => {
    expect(activationOffer("Synced", member({ bondActivated: true })).offer).toBe(false);
    const registered = activationOffer("Synced", member({ validatorActivation: { isActive: true, status: 1, actEpoch: 42, currentEpoch: 40 }, bondedStake: 32_000, bondActivated: true }));
    expect(registered).toMatchObject({ offer: false });
    expect(registered.why).toContain("already has registered stake");
  });
  it("an unlocked bond says 'Unlocked · not activated', no window; an unread lock fails closed", () => {
    expect(activationOffer("Synced", member({ bondUnlocked: true })).why).toBe("Unlocked · not activated · Only an activated bond can be withdrawn.");
    expect(activationOffer("Synced", member({ bondUnlocked: null })).why).toContain("bond lock not read yet");
  });
  it("Sync unknown, Syncing or a supervisor not reporting synced: not offered, and says so", () => {
    expect(activationOffer("Sync unknown · network head unavailable", member()).why).toContain("Activation opens once this node reads Synced");
    expect(activationOffer("Checking network readings", member()).offer).toBe(false);
    expect(activationOffer("Syncing · 70 blocks behind", member()).offer).toBe(false);
    expect(activationOffer("Synced", member({ node: "syncing" })).offer).toBe(false);
  });
  it("offers exactly when canOfferActivation does, over the registry, stake, bond and lock reads", () => {
    const acts = [null, NONE, { ...NONE, status: 2 }, { ...NONE, status: 3 }, { isActive: true, status: 1, actEpoch: 42, currentEpoch: 40 }];
    const tri = [null, false, true];
    for (const validatorActivation of acts)
      for (const bondedStake of [0, 32_000])
        for (const bondActivated of tri)
          for (const bondUnlocked of tri) {
            const s = member({ validatorActivation, bondedStake, bondActivated, bondUnlocked });
            expect(activationOffer("Synced", s).offer, JSON.stringify(s)).toBe(canOfferActivation(bondedStake, validatorActivation, bondActivated, bondUnlocked));
          }
  });
});

// 0.5.7: a node that keeps stopping on start with the same error is named, with its own line,
// instead of reading "Starting" between restarts. EMFILE gets the open-file guidance.
describe("node crash loop (0.5.7)", () => {
  const EMFILE: NodeCrashLoopView = {
    kind: "tooManyOpenFiles",
    line: "Error: IO error: While open a file for random read: /x/node/003500.sst: Too many open files",
    count: 9,
    firstAtUnixMs: 1_000,
    lastAtUnixMs: 241_000,
  };

  it("names the EMFILE loop with the Mac guidance and the node's own line", () => {
    const r = nodeWord({ ...base, node: "prov", localHeight: 0, crashLoop: EMFILE, os: "macos" });
    expect(r.word).toBe(CRASH_LOOP_WORD);
    expect(r.tone).toBe("bad");
    expect(r.running).toBe(false);
    expect(r.why).toContain("Your Mac's open-file limit is too low for the node. Restart Citrate Core; if it persists, run this in Terminal");
    // Review P3: the member is told to quit and reopen after the command, and that it lasts until reboot.
    expect(r.why).toContain("then quit and reopen Citrate Core");
    expect(r.why).toContain("lasts until your Mac restarts");
    expect(r.why.endsWith("sudo launchctl limit maxfiles 65536 200000")).toBe(true);
    expect(r.why).toContain("stopped 9 times in a row");
    expect(r.why).toContain(EMFILE.line);
    expect(r.why).toContain("keeps retrying with backoff");
  });

  it("uses host-neutral guidance off the Mac", () => {
    const r = crashLoopWord(EMFILE, "linux");
    expect(r.why).toContain(OPEN_FILES_GUIDANCE_OTHER);
    expect(r.why).not.toContain("launchctl");
  });

  it("names any other repeated error as the node printed it", () => {
    const r = nodeWord({ ...base, node: "error", crashLoop: { ...EMFILE, kind: "other", line: "Error: genesis mismatch", count: 3 } });
    expect(r.word).toBe(CRASH_LOOP_WORD);
    expect(r.why).toContain("Error: genesis mismatch");
    expect(r.why).not.toContain("open-file limit");
  });

  // Review P1-1: a node that is up and serving reads its normal word, even with a stale loop.
  it("a synced node with stale crash-loop data reads Synced and running", () => {
    const r = nodeWord({ ...base, crashLoop: EMFILE });
    expect(r.word).toBe("Synced");
    expect(r.running).toBe(true);
    expect(nodeWord({ ...base, node: "syncing", localHeight: 100_000, publicHead: 510_000, crashLoop: EMFILE }).word).toBe("Syncing · 410,000 blocks behind");
    // Between restarts (supervisor restarting, RPC not answering) the loop is named.
    expect(nodeWord({ ...base, node: "prov", localHeight: 0, crashLoop: EMFILE }).word).toBe(CRASH_LOOP_WORD);
    expect(nodeWord({ ...base, node: "syncing", localHeight: 0, crashLoop: EMFILE }).word).toBe(CRASH_LOOP_WORD);
  });

  it("without a loop the words are unchanged", () => {
    expect(w({ node: "prov", localHeight: 0, crashLoop: null })).toBe("Starting");
    expect(w({ node: "error" })).toBe("Error");
  });

  it("copy rules: no em-dash, no token or rewards wording", () => {
    for (const os of ["macos", "linux"] as const) {
      for (const kind of ["tooManyOpenFiles", "other"] as const) {
        const r = crashLoopWord({ ...EMFILE, kind }, os);
        const text = r.word + " " + r.why;
        expect(text).not.toMatch(/—/);
        expect(text).not.toMatch(/\b(SALT|token|tokens|reward|rewards|dogfood)\b/i);
      }
    }
  });
});

describe("asynchronous public head observations", () => {
  const ahead = { ...base, publicHead: 100, localHeight: 122, peerTips: [122, 122, 122, 121] };
  it("keeps a known conflict uncertain after expiry but preserves peer-only operation", () => {
    expect(nodeWord({ ...ahead, publicHeadAgeMs: 60_001 })).toMatchObject({ word: "Checking network readings", tone: "warn" });
    expect(nodeWord({ ...ahead, publicHeadError: true })).toMatchObject({ word: "Checking network readings", tone: "warn" });
    expect(nodeWord({ ...ahead, publicHead: null, publicHeadAgeMs: null }).word).toBe("Synced");
    expect(nodeWord({ ...ahead, publicHead: 122, publicHeadAgeMs: 0 }).word).toBe("Synced");
  });
  it("checks an old reading without suggesting a fork or allowing activation", () => {
    const r = nodeWord({ ...ahead, publicHeadAgeMs: 22_000 });
    expect(r.word).toBe("Checking network readings");
    expect(r.tone).toBe("warn");
    expect(r.why).toContain("22 seconds");
    expect(r.why).not.toContain("split");
    expect(nodeWord({ ...ahead, publicHead: 122 }).word).toBe("Synced");
  });
  it("retains disagreement on fresh readings and distinguishes the tolerance boundary", () => {
    expect(nodeWord(ahead).word).toBe(SYNC_SPLIT);
    expect(nodeWord(ahead).why).not.toContain("network may be split");
    expect(nodeWord({ ...ahead, publicHead: 117 }).word).toBe("Synced");
    expect(nodeWord({ ...ahead, publicHead: 116 }).word).toBe(SYNC_SPLIT);
  });
});
