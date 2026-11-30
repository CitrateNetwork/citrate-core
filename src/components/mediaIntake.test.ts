// 0.6.0 L4-WP18b (planset v060 L4 section 4, AR-E7.1, F-16): media intake in the webview. Red first:
// these were written before mediaIntake.ts and fail without it.
import { describe, it, expect } from "vitest";
import { classifyMedia, intakeFiles, keptByReference, MEDIA_COPY_LIMIT, type IntakeFile, type MediaPut } from "./mediaIntake";

const bytes = (...b: number[]) => new Uint8Array(b);
const ascii = (s: string) => new TextEncoder().encode(s);
const cat = (...parts: Uint8Array[]) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let i = 0;
  for (const p of parts) {
    out.set(p, i);
    i += p.length;
  }
  return out;
};

const PNG = bytes(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13);
const WAV = cat(ascii("RIFF"), bytes(0x24, 0, 0, 0), ascii("WAVEfmt "));
const MP4 = cat(bytes(0, 0, 0, 0x20), ascii("ftypisom"), bytes(0, 0, 2, 0));
const PDF = ascii("%PDF-1.7\n");
const ZIP = bytes(0x50, 0x4b, 0x03, 0x04, 0x14, 0, 0, 0);

function file(name: string, type: string, content: Uint8Array, path?: string): IntakeFile {
  return { name, type, size: content.length, path, read: async () => content };
}

/** A put that answers like media_intake_put, recording what it was given. */
function recordingPut() {
  const calls: { name: string; mime: string; path: string | null; bytes: Uint8Array | null }[] = [];
  const put: MediaPut = async (name, mime, path, b) => {
    calls.push({ name, mime, path, bytes: b });
    return { blobId: "0123456789abcdef0123456789abcdef", sha256: "ab".repeat(32), bytes: b?.length ?? 1 };
  };
  return { calls, put };
}

describe("L4-WP18b classifyMedia", () => {
  it("classify_by_magic_bytes_over_extension", () => {
    // The content decides, whatever the name or the browser's mime says.
    expect(classifyMedia("notes.txt", "text/plain", PNG)).toBe("image");
    expect(classifyMedia("song.mp4", "video/mp4", WAV)).toBe("audio");
    expect(classifyMedia("clip.wav", "", MP4)).toBe("video");
    expect(classifyMedia("scan.png", "image/png", PDF)).toBe("pdf");
    expect(classifyMedia("bundle.pdf", "", ZIP)).toBe("archive");
    // And with honest names.
    expect(classifyMedia("a.png", "image/png", PNG)).toBe("image");
    expect(classifyMedia("a.wav", "audio/wav", WAV)).toBe("audio");
    expect(classifyMedia("a.mp4", "video/mp4", MP4)).toBe("video");
    expect(classifyMedia("a.pdf", "application/pdf", PDF)).toBe("pdf");
    expect(classifyMedia("a.zip", "application/zip", ZIP)).toBe("archive");
  });

  it("falls back to the mime, then the extension, when the content has no signature", () => {
    const plain = ascii("pragma solidity ^0.8.24;\ncontract Orchard {}\n");
    expect(classifyMedia("Orchard.sol", "", plain)).toBe("code");
    expect(classifyMedia("main.rs", "", plain)).toBe("code");
    expect(classifyMedia("README.md", "", plain)).toBe("text");
    expect(classifyMedia("data", "text/csv", plain)).toBe("text");
    expect(classifyMedia("voice", "audio/ogg", bytes(1, 2, 3))).toBe("audio");
  });

  it("unknown_is_other_never_rejected", () => {
    expect(classifyMedia("no-extension", "", bytes(1, 2, 3, 4))).toBe("other");
    expect(classifyMedia("", "", new Uint8Array())).toBe("other");
    expect(classifyMedia("weird.xyz", "application/x-unknown", bytes(0xde, 0xad))).toBe("other");
    // A truncated signature is not a match, and never throws.
    expect(classifyMedia("a.png", "", bytes(0x89, 0x50))).toBe("image");
    expect(classifyMedia("a.bin", "", bytes(0x89, 0x50))).toBe("other");
  });
});

