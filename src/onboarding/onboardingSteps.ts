// =====================================================================
// citrate-core: the onboarding progress model (CORE-ONBOARD-064, 0.6.4 rc.3)
//
// One list, in the order the member meets the steps on TOK1B:
//   signed in -> paid -> ID verified (optional) -> member token -> node enrolled -> node bond
//   -> producing.
// Each step's state comes from its own data source, never a placeholder (Rule 1, Rule 7):
//   - signed in:     identity /userinfo, folded into AppState (`signedIn`);
//   - paid:          the member's order from core-membership (`membership_order_current`,
//                    core-membership#104: paid / granting / granted / active / renewed), the node
//                    bond (only a paid membership is bonded), S3 settled (the same chain read), a
//                    checkout this app opened (`membershipCheckoutAt` / `s3: "paying"`), and
//                    core-membership's public health `checkout` field (open / closed). "Paid" is
//                    never claimed from the checkout alone;
//   - ID verified:   identity `/membership/standing` (`kyc`), else the `/userinfo` kyc_status
//                    folded into `s2`. Optional (owner decision 2026-12-20): "Later" never blocks
//                    a non-KYC step; the steps that need it say so and start once verified;
//   - member token:  `membership_standing` (identity commitment + `MemberSBTv2.balanceOf` of the
//                    member's post-quantum account) or the MEMBER-TOKEN-064 hook's own read: minted
//                    when EITHER says so (UI-RECONCILE-066: the scheduler may sleep for hours after a
//                    refused relay; a token the chain shows is never hidden behind its last answer);
//   - node enrolled: the PRODUCE-EARN-064 hook's read (ValidatorRegistryV2); without the hook this
//                    build has no enrollment and says so;
//   - node bond:     `membership_node_grant_status` (NodeGrantPool.bondOf(memberOf(pqAccount)));
//   - producing:     `node_status` (`node`, `miningHold`), folded into AppState.
//
// Pure: everything is an input. The component (OnboardingProgress.tsx) reads, polls, and runs the
// registered hooks; this file decides what each step says.
// =====================================================================
import type { NodeGrantRead } from "../wallet/nodeGrant";
import { nodeGrantLine } from "../wallet/nodeGrant";
import type { StandingView } from "../wallet/membershipStanding";
import type { HookState } from "./onboardingHooks";
import { orderLapsed, orderPaid, type MembershipOrder } from "./membershipOrder";

export type StepId = "signed-in" | "paid" | "id-verified" | "member-token" | "node-enrolled" | "node-bond" | "producing";

/**
 * - done:    finished, from its data source;
 * - running: Core is doing it now, or a service is (no action needed);
 * - action:  the member has something to do (the step's `action` says what);
 * - waiting: it starts by itself once an earlier step is done;
 * - later:   the member chose to verify later (ID verification only);
 * - blocked: it cannot go on and the member should know why (a refusal, a closed checkout);
 * - unread:  its data source did not answer: unknown, never "no".
 */
export type StepState = "done" | "running" | "action" | "waiting" | "later" | "blocked" | "unread";

export type StepAction = "sign-in" | "checkout" | "verify" | "member-token" | "enroll" | "start-node";

export interface ProgressStep {
  id: StepId;
  title: string;
  state: StepState;
  /** One sentence in the member's words. */
  text: string;
  /** The member's next action for this step, when there is one. */
  action: StepAction | null;
  /** True for a step the member may skip (ID verification). */
  optional: boolean;
}

/** What the model reads. `null` is "not read", never "no". */
export interface ProgressFacts {
  signedIn: boolean;
  /** `/userinfo` kyc_status as folded (AppState.s2). */
  s2: "none" | "pending" | "verified" | "failed" | "review";
  /** The member chose "Later" for ID verification (AppState.kycLater). */
  kycLater: boolean;
  /** `membership_standing`, or null when it did not answer / does not apply. */
  standing: StandingView | null;
  /** S3 as persisted: a checkout opened ("paying") or settled on chain ("settled"). */
  s3: "idle" | "paying" | "settled";
  /** When this session opened a checkout (ms), or null. */
  checkoutOpenedAt: number | null;
  /** core-membership health `checkout`: true open, false closed, null not said / not read. */
  checkoutOpen: boolean | null;
  /** The member's order from core-membership (`membership_order_current`), or null when not read. */
  order: MembershipOrder | null;
  /** The node bond read (#1762). */
  bond: NodeGrantRead;
  /** The registered hooks' reads, or null when no hook is registered for the step. */
  tokenHook: HookState | null;
  enrollHook: HookState | null;
  /** `node_status`. */
  node: "off" | "prov" | "syncing" | "synced" | "paused" | "validating" | "stalled" | "error";
  /** Why production is held (`node_status.miningHold`), or null. */
  miningHold: string | null;
  /** Current node_status.miningArmed, or null when the supervisor reading has expired. */
  productionEnabled?: boolean | null;
  /**
   * UI-RECONCILE-066: whether this node's proposer key is in the producer sample (the last 100
   * blocks' proposerPubkey, chainTruth.producingWord). null = not read or too short a sample.
   * The r1007 "validating" word (`node`) is not producer evidence on TOK1B.
   */
  producing: boolean | null;
}

