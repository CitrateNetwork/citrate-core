// L2 bridge namespace `bridge.hic` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// the HIC level (get and set), the session budget and sandbox status. L2 owns this file and its two impls, src/bridge/tauri/l2.ts and
// src/bridge/sim/l2.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L2 adds names its data source (Rule 7) and lands with both impls: the tauri one
// invokes a registered L2 command, the sim one answers honestly or throws `Unavailable`
// (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { HicDefaultView, HicLevelConfirmation, HicLevelView, HicStopAllView, SettableHicLevel } from "../../agent/hic";

export interface HicDomain {
  /** L2-WP04. Data source: `hic_level_get` over `<app data>/agent/hic-levels.json`. A session's
   *  level, or (null) the level a new session runs at. */
  levelGet(sessionId: string | null): Promise<HicLevelView>;
  /** L2-WP04. `hic_level_raise_control`: adds control at once (to HIC-0, or to HIC-1 from 2 or 3);
   *  core refuses every other move. */
  levelRaiseControl(sessionId: string, level: SettableHicLevel): Promise<HicLevelView>;
  /** L2-WP04. `hic_level_lower_prepare`: every other move (including a release from X) needs a
   *  confirmation; this returns what changes and a one-shot id valid for 120 s. */
  levelLowerPrepare(sessionId: string, level: SettableHicLevel): Promise<HicLevelConfirmation>;
  /** L2-WP04. `hic_level_lower_confirm`: written, recorded (`hic.level_changed`), announced. */
  levelLowerConfirm(id: string): Promise<HicLevelView>;
  /** L2-WP04. `hic_default_get`: the setup answer. */
  defaultGet(): Promise<HicDefaultView>;
  /** L2-WP04. `hic_default_set_prepare`: the setup answer's confirmation. */
  defaultSetPrepare(level: SettableHicLevel): Promise<HicLevelConfirmation>;
  /** L2-WP04. `hic_default_set_confirm`. */
  defaultSetConfirm(id: string): Promise<HicDefaultView>;
  /** L2-WP04. `hic_stop_all`: the kill switch; every session quarantined and every agent stopped. */
  stopAll(): Promise<HicStopAllView>;
}
