// =====================================================================
// citrate-core — TOK1B membership identity and mint, STARK proofs (B21)
//
// Core (src-tauri/src/lanes/l0/membership_stark.rs) owns everything secret: it makes the member
// seed, keeps it sealed (post-quantum envelope, key in the OS keyring), proves membership in the
// attestor's tree with the in-app prover, and opens the mint as a pending SignatureCeremony.
// This file never sees the seed or the secret. It holds the wire types, a pure progress model,
// and thin calls. A network without the 0x0131 verifier refuses the mint in core, and the reason
// is shown as-is.
// =====================================================================
import type { CeremonyView } from "../bridge/types";

/** Mirrors Rust `membership_stark::PROGRESS_EVENT`. */
export const STARK_PROGRESS_EVENT = "membership-stark://progress";

/** Mirrors Rust `mint::Stage` (kebab-case), in the order a mint passes them. */
export const STARK_STAGES = ["reading-chain", "tree-checked", "proving", "self-checked", "awaiting-approval"] as const;
export type StarkStage = (typeof STARK_STAGES)[number];

/** Mirrors Rust `IdentityView`: the public commitment only. */
export interface StarkIdentity {
  commitment: string | null;
}

/** Mirrors Rust `MintPrepared`. */
export interface StarkMintPrepared {
  ceremony: CeremonyView;
  proofBytes: number;
  proveMs: number;
  nullifier: string;
  root: string;
}

const LABELS: Record<StarkStage, string> = {
  "reading-chain": "Reading the attestor's member tree and the mint contract",
  "tree-checked": "Member tree checked against the registry",
  proving: "Making the membership proof on this device",
  "self-checked": "Proof checked with the network's verifier rules",
  "awaiting-approval": "Waiting for your approval in the Signature Ceremony",
};

export interface StarkProgress {
  /** 0 to 100. */
  pct: number;
  label: string;
  done: boolean;
}

/** The progress bar for the last stage seen (null = not started). */
export function starkProgress(stage: StarkStage | null): StarkProgress {
  if (!stage) return { pct: 0, label: "Not started", done: false };
  const i = STARK_STAGES.indexOf(stage);
  return {
    pct: Math.round(((i + 1) / STARK_STAGES.length) * 100),
    label: LABELS[stage],
    done: stage === "awaiting-approval",
  };
}

/** A short form of a 0x hex value for display. */
export const shortHex = (h: string) => (h.length > 18 ? `${h.slice(0, 10)}…${h.slice(-6)}` : h);

/** `0x` + 40 hex. */
export const isAddress = (s: string) => /^0x[0-9a-fA-F]{40}$/.test(s.trim());

/** The core seam, injected so tests need no Tauri. */
export interface StarkIo {
  mode: "sim" | "tauri";
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen(event: string, cb: (stage: StarkStage) => void): Promise<() => void>;
}

export async function defaultStarkIo(): Promise<StarkIo> {
  const { BRIDGE_MODE } = await import("../bridge/mode");
  const { invoke } = await import("../bridge/tauri/invoke");
  return {
    mode: BRIDGE_MODE,
    invoke: (cmd, args) => invoke(cmd, args),
    listen: async (event, cb) => {
      const { listen } = await import("@tauri-apps/api/event");
      return listen<{ stage: StarkStage }>(event, (ev) => cb(ev.payload.stage));
    },
  };
}

const DESKTOP_ONLY = "The membership identity is kept in the desktop app.";

export async function loadStarkIdentity(io: StarkIo): Promise<StarkIdentity> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<StarkIdentity>("membership_stark_identity");
}

export async function createStarkIdentity(io: StarkIo): Promise<StarkIdentity> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  return io.invoke<StarkIdentity>("membership_stark_identity_create");
}

/** Prove and open the mint. Stages go to `onStage` while core works; always unlistens. */
export async function requestStarkMint(
  io: StarkIo,
  attestor: string,
  onStage: (stage: StarkStage) => void,
): Promise<StarkMintPrepared> {
  if (io.mode !== "tauri") throw new Error(DESKTOP_ONLY);
  if (!isAddress(attestor)) throw new Error("Enter your attestor's address (0x and 40 hex characters).");
  const unlisten = await io.listen(STARK_PROGRESS_EVENT, onStage);
  try {
    return await io.invoke<StarkMintPrepared>("membership_stark_mint", { attestor: attestor.trim() });
  } finally {
    unlisten();
  }
}
