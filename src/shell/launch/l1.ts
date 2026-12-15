// L1 launch hooks (planset v060, L0-WP07g). L1 owns this file (.agentile/v60-ownership.map); no other
// lane edits it. A hook runs once at launch, right after syncHermesTerminal:
//   import { onLaunch } from "./registry";
//   onLaunch("L1", async (store) => { ... });
// It may be async. This lane's hooks run in order; other lanes' run alongside and never wait on
// them. A throw, or a hook still pending after 30 s, is reported with the lane (devtools log, so
// keep secrets out of thrown messages). Register only under "L1".
import { onLaunch } from "./registry";
import { BRIDGE_MODE } from "../../bridge/mode";
import { bridge } from "../../bridge";
import { gatewayCardWatcher } from "../actions/l1/gatewayCards";
import { agentSlice, startRuntime } from "../slices/agent";
import { autostartHermes, whenHermesStartsSettle } from "../slices/agentRuntimeIntent";

// L1-WP08 (D1): Hermes starts by itself at launch unless the member stopped it. The tries and
// their backoff can take longer than the 30 s hook budget, so the hook starts them and returns.
onLaunch("L1", (store) => {
  if (BRIDGE_MODE !== "tauri") return;
  void autostartHermes({
    settled: whenHermesStartsSettle,
    start: () => startRuntime("hermes"),
    running: () => agentSlice.get().attached.some((r) => r.id === "hermes" && r.state === "running"),
    starting: () => agentSlice.get().busy || agentSlice.get().attached.some((r) => r.id === "hermes" && r.state === "starting"),
    wait: (ms) => new Promise((r) => setTimeout(r, ms)),
    notify: (m) => store.toast(m),
  });
});

// L1-WP26a: approval cards for gateway connector tool calls. Core opens one when an agent calls a
// connector tool that writes (always) or a read the HIC policy asks about; the member decides it
// here, on core's decoded rows. Cards open before this hook ran are shown by the first check.
onLaunch("L1", async (store) => {
  if (BRIDGE_MODE !== "tauri") return;
  const check = gatewayCardWatcher({
    cards: () => bridge.acp.permissionCards(),
    decide: (cardId, allow, rawAck) => bridge.acp.permissionDecide(cardId, allow, rawAck),
    ask: (spec) => store.requestSig(spec),
    notify: (m) => store.toast(m),
  });
  await bridge.acp.onApprovalRequested(() => void check());
  void check();
});
