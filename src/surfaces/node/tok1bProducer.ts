// =====================================================================
// citrate-core: the TOK1B producer word for Node › Status (UI-RECONCILE-066, 0.6.6)
//
// On a NodeGrantPool network (TOK1B) a member's node produces once its keys are enrolled to the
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
import { producerShortfall, producerWindowLabel, producingWord, type ProducerSample } from "../../shell/chainTruth";
import { UNKNOWN_GLYPH } from "../../fl/primitives";

/** The unknown glyph, then why: the glyph by name (the copy lint refuses a literal one in new copy). */
const dash = (why: string) => `${UNKNOWN_GLYPH} · ${why}`;

export type Tok1bProducerWord = "Not enrolled" | "Enrolled, waiting to produce" | "Producing blocks";

export interface Tok1bProducer {
  /** The word, or null while enrollment is not read (or this is not a TOK1B network). */
  word: Tok1bProducerWord | null;
  /** The line under the word: Core's enrollment sentence, or why there is no word. */
  detail: string;
  /** The Producing row, in the shape of Node.tsx producingLine. */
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
  const seen = producingWord(sample, key);
  if (seen === "Producing blocks" && sample) {
    return { word: "Producing blocks", detail: enroll.sentence, producing: { text: seen, known: true, window: producerWindowLabel(sample) } };
  }
  const waiting = (p: Tok1bProducer["producing"]): Tok1bProducer => ({ word: "Enrolled, waiting to produce", detail: enroll.sentence, producing: p });
  if (seen && sample) return waiting({ text: seen, known: true, window: producerWindowLabel(sample) });
  const short = sample ? producerShortfall(sample) : null;
  if (short) return waiting(unknown(dash("producer sample incomplete: " + short)));
  if (sampleError) return waiting(unknown(dash("producer sample unavailable: " + sampleError)));
  if (!key) return waiting(unknown(dash("producer key not read yet")));
  return waiting(unknown(dash("not sampled yet")));
}

/** The page sentence: the node word, then the producer state ("Synced, not enrolled"). */
export function tok1bSentence(nodeWord: string, p: Tok1bProducer): string {
  switch (p.word) {
    case "Not enrolled":
      return nodeWord + ", not enrolled";
    case "Enrolled, waiting to produce":
      return nodeWord + ", enrolled, waiting to produce";
    case "Producing blocks":
      return nodeWord + ", producing blocks";
    default:
      return nodeWord;
  }
}
