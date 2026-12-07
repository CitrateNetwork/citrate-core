// =====================================================================
// HUP-S2.4 / A8 — the reviewed taint annotations for every chat-agent tool.
//
// Shape matches citrate-agent-runtime's `ToolAnnotations` (HUP-S2.7): `effect` says what running
// the tool can change (none | write | spend | sign) and `trust` says whether its OUTPUT can be
// taken as instruction-free context (trusted | untrusted). The sidecar uses them for its taint
// downgrade: once a session has read untrusted output, every effectful call needs the member's
// explicit decision. Core keeps exactly one annotation per tool (the Record type makes a missing
// one a compile error; src/agent/toolAnnotations.test.ts is the enumeration tripwire) and
// build_session_body in src-tauri refuses a tool without both values.
//
// Trust reasoning: output written by the member or produced by their own node is trusted; output
// that other people can author (on-chain registries, group names and rosters, the opt-in
// directory, a saved skill body that may have been written from untrusted content) is untrusted.
// =====================================================================
import { AGENT_TOOLS } from "./harness.ts";
import { LANE_TOOL_RECORDS, mergeLaneTools } from "./lanes/index.ts";

import type { AgentToolDef } from "./lanes/types";
export type { AgentToolDef, LaneToolCtx, LaneToolRecord } from "./lanes/types";

export type ToolEffect = "none" | "write" | "spend" | "sign";
export type ToolTrust = "trusted" | "untrusted";

export interface ToolAnnotation {
  effect: ToolEffect;
  trust: ToolTrust;
}

export type AgentToolName = (typeof AGENT_TOOLS)[number]["function"]["name"];

/** Every lane's agent tools (src/agent/lanes/l<N>Tools.ts), merged once: a duplicate name, a name
 *  that shadows a core tool, or a def without annotation or label throws here, at load. */
export const LANE_TOOLS = mergeLaneTools(LANE_TOOL_RECORDS, AGENT_TOOLS.map((t) => t.function.name));

