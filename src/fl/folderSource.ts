// =====================================================================
// citrate-core 0.6.0 (L8-WP08a): the "Local files" dataset source, webview side.
//
// A dataset is built from a folder in place: core (fl_datasets.rs, fl_dataset_create with
// source `folder`) reads the folder only when it lies inside an active folder grant for reading,
// and writes version 1 sealed on this device. Nothing is uploaded.
//
// This module is the typed seam the Datasets view uses: the native folder picker, the member's
// folder grants (agent_grants.rs, the one grant list Hermes also uses) and the dataset create.
// `folderReadGranted` only decides whether to show the grant card first; core checks the grant
// again, on the canonical path, before it reads anything.
// =====================================================================
import type { GrantsChange, GrantsView } from "../agent/grants/grants";
import { consentStatement } from "../agent/flDatasetTools";
import type { FlDatasetCreateOutcome, FlDatasetCreateRequest } from "./datasetTypes";

export interface FolderSourceIo {
  mode: "tauri" | "sim";
  pickFolder(): Promise<string | null>;
  grantsView(): Promise<GrantsView>;
  /** Grant `path` for reading only (never writing). */
  grantRead(path: string): Promise<GrantsChange>;
  create(request: FlDatasetCreateRequest): Promise<FlDatasetCreateOutcome>;
}

export const FOLDER_NEEDS_DESKTOP = "Building from a folder needs the desktop app. The web preview cannot read your files.";

/** A data class: 1 to 48 of [a-z0-9-], not starting or ending with "-" (core's valid_data_class). */
export const DATA_CLASS_RE = /^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$/;

function norm(p: string): string {
  const s = p.replace(/\\/g, "/");
  return s.length > 1 ? s.replace(/\/+$/, "") : s;
}

/** True when `root` is `path` or one of its ancestors, comparing whole path segments. */
export function isInside(root: string, path: string): boolean {
  const r = norm(root);
  const p = norm(path);
  if (r === "" || p === "") return false;
  if (r === p) return true;
  return p.startsWith(r === "/" ? "/" : r + "/");
}

/** Is `path` inside an active folder grant for reading? (The 24 h full-access window does not
 * count, as in core's `folder_read_granted`.) */
export function folderReadGranted(view: GrantsView, path: string): boolean {
  if (view.status !== "ok") return false;
  return view.grants.some((g) => g.kind === "folder" && g.access === "read" && g.status === "active" && isInside(g.root, path));
}

/** The folder's last path segment, as a default dataset name. */
export function folderName(path: string): string {
  const parts = norm(path).split("/").filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

/** The consent words the member agrees to in the Build dialog: the Hermes create card's own
 * words (`flDatasetTools.consentStatement`, one source, Rule 9). */
export function folderConsentStatement(name: string, path: string): string {
  return consentStatement(name, { kind: "folder", path });
}

/** The production IO: the dialog plugin, the grant commands and the dataset create. */
export async function desktopFolderSourceIo(): Promise<FolderSourceIo> {
  const { desktopGrantsIo } = await import("../agent/grants/grants");
  const g = await desktopGrantsIo();
  const { tauriFlDatasets } = await import("../bridge/tauri/flDatasets");
  return {
    mode: g.mode,
    pickFolder: () => g.pickFolder(),
    grantsView: () => g.invoke<GrantsView>("agent_grants_view", {}),
    grantRead: (path) => g.invoke<GrantsChange>("agent_grants_add_folder", { path, read: true, write: false }),
    create: (request) => tauriFlDatasets.create(request),
  };
}
