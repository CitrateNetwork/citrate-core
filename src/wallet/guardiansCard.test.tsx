// GUARDIANS-064: what the Recovery guardians card says in each state (the pure view).
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { GuardiansView, type GuardiansViewProps } from "./GuardiansCard";
import type { GuardiansStatus } from "./guardians";
import type { PqCallReady } from "./pqCall";

const ME = "0x" + "42".repeat(20);
const A = "0x" + "a1".repeat(20);
const B = "0x" + "b2".repeat(20);
const noop = () => {};

const status = (over: Partial<GuardiansStatus> = {}): GuardiansStatus => ({
  available: true,
  reason: null,
  account: ME,
  deployed: true,
  guardians: [],
  threshold: 0,
  recoveryDelaySecs: 0,
  pendingRecovery: null,
  summary: "No recovery guardians yet. Without them, losing this device means losing this account.",
  myGuardianAddress: ME,
  ...over,
});

function props(over: Partial<GuardiansViewProps> = {}): GuardiansViewProps {
  return {
    status: status(),
    nowSecs: 1_000,
    setupOpen: false,
    drafts: [
      { address: "", name: "" },
      { address: "", name: "" },
      { address: "", name: "" },
    ],
    threshold: 2,
    ready: null,
    busy: false,
    error: null,
    sent: null,
    copied: false,
    onOpenSetup: noop,
    onCloseSetup: noop,
    onDraft: noop,
    onAddSlot: noop,
    onRemoveSlot: noop,
    onThreshold: noop,
    onReview: noop,
    onApprove: noop,
    onCancel: noop,
    onStopRecovery: noop,
    onCopyMyAddress: noop,
    ...over,
  };
}

const html = (over: Partial<GuardiansViewProps> = {}) => renderToStaticMarkup(<GuardiansView {...props(over)} />);

const three = status({
  summary: "2 of 3 guardians set.",
  threshold: 2,
  recoveryDelaySecs: 14 * 86_400,
  guardians: [
    { keyHash: "0x" + "22".repeat(32), cosigner: "0x" + "bb".repeat(20), address: A, name: "Ana", stillMatches: true },
    { keyHash: "0x" + "33".repeat(32), cosigner: "0x" + "cc".repeat(20), address: B, name: null, stillMatches: false },
    { keyHash: "0x" + "44".repeat(32), cosigner: "0x" + "dd".repeat(20), address: null, name: null, stillMatches: null },
  ],
});

describe("Recovery guardians card", () => {
  it("is optional and offers setup when none are set", () => {
    const h = html();
    expect(h).toContain("Recovery guardians · optional");
    expect(h).toContain("No recovery guardians yet");
    expect(h).toContain("Set up guardians");
    expect(h).toContain(ME); // the member's own guardian address, to give to others
    expect(h).toContain("Lost a device?");
  });

  it("shows 2 of 3 set, each guardian, and a guardian whose keys changed", () => {
    const h = html({ status: three });
    expect(h).toContain("2 of 3 guardians set.");
    expect(h).toContain("Any 2 of your 3 guardians can help.");
    expect(h).toContain("Ana");
    expect(h).toContain("changed their keys since; replace them");
    expect(h).toContain("added on another device");
    expect(h).toContain("Change guardians");
  });

  it("a waiting recovery comes first with Stop, and setup is closed meanwhile", () => {
    const h = html({ status: status({ ...three, summary: "A recovery of this account has been started.", pendingRecovery: { configHash: "0x" + "77".repeat(32), executeAfterSecs: 2_000 } }) });
    expect(h).toContain('data-testid="guardians-pending"');
    expect(h).toContain("Stop recovery");
    expect(h).toMatch(/data-testid="guardians-open-setup"[^>]*disabled|disabled[^>]*data-testid="guardians-open-setup"/);
  });

  it("before the member account exists, says when guardians can be added and offers nothing to click", () => {
    const h = html({ status: status({ account: null, deployed: false, myGuardianAddress: null }) });
    expect(h).toContain("created with your membership mint");
    expect(h).not.toContain('data-testid="guardians-my-address"');
    expect(h).toMatch(/disabled[^>]*data-testid="guardians-open-setup"|data-testid="guardians-open-setup"[^>]*disabled/);
  });

  it("a member account not on the network yet: says so and setup stays closed", () => {
    const h = html({ status: status({ deployed: false, myGuardianAddress: null }) });
    expect(h).toContain("goes on the network with your membership mint");
    expect(h).toMatch(/disabled[^>]*data-testid="guardians-open-setup"|data-testid="guardians-open-setup"[^>]*disabled/);
  });

  it("setup explains guardians in plain words, defaults to 3 rows and 2 needed, and checks the rows", () => {
    const h = html({ setupOpen: true });
    expect(h).toContain("Recovery guardians are people you trust");
    expect(h).toContain("Wallet, Recovery guardians");
    expect(h).toContain('data-testid="guardians-address-2"');
    expect(h).toContain("2 of 2"); // no rows filled yet: the smallest setup
    expect(h).toContain("sponsor pays the network fee");
    const filled = html({
      setupOpen: true,
      drafts: [
        { address: A, name: "Ana" },
        { address: B, name: "Ben" },
        { address: "0x" + "c3".repeat(20), name: "Cy" },
      ],
    });
    expect(filled).toContain("2 of 3");
    expect(filled).toContain("3 of 3");
    expect(filled).toContain("Any 2 of your 3 guardians can help. A recovery waits 14 days");
    const own = html({
      setupOpen: true,
      drafts: [
        { address: A, name: "" },
        { address: ME, name: "" },
      ],
    });
    expect(own).toContain("your own member account");
  });

  it("the review shows core's plan, who pays, and Approve / Cancel", () => {
    const ready: PqCallReady = {
      ceremony: { id: "c1" } as PqCallReady["ceremony"],
      account: ME,
      to: ME,
      valueWei: "0",
      data: "0x7353a2b1",
      deploying: false,
      paymaster: "0x" + "9a".repeat(20),
      maxCostWei: "1",
      userOpHash: "0x" + "ab".repeat(32),
      expiresInSecs: 600,
      review: { action: "Set recovery guardians. Any 2 of your 3 guardians (Ana, Ben, Cy) together can start moving this account to a new device if you lose this one.", destination: ME, valueWei: "0", selector: "0x7353a2b1", data: "0x7353a2b1", requiresRawAck: false, origin: "local-user" },
    };
    const h = html({ ready });
    expect(h).toContain("Any 2 of your 3 guardians (Ana, Ben, Cy)");
    expect(h).toContain("pays the network fee");
    expect(h).toContain("Approve");
    expect(h).toContain("Cancel");
    expect(h).not.toContain("Core cannot decode this call");
  });
});