/** The sentence every KYC-dependent step carries while the member is not verified. */
export const VERIFY_TO_PRODUCE = "We can't make your node a producer and earning node until you verify your ID.";

/** The member's KYC standing, folded from the two sources (identity standing first). */
export type KycFold = "verified" | "pending" | "review" | "started" | "not_started" | "refused" | "unread";

export function foldKyc(f: Pick<ProgressFacts, "s2" | "standing">): KycFold {
  const k = f.standing?.facts.kyc;
  switch (k) {
    case "verified":
      return "verified";
    case "pending":
      return "pending";
    case "needs_review":
      return "review";
    case "started":
      return "started";
    case "not_started":
      return "not_started";
    case "rejected":
    case "revoked":
    case "expired":
    case "not_adult":
    case "no_person":
    case "person_revoked":
      return "refused";
    default:
      break;
  }
  switch (f.s2) {
    case "verified":
      return "verified";
    case "pending":
      return "pending";
    case "review":
      return "review";
    case "failed":
      return "refused";
    case "none":
      return "not_started";
  }
}

function bondHeld(read: NodeGrantRead): boolean | null {
  if (read.kind !== "read") return null;
  if (!read.status.available) return null;
  return nodeGrantLine(read).bonded;
}

/**
 * Whether the member token is minted (UI-RECONCILE-066, one rule for the list and `hookToRun`):
 * true when the scheduler says live OR the chain read behind the standing (`balanceOf`) says
 * minted; otherwise the scheduler's "not yet" when it is registered, else the standing's answer
 * (null = not read).
 */
export function tokenMinted(f: Pick<ProgressFacts, "tokenHook" | "standing"> & Partial<Pick<ProgressFacts, "bond">>): boolean | null {
  // memberOf(account) is the first read behind the bond. A delayed standing or relay
  // response must not offer a second mint while the bond is still being issued.
  if (f.bond?.kind === "read" && f.bond.status.available && /^[1-9][0-9]*$/.test(f.bond.status.tokenId ?? "")) return true;
  if (f.tokenHook?.phase === "done" || f.standing?.facts.minted === true) return true;
  if (f.tokenHook) return false;
  return f.standing?.facts.minted ?? null;
}

function step(id: StepId, title: string, state: StepState, text: string, action: StepAction | null = null, optional = false): ProgressStep {
  return { id, title, state, text, action, optional };
}

function hookStep(id: StepId, title: string, h: HookState): ProgressStep {
  const state: StepState =
    h.phase === "done" ? "done" : h.phase === "running" ? "running" : h.phase === "needs-approval" ? "action" : h.phase === "failed" ? "blocked" : h.phase === "unavailable" ? "blocked" : "waiting";
  return step(id, title, state, h.text, h.phase === "needs-approval" || h.phase === "failed" ? (id === "member-token" ? "member-token" : "enroll") : null);
}

/** A token can exist and still be ineligible. These status values mirror MemberSBTv2
 * (see src-tauri/src/lanes/l0/member_token_auto.rs, token_step). */
function tokenBlock(f: ProgressFacts): string | null {
  if (f.standing?.facts.account === "conflict") return "This member account is linked to another identity. Check the account before continuing.";
  if (f.standing?.facts.commitment === "revoked") return "This membership registration was revoked. Contact Citrate support.";
  if (f.tokenHook?.mintReview === false) return f.tokenHook.text;
  if (f.bond.kind === "read" && f.bond.status.available && f.bond.status.tokenId && f.bond.status.memberStatus !== 1)
    return f.bond.status.memberStatus === 3 ? "Your member token needs renewal. Core checks for renewal automatically."
      : "Your member token is not active. Contact Citrate support.";
  return null;
}

/** The relay requested approval or refused an otherwise ready mint. Never interrupt an
 * active relay, retry a revoked membership or use a service error string as a decision. */
export function reviewMintHere(f: ProgressFacts): boolean {
  if (!f.signedIn || tokenBlock(f) || foldKyc(f) !== "verified" || tokenMinted(f) === true) return false;
  if (f.tokenHook?.manualPending) return true;
  if (f.tokenHook?.mintReview !== undefined) return f.tokenHook.mintReview;
  const st = f.standing?.facts;
  if (!f.tokenHook) return st?.minted === false || !!(f.standing?.copy && !f.standing.copy.ok);
  return f.tokenHook.phase === "failed" && st?.minted === false && st.account === "bound" && st.commitment === "committed";
}

