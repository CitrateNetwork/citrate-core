// 0.6.3 (AUTONOMY-IMPL AI-2): runtime permission profiles, as the Rust side
// (src-tauri/src/lanes/l2/runtime_profile.rs) serializes them. Types and pure helpers only.
// Data source (Rule 7): the sealed `<app data>/agent/runtime-profiles.json`, through the
// `runtime_profile_*` commands (bridge.hic.runtimeProfile*).

export type ProfileMode = "ask_each_time" | "auto_safe";
export type FolderKind = "none" | "session_worktree" | "granted";
export type ProfileCommands = "none" | "build_test_git" | "any_in_folder";
export type NetworkKind = "off" | "allowlist" | "open";
export type ProfileInstalls = "ask" | "allowlisted_registries";
/** Pushes and pull requests always ask in 0.6.3 (D12). */
export type ProfileGitRemote = "ask";
export type ProfileTurnLimit = "standard" | "long";

export interface ProfileTerms {
  runtimeId: string;
  profileId: string;
  mode: ProfileMode;
  folders: { kind: FolderKind; roots: string[] };
  commands: ProfileCommands;
  network: { kind: NetworkKind; hosts: string[] };
  installs: ProfileInstalls;
  gitRemote: ProfileGitRemote;
  turnLimit: ProfileTurnLimit;
  stillAsks: string[];
}

export interface ProfileVersion {
  version: number;
  terms: ProfileTerms;
  termsHash: string;
  signedAtMs: number;
  signedBy: string;
  deviceId: string;
  supersedes: string | null;
  revokedAtMs: number | null;
}

export interface RuntimeProfileView {
  runtimeId: string;
  /** `none`: ask each time, offer the sign-off. `unreadable`: ask each time, say why. */
  state: "none" | "signed" | "unreadable";
  reason: string | null;
  current: ProfileVersion | null;
  /** The terms the sign-off screen starts from. */
  offered: ProfileTerms;
  /** Whether this build offers more than "Ask each time" for the runtime. */
  offersAuto: boolean;
}

export interface ProfileConfirmation {
  id: string;
  runtimeId: string;
  version: number;
  termsHash: string;
  /** The change gives the runtime more freedom somewhere. */
  widens: boolean;
  /** Plain-language lines; for a change, "Before: ... Now: ...". */
  changes: string[];
  expiresAtMs: number;
}
