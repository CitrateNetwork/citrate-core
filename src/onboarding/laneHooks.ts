// CORE-ONBOARD-064: the other 0.6.4 lanes' onboarding hooks, registered once at app start
// (src/main.tsx, main window only; tests and pop-outs never load this module).
//
//   - member-token: MEMBER-TOKEN-064's `memberTokenHook` (src/identity/memberTokenAuto.ts, #1958).
//     The adapter imports that module on first use, so the app's start-up import graph is unchanged.
//
//   - producer-enrollment: PRODUCE-EARN-064's enrollment driver (src/shell/nodeEnroll.ts, #1956),
//     the Store's active one. Before the Store exists the step reads "unavailable".
import { nodeEnrollment } from "../shell/nodeEnroll";
import { registerOnboardingHook } from "./onboardingHooks";

let registered = false;

export function registerLaneHooks(): void {
  if (registered) return;
  registered = true;
  const memberToken = () => import("../identity/memberTokenAuto").then((m) => m.memberTokenHook);
  registerOnboardingHook("member-token", {
    read: async () => (await memberToken()).read(),
    run: async (decision) => (await memberToken()).run({ decision }),
  });
  registerOnboardingHook("producer-enrollment", {
    read: async () => nodeEnrollment()?.hook.read() ?? { phase: "unavailable", text: "Producer enrollment is not available in this window." },
    run: async () => {
      await nodeEnrollment()?.hook.run();
    },
  });
}
