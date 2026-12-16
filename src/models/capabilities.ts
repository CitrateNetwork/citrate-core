// L5-WP06: the badges a model shows, from core's capability record (`model_capabilities_list/get`,
// src-tauri/src/lanes/l5/model_caps_ipc.rs). A badge is drawn only for a capability usable now;
// a `yes` that needs something is said as what it needs. Nothing here guesses a capability.
import type { CapName, ModelCapabilities } from "../bridge/lanes/l5";
import { humanBytes } from "./inspect";

/** The badge order, always the same. */
export const CAP_ORDER: CapName[] = ["text", "vision", "audioIn", "audioOut", "imageGen", "tools", "reasoning"];

const CAP_LABEL: Record<CapName, string> = {
  text: "Text",
  vision: "Vision",
  audioIn: "Audio in",
  audioOut: "Audio out",
  imageGen: "Images",
  tools: "Tools",
  reasoning: "Reasoning",
};

/** The word a badge shows for a capability. */
export function capLabel(cap: CapName): string {
  return CAP_LABEL[cap];
}

/** The capabilities usable now, in [`CAP_ORDER`]. */
export function usableBadges(c: ModelCapabilities): CapName[] {
  return CAP_ORDER.filter((cap) => c.usable[cap] === true);
}

/** One line per need: the capability, what to do, and its size when core gave one. */
export function needLine(c: ModelCapabilities): string[] {
  return c.needs.map((n) => `${CAP_LABEL[n.cap]}: ${n.label}${n.bytes ? ` (${humanBytes(n.bytes)})` : ""}`);
}
