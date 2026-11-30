// =====================================================================
// citrate-core 0.6.0 (L8-WP18a): the "train-together" setup card for L3's checklist (AR-E4.5).
//
// Done only when this computer holds a round consent for a round the coordinator lists now: the
// receipt of joining is the consent core wrote, never a click in the webview.
// Data sources (Rule 7): bridge.flRounds.overview() (fl_overview: the worker's consent file,
// fl_consent.json, the same file Train together's one consent writes through
// FlRounds::grant_round_consent) and bridge.trainTogether.rounds() (fl_together_rounds: the
// coordinator's signed round list verified in core). A consented round the list no longer carries
// (it closed before the chain accepted it) counts when fl_round_detail answers it from the entry
// core saw while it was listed (bridge.trainTogether.roundDetail, #1401). All of it is read into
// the memory slice `l8.trainTogetherCard` by refreshTrainTogetherCard; progress reads only that
// slice.
// A consent that cannot be matched to the list, or an unreadable consent file, is "unavailable"
// with the reason, never "done".
// L3 registers the card and calls the refresh (src/setup/cards/index.ts is L3's; seam IR).
// =====================================================================
import { bridge } from "../bridge";
import type { FlOverview } from "../bridge/domains/flRounds";
import type { RoundDetail, TogetherRounds } from "../bridge/lanes/l8";
import { createSlice } from "../shell/slices/createSlice";
import { registerSlice } from "../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../setup/types";

export const TRAIN_TOGETHER_CARD_SLICE_ID = "l8.trainTogetherCard";
export const TRAIN_TOGETHER_CARD_SOURCE = "this computer's round consents (fl_overview) and the coordinator's signed round list (fl_together_rounds)";
/** Groups › Train together. */
const TRAIN_TOGETHER_ROUTE = "groups/train";

export interface TrainTogetherCardState {
  /** The round list, or why it could not be read. */
  rounds: { ok: TogetherRounds } | { failed: string } | null;
  /** The round ids in this computer's consent file, or why it could not be read. */
  consents: { ok: string[] } | { failed: string } | null;
  /** Consented rounds not in the list read now that core still knows (closed rounds). */
  closedJoined: { roundId: string; title: string }[];
  readAt: number | null;
}

export const trainTogetherCardSlice = registerSlice({
  id: TRAIN_TOGETHER_CARD_SLICE_ID,
  lane: "L8",
  slice: createSlice<TrainTogetherCardState>({ rounds: null, consents: null, closedJoined: [], readAt: null }),
});

export interface TrainTogetherCardIo {
  rounds: () => Promise<TogetherRounds>;
  overview: () => Promise<FlOverview>;
  /** fl_round_detail, for consented rounds the list does not carry now. */
  roundDetail?: (roundId: string) => Promise<RoundDetail>;
}

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Read both sources once. Never throws, never writes. */
export async function readTrainTogetherCard(io: TrainTogetherCardIo, now: number): Promise<TrainTogetherCardState> {
  const [r, o] = await Promise.allSettled([io.rounds(), io.overview()]);
  const rounds = r.status === "fulfilled" ? { ok: r.value } : { failed: why(r.reason) };
  let consents: TrainTogetherCardState["consents"];
  if (o.status === "rejected") consents = { failed: why(o.reason) };
  else if (o.value.consentError) consents = { failed: o.value.consentError };
  else consents = { ok: Array.isArray(o.value.consentedRounds) ? o.value.consentedRounds : [] };
  const closedJoined: TrainTogetherCardState["closedJoined"] = [];
  if ("ok" in consents && io.roundDetail) {
    const list = "ok" in rounds ? rounds.ok : null;
    const listedIds = new Set(list && list.state === "listed" ? list.rounds.map((x) => x.roundId) : []);
    for (const id of consents.ok) {
      if (listedIds.has(id)) continue;
      try {
        const d = await io.roundDetail(id);
        closedJoined.push({ roundId: id, title: d.entry.title });
      } catch {
        /* core has no entry for this consent: it does not count */
      }
    }
  }
  return { rounds, consents, closedJoined, readAt: now };
}

/** Read the card's sources from core into its slice (L3 calls this when the shell mounts). */
export async function refreshTrainTogetherCard(now: number = Date.now()): Promise<void> {
  trainTogetherCardSlice.set(
    await readTrainTogetherCard({ rounds: () => bridge.trainTogether.rounds(), overview: () => bridge.flRounds.overview(), roundDetail: (id) => bridge.trainTogether.roundDetail(id) }, now),
  );
}

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: TRAIN_TOGETHER_CARD_SOURCE, pct: null });
const count = (n: number) => (n === 1 ? "1 round is" : `${n} rounds are`);

function progress(s: TrainTogetherCardState | undefined): CardProgress {
  if (!s || s.readAt === null || !s.rounds || !s.consents) return at("todo", "Not checked yet. Open Train together to check.");
  if ("failed" in s.consents) return at("unavailable", `This computer's round consents could not be read (${s.consents.failed}).`);
  const mine = new Set(s.consents.ok);
  const list = "ok" in s.rounds ? s.rounds.ok : null;
  const listedJoined = list && list.state === "listed" ? list.rounds.filter((r) => mine.has(r.roundId)) : [];
  const joined = [...listedJoined.map((r) => r.title), ...(Array.isArray(s.closedJoined) ? s.closedJoined.map((r) => r.title) : [])];
  if (joined.length === 1) return at("done", `You joined "${joined[0]}".`);
  if (joined.length > 1) return at("done", `You joined ${joined.length} rounds.`);
  if ("failed" in s.rounds) return at("unavailable", `The round list could not be read (${s.rounds.failed}), so this step cannot be checked.`);
  if (s.rounds.ok.state !== "listed") return at("unavailable", `No round is open to join: ${s.rounds.ok.reason}.`);
  if (s.rounds.ok.rounds.length === 0) return at("unavailable", "No round is open to join: the coordinator lists no round right now.");
  return at("todo", `${count(s.rounds.ok.rounds.length)} open to join.`);
}

export const trainTogetherCard: SetupCardDef = {
  id: "train-together",
  setup: "train",
  ownerLane: "L8",
  eyebrow: "Groups",
  title: "Train together",
  why: "Help train a shared model from this computer, under one consent you can withdraw.",
  teach: { changes: "One consent names the data you pick and the hours this computer shares. You can withdraw at any time." },
  order: 10,
  agentOfferable: true,
  progress: ({ slices }) => progress(slices[TRAIN_TOGETHER_CARD_SLICE_ID] as TrainTogetherCardState | undefined),
  action: { kind: "route", label: "Open Train together", route: TRAIN_TOGETHER_ROUTE },
};