export const AGENT_TOOL_ANNOTATIONS: Readonly<Record<AgentToolName, ToolAnnotation>> = {
  ...LANE_TOOLS.annotations,
  memory_search: { effect: "none", trust: "trusted" }, // shipped Citrate docs + the member's own approved notes
  memory_recall: { effect: "none", trust: "trusted" },
  app_navigate: { effect: "none", trust: "trusted" }, // moves the UI only
  memory_assert: { effect: "write", trust: "trusted" },
  journal_append: { effect: "write", trust: "trusted" },
  journal_read: { effect: "none", trust: "trusted" }, // the member's own journal
  node_status: { effect: "none", trust: "trusted" },
  staking_status: { effect: "none", trust: "trusted" },
  groups_list: { effect: "none", trust: "untrusted" }, // group names are set by other members
  group_roster: { effect: "none", trust: "untrusted" },
  group_create: { effect: "write", trust: "trusted" },
  group_invite: { effect: "write", trust: "trusted" },
  // 0.5.4 WP-H2 (src/agent/groupClusterTools.ts). Invite previews, roster rows, peer addresses and
  // device labels are written by other members, so the reads are untrusted. Invite labels come from
  // this device, but Hermes may have copied one from untrusted text: untrusted too (conservative).
  group_join_propose: { effect: "write", trust: "untrusted" }, // its result names the group and inviter from the link
  group_invites_list: { effect: "none", trust: "untrusted" },
  group_invite_revoke: { effect: "write", trust: "trusted" }, // lowers authority; no card
  group_role_propose: { effect: "write", trust: "trusted" }, // a comms-key grant, after the member's card
  cluster_read: { effect: "none", trust: "untrusted" },
  cluster_mesh_propose: { effect: "write", trust: "trusted" }, // on after a card; off at once
  cluster_add_machine_open: { effect: "none", trust: "trusted" }, // moves the UI only; returns no link
  directory_find: { effect: "none", trust: "untrusted" }, // third-party published bindings
  skills_list: { effect: "none", trust: "untrusted" }, // permissionless on-chain SkillRegistry
  skill_write: { effect: "write", trust: "trusted" },
  skill_run: { effect: "none", trust: "untrusted" }, // returns stored instructions into the loop
  belnap_codec: { effect: "none", trust: "trusted" }, // US-9.2 AC2: pure local Q16 byte math over the member's own arguments
  widget_create: { effect: "write", trust: "trusted" }, // HUP-S10.3: saves a sandboxed tile, after approval
  models_list: { effect: "none", trust: "untrusted" }, // permissionless on-chain ModelRegistry
  contract_deploy: { effect: "sign", trust: "trusted" }, // opens a SignatureCeremony for a creation tx
  get_verified_source: { effect: "none", trust: "untrusted" }, // HUP-S4.3: deployer-written source from CitrateScan
  contract_view: { effect: "none", trust: "untrusted" }, // HUP-S6.7 / US-6.3 AC2: an eth_call; values chosen by the contract
  // CORE-A1 / CORE-A2: all reads. Registry names, token symbols, explorer contract names and
  // decoded call/event values are chosen by whoever deployed or called a contract: untrusted.
  address_book_lookup: { effect: "none", trust: "untrusted" },
  get_code: { effect: "none", trust: "untrusted" },
  identify_contract: { effect: "none", trust: "untrusted" },
  decode_calldata: { effect: "none", trust: "untrusted" },
  decode_log: { effect: "none", trust: "untrusted" },
  explain_tx: { effect: "none", trust: "untrusted" },
  // HUP-S9.4: the plan text is composed by core; only typed counts and one of three fixed
  // settlement words come from the coordinator (fl_rounds.rs parse_status), so it is trusted.
  fl_round_plan: { effect: "none", trust: "trusted" },
  fl_round_start: { effect: "write", trust: "trusted" }, // records the member's approval of one plan
  // 0.5.4 WP-H3 (src/agent/flWorkTools.ts): the member's own sealed terms and consents, and this
  // machine's local probe. Nothing another person writes reaches these results.
  fl_terms_read: { effect: "none", trust: "trusted" },
  fl_consent_list: { effect: "none", trust: "trusted" },
  fl_consent_withdraw: { effect: "write", trust: "trusted" }, // lowers authority; no card
  fl_eligibility: { effect: "none", trust: "trusted" },
  // 0.5.4 WP-H4 (src/agent/flEnvelopeTools.ts): core's own words over the member's sealed envelope.
  fl_envelope_read: { effect: "none", trust: "trusted" },
  fl_envelope_propose: { effect: "write", trust: "trusted" }, // on after the member's card; off at once
  // 0.5.4 WP-H9: gate records are core's, but their reasons can quote the model and dataset names
  // in scorecard files, which may come from someone else, so the read is untrusted.
  fl_adapter_gate_read: { effect: "none", trust: "untrusted" },
  fl_adapter_load_propose: { effect: "write", trust: "trusted" }, // after the member's approval card; core re-checks the gate
  fl_adapter_unload: { effect: "write", trust: "trusted" }, // lowers authority: base model alone
  // 0.5.4 WP-H6: dataset rows can come from collected web pages and names can quote them, so both
  // reads are untrusted. The two writes run only after the member's card; core re-checks.
  fl_dataset_list: { effect: "none", trust: "untrusted" },
  fl_dataset_sample: { effect: "none", trust: "untrusted" },
  fl_dataset_create: { effect: "write", trust: "trusted" }, // a granted folder or the verified conversations, sealed locally
  fl_dataset_clean_propose: { effect: "write", trust: "trusted" }, // version N+1 bound to the approved diff
  fl_round_draft_read: { effect: "none", trust: "untrusted" }, // 0.5.4 WP-H5: a draft can carry a group card's text (fenced)
  fl_offers_list: { effect: "none", trust: "untrusted" }, // 0.5.4 WP-H5: offer text is written by its poster
  fl_join_propose: { effect: "spend", trust: "trusted" }, // the join bond; the member signs it in the wallet review
  fl_round_open_propose: { effect: "spend", trust: "trusted" }, // the escrow; the member signs WorkMarket.open in the wallet review
  fl_payouts_list: { effect: "none", trust: "trusted" }, // 0.5.4 WP-H10: numbers and fixed status words from WorkMarket
  fl_withdraw_propose: { effect: "spend", trust: "trusted" }, // the member signs WorkMarket.withdraw() in the wallet review
  // Named-blocked in 0.5.4: no card, no call built (see flPayoutTools.ts). A card makes them "spend".
  fl_claim_propose: { effect: "none", trust: "trusted" },
  fl_dispute_propose: { effect: "none", trust: "trusted" },
  // 0.5.4 WP-H5: chain reads of numbers, addresses and fixed enum words, plus the coordinator's
  // typed counts (as fl_round_plan); no free text anyone else writes reaches the model.
  fl_round_status: { effect: "none", trust: "trusted" },
  fl_lease_explain: { effect: "none", trust: "trusted" },
  // 0.5.4 WP-H10: this device's own record (no scorecard text) and ledger numbers.
  fl_history_read: { effect: "none", trust: "trusted" },
  fl_patronage_read: { effect: "none", trust: "trusted" },
  // WP-H7: core's scanner and license check over the member's own dataset; nothing the model
  // writes reaches the verdict. The scan's record is core's, not a change to the dataset.
  fl_dataset_pii_scan: { effect: "none", trust: "trusted" },
  fl_dataset_license_check: { effect: "none", trust: "trusted" },
  // WP-H8: the verdict is core's (host names from the member's own URLs); a run writes a dataset
  // version from other people's pages, so its result is untrusted and taints the session.
  fl_source_check: { effect: "none", trust: "trusted" },
  fl_collect_plan: { effect: "write", trust: "untrusted" },
  fl_dataset_publish_propose: { effect: "write", trust: "trusted" }, // IPFS after the card; core gates license and PII scan
  // HUP-S10.2: a shared sheet's cells and an invitation's event title are written by other people,
  // so both Google reads are untrusted (conservative; pending owner sign-off). Hermes's own
  // schedule is written by the member or approved by them.
  gsheets_read: { effect: "none", trust: "untrusted" },
  gsheets_append: { effect: "write", trust: "trusted" }, // after the member's approval card
  schedule_list: { effect: "none", trust: "trusted" },
  schedule_add: { effect: "write", trust: "trusted" }, // after the member's approval card
  calendar_list: { effect: "none", trust: "untrusted" },
  // Board 01: only renders a card core checked; the member's Confirm on it is the write (HIC-1).
  worker_terms_propose: { effect: "none", trust: "trusted" },
  // Board 07: only renders a draft card; the member opens it in Open a round and signs there.
  round_draft_propose: { effect: "none", trust: "trusted" },
};

