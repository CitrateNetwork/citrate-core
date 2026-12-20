// L1: the turn dispatch for lane agent tools (the L0 seam src/agent/lanes, core #1344, R1).
//
// A lane tool runs through its lane's own handler. One rule holds for every lane, so no lane can
// skip it: a tool whose reviewed annotation has an effect (write, spend, sign) runs only after the
// member approves its card, and the handler is told so (`approved: true`); a read runs directly.
// A handler that throws gives an error result for the model; the turn goes on. A handler that
// needs its own ceremony (a signature) asks inside it as well; this card is the gate in front.
import type { MergedLaneTools } from "../../../agent/lanes/index";
import type { MediaAttachment } from "../../../components/mediaIntake";
import type { ChatMsg } from "../../state";

export interface LaneToolDeps {
  /** The member's decision on the tool's approval card: "approved", "declined" or "expired". */
  ask: () => Promise<string>;
  /** L1-WP28a: put sealed media on this turn's reply (L5's image_generate attaches the sealed copy
   *  of the image it made). The handler receives it as `ctx.attachMedia`, checked by
   *  [`checkReplyMedia`] first. */
  attachMedia?: (m: MediaAttachment) => void;
}

const HEX32 = /^[0-9a-f]{32}$/;
const HEX64 = /^[0-9a-f]{64}$/;

/** L1-WP28a: a lane may attach only a sealed media attachment core made: a well-formed blob id
 *  (the store's own id rule, so it can never name a path), its sha256, a size, an image, audio or
 *  video kind, and source `generated`. Throws otherwise; nothing is attached. */
export function checkReplyMedia(m: unknown): MediaAttachment {
  const a = (m && typeof m === "object" ? m : {}) as Record<string, unknown>;
  const ok =
    typeof a.id === "string" &&
    a.id.length > 0 &&
    a.id.length <= 64 &&
    typeof a.blobId === "string" &&
    HEX32.test(a.blobId) &&
    typeof a.sha256 === "string" &&
    HEX64.test(a.sha256) &&
    typeof a.bytes === "number" &&
    Number.isSafeInteger(a.bytes) &&
    a.bytes >= 0 &&
    (a.kind === "image" || a.kind === "audio" || a.kind === "video") &&
    typeof a.mime === "string" &&
    a.mime.length <= 127 &&
    typeof a.name === "string" &&
    a.name.length > 0 &&
    a.name.length <= 255 &&
    a.source === "generated";
  if (!ok) throw new Error("not a sealed media attachment; nothing was attached");
  return {
    id: a.id as string,
    kind: a.kind as MediaAttachment["kind"],
    mime: a.mime as string,
    name: a.name as string,
    bytes: a.bytes as number,
    sha256: a.sha256 as string,
    blobId: a.blobId as string,
    source: "generated",
  };
}

/** L1-WP28a: `msgs` with `m` added to message `replyId`'s media, once per blob. Other messages are
 *  returned as they were. The reply's media is what the chat renders and what the history keeps
 *  referenced (`hermes_history::media_ids`), so the sealed copy follows the chat's retention. */
export function appendReplyMedia(msgs: ChatMsg[], replyId: string, m: MediaAttachment): ChatMsg[] {
  return msgs.map((x) => {
    if (x.id !== replyId) return x;
    if ((x.media ?? []).some((y) => y.blobId === m.blobId)) return x;
    return { ...x, media: [...(x.media ?? []), m] };
  });
}

export interface LaneToolOutcome {
  status: string;
  result: string;
}

/** Run lane tool `name`, or null when no lane owns it. */
export async function runLaneTool(tools: MergedLaneTools, name: string, args: unknown, deps: LaneToolDeps): Promise<LaneToolOutcome | null> {
  if (!tools.defs.some((d) => d.function.name === name)) return null;
  const effect = tools.annotations[name]?.effect ?? "write";
  const gated = effect !== "none";
  if (gated) {
    const r = await deps.ask();
    if (r !== "approved") {
      return {
        status: r === "expired" ? "expired" : "declined",
        result: r === "expired" ? `The approval for ${name} expired; nothing was done.` : `The member declined ${name}; nothing was done.`,
      };
    }
  }
  try {
    const attach = deps.attachMedia;
    const ctx = {
      ...(gated ? { approved: true } : {}),
      ...(attach ? { attachMedia: (m: unknown) => attach(checkReplyMedia(m)) } : {}),
    };
    const out = await tools.handle(name, args, ctx);
    return { status: "ok", result: typeof out === "string" ? out : JSON.stringify(out ?? null) };
  } catch (e) {
    return { status: "error", result: `${name} failed: ${e instanceof Error ? e.message : String(e)}` };
  }
}
