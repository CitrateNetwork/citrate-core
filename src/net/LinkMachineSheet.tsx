// L7-WP08 part g (AR-E9.1, F-21; WP08 step 3): "Link a machine", the first sheet behind Node >
// Machines' "Add a machine". It asks how the member's machines reach each other (`ConnectChoice`)
// and guides that link's next step; its "Make a pairing link" hands over to the existing Add a
// machine sheet, which makes the link and QR. Data source (Rule 7): core `net_status` and
// `net_choose_link` through `ConnectChoice`; this sheet adds no reading of its own.
// A real modal like Add a machine: focus starts on Close and Escape closes it.
import type { NetDomain } from "../bridge/lanes/l7";
import { ModalDialog } from "../shell/ModalDialog";
import { ConnectChoice } from "./ConnectChoice";

export interface LinkMachineSheetProps {
  net: Pick<NetDomain, "status" | "chooseLink">;
  /** Open the Add a machine sheet (this sheet closes first). */
  onPair: () => void;
  onClose: () => void;
}

export function LinkMachineSheet({ net, onPair, onClose }: LinkMachineSheetProps) {
  return (
    <ModalDialog
      labelledBy="link-machine-h"
      onEscape={onClose}
      focusKey="link"
      register="charter"
      zIndex={60}
      panelStyle={{ background: "var(--srf-1)", color: "var(--tx-1)", border: "1px solid var(--line-1)", borderRadius: "var(--r-2)", width: "min(640px, 100%)", maxHeight: "90vh", overflow: "auto", padding: "18px 20px", display: "flex", flexDirection: "column", gap: 14 }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
        <h2 id="link-machine-h" style={{ margin: 0, fontSize: 18, fontWeight: 500 }}>Link a machine</h2>
        <span style={{ flex: 1 }} />
        <button type="button" className="btn btn-ghost btn-sm" data-autofocus onClick={onClose}>Close</button>
      </div>
      <ConnectChoice net={net} onPair={onPair} />
    </ModalDialog>
  );
}
