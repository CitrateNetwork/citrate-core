// L6 launch hooks (planset v060, L0-WP07g). L6 owns this file (.agentile/v60-ownership.map); no other
// lane edits it. A hook runs once at launch, right after syncHermesTerminal:
//   import { onLaunch } from "./registry";
//   onLaunch("L6", async (store) => { ... });
// It may be async. This lane's hooks run in order; other lanes' run alongside and never wait on
// them. A throw, or a hook still pending after 30 s, is reported with the lane (devtools log, so
// keep secrets out of thrown messages). Register only under "L6". No hooks yet.
export {};
