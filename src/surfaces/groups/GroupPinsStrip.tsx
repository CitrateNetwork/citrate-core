// =====================================================================
// citrate-core: Groups pinned strip (0.6.0 L4-WP10, AR-E5.5, F-14).
//
// Under the thread head: "Pinned by admins · n of 3", each pin with its text, who wrote it and who
// pinned it ("Maya (admin)"), and the line saying pins reach later joiners. A pin whose message this
// device does not have says whose snapshot quoted it, and a pinner named only in someone else's
// snapshot says who listed it. With the list full,
// pinning another asks which pin it replaces. Unpin and replace are offered only to an owner or
// admin; what is shown comes from groupPins.ts (current roles, at most 3).
//
// Data source (Rule 7): applyPins over the group's retained history and roster (shell/slices/groups).
// =====================================================================
import { MAX_PINS, type PinRecord } from "./groupPins";

export const PINS_NOTICE = "Pinned messages are shown to everyone who joins later.";

const short = (t: string, n = 60): string => ([...t].length > n ? [...t].slice(0, n - 1).join("") + "…" : t);

export function GroupPinsStrip(props: {
  pins: PinRecord[];
  /** The pinner's label with their current role, e.g. "Maya (admin)". */
  pinnerOf: (address: string) => string;
  nameOf: (address: string) => string;
  canEdit: boolean;
  /** The message waiting for a free place (the list is full), or null. */
  replacing: string | null;
  onUnpin: (ref: string) => void;
  onReplace: (ref: string) => void;
  onCancelReplace: () => void;
}) {
  const { pins } = props;
  if (pins.length === 0) return null;
  return (
    <section className="grp-pins" aria-label="Pinned messages" data-testid="group-pins">
      <span className="eyebrow">
        Pinned by admins · {pins.length} of {MAX_PINS}
      </span>
      <ul className="grp-pins-list">
        {pins.map((p) => (
          <li key={p.ref} className="grp-pin">
            <span className="grp-pin-text">{p.text ? short(p.text, 140) : "A message this device has not received"}</span>
            <span className="grp-faint">
              {p.author ? `by ${props.nameOf(p.author)} · ` : ""}pinned by {props.pinnerOf(p.pinnedBy)}
              {p.pinnerListedBy ? `, as listed by ${props.pinnerOf(p.pinnerListedBy)}` : ""}
              {p.quotedBy ? ` · as quoted by ${props.pinnerOf(p.quotedBy)}, not checked on this device` : ""}
            </span>
            {props.canEdit && !props.replacing && (
              <button className="btn btn-ghost btn-sm" aria-label={`Unpin "${short(p.text || p.ref, 40)}"`} onClick={() => props.onUnpin(p.ref)}>
                Unpin
              </button>
            )}
          </li>
        ))}
      </ul>
      {props.canEdit && props.replacing && (
        <div className="grp-inline" role="group" aria-label="Choose the pin to replace" data-testid="pin-replace">
          <span className="grp-note">Which pin should this replace?</span>
          {pins.map((p) => (
            <button key={p.ref} className="btn btn-sm" onClick={() => props.onReplace(p.ref)}>
              Replace "{short(p.text || p.ref, 40)}"
            </button>
          ))}
          <button className="btn btn-ghost btn-sm" onClick={props.onCancelReplace}>
            Cancel
          </button>
        </div>
      )}
      <span className="grp-faint">{PINS_NOTICE}</span>
    </section>
  );
}
