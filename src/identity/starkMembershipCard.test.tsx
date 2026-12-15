// CORE-MINT (HIC-1): the membership card shows the member what the prepared mint does before
// anything is signed, warns that the account has no recovery guardians, and offers Approve and
// Cancel; after sending it says honestly where the mint stands.
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { StarkMembershipView, type StarkMembershipViewProps } from "./StarkMembershipCard";
import type { PqBindReady, PqMintReady } from "./pqMint";
import type { RegistrationView } from "./starkRegister";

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
  expiresInSecs: 540,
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
  registration: {
    state: "committed",
    kycStatus: "verified",
    kycExpiresAt: null,
    attestor: "0x" + "a7".repeat(20),
    leafIndex: 4,
    mintReady: true,
    message: "Your commitment is in the member tree on the network (member 4). You can now prove membership and prepare the mint.",
  },
  pollGaveUp: false,
  registrationFailed: false,
  attestor: "",
  onAttestor: () => {},
  onCreate: () => {},
  onRegister: () => {},
  onCheckAgain: () => {},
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
    expect(h).toContain("expires in 9 minutes");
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

// MINT-062: register the commitment with Citrate, wait for it on the network, then mint.
const reg = (state: RegistrationView["state"], over: Partial<RegistrationView> = {}): RegistrationView => ({
  state,
  kycStatus: "verified",
  kycExpiresAt: null,
  attestor: state === "none" ? null : "0x" + "a7".repeat(20),
  leafIndex: null,
  mintReady: false,
  message: `msg-${state}`,
  ...over,
});
const MINT_DISABLED = /data-testid="stark-mint"[^>]*disabled|disabled[^>]*data-testid="stark-mint"/;

describe("StarkMembershipView registration with Citrate", () => {
  it("no identity yet: only Create, no registration step", () => {
    const h = html({ identity: { commitment: null }, registration: null });
    expect(h).toContain('data-testid="stark-create"');
    expect(h).not.toContain('data-testid="stark-registration"');
    expect(h).not.toContain("give it to your attestor");
  });

  it("while the standing is read: says so, offers nothing, mint closed", () => {
    const h = html({ registration: null });
    expect(h).toContain("Checking your registration with Citrate.");
    expect(h).not.toContain('data-testid="stark-register"');
    expect(h).toMatch(MINT_DISABLED);
  });

  it("the standing could not be read: says so, offers Check again, never Register, mint closed", () => {
    const h = html({ registration: null, registrationFailed: true, error: "Core could not reach Citrate's identity service." });
    expect(h).toContain("Core could not read your registration with Citrate.");
    expect(h).not.toContain("Checking your registration with Citrate.");
    expect(h).toContain('data-testid="stark-check-again"');
    expect(h).not.toContain('data-testid="stark-register"');
    expect(h).toContain("Core could not reach Citrate&#x27;s identity service.");
    expect(h).toMatch(MINT_DISABLED);
  });

  it("a failed re-read keeps the last known standing and does not offer a second Check again", () => {
    const h = html({ registration: reg("queued"), registrationFailed: true });
    expect(h).toContain("msg-queued");
    expect(h).not.toContain("Core could not read your registration with Citrate.");
    expect(h).not.toContain('data-testid="stark-check-again"');
  });

  it("not registered: Register with Citrate, says only the commitment is sent, mint closed", () => {
    const h = html({ registration: reg("none", { message: "Not registered with Citrate yet." }) });
    expect(h).toContain('data-testid="stark-register"');
    expect(h).toContain("Not registered with Citrate yet.");
    expect(h).toContain("Only the commitment above is sent");
    expect(h).toContain("stays on this device");
    expect(h).toMatch(MINT_DISABLED);
    expect(h).toContain('data-testid="stark-mint-waits"');
  });

  it("queued: the waiting line, no Register, mint closed", () => {
    const h = html({ registration: reg("queued") });
    expect(h).toContain("msg-queued");
    expect(h).toContain('data-testid="stark-registration-waiting"');
    expect(h).not.toContain('data-testid="stark-register"');
    expect(h).not.toContain('data-testid="stark-check-again"');
    expect(h).toMatch(MINT_DISABLED);
  });

  it("queued after the poll's bound: says so and offers Check again", () => {
    const h = html({ registration: reg("queued"), pollGaveUp: true });
    expect(h).toContain('data-testid="stark-registration-gave-up"');
    expect(h).toContain("not on the network after 20 minutes");
    expect(h).toContain('data-testid="stark-check-again"');
    expect(h).not.toContain('data-testid="stark-registration-waiting"');
    expect(h).toMatch(MINT_DISABLED);
  });

  it("on the network with a current verification: the mint opens", () => {
    const h = html({});
    expect(h).toContain("You can now prove membership and prepare the mint.");
    expect(h).not.toMatch(MINT_DISABLED);
    expect(h).not.toContain('data-testid="stark-mint-waits"');
  });

  it("on the network but the verification is not current: core's sentence, mint closed", () => {
    const h = html({ registration: reg("committed", { kycStatus: "kyc_expired", message: "needs a current verification" }) });
    expect(h).toContain("needs a current verification");
    expect(h).toMatch(MINT_DISABLED);
  });

  it.each(["revoked", "elsewhere"] as const)("%s: core's sentence, no Register, mint closed", (state) => {
    const h = html({ registration: reg(state) });
    expect(h).toContain(`msg-${state}`);
    expect(h).not.toContain('data-testid="stark-register"');
    expect(h).toMatch(MINT_DISABLED);
  });

  it("the copy has no dashes and no token or reward language", () => {
    for (const p of [{}, { registration: reg("none") }, { registration: reg("queued"), pollGaveUp: true }, { registration: null }, { registration: null, registrationFailed: true }]) {
      const text = html(p).replace(/<[^>]+>/g, " ");
      expect(text).not.toMatch(/[\u2013\u2014]/);
      expect(text.toLowerCase()).not.toMatch(/token|reward|salt|earn|airdrop/);
    }
  });
});

