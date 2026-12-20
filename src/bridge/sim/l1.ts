// L1 bridge impl, SIM (web/dev): `bridge.acp` in the browser preview (src/bridge/lanes/l1.ts).
// The preview has no backend for L1, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { AcpDomain } from "../lanes/l1";
import type { SimHost } from "./index";
import { Unavailable } from "../types";

const WHY = "agent homes live in the desktop app's data folder";

export function simAcp(_host: SimHost): AcpDomain {
  const no = (op: string) => async (): Promise<never> => {
    throw new Unavailable("acp", op, WHY);
  };
  return {
    authStatus: no("authStatus"),
    signOut: no("signOut"),
    removeAgent: no("removeAgent"),
    // #691: no sidecar in the preview, so no running turn to steer (the chat sends it next).
    sessionSteer: no("sessionSteer"),
    sessionOpenBranch: no("sessionOpenBranch"),
    // L1-WP21c: the preview has no home folder or grant document, so no workspace to report.
    workspaceStatus: no("workspaceStatus"),
    workspaceGrant: no("workspaceGrant"),
    // L1-WP17b: the preview runs no local model server, so it has no serving window.
    servingWindow: no("servingWindow"),
    // L1-WP20c: avatar files live in the desktop app's data folder; the preview keeps none.
    avatarSave: no("avatarSave"),
    avatarRead: no("avatarRead"),
    // L1-WP09: the preview has no ACP host and no agent binaries, so no harness runs and no session
    // starts; the chat keeps its other providers.
    runtimesList: no("runtimesList"),
    sessionNew: no("sessionNew"),
    sessionPrompt: no("sessionPrompt"),
    sessionCancel: no("sessionCancel"),
    sessionEvents: no("sessionEvents"),
    sessionClose: no("sessionClose"),
    permissionDecide: no("permissionDecide"),
    // L1-WP26a: the preview has no gateway and no connector tokens, so no card opens and no
    // connector tool runs.
    permissionCards: async () => [],
    // No Hermes sidecar runs in the preview, so no Hermes card can wait.
    hermesWaiting: async () => [],
    onApprovalRequested: async () => () => {},
    connectorTools: no("connectorTools"),
    connectorCall: no("connectorCall"),
    // No core in the browser preview: no connector is served, so there is no switch to show.
    connectorReads: async () => [],
    setConnectorRead: no("setConnectorRead"),
    sessionToolResult: no("sessionToolResult"),
  };
}
