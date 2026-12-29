// Local user-selected raster only. Never request a remote thumbnail or retain a filename,
// EXIF data or the original bytes. Reject excessive dimensions before allocating a bitmap.
import { checkAvatarFile, MAX_AVATAR_BYTES } from "../agent/agentProfile";

export const MAX_SNAPSHOT = 230_000;
const JPEG_PREFIX = "data:image/jpeg;base64,";
const fits = (w: number, h: number, max: number) => w > 0 && h > 0 && w <= max && h <= max;

export function rasterFits(bytes: Uint8Array, mime: string, max = 4096): boolean {
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const marker = (at: number, text: string) => [...text].every((c, i) => bytes[at + i] === c.charCodeAt(0));
  if (mime === "image/png") {
    return bytes.length >= 33 && marker(12, "IHDR") && fits(v.getUint32(16), v.getUint32(20), max);
  }
  if (mime === "image/webp" && bytes.length >= 30) {
    if (marker(12, "VP8X")) {
      const le24 = (i: number) => v.getUint16(i, true) + bytes[i + 2] * 65536;
      return !(bytes[20] & 2) && fits(le24(24) + 1, le24(27) + 1, max);
    }
    if (marker(12, "VP8L") && bytes[20] === 47) {
      const n = v.getUint32(21, true);
      return fits((n & 16383) + 1, ((n >>> 14) & 16383) + 1, max);
    }
    return marker(12, "VP8 ") && marker(23, "\x9d\x01\x2a") &&
      fits(v.getUint16(26, true) & 16383, v.getUint16(28, true) & 16383, max);
  }
  if (mime !== "image/jpeg" || bytes[0] !== 255 || bytes[1] !== 216) return false;
  for (let i = 2; i + 9 < bytes.length && bytes[i] === 255;) {
    while (bytes[i] === 255) i++;
    if (i + 9 > bytes.length) return false;
    const tag = bytes[i++];
    const len = v.getUint16(i);
    if (tag === 218 || tag === 217 || len < 2 || i + len > bytes.length) return false;
    if ([192,193,194].includes(tag)) return len >= 8 && fits(v.getUint16(i + 5), v.getUint16(i + 3), max);
    i += len;
  }
  return false;
}

export function validPhoto(data: unknown): data is string {
  if (typeof data !== "string" || data.length > MAX_SNAPSHOT || !data.startsWith(JPEG_PREFIX)) return false;
  const base64 = data.slice(JPEG_PREFIX.length);
  if (!/^[a-zA-Z0-9+/]+={0,2}$/.test(base64)) return false;
  try {
    const bytes = Uint8Array.from(atob(base64), c => c.charCodeAt(0));
    return rasterFits(bytes, "image/jpeg", 960);
  } catch { return false; }
}

export async function timelinePhoto(file: File): Promise<string> {
  if (!file.size || file.size > MAX_AVATAR_BYTES) throw new Error("size");
  const bytes = new Uint8Array(await file.arrayBuffer());
  const result = checkAvatarFile(bytes);
  if (!result.ok || (file.type && file.type !== result.type) || !rasterFits(bytes, result.type)) throw new Error("type");
  const bitmap = await createImageBitmap(new Blob([bytes], { type: result.type }));
  try {
    if (!fits(bitmap.width, bitmap.height, 4096)) throw new Error("size");
    const canvas = document.createElement("canvas");
    for (const side of [960, 640, 400]) {
      const scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const ctx = canvas.getContext("2d");
      if (!ctx) throw new Error("canvas");
      ctx.fillStyle = "#fff";
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL("image/jpeg", .8);
      if (validPhoto(data)) return data;
    }
    throw new Error("encode");
  } finally { bitmap.close(); }
}