// ------------------------------------------------------------------ 0.6.2 follow-up (M2, M3, M5)

describe("StarkMembershipView: a way to re-read in every resting state", () => {
  const CHECK = 'data-testid="stark-check-again"';
  const count = (h: string, what: string) => h.split(what).length - 1;

  it("on the network but the verification is not current: Check again, mint closed", () => {
    const h = html({ registration: reg("committed", { kycStatus: "kyc_expired", mintReady: false }) });
    expect(h).toContain("msg-committed");
    expect(h).toContain(CHECK);
    expect(h).toMatch(MINT_DISABLED);
  });

  it("revoked and registered elsewhere: Check again", () => {
    for (const s of ["revoked", "elsewhere"] as const) {
      const h = html({ registration: reg(s) });
      expect(h).toContain(`msg-${s}`);
      expect(h).toContain(CHECK);
      expect(h).not.toContain('data-testid="stark-register"');
    }
  });

  it("not registered: Check again beside Register (a register that timed out may have been recorded)", () => {
    const h = html({ registration: reg("none"), registrationError: "Citrate did not answer in time, so Core cannot say whether your registration was recorded." });
    expect(h).toContain('data-testid="stark-register"');
    expect(h).toContain(CHECK);
    expect(h).toContain('data-testid="stark-registration-error"');
    expect(h).toContain("cannot say whether your registration was recorded");
  });

  it("ready to mint: no Check again; never two of them", () => {
    expect(html({})).not.toContain(CHECK);
    for (const p of [
      { registration: null, registrationFailed: true },
      { registration: reg("queued"), pollGaveUp: true },
      { registration: reg("queued"), pollGaveUp: true, pollStopped: true },
      { registration: reg("revoked"), registrationFailed: true },
    ]) {
      expect(count(html(p), CHECK)).toBe(1);
    }
  });

  it("a poll stopped by a sign-in or limit answer: says why, that Core stopped asking, and offers Check again", () => {
    const why = "Your Citrate sign-in has expired. Sign in again, then try again.";
    const h = html({ registration: reg("queued"), pollStopped: true, registrationError: why });
    expect(h).toContain("Your Citrate sign-in has expired.");
    expect(h).toContain('data-testid="stark-registration-stopped"');
    expect(h).toContain("Core has stopped checking by itself");
    expect(h).not.toContain('data-testid="stark-registration-waiting"');
    expect(h).not.toContain("Core checks again every 30 seconds");
    expect(h).toContain(CHECK);
  });

  it("the registration's line and the card's other error are shown apart", () => {
    const h = html({ registration: reg("queued"), error: "the account could not be read", registrationError: "Citrate's membership service is starting up." });
    expect(h).toContain("the account could not be read");
    expect(h).toContain("Citrate&#x27;s membership service is starting up.");
  });
});
