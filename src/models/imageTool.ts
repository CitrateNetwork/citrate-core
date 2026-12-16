// L5-WP08 (planset v060, L5_MODELS_MULTIMODAL_LORA 4): the `image_generate` agent tool.
//
// The agent asks for one image; the turn loop shows the member the tool's approval card first
// (src/shell/actions/l1/laneTools.ts: an effectful lane tool runs only after "approved"). This
// handler then reads the image routes core reports (`media_options`), picks the route (the one
// the approved call named, else local when it is available; a provider route only when the call
// named it, so it was on the card the member approved), gets core's one-time consent for exactly
// that provider and prompt, and runs `media_generate_for_chat`, which saves the file only into a live
// write folder grant and records it in the gallery. No route: the tool says why, in core's words.
//
// Data sources (Rule 7): `media_options` (settings, tier, provider, "Local model only", grants),
// `media_consent_prepare` (core's consent book) and `media_generate_for_chat` (the backend reply,
// the grant, `<app data>/media/gallery.json`). Nothing here invents a route, a folder or a cost.
import type { ChatImageRequest, ChatImageResult, MediaImageOptions, MediaImageRoute } from "../bridge/lanes/l5";

export const IMAGE_TOOL = "image_generate";

/** The longest prompt core accepts (Rust `media::MAX_PROMPT_CHARS`). */
export const IMAGE_PROMPT_MAX = 4000;

/** The sizes core accepts (Rust `media::SIZES`). */
export const IMAGE_SIZES = ["512x512", "1024x1024", "1024x1536", "1536x1024"] as const;

export const IMAGE_GENERATE_DEF = {
  type: "function" as const,
  function: {
    name: IMAGE_TOOL,
    description:
      "Make one image from a text description and show it in this chat. The member approves each call on its card first. " +
      "It runs on this device when a local image server is set up. A provider image (billed to the member's key) runs only when the call names route \"remote\", which the member sees on the approval card; never pick it unless the member asked for a provider image. " +
      "The image is saved only into a folder the member granted for writing. If no route or folder is available the result says why: tell the member, never claim an image was made.",
    parameters: {
      type: "object",
      properties: {
        prompt: { type: "string", maxLength: IMAGE_PROMPT_MAX, description: "What the image should show." },
        size: { type: "string", enum: [...IMAGE_SIZES], description: "Width x height. Default 1024x1024." },
        route: { type: "string", enum: ["local", "remote"], description: "\"remote\" only when the member asked for a provider image." },
        grantId: { type: "string", description: "A write folder grant id, only when the member has several and named one." },
      },
      required: ["prompt"],
      additionalProperties: false,
    },
  },
};

export interface ImageToolDeps {
  options(): Promise<MediaImageOptions>;
  consent(providerId: string, prompt: string): Promise<{ consentId: string }>;
  generate(req: ChatImageRequest): Promise<ChatImageResult>;
  /** L5-WP08n: put the sealed copy on the reply (the turn loop's handler context, L1). Absent when
   *  the turn offers no way to attach. */
  attachMedia?: (media: GeneratedMedia) => void;
}

/** One generated image as reply media: the shape of a sealed chat attachment (L4 `MediaAttachment`,
 *  source `generated`). Every field comes from core's answer. */
export interface GeneratedMedia {
  id: string;
  kind: "image";
  mime: string;
  name: string;
  bytes: number;
  sha256: string;
  blobId: string;
  source: "generated";
}

/** The reply media for a result with a sealed copy, else null. */
export function generatedMedia(img: ChatImageResult): GeneratedMedia | null {
  if (!img.blobId || !img.sha256 || typeof img.bytes !== "number") return null;
  const ext = img.mime === "image/jpeg" ? "jpg" : img.mime === "image/webp" ? "webp" : "png";
  const dims = img.width && img.height ? ` ${img.width}x${img.height}` : "";
  return {
    id: "gen-" + img.blobId,
    kind: "image",
    mime: img.mime,
    name: `Generated image${dims}.${ext}`,
    bytes: img.bytes,
    sha256: img.sha256,
    blobId: img.blobId,
    source: "generated",
  };
}

