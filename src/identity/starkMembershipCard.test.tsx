// CORE-MINT (HIC-1): the membership card shows the member what the prepared mint does before
// anything is signed, warns that the account has no recovery guardians, and offers Approve and
// Cancel; after sending it says honestly where the mint stands.
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { StarkMembershipView, type StarkMembershipViewProps } from "./StarkMembershipCard";
import type { PqBindReady, PqMintReady } from "./pqMint";

const READY: PqMintReady = {
  ceremony: {
    id: "7",
    origin: "local-user",
    kind: "personal_sign",
    chainId: 40204,
    decoded: { action: "Sign 32 raw bytes (binary message)", cost: "no funds moved", destination: "local-user" },
    requiresRawAck: false,
  },
  account: "0x" + "11".repeat(20),
  deploying: true,
  mintContract: "0x" + "b7".repeat(20),
  paymaster: "0x" + "9a".repeat(20),
  maxCostWei: "1000",
  userOpHash: "0x" + "cd".repeat(32),
  proofBytes: 627_634,
  proveMs: 180,
  expiresInSecs: 600,
};

const base: StarkMembershipViewProps = {
  identity: { commitment: "0x" + "ab".repeat(48) },
  error: null,
  busy: false,
  stage: null,
  account: { address: null, guardians: 0 },
  ready: null,
  binding: null,
  sent: null,
  attestor: "",
  onAttestor: () => {},
  onCreate: () => {},
  onMint: () => {},
  onApprove: () => {},
  onCancel: () => {},
};

const html = (p: Partial<StarkMembershipViewProps>) => renderToStaticMarkup(<StarkMembershipView {...base} {...p} />);

describe("StarkMembershipView mint", () => {
  it("before a mint: no confirmation, the guardian warning, and the account made on first mint", () => {
    const h = html({});
    expect(h).not.toContain('data-testid="pq-confirm"');
    expect(h).toContain("cannot be recovered");
    expect(h).toContain("made on this device with your first mint");
  });

  it("a prepared mint shows what it does, who pays, the hash, and Approve / Cancel", () => {
    const h = html({ ready: READY, account: { address: READY.account, guardians: 0 } });
    expect(h).toContain('data-testid="pq-confirm"');
    expect(h).toContain(READY.mintContract);
    expect(h).toContain("You pay nothing");
    expect(h).toContain(READY.userOpHash);
    expect(h).toContain("Nothing has been signed or sent yet");
    expect(h).toContain("expires in 10 minutes");
    expect(h).toContain('data-testid="pq-approve"');
    expect(h).toContain('data-testid="pq-cancel"');
  });

  it("after sending: the status line, never a claim of success before inclusion", () => {
    const pending = html({ sent: { hash: READY.userOpHash, status: null } });
    expect(pending).toContain("Waiting for it to be included");
    expect(pending).not.toContain("Minted in block");
    const reverted = html({
      sent: { hash: READY.userOpHash, status: { state: "included", success: false, transactionHash: "0xt", blockNumber: "5" } },
    });
    expect(reverted).toContain("no membership was minted");
  });
});

const BINDING: PqBindReady = {
  bound: false,
  account: "0x" + "11".repeat(20),
  ceremony: READY.ceremony,
  digest: "0x" + "ef".repeat(32),
  expiresInSecs: 300,
};

describe("StarkMembershipView identity binding", () => {
  it("a pending binding shows what is registered and the hash, with Approve / Cancel, and blocks the mint button", () => {
    const h = html({ binding: BINDING });
    expect(h).toContain('data-testid="pq-bind-confirm"');
    expect(h).toContain(BINDING.account);
    expect(h).toContain(BINDING.digest as string);
    expect(h).toContain("Nothing has been signed or sent yet");
    expect(h).toContain('data-testid="pq-approve"');
    expect(h).toContain('data-testid="pq-cancel"');
    expect(h).not.toContain('data-testid="pq-confirm"');
    expect(h).toMatch(/data-testid="stark-mint"[^>]*disabled|disabled[^>]*data-testid="stark-mint"/);
  });
});
