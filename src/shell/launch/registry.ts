// L0-WP07g (planset v060, lanes/L0_INTEGRATION_SEAMS.md 3.4, L0-WP07): per-lane launch hooks.
// Store.start() runs every registered hook once, right after syncHermesTerminal, in lane order
// (L0 to L9, the order ./index.ts loads the lane files) and then registration order. A hook may be
// async; one lane's throw or rejection is reported with its lane and never stops another lane's
// hook or the launch. A lane registers only from its own file, src/shell/launch/l<N>.ts.
import type { Store } from "../store";

export type LaunchLane = `L${0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9}`;
export type LaunchHook = (store: Store) => void | Promise<void>;

/** The lanes, in the order their launch hooks run. */
export const LAUNCH_LANES: readonly LaunchLane[] = Object.freeze(["L0", "L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8", "L9"]);

const hooks = new Map<LaunchLane, LaunchHook[]>();

/** Register a launch hook for `lane`. */
export function onLaunch(lane: LaunchLane, fn: LaunchHook): void {
  if (!LAUNCH_LANES.includes(lane)) throw new Error(`launch hook: lane must be L0 to L9, got ${String(lane)}`);
  if (typeof fn !== "function") throw new Error(`launch hook for ${lane}: must be a function`);
  const list = hooks.get(lane) ?? [];
  list.push(fn);
  hooks.set(lane, list);
}

/** One lane's hooks, in registration order. */
export function launchHooksOf(lane: LaunchLane): readonly LaunchHook[] {
  return [...(hooks.get(lane) ?? [])];
}

export interface LaunchFailure {
  lane: LaunchLane;
  message: string;
}

/** Run every hook in lane order. Resolves once all have settled, with each failure and its lane. */
export async function runLaunchHooks(store: Store): Promise<LaunchFailure[]> {
  const failures: LaunchFailure[] = [];
  for (const lane of LAUNCH_LANES) {
    for (const fn of hooks.get(lane) ?? []) {
      try {
        await fn(store);
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        failures.push({ lane, message });
        console.error(`launch hook (${lane}) failed: ${message}`);
      }
    }
  }
  return failures;
}

/** Tests only: forget every registered hook. */
export function resetLaunchHooksForTest(): void {
  hooks.clear();
}
