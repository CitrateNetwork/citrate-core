// =====================================================================
// citrate-core: the TOK1B producer word for Node › Status (UI-RECONCILE-066, 0.6.6)
//
// On a NodeGrantPool network (TOK1B) a member's node is eligible when its keys are enrolled to the
// member token in ValidatorRegistryV2. The r1007 validator words (ValidatorRegistry activation and
// stakeOf) have nothing to read there, and showing them ("Not a validator") next to setup cards
// that read enrollment made two screens disagree. This module gives Node › Status the same answer
// the setup cards and the onboarding list give, from the same two sources (Rule 9):
//   - enrollment: node_enroll_status (MemberSBTv2, ValidatorRegistryV2, this node's producer key),
//     the last answer in slice l0.memberChain;
//   - production: the producer sample (distinct proposerPubkey over the last 100 blocks,
//     chainTruth.producingWord) against the enrolled key.
// Pure: no I/O. Unknown is never a word.
// =====================================================================
import type { EnrollStatus } from "../../shell/nodeEnroll";
import { producerShortfall, producingWord, type ProducerSample } from "../../shell/chainTruth";
import { UNKNOWN_GLYPH } from "../../fl/primitives";

/** The unknown glyph, then why: the glyph by name (the copy lint refuses a literal one in new copy). */
const dash = (why: string) => `${UNKNOWN_GLYPH} · ${why}`;

export type Tok1bProducerWord = "Not enrolled" | "Enrolled";

export interface Tok1bProducer {
  /** The word, or null while enrollment is not read (or this is not a TOK1B network). */
  word: Tok1bProducerWord | null;
  /** The line under the word: Core's enrollment sentence, or why there is no word. */
  detail: string;
  /** The sampled range is historical. Only a match is evidence of a block. */
  matchHead?: number;
  producing: { text: string; known: boolean; window: string | null };
}

const unknown = (text: string) => ({ text, known: false, window: null });

/**
 * The producer word from the enrollment status and the producer sample. The key checked against
 * the sample is the enrolled key (`edKey`, the one bound in ValidatorRegistryV2), falling back to
 * the node's proposer key the store read.
 */
export function tok1bProducer(enroll: EnrollStatus | null, sample: ProducerSample | null, nodeKey: string | null, sampleError: string | null): Tok1bProducer {
  if (!enroll) return { word: null, detail: dash("enrollment not read yet"), producing: unknown(dash("enrollment not read yet")) };
  if (enroll.state === "not-this-network") return { word: null, detail: enroll.sentence, producing: unknown(dash(enroll.sentence)) };
  if (enroll.state !== "enrolled") return { word: "Not enrolled", detail: enroll.sentence, producing: unknown(dash("not enrolled")) };
  const key = enroll.edKey ?? nodeKey;
  const enrolled = (producing: Tok1bProducer["producing"]): Tok1bProducer => ({
    word: "Enrolled",
    detail: "This node’s key is linked to your membership.",
    producing,
  });
  if (sampleError) return enrolled(unknown(dash("producer sample unavailable: " + sampleError)));
  if (!key) return enrolled(unknown(dash("producer key not read yet")));
  if (!sample) return enrolled(unknown(dash("not sampled yet")));
  const short = producerShortfall(sample);
  if (short) return enrolled(unknown(dash("producer sample incomplete: " + short)));
  const seen = producingWord(sample, key);
  if (!seen || !Number.isSafeInteger(sample.head) || sample.head <= 0) {
    return enrolled(unknown(dash("block history unavailable")));
  }
  const match = seen === "Producing blocks";
  const result = enrolled({
    text: match ? "Block seen from this node" : "No block seen from this node",
    known: true,
    window: sample.window + " blocks checked through block " + sample.head.toLocaleString("en-US"),
  });
  if (match) result.matchHead = sample.head;
  return result;
}

export type ProducerMode = "follower" | "paused" | "enabled" | "off" | "unknown";

/** Membership, the supervisor switch and public history are independent.
 * Only a complete sample at the current public head supports a present-tense claim. */
export function tok1bSentence(nodeWord: string, p: Tok1bProducer, mode: ProducerMode = "unknown", publicHead: number | null = null): string {
  if (!p.word) return nodeWord;
  if (p.word === "Not enrolled") return nodeWord + ", not enrolled";
  switch (mode) {
    case "off": return nodeWord;
    case "paused": return nodeWord + " · Production paused";
    case "follower": return nodeWord + " · Following the network";
    case "enabled":
      if (nodeWord !== "Synced") return nodeWord + " · Production requested";
      if (publicHead != null && p.matchHead === publicHead) return nodeWord + ", producing blocks";
      return nodeWord + " · Production enabled";
    case "unknown": return nodeWord + " · Production status unavailable";
  }
}