/** What the model gets back: the chat-image record (no provider text) or the reason. */
export type ImageToolOutput =
  | { ok: true; image: ChatImageResult; shown: string }
  | { ok: false; reason: string };

/** The route to use: the one asked for if it is available, else local. A provider route runs only
 *  when the call named it, because the approval card shows the call's arguments: a member who
 *  approved a call that does not name the remote route never chose to send the prompt to a provider. */
export function pickImageRoute(routes: MediaImageRoute[], requested?: string): { route: MediaImageRoute } | { reason: string } {
  if (requested !== undefined) {
    const r = routes.find((x) => x.id === requested);
    if (!r) return { reason: `There is no "${requested}" image route.` };
    return r.available ? { route: r } : { reason: r.reason ?? `The ${requested} image route is not available.` };
  }
  const local = routes.find((x) => x.id === "local");
  if (local?.available) return { route: local };
  const remote = routes.find((x) => x.id === "remote");
  if (remote?.available) {
    return {
      reason:
        `${local?.reason ?? "There is no local image route."} A provider image (${remote.destination}; ${remote.cost}) ` +
        `is made only when the member asks for one: call again with route "remote" so the approval card shows it.`,
    };
  }
  const why = routes.map((r) => r.reason).filter((s): s is string => !!s);
  return { reason: `No image route is available. ${why.join(" ")}`.trim() };
}

/** Keep only numeric usage counters: a provider-written string never reaches the model. */
export function numericUsage(u: Record<string, unknown> | null | undefined): Record<string, number> | null {
  if (!u || typeof u !== "object") return null;
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(u)) if (typeof v === "number" && Number.isFinite(v) && /^[a-z_]{1,40}$/.test(k)) out[k] = v;
  return Object.keys(out).length ? out : null;
}

const asText = (v: unknown) => (typeof v === "string" ? v : undefined);

/** Run one approved `image_generate` call. */
export async function runImageGenerate(args: unknown, deps: ImageToolDeps): Promise<ImageToolOutput> {
  const a = (args && typeof args === "object" ? args : {}) as Record<string, unknown>;
  const prompt = (asText(a.prompt) ?? "").trim();
  if (!prompt) return { ok: false, reason: "Describe the image first." };
  if (prompt.length > IMAGE_PROMPT_MAX) return { ok: false, reason: `The description is longer than ${IMAGE_PROMPT_MAX} characters.` };
  const size = asText(a.size);
  if (size !== undefined && !(IMAGE_SIZES as readonly string[]).includes(size)) {
    return { ok: false, reason: `The size must be one of ${IMAGE_SIZES.join(", ")}.` };
  }
  const opts = await deps.options();
  const pick = pickImageRoute(opts.image, asText(a.route));
  if ("reason" in pick) return { ok: false, reason: pick.reason };
  const grantId = asText(a.grantId);
  if (grantId !== undefined && !opts.targets.some((t) => t.grantId === grantId)) {
    return { ok: false, reason: "That folder is not granted for writing. Ask the member to grant one in Settings." };
  }
  const req: ChatImageRequest = { prompt, route: pick.route.id, ...(size ? { size } : {}), ...(grantId ? { grantId } : {}) };
  if (pick.route.id === "remote") {
    const provider = opts.settings.remoteProvider ?? "";
    const c = await deps.consent(provider, prompt);
    req.consentId = c.consentId;
  }
  const img = await deps.generate(req);
  const image: ChatImageResult = { ...img, usage: numericUsage(img.usage) };
  // Say "shown" only when the sealed copy was put on the reply.
  const media = generatedMedia(img);
  let notShown: string | null = img.keptError ?? null;
  if (media && deps.attachMedia) {
    try {
      deps.attachMedia(media);
    } catch (e) {
      notShown = e instanceof Error ? e.message : String(e);
    }
  }
  const shown = media && deps.attachMedia && notShown === null
    ? `Shown in the chat. ${img.costLine}`
    : notShown !== null
      ? `Saved in the member's folder; not shown in the chat (${notShown}). ${img.costLine}`
      : `Saved in the member's folder. ${img.costLine}`;
  return { ok: true, image, shown };
}
