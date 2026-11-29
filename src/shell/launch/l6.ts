// L6 launch hooks (planset v060, L0-WP07g). L6 owns this file (.agentile/v60-ownership.map); no other
// lane edits it. A hook runs once at launch, right after syncHermesTerminal:
//   import { onLaunch } from "./registry";
//   onLaunch("L6", async (store) => { ... });
// It may be async; a throw is reported with its lane and never stops other lanes. No hooks yet.
export {};
