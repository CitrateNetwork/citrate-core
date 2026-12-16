// =====================================================================
// 0.6.0 L4-WP18b (planset v060 L4 section 4, AR-E7.1, F-16): media intake in the webview.
//
// Every file the member drops, pastes or picks into a chat becomes a chip: its kind, name and size.
// Nothing is refused for its type. `classifyMedia` reads the first bytes, so the content decides
// the kind over the name or the browser's mime. `intakeFiles` hands each file to the sealed store
// (`media_intake_put`, src-tauri/src/lanes/l4/media_intake.rs) and never rejects: a file that could
// not be kept is still a chip, labelled with the reason, and the message still sends.
//
// Data source (Rule 7): the files come from the OS file picker (`@tauri-apps/plugin-dialog`, by
// path, so Rust reads the file and nothing large crosses the bridge) or from `DataTransfer` on a
// drop or paste (bytes read here). The sha256 and the blob id come back from the store; nothing in
// a chip is computed or guessed here except the kind.
//
// What the model receives is L5's (`buildModelContent`); a chip only says what was kept.
// =====================================================================

/** FROZEN (L4 section 3.1). */
export type MediaKind = "image" | "audio" | "video" | "pdf" | "text" | "code" | "archive" | "other";

/** FROZEN (L4 section 3.1): one file attached to a message. */
export interface MediaAttachment {
  id: string;
  kind: MediaKind;
  mime: string;
  name: string;
  bytes: number;
  sha256: string;
  /** The sealed blob; null only while intake is in flight or when it failed (see intakeError). */
  blobId: string | null;
  /** `generated`: an image Hermes made (L5-WP08n), sealed by core and put on the reply (L1-WP28a). */
  source: "picker" | "drop" | "paste" | "generated";
  /** Set when sealing failed; the chip says so, the message still sends. */
  intakeError?: string;
}

/** The store's answer (Rust `MediaRef`). `byReference` is present only for a file over the limit. */
export interface MediaRef {
  blobId: string;
  sha256: string;
  bytes: number;
  byReference?: boolean;
  /** L4-WP18i: blobs removed to stay under the 5 GB media cap, oldest first (absent when none). */
  evicted?: string[];
}

/** `media_intake_put`'s shape: exactly one of `path` or `bytes`. */
export type MediaPut = (name: string, mime: string, path: string | null, bytes: Uint8Array | null) => Promise<MediaRef>;

/** One file to take in: a picked path, or a dropped or pasted `File`. */
export interface IntakeFile {
  name: string;
  /** The browser's mime ("" when it has none). */
  type: string;
  size: number;
  /** Set for a picked file: Rust reads it, the webview never does. */
  path?: string;
  /** The whole file's bytes (a drop or paste). */
  read: () => Promise<Uint8Array>;
  /** The first bytes, when known without reading the whole file (a picked file). */
  head?: Uint8Array;
}

/** The largest file the store copies (owner answer L4-Q3: 512 MB); mirrors Rust `COPY_LIMIT`. */
export const MEDIA_COPY_LIMIT = 512 * 1024 * 1024;

const KEPT_AS_NAME = "kept as a name only: ";

const at = (head: Uint8Array, offset: number, sig: readonly number[]) =>
  head.length >= offset + sig.length && sig.every((b, i) => head[offset + i] === b);
const ascii = (s: string) => Array.from(s, (c) => c.charCodeAt(0));

/** File signatures, checked in order. Each is the start of the file unless an offset is given. */
const SIGNATURES: { kind: MediaKind; test: (h: Uint8Array) => boolean }[] = [
  { kind: "image", test: (h) => at(h, 0, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) },
  { kind: "image", test: (h) => at(h, 0, [0xff, 0xd8, 0xff]) },
  { kind: "image", test: (h) => at(h, 0, ascii("GIF87a")) || at(h, 0, ascii("GIF89a")) },
  { kind: "image", test: (h) => at(h, 0, ascii("RIFF")) && at(h, 8, ascii("WEBP")) },
  { kind: "audio", test: (h) => at(h, 0, ascii("RIFF")) && at(h, 8, ascii("WAVE")) },
  { kind: "video", test: (h) => at(h, 0, ascii("RIFF")) && at(h, 8, ascii("AVI ")) },
  { kind: "pdf", test: (h) => at(h, 0, ascii("%PDF-")) },
  { kind: "archive", test: (h) => ([[3, 4], [5, 6], [7, 8]] as const).some(([a, b]) => at(h, 0, [0x50, 0x4b, a, b])) },
  { kind: "archive", test: (h) => at(h, 0, [0x1f, 0x8b]) },
  { kind: "archive", test: (h) => at(h, 0, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) },
  { kind: "archive", test: (h) => at(h, 0, ascii("Rar!")) },
  { kind: "archive", test: (h) => at(h, 257, ascii("ustar")) },
  { kind: "audio", test: (h) => at(h, 0, ascii("OggS")) || at(h, 0, ascii("fLaC")) || at(h, 0, ascii("ID3")) },
  { kind: "audio", test: (h) => at(h, 4, ascii("ftypM4A ")) },
  { kind: "image", test: (h) => ["heic", "heix", "mif1", "avif"].some((b) => at(h, 4, ascii(`ftyp${b}`))) },
  { kind: "video", test: (h) => at(h, 4, ascii("ftyp")) },
  { kind: "video", test: (h) => at(h, 0, [0x1a, 0x45, 0xdf, 0xa3]) },
];

