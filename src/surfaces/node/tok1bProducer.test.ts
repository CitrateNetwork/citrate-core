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

  it("enrolled and in the producer sample is Producing blocks, with the sample's window", () => {
    const p = tok1bProducer(enroll("enrolled"), sample([OTHER, KEY]), null, null);
    expect(p.word).toBe("Producing blocks");
    expect(p.producing).toEqual({ text: "Producing blocks", known: true, window: "sampled over the last 100 blocks" });
  });

  it("enrolled but not seen, or the sample unknown, is waiting to produce, never Producing", () => {
    const notSeen = tok1bProducer(enroll("enrolled"), sample([OTHER]), KEY, null);
    expect(notSeen.word).toBe("Enrolled, waiting to produce");
    expect(notSeen.producing).toMatchObject({ text: "Not seen producing in the last 100 blocks", known: true });
    for (const p of [
      tok1bProducer(enroll("enrolled"), null, KEY, null),
      tok1bProducer(enroll("enrolled"), null, KEY, "rpc down"),
      tok1bProducer(enroll("enrolled"), sample([KEY], 40), KEY, null),
      tok1bProducer(enroll("enrolled", "x", null), sample([KEY]), null, null),
    ]) {
      expect(p.word).toBe("Enrolled, waiting to produce");
      expect(p.producing.known).toBe(false);
      expect(p.producing.text.startsWith("— · ")).toBe(true);
    }
    expect(tok1bProducer(enroll("enrolled"), null, KEY, "rpc down").producing.text).toContain("rpc down");
  });

  it("the enrolled key is the one checked, not a stale node key", () => {
    expect(tok1bProducer(enroll("enrolled", "x", KEY), sample([KEY]), OTHER, null).word).toBe("Producing blocks");
    expect(tok1bProducer(enroll("enrolled", "x", KEY), sample([OTHER]), OTHER, null).word).toBe("Enrolled, waiting to produce");
  });

  it("unread enrollment and another network say so, never a word", () => {
    const unread = tok1bProducer(null, sample([KEY]), KEY, null);
    expect(unread.word).toBeNull();
    expect(unread.detail).toBe("— · enrollment not read yet");
    expect(unread.producing.known).toBe(false);
    expect(tok1bProducer(enroll("not-this-network"), null, KEY, null).word).toBeNull();
  });

  it("the sentence: Synced, not enrolled / enrolled, waiting to produce / producing blocks", () => {
    const word = (st: EnrollState, s: ProducerSample | null) => tok1bProducer(enroll(st), s, KEY, null);
    expect(tok1bSentence("Synced", word("register-node", null))).toBe("Synced, not enrolled");
    expect(tok1bSentence("Synced", word("enrolled", sample([OTHER])))).toBe("Synced, enrolled, waiting to produce");
    expect(tok1bSentence("Synced", word("enrolled", sample([KEY])))).toBe("Synced, producing blocks");
    expect(tok1bSentence("Catching up", tok1bProducer(null, null, null, null))).toBe("Catching up");
    for (const st of ["register-node", "enrolled"] as const) expect(tok1bSentence("Synced", word(st, null))).not.toMatch(/validator/i);
  });
});
