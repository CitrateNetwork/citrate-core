// L0-WP07g (planset v060, lanes/L0_INTEGRATION_SEAMS.md 3.4, L0-WP07): per-lane launch hooks.
// Store.start() runs every registered hook once, right after syncHermesTerminal, in lane order
// (L0 to L9, the order ./index.ts loads the lane files) and then registration order. A hook may be
// async. Lanes start in lane order but do not wait for each other: each lane's hooks run one after
// another in their own chain, and the chains run side by side, so a slow or stuck hook holds back
// only the later hooks of its own lane. A hook still pending after LAUNCH_HOOK_BUDGET_MS is reported
// as a failure of its lane and its lane's next hook starts (the late hook is not cancelled; its
// result is ignored). A throw or rejection is reported with its lane and never stops another hook or
// the launch. A lane registers only from its own file, src/shell/launch/l<N>.ts, and only under its
// own lane (launch.test.ts checks the files). Failure messages go to the devtools log: a hook must
// not put a secret in what it throws.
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

/** How long one hook may stay pending before it is reported and its lane moves on. */
export const LAUNCH_HOOK_BUDGET_MS = 30_000;

const message = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** One hook, bounded by the budget: undefined when it settled ok, else the failure message. */
async function runOne(fn: LaunchHook, store: Store, budgetMs: number): Promise<string | undefined> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<string>((resolve) => {
    timer = setTimeout(() => resolve(`did not finish within ${budgetMs} ms`), budgetMs);
  });
  try {
    const done = Promise.resolve()
      .then(() => fn(store))
      .then(
        () => undefined,
        (e: unknown) => message(e),
      );
    return await Promise.race([done, late]);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Run every hook: lanes start in lane order and run side by side, hooks inside a lane in
 * registration order. Resolves once every lane's chain is done, with each failure and its lane (in
 * lane order, then registration order).
 */
export async function runLaunchHooks(store: Store, opts: { budgetMs?: number } = {}): Promise<LaunchFailure[]> {
  const budgetMs = opts.budgetMs ?? LAUNCH_HOOK_BUDGET_MS;
  const lane = async (l: LaunchLane, fns: readonly LaunchHook[]): Promise<LaunchFailure[]> => {
    const out: LaunchFailure[] = [];
    for (const fn of fns) {
      const failed = await runOne(fn, store, budgetMs);
      if (failed === undefined) continue;
      out.push({ lane: l, message: failed });
      console.error(`launch hook (${l}) failed: ${failed}`);
    }
    return out;
  };
  // Each lane's chain is started here, in lane order, before any is awaited. runOne never rejects.
  const chains = LAUNCH_LANES.map((l) => lane(l, [...(hooks.get(l) ?? [])]));
  return (await Promise.all(chains)).flat();
}

/** Tests only: forget every registered hook. */
export function resetLaunchHooksForTest(): void {
  hooks.clear();
}