/** The whole list. Pure. */
export function onboardingSteps(f: ProgressFacts): ProgressStep[] {
  const steps: ProgressStep[] = [];

  // 1. Signed in.
  if (!f.signedIn) {
    steps.push(step("signed-in", "Signed in", "action", "Sign in with your Citrate identity to start.", "sign-in"));
  } else {
    steps.push(step("signed-in", "Signed in", "done", "You are signed in with your Citrate identity."));
  }

  const kyc = foldKyc(f);
  const verified = kyc === "verified";
  const bonded = bondHeld(f.bond);
  const minted = tokenMinted(f);

  // 2. Paid. The order, bonded or settled is proof (only a paid membership is bonded); a checkout
  // opened is not.
  if (orderPaid(f.order) || bonded === true || f.s3 === "settled") {
    steps.push(step("paid", "Membership paid", "done", verified ? "Your membership is paid." : "Paid. Verify your ID to start producing and earning."));
  } else if (!f.signedIn) {
    steps.push(step("paid", "Membership paid", "waiting", "After you sign in."));
  } else if (orderLapsed(f.order) && f.checkoutOpen !== false) {
    steps.push(step("paid", "Membership paid", "action", "Your membership has lapsed. Renew it to continue.", "checkout"));
  } else if (f.checkoutOpen === false) {
    steps.push(step("paid", "Membership paid", "blocked", "Membership checkout is not open right now. Your node runs as a full node meanwhile, and checkout opens here once Citrate is issuing memberships."));
  } else if (f.s3 === "paying" || f.checkoutOpenedAt !== null) {
    steps.push(
      step(
        "paid",
        "Membership paid",
        "running",
        verified
          ? "Checkout was opened. Once the payment is confirmed, Citrate issues your node bond; this list updates by itself."
          : "Checkout was opened. If you paid, verify your ID next: producing and earning start after that.",
      ),
    );
  } else {
    steps.push(step("paid", "Membership paid", "action", "Buy a membership to get a node bond. Your node runs as a full node without one.", "checkout"));
  }

  // 3. ID verified (optional).
  if (!f.signedIn) {
    steps.push(step("id-verified", "ID verified", "waiting", "After you sign in.", null, true));
  } else if (verified) {
    steps.push(step("id-verified", "ID verified", "done", "Your identity is verified.", null, true));
  } else if (kyc === "pending" || kyc === "review") {
    steps.push(
      step(
        "id-verified",
        "ID verified",
        "running",
        kyc === "review" ? "Your verification is in review: a person at Citrate is checking it. You do not need to do anything now." : "Your verification is being checked. This usually finishes on its own in a few minutes.",
        null,
        true,
      ),
    );
  } else if (kyc === "refused") {
    steps.push(step("id-verified", "ID verified", "action", (f.standing?.copy?.text ?? "Your identity verification was not accepted.") + " " + VERIFY_TO_PRODUCE, "verify", true));
  } else if (f.kycLater) {
    steps.push(step("id-verified", "ID verified", "later", "You chose to verify later. " + VERIFY_TO_PRODUCE, "verify", true));
  } else {
    steps.push(
      step(
        "id-verified",
        "ID verified",
        "action",
        (kyc === "started" ? "You started a verification and did not finish it. " : "Optional now, needed to produce and earn. ") + VERIFY_TO_PRODUCE,
        "verify",
        true,
      ),
    );
  }

  // 4. Member token: runs by itself (MEMBER-TOKEN-064 hook). Its loop starts at sign-in (the
  //    post-quantum account binding needs no KYC) and waits for verification by itself, so the
  //    hook's own read is shown whenever a hook is registered.
  const block = tokenBlock(f);
  if (block) {
    steps.push(step("member-token", "Member token", "blocked", block));
  } else if (minted === true) {
    steps.push(step("member-token", "Member token", "done", "Your membership token is minted to your member account."));
  } else if (f.tokenHook?.manualPending) {
    steps.push(step("member-token", "Member token", "running", f.tokenHook.text));
  } else if (reviewMintHere(f)) {
    const why = f.tokenHook?.phase === "failed" ? f.tokenHook.text + " " : "";
    steps.push(step("member-token", "Member token", "action", why + "Review the sponsored mint below. Citrate issues your bond once payment and the token are confirmed.", "member-token"));
  } else if (f.tokenHook?.mintReview) {
    steps.push(step("member-token", "Member token", "waiting", VERIFY_TO_PRODUCE));
  } else if (f.tokenHook && f.signedIn) {
    steps.push(hookStep("member-token", "Member token", f.tokenHook));
  } else if (!verified) {
    steps.push(step("member-token", "Member token", "waiting", "Starts by itself after your ID is verified."));
  } else {
    steps.push(step("member-token", "Member token", "unread", "Whether your membership token is minted could not be read just now."));
  }

  // 5. Node enrolled: needs the token (PRODUCE-EARN-064 hook). No bond is needed to enroll.
  if (block) {
    steps.push(step("node-enrolled", "Node enrolled", "waiting", "An active membership is required to enroll."));
  } else if (f.enrollHook?.phase === "done") {
    steps.push(step("node-enrolled", "Node enrolled", "done", f.enrollHook.text));
  } else if (minted !== true) {
    steps.push(step("node-enrolled", "Node enrolled", "waiting", verified ? "Starts by itself after your member token is minted." : VERIFY_TO_PRODUCE));
  } else if (f.enrollHook) {
    steps.push(hookStep("node-enrolled", "Node enrolled", f.enrollHook));
  } else {
    steps.push(step("node-enrolled", "Node enrolled", "blocked", "This version cannot enroll your node as a block producer yet. Your node keeps running as a full node."));
  }

  // 6. Node bond (NodeGrantPool), issued by Citrate for a paid membership with a member token.
  if (bonded === true) {
    steps.push(step("node-bond", "Node bond", "done", nodeGrantLine(f.bond).value + ". " + nodeGrantLine(f.bond).note));
  } else if (!verified) {
    steps.push(step("node-bond", "Node bond", "waiting", VERIFY_TO_PRODUCE));
  } else if (minted !== true) {
    steps.push(step("node-bond", "Node bond", "waiting", "Citrate issues the bond after your member token is minted and your membership is paid."));
  } else if (bonded === null) {
    steps.push(step("node-bond", "Node bond", "unread", nodeGrantLine(f.bond).note));
  } else {
    steps.push(step("node-bond", "Node bond", "running", "Waiting for Citrate to issue your node bond for your paid membership. This list updates by itself."));
  }

  // The sample is historical. A cached match must never hide a stopped node or a pause.
  const nodeUp = f.node === "synced" || f.node === "validating" || f.node === "syncing" || f.node === "prov" || f.node === "stalled";
  const enrolled = f.enrollHook?.phase === "done";
  const caughtUp = f.node === "synced" || f.node === "validating";
  if (!nodeUp) {
    steps.push(step("producing", "Block production", "action", "Your node is not running. Start it from the Node page.", "start-node"));
  } else if (!verified) {
    steps.push(step("producing", "Block production", "waiting", "Your node is running as a full node. " + VERIFY_TO_PRODUCE));
  } else if (f.miningHold) {
    steps.push(step("producing", "Block production", "waiting", f.miningHold));
  } else if (!caughtUp) {
    steps.push(step("producing", "Block production", "waiting", f.node === "stalled" ? "Sync stalled. Check Node status." : "Your node is starting or catching up."));
  } else if (f.productionEnabled == null) {
    steps.push(step("producing", "Block production", "waiting", "Waiting for a current production status from your node."));
  } else if (!f.productionEnabled) {
    steps.push(step("producing", "Block production", "waiting", "Your node is following the network. Production is off."));
  } else if (enrolled && f.producing === true) {
    steps.push(step("producing", "Block observed", "done", "The network saw a block from this node in the sample."));
  } else {
    const detail = enrolled && f.producing === false ? "No block from this node appeared in the sample." : "Check Node status for recent blocks.";
    steps.push(step("producing", "Block production", "waiting", "Production is enabled. " + detail));
  }

  return steps;
}

