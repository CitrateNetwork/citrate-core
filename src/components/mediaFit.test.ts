// L4-WP19 (AR-E7.1, F-16): what a chip says about each attachment and the model the turn used.
// "sent" only when the model can read that kind and it was really sent; "described" when only a
// description went; "kept" with the reason otherwise; "capabilities not reported" when L5's
// registry does not know (null), never "not supported".
import { describe, expect, it } from "vitest";
import { mediaFit, type CapsView } from "./mediaFit";
import type { MediaAttachment, MediaKind } from "./mediaIntake";

const att = (kind: MediaKind, name = "file"): MediaAttachment => ({ id: "m1", kind, mime: "", name, bytes: 10, sha256: "", blobId: "b1", source: "picker" });
const caps = (over: Partial<CapsView> = {}): CapsView => ({ text: true, vision: null, audioIn: null, video: null, pdf: null, ...over });
const M = "Qwen 7B";

describe("L4-WP19: mediaFit", () => {
  it("vision_true_image_sent", () => {
    expect(mediaFit(att("image", "a.png"), M, caps({ vision: true }), "sent")).toEqual({ outcome: "sent", label: "sent to Qwen 7B" });
  });

  it("vision_false_image_kept_labelled", () => {
    expect(mediaFit(att("image"), M, caps({ vision: false }))).toEqual({ outcome: "kept", label: "kept, Qwen 7B cannot see images" });
    expect(mediaFit(att("audio"), M, caps({ audioIn: false }))).toEqual({ outcome: "kept", label: "kept, Qwen 7B cannot hear audio" });
    expect(mediaFit(att("video"), M, caps({ video: false })).label).toBe("kept, Qwen 7B cannot watch video");
    expect(mediaFit(att("pdf"), M, caps({ pdf: false })).label).toBe("kept, Qwen 7B cannot read PDFs");
  });

  it("null_capability_reads_not_reported", () => {
    expect(mediaFit(att("image"), M, caps({ vision: null }))).toEqual({ outcome: "kept", label: "kept, capabilities not reported for Qwen 7B" });
    expect(mediaFit(att("audio"), M, null).label).toBe("kept, capabilities not reported for Qwen 7B");
    for (const k of ["image", "audio", "video", "pdf"] as MediaKind[]) {
      expect(mediaFit(att(k), M, null).label).not.toMatch(/not supported|cannot/);
    }
  });

  it("other_kind_always_kept_labelled", () => {
    for (const k of ["archive", "other"] as MediaKind[]) {
      const all = caps({ vision: true, audioIn: true, video: true, pdf: true });
      expect(mediaFit(att(k), M, all, "sent")).toEqual({ outcome: "kept", label: "kept on this device, not sent to a model" });
    }
    // A failed intake says so whatever the model can do.
    const failed = { ...att("image"), blobId: null, intakeError: "kept as a name only: disk full" };
    expect(mediaFit(failed, M, caps({ vision: true }), "sent")).toEqual({ outcome: "kept", label: "kept as a name only: disk full" });
  });

  it("fit_uses_what_was_sent_not_what_was_hoped", () => {
    // The model can see, but L5 reports it sent a description: the chip says what happened.
    expect(mediaFit(att("image"), M, caps({ vision: true }), "described")).toEqual({ outcome: "described", label: "described to Qwen 7B, not sent" });
    // Before the send, a capable model reads as "will be sent"; nothing claims "sent" yet.
    expect(mediaFit(att("image"), M, caps({ vision: true }))).toEqual({ outcome: "pending", label: "will be sent to Qwen 7B" });
    // Text and code go as text when the model reads text.
    expect(mediaFit(att("code", "a.ts"), M, caps(), "sent")).toEqual({ outcome: "sent", label: "sent to Qwen 7B as text" });
  });
});
