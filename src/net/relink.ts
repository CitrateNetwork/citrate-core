// L7-WP03: when a shown pairing link no longer matches this machine's private addresses.
// Pure; the Add a machine sheet asks it after core says the addresses changed.

/** At most this many links are remade for one "Add a machine" round. */
export const MAX_RELINKS = 3;

/** The address part of each `ip:port` / `[v6]:port` hint, in order. */
export function hintIps(hints: readonly string[]): string[] {
  return hints.map((h) => {
    const v6 = /^\[([^\]]+)\]:\d+$/.exec(h);
    if (v6) return v6[1];
    const i = h.lastIndexOf(":");
    return i > 0 ? h.slice(0, i) : h;
  });
}

/** True when the addresses core can offer now differ from the ones the shown link carries. */
export function addressesChanged(privateAddrs: readonly string[], hints: readonly string[]): boolean {
  const shown = new Set(hintIps(hints));
  const now = new Set(privateAddrs);
  if (shown.size !== now.size) return true;
  for (const a of now) if (!shown.has(a)) return true;
  return false;
}
