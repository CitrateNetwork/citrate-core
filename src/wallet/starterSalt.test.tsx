// FAUCET: the starter SALT card says honestly where the member stands (not a member yet, on its
// way, received, paused, faucet empty), offers the claim only when core says it can be claimed,
// and never shows a state it was not given.
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { readFileSync } from "node:fs";
import { StarterSaltView, type StarterSaltViewProps } from "./StarterSaltCard";
import { claimStarterSalt, loadStarterSalt, shouldPoll, showsStarterCard, starterErrorText, starterHeading, type StarterIo, type StarterState, type StarterView } from "./starterSalt";

const TX = "0x" + "11".repeat(32);

const view = (state: StarterState, extra: Partial<StarterView> = {}): StarterView => ({
  state,
  amountWei: "25000000000000000000",
  account: "0x" + "a1".repeat(20),
  txHash: null,
  reason: null,
  canClaim: state === "eligible",
  message: `core sentence for ${state}`,
  ...extra,
});

const base: StarterSaltViewProps = { view: null, error: null, busy: false, stalled: false, txUrl: null, onClaim: () => {}, onCheck: () => {}, onOpenTx: () => {} };
const html = (p: Partial<StarterSaltViewProps>) => renderToStaticMarkup(<StarterSaltView {...base} {...p} />);

function io(mode: "sim" | "tauri", answer?: StarterView) {
  const calls: [string, Record<string, unknown> | undefined][] = [];
  const x: StarterIo = {
    mode,
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push([cmd, args]);
      return answer as T;
    },
  };
  return { x, calls };
}

describe("wire calls", () => {
  it("status and claim are core commands with no arguments: no address and no amount leave the view", async () => {
    const { x, calls } = io("tauri", view("pending"));
    expect((await loadStarterSalt(x))?.state).toBe("pending");
    expect((await claimStarterSalt(x)).state).toBe("pending");
    expect(calls).toEqual([
      ["starter_salt_status", undefined],
      ["starter_salt_claim", undefined],
    ]);
  });

  it("outside the desktop app nothing is asked and no state is made up", async () => {
    const { x, calls } = io("sim", view("eligible"));
    expect(await loadStarterSalt(x)).toBeNull();
    await expect(claimStarterSalt(x)).rejects.toThrow("desktop app");
    expect(calls).toEqual([]);
  });
});

describe("what the card shows", () => {
  it("nothing before an answer, and nothing when identity does not offer starter SALT", () => {
    expect(html({})).toBe("");
    expect(html({ view: view("unavailable", { amountWei: null }) })).toBe("");
    expect(showsStarterCard(null)).toBe(false);
  });

  it("eligible: the heading, core's sentence and the one claim button", () => {
    const h = html({ view: view("eligible") });
    expect(h).toContain("Get starter SALT");
    expect(h).toContain("core sentence for eligible");
    expect(h).toContain('data-testid="starter-salt-claim"');
    expect(h).not.toContain('data-testid="starter-salt-check"');
  });

  it("the claim button is offered only when core says so, and is disabled while a call runs", () => {
    const states: StarterState[] = ["notVerified", "noAccount", "accountNotActive", "notMember", "pending", "sent", "refused", "paused", "empty"];
    for (const s of states) {
      const h = html({ view: view(s, s === "sent" ? { txHash: TX } : {}) });
      expect(h, s).toContain(`core sentence for ${s}`);
      expect(h, s).not.toContain('data-testid="starter-salt-claim"');
    }
    // A view that claims to be claimable without the eligible state is still core's call.
    expect(html({ view: view("eligible"), busy: true })).toMatch(/<button[^>]*disabled=""[^>]*data-testid="starter-salt-claim"/);
  });

  it("not a member yet, paused and empty each keep their own heading and a way to check again", () => {
    expect(starterHeading(view("notMember"))).toBe("Starter SALT");
    expect(starterHeading(view("paused"))).toBe("Starter SALT is paused");
    expect(starterHeading(view("empty"))).toBe("The faucet is empty");
    expect(starterHeading(view("refused"))).toBe("Starter SALT not sent");
    for (const s of ["notMember", "paused", "empty", "pending"] as StarterState[]) {
      expect(html({ view: view(s) }), s).toContain('data-testid="starter-salt-check"');
    }
  });

  it("received: the transaction is shown, opened on the explorer when the network has one, and no claim remains", () => {
    const linked = html({ view: view("sent", { txHash: TX }), txUrl: `https://scan.example/tx/${TX}` });
    expect(linked).toContain("Starter SALT received");
    expect(linked).toContain('data-testid="starter-salt-tx-open"');
    expect(linked).not.toContain('data-testid="starter-salt-claim"');
    expect(linked).not.toContain('data-testid="starter-salt-check"');
    const plain = html({ view: view("sent", { txHash: TX }) });
    expect(plain).toContain(TX);
    expect(plain).not.toContain("<button");
  });

  it("a failed call shows its error with a way to check again, and no state of its own", () => {
    const h = html({ error: "Core could not reach Citrate's identity service." });
    expect(h).toContain('role="alert"');
    expect(h).toContain("could not reach");
    expect(h).toContain('data-testid="starter-salt-check"');
    expect(h).not.toContain('data-testid="starter-salt-message"');
    // The last known state stays visible beside a later error.
    const both = html({ view: view("pending"), error: "x failed" });
    expect(both).toContain("core sentence for pending");
    expect(both).toContain("x failed");
  });

  it("core's error sentences pass through; the bridge deadline gets plain words", () => {
    expect(starterErrorText("Your Citrate sign-in has expired. Sign in again, then try again.")).toContain("sign-in has expired");
    expect(starterErrorText(new Error("boom"))).toBe("boom");
    const slow = starterErrorText(new Error('command "starter_salt_claim" timed out after 12000ms'));
    expect(slow).toContain("never paid twice");
    expect(slow).not.toContain("starter_salt_claim");
  });

  it("only a claim on its way is asked about again", () => {
    expect(shouldPoll(view("pending"))).toBe(true);
    for (const s of ["eligible", "sent", "refused", "paused", "empty", "notMember", "unavailable"] as StarterState[]) expect(shouldPoll(view(s)), s).toBe(false);
    expect(shouldPoll(null)).toBe(false);
  });
});

describe("copy and wiring", () => {
  it("the view's own words make no promise about worth or earnings", () => {
    const src = readFileSync("src/wallet/StarterSaltCard.tsx", "utf8") + readFileSync("src/wallet/starterSalt.ts", "utf8");
    for (const w of ["reward", "earn", "worth", "price", "airdrop", "profit", "free money", "—"]) expect(src.toLowerCase(), w).not.toContain(w);
  });

  it("the Wallet overview mounts the card once, and the card refreshes the balance when paid", () => {
    const wallet = readFileSync("src/surfaces/Wallet.tsx", "utf8");
    expect(wallet).toContain('import { StarterSaltCard } from "../wallet/StarterSaltCard";');
    expect(wallet.match(/<StarterSaltCard /g)?.length).toBe(1);
    expect(wallet).toContain("<StarterSaltCard onPaid={() => void store.refreshWallet()} onOpen={(url) => void store.openExternal(url)} />");
  });
});