/** The annotation for a tool name, or null for a name core does not offer. */
export function annotationFor(name: string): ToolAnnotation | null {
  return Object.prototype.hasOwnProperty.call(AGENT_TOOL_ANNOTATIONS, name)
    ? AGENT_TOOL_ANNOTATIONS[name as AgentToolName]
    : null;
}

/**
 * The tool list for a sidecar session: each OpenAI wrapper plus its annotations (top level, which
 * build_session_body reads). The gateway and local tool loops keep sending plain AGENT_TOOLS.
 */
export function annotatedAgentTools() {
  return annotatedToolsFor(AGENT_TOOLS, AGENT_TOOL_ANNOTATIONS, LANE_TOOLS);
}

/**
 * The core tools with their annotations, then every lane def with its lane annotation (L0-WP07j,
 * L1 ask 2026-11-30T04:53Z): a sidecar session offers the lane tools too, and its calls come back
 * through the same tool handler. Each wrapper is a copy; the defs keep their plain shape.
 */
export function annotatedToolsFor(
  core: readonly AgentToolDef[],
  coreAnnotations: Readonly<Record<string, ToolAnnotation>>,
  lane: Pick<typeof LANE_TOOLS, "defs" | "annotations">,
) {
  return [
    ...core.map((t) => ({ ...t, annotations: coreAnnotations[t.function.name] })),
    ...lane.defs.map((t) => ({ ...t, annotations: lane.annotations[t.function.name] })),
  ];
}
