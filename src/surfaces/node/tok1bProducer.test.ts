// UI-RECONCILE-066: on TOK1B, Node › Status reads the same sources as the setup cards and the
// onboarding list (node_enroll_status, the producer sample), so no screen contradicts another.
import { describe, expect, it } from "vitest";
import type { EnrollState, EnrollStatus } from "../../shell/nodeEnroll";
import type { ProducerSample } from "../../shell/chainTruth";
import { tok1bProducer, tok1bSentence } from "./tok1bProducer";

const KEY = "0x" + "ab".repeat(32);
const OTHER = "0x" + "cd".repeat(32);
const enroll = (state: EnrollState, sentence = "Core's sentence.", edKey: string | null = KEY): EnrollStatus => ({
  state,
  sentence,
  step: null,
  holder: null,
  tokenId: "0x01",
  edKey,
  nodeId: null,
  verifierDeployed: true,
});
const sample = (proposers: string[], window = 100): ProducerSample => ({ head: 1_000, window, proposers });

describe("tok1bProducer", () => {
  it("not enrolled, from Core's enrollment status, with Core's sentence", () => {
    for (const st of ["no-member-token", "token-not-live", "node-key-missing", "network-not-open", "register-node", "bind-keys", "node-of-another-token", "keys-on-another-node"] as const) {
      const p = tok1bProducer(enroll(st, "Why not."), sample([KEY]), KEY, null);
      expect(p.word, st).toBe("Not enrolled");
      expect(p.detail).toBe("Why not.");
      expect(p.producing).toEqual({ text: "— · not enrolled", known: false, window: null });
    }
  });

  it("records a matching key and the exact historical sample boundary", () => {
    const p = tok1bProducer(enroll("enrolled"), sample([OTHER, KEY]), null, null);
    expect(p.word).toBe("Enrolled");
    expect(p.matchHead).toBe(1_000);
    expect(p.producing).toEqual({ text: "Block seen from this node", known: true, window: "100 blocks checked through block 1,000" });
  });

  it("does not infer live production from enrollment or incomplete history", () => {
    const notSeen = tok1bProducer(enroll("enrolled"), sample([OTHER]), KEY, null);
    expect(notSeen.word).toBe("Enrolled");
    expect(notSeen.producing).toMatchObject({ text: "No block seen from this node", known: true, window: "100 blocks checked through block 1,000" });
    for (const p of [
      tok1bProducer(enroll("enrolled"), null, KEY, null),
      tok1bProducer(enroll("enrolled"), null, KEY, "rpc down"),
      tok1bProducer(enroll("enrolled"), sample([KEY], 40), KEY, null),
      tok1bProducer(enroll("enrolled", "x", null), sample([KEY]), null, null),
    ]) {
      expect(p.word).toBe("Enrolled");
      expect(p.producing.known).toBe(false);
      expect(p.producing.text.startsWith("— · ")).toBe(true);
    }
    expect(tok1bProducer(enroll("enrolled"), null, KEY, "rpc down").producing.text).toContain("rpc down");
  });

  it("the enrolled key is the one checked, not a stale node key", () => {
    expect(tok1bProducer(enroll("enrolled", "x", KEY), sample([KEY]), OTHER, null).matchHead).toBe(1_000);
    expect(tok1bProducer(enroll("enrolled", "x", KEY), sample([OTHER]), OTHER, null).matchHead).toBeUndefined();
  });

  it("drops a stale match on a failed sample and rejects an invalid head", () => {
    for (const p of [
      tok1bProducer(enroll("enrolled"), sample([KEY]), KEY, "failed"),
      tok1bProducer(enroll("enrolled"), { ...sample([KEY]), head: 0 }, KEY, null),
    ]) {
      expect(p.matchHead).toBeUndefined();
      expect(p.producing.known).toBe(false);
    }
  });

  it("unread enrollment and another network say so, never a word", () => {
    const unread = tok1bProducer(null, sample([KEY]), KEY, null);
    expect(unread.word).toBeNull();
    expect(unread.detail).toBe("— · enrollment not read yet");
    expect(unread.producing.known).toBe(false);
    expect(tok1bProducer(enroll("not-this-network"), null, KEY, null).word).toBeNull();
  });

  it("the sentence needs live mode, sync and a matching sample at the current tip", () => {
    const word = (st: EnrollState, s: ProducerSample | null) => tok1bProducer(enroll(st), s, KEY, null);
    expect(tok1bSentence("Synced", word("register-node", null))).toBe("Synced, not enrolled");
    expect(tok1bSentence("Synced", word("enrolled", sample([OTHER])), "enabled", 1000)).toBe("Synced · Production enabled");
    expect(tok1bSentence("Synced", word("enrolled", sample([KEY])), "enabled", 1000)).toBe("Synced, producing blocks");
    const prior = word("enrolled", sample([KEY]));
    expect(tok1bSentence("Synced", prior, "enabled", 1001)).toBe("Synced · Production enabled");
    expect(tok1bSentence("Synced", prior, "follower", 1000)).toBe("Synced · Following the network");
    expect(tok1bSentence("Starting", prior, "paused")).toBe("Starting · Production paused");
    expect(tok1bSentence("Off", prior, "off")).toBe("Off");
    expect(tok1bSentence("Sync stalled", prior, "enabled", 1000)).toBe("Sync stalled · Production requested");
    expect(tok1bSentence("Synced", prior)).toBe("Synced · Production status unavailable");
    expect(tok1bSentence("Catching up", tok1bProducer(null, null, null, null))).toBe("Catching up");
    for (const st of ["register-node", "enrolled"] as const) expect(tok1bSentence("Synced", word(st, null))).not.toMatch(/validator/i);
  });
});