const MIME_ARCHIVES = new Set([
  "application/zip",
  "application/gzip",
  "application/x-gzip",
  "application/x-tar",
  "application/x-7z-compressed",
  "application/vnd.rar",
  "application/x-rar-compressed",
]);

const EXT_KIND: Record<string, MediaKind> = {};
const extKinds: [MediaKind, string][] = [
  ["image", "png jpg jpeg gif webp heic heif avif bmp svg tif tiff"],
  ["audio", "wav mp3 m4a aac ogg oga opus flac"],
  ["video", "mp4 m4v mov webm mkv avi"],
  ["pdf", "pdf"],
  ["archive", "zip gz tgz tar 7z rar bz2 xz"],
  ["text", "txt md markdown rst csv tsv log"],
  [
    "code",
    "sol rs ts tsx js jsx mjs cjs py go c h cc cpp hpp java kt swift rb php sh bash zsh sql toml yaml yml json jsonc html css scss vy move cairo",
  ],
];
for (const [kind, list] of extKinds) for (const ext of list.split(" ")) EXT_KIND[ext] = kind;

/** The kind of a file: its signature first, then a media mime, then its extension, then a text
 *  mime; anything else is "other" (kept, never rejected). Never throws. */
export function classifyMedia(name: string, mime: string, head: Uint8Array): MediaKind {
  const sig = SIGNATURES.find((s) => s.test(head));
  if (sig) return sig.kind;
  const m = mime.trim().toLowerCase();
  const major = m.split("/")[0];
  if (major === "image" || major === "audio" || major === "video") return major;
  if (m === "application/pdf") return "pdf";
  if (MIME_ARCHIVES.has(m)) return "archive";
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  const byExt = EXT_KIND[ext];
  if (byExt) return byExt;
  if (major === "text") return "text";
  return "other";
}

/** A chip id (local to this device, never a secret). */
function newId(): string {
  const c = globalThis.crypto as Crypto | undefined;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return "m-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 10);
}

const reason = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : "it could not be kept");

/** Take in every file, in order. Never rejects: a file that could not be kept is a chip with
 *  `intakeError` and `blobId: null`. */
export async function intakeFiles(files: IntakeFile[], source: MediaAttachment["source"], put: MediaPut): Promise<MediaAttachment[]> {
  const out: MediaAttachment[] = [];
  for (const f of files) {
    const base = { id: newId(), mime: f.type, name: f.name, bytes: f.size, source };
    let head = f.head ?? new Uint8Array();
    try {
      let ref: MediaRef;
      if (f.path) {
        ref = await put(f.name, f.type, f.path, null);
      } else if (f.size > MEDIA_COPY_LIMIT) {
        const mb = MEDIA_COPY_LIMIT / (1024 * 1024);
        throw new Error(`larger than the ${mb} MB copy limit for a drop or paste; use Add files to keep it by reference`);
      } else {
        const b = await f.read();
        head = b.subarray(0, 512);
        ref = await put(f.name, f.type, null, b);
      }
      out.push({ ...base, kind: classifyMedia(f.name, f.type, head), bytes: ref.bytes, sha256: ref.sha256, blobId: ref.blobId });
    } catch (e) {
      out.push({ ...base, kind: classifyMedia(f.name, f.type, head), sha256: "", blobId: null, intakeError: KEPT_AS_NAME + reason(e) });
    }
  }
  return out;
}

/** The store kept this file by reference (its path and sha256, no copy): it is over the copy
 *  limit, which only a picked file can be. The chip says so. */
export function keptByReference(a: MediaAttachment): boolean {
  return a.blobId !== null && a.bytes > MEDIA_COPY_LIMIT;
}
