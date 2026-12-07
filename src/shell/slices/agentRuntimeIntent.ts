// =====================================================================
// citrate-core: Hermes auto-start at launch (L1-WP08, planset v060 lanes/L1_AGENT_RUNTIME.md, D1)
//
// Hermes starts by itself when the app launches, unless the member stopped it. The member's
// intent ("run" or "stopped") is an L1 slice kept on this device (citrate-core.v60.l1.hermes-intent);
// the member's Start and Stop (Agent, Node › Services, the chat's Start, all through startRuntime
// and stopRuntime in ./agent.ts) set it. The L1 launch hook (src/shell/launch/l1.ts) runs
// autostartHermes: it waits until no Hermes start or restart is in flight (the launch
// terminal-setting sync takes one, so a restart from that sync never races this start), then
// starts Hermes, at most three times with 2 s and 8 s between tries, and names the error once if
// all three fail. Chat follows Hermes as before (Store.followHermes), so the first message after
// launch goes to Hermes once it runs; while it does not, the existing fallback notice applies.
//
// Data sources (Rule 7): the intent slice above; Hermes's state from the Agent slice (core's
// harness status); the start-in-flight count from hermesRunningSlice.
// =====================================================================
import { createSlice } from "./createSlice";
import { registerSlice } from "./registry";
import { hermesRunningSlice } from "./hermesRunning";

export type HermesIntent = "run" | "stopped";

export const HERMES_INTENT_STORAGE_KEY = "citrate-core.v60.l1.hermes-intent" as const;

export const hermesIntentSlice = registerSlice({
  id: "l1.hermesIntent",
  lane: "L1",
  slice: createSlice<{ intent: HermesIntent }>({ intent: "run" }),
  persist: { scope: "device", keys: ["intent"], storageKey: HERMES_INTENT_STORAGE_KEY },
});

/** The member's intent. Anything saved other than "stopped" reads as the default, "run". */
export function hermesIntent(): HermesIntent {
  return hermesIntentSlice.get().intent === "stopped" ? "stopped" : "run";
}

export function setHermesIntent(intent: HermesIntent): void {
  if (hermesIntentSlice.get().intent !== intent) hermesIntentSlice.set({ intent });
}

/** The waits between the three launch tries. */
export const AUTOSTART_BACKOFF_MS: readonly number[] = Object.freeze([2_000, 8_000]);
const AUTOSTART_TRIES = AUTOSTART_BACKOFF_MS.length + 1;

/** Resolves once no Hermes start or restart is in flight (hermesRunningSlice.starting is 0). */
export function whenHermesStartsSettle(): Promise<void> {
  if (hermesRunningSlice.get().starting === 0) return Promise.resolve();
  return new Promise((resolve) => {
    const off = hermesRunningSlice.subscribe(() => {
      if (hermesRunningSlice.get().starting === 0) {
        off();
        resolve();
      }
    });
  });
}

export interface AutostartDeps {
  /** Resolves when the launch terminal sync (and any start it made) has settled. */
  settled: () => Promise<void>;
  /** startRuntime("hermes"): null once Hermes runs, else the reason. */
  start: () => Promise<string | null>;
  /** Whether Hermes reports running now. */
  running: () => boolean;
  /** Whether a start is in flight now (a tap's, say): its own outcome reaches the member. */
  starting: () => boolean;
  wait: (ms: number) => Promise<void>;
  /** Shown once, when every try failed. */
  notify: (message: string) => void;
}

export type AutostartOutcome = "started" | "already_running" | "stopped_by_member" | "left_to_member_start" | "failed";

/** Start Hermes at launch, per the member's intent. Never throws. */
export async function autostartHermes(d: AutostartDeps): Promise<AutostartOutcome> {
  await d.settled();
  if (hermesIntent() === "stopped") return "stopped_by_member";
  if (d.running()) return "already_running";
  let last = "";
  for (let i = 0; i < AUTOSTART_TRIES; i++) {
    if (i > 0) {
      await d.wait(AUTOSTART_BACKOFF_MS[i - 1]);
      if (hermesIntent() === "stopped") return "stopped_by_member";
      if (d.running()) return "started";
    }
    let err: string | null;
    try {
      err = await d.start();
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    }
    // A start made by a tap meanwhile counts: Hermes is up either way.
    if (err === null || d.running()) return "started";
    last = err;
  }
  // A start still in flight (a tap's) reports its own outcome on the Agent page: no notice here.
  if (d.starting()) return "left_to_member_start";
  d.notify(`Hermes did not start: ${last}. Chat answers without Hermes's tools until you start it from Agent.`);
  return "failed";
}
