// 0.6.0 L4-WP04 (AR-E5.4): the time on a group message's meta line, and whose clock it is.
//
// Data source (Rule 7): the message's own times as the Tauri groups bridge mapped them from the
// comms-member-daemon Poll answer (`groups_messages` MsgRow): `sentAt` is the sender's send time
// from inside the MLS plaintext (null from an older daemon or sender), `receivedAt` this device's
// receive time, `ts` the sort key. Retained history from before L4-WP04 has only `ts`, which was the
// receipt time (or, for this device's own echoed send, its send time).
import { sendTimeTrust } from "../../bridge/domains";

export interface MessageTimes {
  ts: number;
  sentAt?: number | null;
  receivedAt?: number;
}

export interface TimeLabel {
  /** Shown on the meta line, e.g. "14:31" or "received 14:32". */
  text: string;
  /** The tooltip: whose clock the time comes from. */
  title: string;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const pad = (n: number) => String(n).padStart(2, "0");

/** HH:MM in local time; the date is added when it is not today, and the year when not this year. */
export function clockText(t: number, now: number): string {
  const d = new Date(t);
  const today = new Date(now);
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const sameDay = d.getFullYear() === today.getFullYear() && d.getMonth() === today.getMonth() && d.getDate() === today.getDate();
  if (sameDay) return hm;
  const day = `${MONTHS[d.getMonth()]} ${d.getDate()}`;
  return d.getFullYear() === today.getFullYear() ? `${day}, ${hm}` : `${day}, ${d.getFullYear()}, ${hm}`;
}

const usable = (t: number | null | undefined): t is number => typeof t === "number" && Number.isFinite(t) && t > 0;

/** The meta-line time for a message, or null when it has no usable time (nothing is better than a
 *  wrong time). `mine` is whether this device sent it. */
export function timeLabel(m: MessageTimes, mine: boolean, now: number): TimeLabel | null {
  const received = usable(m.receivedAt) ? m.receivedAt : m.ts;
  if (!usable(received)) return null;
  if (m.sentAt == null && m.receivedAt === undefined) {
    // Retained history from before send times: ts was the receipt time, or this device's own send.
    return mine
      ? { text: clockText(received, now), title: "sent by this device" }
      : { text: `received ${clockText(received, now)}`, title: "received by this device" };
  }
  const trust = sendTimeTrust(m.sentAt, received);
  if (trust === "trusted" && usable(m.sentAt)) {
    return { text: clockText(m.sentAt, now), title: mine ? "sent by this device" : "sent by their device" };
  }
  const rx = `received ${clockText(received, now)}`;
  if (trust === "ahead") return { text: `${rx} · sender clock ahead`, title: "received by this device; the sender's clock is ahead of this device" };
  if (trust === "behind") return { text: `${rx} · sender clock behind`, title: "received by this device; the sender's clock is behind this device" };
  return { text: rx, title: "received by this device" };
}
