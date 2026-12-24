/** The longest link the app passes on (Rust refuses longer ones too). */
export const MAX_INVITE_LINK = 2048;

// A shorter, reversible spelling of a complete native link. No shortener service,
// lookup, or token truncation. Only canonical links carrying the hybrid key digest
// can be packed. Rust remains the validator for both preview and submission.
const COMPACT = "citrate://invite?c=";
const FULL = /^citrate:\/\/invite\?g=([a-f0-9]{64})&t=([\w-]{43})&k=(0[23][a-f0-9]{64})&e=(\d{1,20})(?:&n=([0-9a-f]+))?(?:&by=([0-9a-f]+))?&x=([a-f0-9]{64})$/;

function packHex(hex = ""): string {
  const bytes = hex.replace(/../g, pair => String.fromCharCode(parseInt(pair, 16)));
  return btoa(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function unpackHex(value: string): string {
  const bytes = atob(value.replace(/-/g, "+").replace(/_/g, "/"));
  return Array.from(bytes, c => c.charCodeAt(0).toString(16).padStart(2, "0")).join("");
}

export function compactInvite(link: string): string {
  if (link.length > MAX_INVITE_LINK) return link;
  const match = FULL.exec(link);
  if (!match || match[0] !== link) return link;
  const [, group, token, key, expires, name = "", inviter = "", digest] = match;
  if (name.length % 2 || inviter.length % 2) return link;
  return COMPACT + [packHex(group), token, packHex(key), expires, packHex(name), packHex(inviter), packHex(digest)].join(".");
}

export function nativeInvite(link: string): string {
  if (!link.startsWith(COMPACT)) return link;
  const malformed = new Error("That invite is incomplete. Ask for a fresh link.");
  if (link.length > MAX_INVITE_LINK) throw malformed;
  const fields = link.slice(COMPACT.length).split(".");
  if (fields.length !== 7 || !fields.every(part => /^[\w-]*$/.test(part))) throw malformed;
  const [group, token, key, expires, name, inviter, digest] = fields;
  try {
    const full = "citrate://invite?g=" + unpackHex(group) + "&t=" + token + "&k=" + unpackHex(key) + "&e=" + expires +
      (name ? "&n=" + unpackHex(name) : "") + (inviter ? "&by=" + unpackHex(inviter) : "") + "&x=" + unpackHex(digest);
    // Reject noncanonical encodings and any loss of group, key material or metadata.
    if (compactInvite(full) === link) return full;
  } catch {
    // Never include the link or a decoder's input in diagnostics.
  }
  throw malformed;
}
