// =====================================================================
// citrate-core: Groups › Chat: what the relay link means for the composer (0.6.2 L4-WP22a).
//
// The chip in the group list (RelayStatusChip) shows the relay link. A member typing a message is
// looking at the composer, so the composer says, in a sentence, when a message may not go out.
// Nothing here stops a send: a send the relay refuses keeps the member's text and shows the reason.
//
// Data source (Rule 7): bridge.groups.relayStatus(), the comms member daemon's own link state
// (`groups_relay_status`), read every RELAY_POLL_MS while the board is on screen. The states are
// the daemon's: idle, local, connecting, connected, reconnecting, degraded. A read that fails is
// "unknown" and says so; it is never shown as connected.
// =====================================================================
import { useEffect, useState } from "react";
import { bridge } from "../../bridge";

export type RelayLink = "idle" | "local" | "connecting" | "connected" | "reconnecting" | "degraded" | "unknown";

/** The same cadence as the chip. */
export const RELAY_POLL_MS = 5000;

const KNOWN: ReadonlySet<string> = new Set(["idle", "local", "connecting", "connected", "reconnecting", "degraded"]);

/** The line above the composer for each link state; null where there is nothing to say. */
export function relayComposerNote(link: RelayLink | null): string | null {
  switch (link) {
    case "reconnecting":
      return "The relay link dropped and Citrate Core is redialing it. Messages cannot be sent until it is back. Your text stays in the box.";
    case "degraded":
      return "The relay link is down, so messages cannot be sent. Quit and reopen Citrate Core to reconnect. Your text stays in the box.";
    case "unknown":
      return "The relay status could not be read. If a message cannot be sent, your text stays in the box and the reason shows here.";
    default:
      return null;
  }
}

/** The relay link as the daemon reports it, or null before the first read. */
export function useRelayLink(): RelayLink | null {
  const [link, setLink] = useState<RelayLink | null>(null);
  useEffect(() => {
    let on = true;
    const read = async () => {
      try {
        const s = await bridge.groups.relayStatus();
        if (on) setLink(KNOWN.has(s) ? (s as RelayLink) : "unknown");
      } catch {
        if (on) setLink("unknown");
      }
    };
    void read();
    const t = setInterval(() => void read(), RELAY_POLL_MS);
    return () => {
      on = false;
      clearInterval(t);
    };
  }, []);
  return link;
}