describe("L4-WP18b intakeFiles", () => {
  it("paste_image_creates_chip", async () => {
    const { calls, put } = recordingPut();
    const [chip, ...rest] = await intakeFiles([file("image.png", "image/png", PNG)], "paste", put);
    expect(rest).toHaveLength(0);
    expect(chip.kind).toBe("image");
    expect(chip.source).toBe("paste");
    expect(chip.name).toBe("image.png");
    expect(chip.blobId).toBe("0123456789abcdef0123456789abcdef");
    expect(chip.sha256).toBe("ab".repeat(32));
    expect(chip.intakeError).toBeUndefined();
    // A paste has no path: its bytes are sealed.
    expect(calls[0].path).toBeNull();
    expect(calls[0].bytes).toEqual(PNG);
  });

  it("drop_many_files_creates_many_chips", async () => {
    const { calls, put } = recordingPut();
    const dropped = [
      file("a.png", "image/png", PNG),
      file("b.wav", "audio/wav", WAV),
      file("c.mp4", "video/mp4", MP4),
      file("d.pdf", "application/pdf", PDF),
      file("e.sol", "", ascii("contract E {}")),
      file("f.zip", "application/zip", ZIP),
      file("noext", "", bytes(9, 9, 9)),
    ];
    const chips = await intakeFiles(dropped, "drop", put);
    expect(chips.map((c) => c.kind)).toEqual(["image", "audio", "video", "pdf", "code", "archive", "other"]);
    expect(chips.every((c) => c.source === "drop" && !c.intakeError)).toBe(true);
    expect(new Set(chips.map((c) => c.id)).size).toBe(chips.length);
    expect(calls).toHaveLength(dropped.length);
  });

  it("a picked file goes by path, so Rust reads it and nothing large crosses the bridge", async () => {
    const { calls, put } = recordingPut();
    const picked: IntakeFile = {
      name: "talk.mp4",
      type: "",
      size: MEDIA_COPY_LIMIT + 1,
      path: "/Users/m/Movies/talk.mp4",
      read: async () => {
        throw new Error("a picked file is never read in the webview");
      },
      head: MP4,
    };
    const [chip] = await intakeFiles([picked], "picker", put);
    expect(chip.kind).toBe("video");
    expect(calls[0]).toMatchObject({ path: "/Users/m/Movies/talk.mp4", bytes: null });
  });

  it("a picked file over the copy limit reads as kept by reference; a copy and a failure do not", async () => {
    const big: MediaPut = async () => ({ blobId: "0123456789abcdef0123456789abcdef", sha256: "cd".repeat(32), bytes: MEDIA_COPY_LIMIT + 1, byReference: true });
    const picked: IntakeFile = { name: "talk.mp4", type: "video/mp4", size: MEDIA_COPY_LIMIT + 1, path: "/m/talk.mp4", read: async () => new Uint8Array() };
    const [ref] = await intakeFiles([picked], "picker", big);
    expect(keptByReference(ref)).toBe(true);
    const { put } = recordingPut();
    const [copy] = await intakeFiles([file("a.png", "image/png", PNG)], "drop", put);
    expect(keptByReference(copy)).toBe(false);
    const [failed] = await intakeFiles([{ ...picked, path: undefined }], "paste", put);
    expect(keptByReference(failed)).toBe(false);
  });

  it("intake_error_labels_chip_and_send_proceeds", async () => {
    const failing: MediaPut = async () => {
      throw "could not be saved on this device (disk full)";
    };
    const chips = await intakeFiles([file("a.png", "image/png", PNG), file("b.txt", "", ascii("hi"))], "drop", failing);
    // Intake never rejects: every file is still a chip, labelled, and the message can send.
    expect(chips).toHaveLength(2);
    expect(chips[0].kind).toBe("image");
    expect(chips[0].blobId).toBeNull();
    expect(chips[0].intakeError).toBe("kept as a name only: could not be saved on this device (disk full)");
  });

  it("a paste over the copy limit is kept as a name with the reason, never sent to Rust", async () => {
    const { calls, put } = recordingPut();
    const huge: IntakeFile = {
      name: "huge.mov",
      type: "video/quicktime",
      size: MEDIA_COPY_LIMIT + 1,
      read: async () => {
        throw new Error("never read");
      },
    };
    const [chip] = await intakeFiles([huge], "paste", put);
    expect(calls).toHaveLength(0);
    expect(chip.kind).toBe("video");
    expect(chip.intakeError).toMatch(/^kept as a name only: .*Add files/);
  });

  it("the copy limit matches the store's (owner answer L4-Q3, 512 MB)", () => {
    expect(MEDIA_COPY_LIMIT).toBe(512 * 1024 * 1024);
  });
});
