// CORE-ONBOARD-064: the other 0.6.4 lanes' onboarding hooks, registered once at app start
// (src/main.tsx, main window only; tests and pop-outs never load this module).
//
//   - member-token: MEMBER-TOKEN-064's `memberTokenHook` (src/identity/memberTokenAuto.ts, #1958).
//     The adapter imports that module on first use, so the app's start-up import graph is unchanged.
//
// PRODUCE-EARN-064's `producer-enrollment` line is added here by whichever of #1956 and this
// lands second.
import { registerOnboardingHook } from "./onboardingHooks";

let registered = false;

export function registerLaneHooks(): void {
  if (registered) return;
  registered = true;
  const memberToken = () => import("../identity/memberTokenAuto").then((m) => m.memberTokenHook);
  registerOnboardingHook("member-token", {
    read: async () => (await memberToken()).read(),
    run: async () => (await memberToken()).run(),
  });
}
