// =====================================================================
// citrate-core — what a media chip says (0.6.0 L4-WP19, AR-E7.1, F-16).
//
// For one attachment and the model a turn used: "sent" only when that model reads the kind and L5
// reports it was really sent; "described" when only a description went (L5's buildModelContent);
// "kept" with the reason otherwise; "capabilities not reported" when the registry does not know
// (null), never "not supported". Before a send, a capable model reads "will be sent".
//
// Data source (Rule 7): L5's capability registry for the model (`capabilitiesFor`, ModelCapabilities,
// lane L5 E7.2) and what L5 reports it sent; the attachment from the sealed intake (WP18).
// `CapsView` is the part of L5's ModelCapabilities this reads, so L4 never redefines L5's type.
// =====================================================================
import type { MediaAttachment } from "./mediaIntake";

export interface CapsView {
  text: boolean | null;
  vision: boolean | null;
  audioIn: boolean | null;
  video: boolean | null;
  pdf: boolean | null;
}

export type FitOutcome = "pending" | "sent" | "described" | "kept";
export interface MediaFit {
  outcome: FitOutcome;
  label: string;
}

/** What went to the model for this attachment, as L5 reports it; absent before the send. */
export type SentAs = "sent" | "described" | null | undefined;

const NEEDS: Partial<Record<MediaAttachment["kind"], { cap: keyof CapsView; cannot: string; as?: string }>> = {
  image: { cap: "vision", cannot: "cannot see images" },
  audio: { cap: "audioIn", cannot: "cannot hear audio" },
  video: { cap: "video", cannot: "cannot watch video" },
  pdf: { cap: "pdf", cannot: "cannot read PDFs" },
  text: { cap: "text", cannot: "cannot read text", as: " as text" },
  code: { cap: "text", cannot: "cannot read text", as: " as text" },
};

const KIND_WORD: Record<MediaAttachment["kind"], string> = {
  image: "an image",
  audio: "an audio file",
  video: "a video",
  pdf: "a PDF",
  text: "a text file",
  code: "a code file",
  archive: "an archive",
  other: "a file",
};

function sizeWords(n: number): string {
  if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(1)} GB`;
  if (n >= 1000 * 1000) return `${(n / (1000 * 1000)).toFixed(1)} MB`;
  if (n >= 1000) return `${Math.round(n / 1000)} KB`;
  return `${n} bytes`;
}

/** L4-WP18f, until L5's buildModelContent sends files (L4 section 3.2 fallback): what the model is
 *  told about a message's media, one line per item, in front of the member's words. The file stays
 *  on this device; its chip then reads "described" (mediaFit with sentAs "described"). A name is
 *  one line with no brackets, at most 120 characters; no path or blob id is ever included. */
export function mediaPreamble(items: readonly MediaAttachment[] | undefined): string {
  if (!items?.length) return "";
  return items
    .map((a) => {
      const name = a.name.replace(/[\r\n\[\]]+/g, " ").trim().slice(0, 120) || "unnamed";
      return `[Attached: ${KIND_WORD[a.kind] ?? "a file"} named ${name}, ${sizeWords(a.bytes)}, kept on this device; only this line was sent to the model.]\n`;
    })
    .join("");
}

export function mediaFit(a: MediaAttachment, model: string, caps: CapsView | null, sentAs?: SentAs): MediaFit {
  if (a.intakeError) return { outcome: "kept", label: a.intakeError };
  const need = NEEDS[a.kind];
  if (!need) return { outcome: "kept", label: "kept on this device, not sent to a model" };
  if (sentAs === "described") return { outcome: "described", label: `described to ${model}, not sent` };
  const can = caps ? caps[need.cap] : null;
  if (can === null) return { outcome: "kept", label: `kept, capabilities not reported for ${model}` };
  if (!can) return { outcome: "kept", label: `kept, ${model} ${need.cannot}` };
  if (sentAs === "sent") return { outcome: "sent", label: `sent to ${model}${need.as ?? ""}` };
  return { outcome: "pending", label: `will be sent to ${model}${need.as ?? ""}` };
}
