// L5-WP03: the Hugging Face repo inspection view and the catalog row line. Pure over the JSON
// core returns: `model_catalog_inspect` (RepoInspection) and `model_catalog_search` (CatalogHit),
// both from src-tauri/src/model_catalog.rs. Nothing here invents a fact core did not report.
import type { CatalogHit, RepoFileRole, RepoInspection } from "../bridge/domains";

/** Bytes as the Models screen shows them. */
export function humanBytes(n: number): string {
  if (!n || n < 0) return "—";
  const gb = n / 1e9;
  if (gb >= 1) return `${gb.toFixed(gb >= 10 ? 0 : 1)} GB`;
  return `${Math.max(1, Math.round(n / 1e6))} MB`;
}

const ROLE_LABEL: Record<RepoFileRole, string> = {
  weights: "Model weights",
  mmproj: "Vision and audio projector",
  draft: "Draft model",
  adapter: "Adapter",
  other: "Other file (never downloaded)",
};

const COMPANION_LABEL: Record<RepoFileRole, string> = {
  weights: "weights",
  mmproj: "projector",
  draft: "draft",
  adapter: "adapter",
  other: "file",
};

export function roleLabel(role: RepoFileRole): string {
  return ROLE_LABEL[role];
}

/** A 40-hex commit sha, as core pins every Hugging Face descriptor. */
const isCommit = (s: string | undefined): s is string => !!s && /^[0-9a-f]{40}$/.test(s);

export interface InspectionRow {
  path: string;
  role: string;
  size: string;
  quant: string | null;
}

export interface InspectionView {
  title: string;
  commitLine: string;
  licenseLine: string;
  rows: InspectionRow[];
  warnings: string[];
}

export function inspectionView(i: RepoInspection): InspectionView {
  const l = i.license;
  const name = l.spdx ?? l.name ?? "not stated";
  const needs = l.acceptance === "needed" ? " (needs your acceptance)" : "";
  const gated = l.gated ? " · gated on Hugging Face" : "";
  return {
    title: i.repo,
    commitLine: `At commit ${i.commit.slice(0, 7)}`,
    licenseLine: `Licence: ${name}${needs}${gated}`,
    rows: i.files.map((f) => ({ path: f.path, role: roleLabel(f.role), size: humanBytes(f.sizeBytes), quant: f.quant })),
    warnings: [...i.warnings],
  };
}

/** The second line of a Hugging Face search result: the commit it is pinned to and its companions.
 *  `null` when there is nothing pinned to say (a GitHub release, or a descriptor without a commit). */
export function catalogHitDetail(hit: CatalogHit): string | null {
  if (hit.source !== "hf" || !isCommit(hit.revision)) return null;
  const parts = [`at commit ${hit.revision.slice(0, 7)}`];
  const companions = hit.companions ?? [];
  if (companions.length > 0) {
    const list = companions.map((c) => `${c.path} (${COMPANION_LABEL[c.role]}, ${humanBytes(c.sizeBytes)})`).join(", ");
    parts.push(`companions: ${list}`);
  }
  return parts.join(" · ");
}

/** The latest-request gate of the Details panel: `begin` starts a request, `isCurrent` says
 *  whether its answer may still be shown, `cancel` drops every pending one (Close). */
export function latestRequest(): { begin: () => number; isCurrent: (t: number) => boolean; cancel: () => void } {
  let n = 0;
  return {
    begin: () => ++n,
    isCurrent: (t) => t === n,
    cancel: () => {
      n += 1;
    },
  };
}

/** The local file name of a catalog path: its final segment (core saves a nested HF file flat). */
export function localFileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}