/** True once every step is done (the card then folds to one line). */
export function onboardingComplete(steps: ProgressStep[]): boolean {
  return steps.every((s) => s.state === "done");
}

/**
 * Which hook the surface should start now, if any.
 *  - member-token: as soon as the member is signed in. Its loop (MEMBER-TOKEN-064) asks for the
 *    one approval that needs no KYC (binding the post-quantum account) and then waits for
 *    verification by itself; nothing KYC-dependent happens before identity says verified.
 *  - producer-enrollment: once the token is minted and the member is verified (the token is live).
 * Only a hook that reads "idle" (registered, not started) is started.
 */
export function hookToRun(f: ProgressFacts): "member-token" | "producer-enrollment" | null {
  if (!f.signedIn) return null;
  // Existing lapsed tokens need the renewal scheduler, never a replacement mint.
  if (f.tokenHook?.phase === "idle" && f.bond.kind === "read" && f.bond.status.available &&
      f.bond.status.tokenId && f.bond.status.memberStatus === 3 && f.standing?.facts.account !== "conflict" &&
      f.standing?.facts.commitment !== "revoked") return "member-token";
  if (tokenBlock(f)) return null;
  const minted = tokenMinted(f);
  if (minted !== true) return f.tokenHook && f.tokenHook.phase === "idle" ? "member-token" : null;
  if (foldKyc(f) !== "verified") return null;
  if (f.enrollHook && f.enrollHook.phase === "idle") return "producer-enrollment";
  return null;
}
