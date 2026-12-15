// FAUCET: the starter SALT card says honestly where the member stands (not a member yet, on its
// way, received, paused, faucet empty), offers the claim only when core says it can be claimed,
// and never shows a state it was not given.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { readFileSync } from "node:fs";
import { StarterSaltCard, StarterSaltView, type StarterSaltViewProps } from "./StarterSaltCard";
import {
  STARTER_CARD_START,
  afterStarterAnswer,
  afterStarterFailure,
  claimStarterSalt,
  loadStarterSalt,
  shortAccount,
  shouldPoll,
  showsStarterCard,
  starterAccountNote,
  starterErrorText,
  starterHeading,
  type StarterIo,
  type StarterState,
  type StarterView,
} from "./starterSalt";

const TX = "0x" + "11".repeat(32);
const ON_RECORD = "0x" + "a1".repeat(20);
const OTHER = "0x" + "b2".repeat(20);

const view = (state: StarterState, extra: Partial<StarterView> = {}): StarterView => ({
  state,
  amountWei: "25000000000000000000",
  account: ON_RECORD,
  txHash: null,
  reason: null,
  canClaim: state === "eligible",
  message: `core sentence for ${state}`,
  ...extra,
});

const base: StarterSaltViewProps = { view: null, error: null, memberAccount: ON_RECORD, busy: false, stalled: false, txUrl: null, onClaim: () => {}, onCheck: () => {}, onOpenTx: () => {} };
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
    // Before identity has said starter SALT is offered there is no card to put an error in.
    expect(html({ error: "Core could not reach Citrate's identity service." })).toBe("");
    expect(html({ view: view("unavailable", { amountWei: null }), error: "Core could not reach Citrate's identity service." })).toBe("");
    const h = html({ view: view("eligible"), error: "Core could not reach Citrate's identity service." });
    expect(h).toContain('role="alert"');
    expect(h).toContain("could not reach");
    expect(h).toContain('data-testid="starter-salt-check"');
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
    // Mounted as the membership card is: in the desktop app, for a signed-in member, with the
    // member account this Wallet shows.
    expect(wallet).toContain(
      '{BRIDGE_MODE === "tauri" && s.signedIn && <StarterSaltCard account={s.pqAddr || null} onPaid={() => void store.refreshWallet()} onOpen={(url) => void store.openExternal(url)} />}',
    );
  });
});

// ---- review hardening: nothing before identity offers it, the account that is paid, plain words ----

const SIGNED_OUT = "Sign in to your Citrate identity first: starter SALT is requested with your signed-in session.";
const EXPIRED = "Your Citrate sign-in has expired. Sign in again, then try again.";

describe("the card says nothing until identity has said starter SALT is offered", () => {
  it("a failed first read is not an alert: signed out, expired session, or any other failure", () => {
    for (const e of [SIGNED_OUT, EXPIRED, "Core could not reach Citrate's identity service. Check your connection and try again."]) {
      const c = afterStarterFailure(STARTER_CARD_START, e);
      expect(c.error, e).toBeNull();
      expect(c.offered, e).toBe(false);
      expect(html({ view: c.view, error: c.error }), e).toBe("");
    }
  });

  it("an identity without the route (404) or with it switched off (503) leaves the card absent, also after a later failure", () => {
    const gone = afterStarterAnswer(STARTER_CARD_START, view("unavailable", { amountWei: null, account: null }));
    expect(gone.offered).toBe(false);
    expect(html({ view: gone.view, error: gone.error })).toBe("");
    const later = afterStarterFailure(gone, EXPIRED);
    expect(later.error).toBeNull();
    expect(html({ view: later.view, error: later.error })).toBe("");
  });

  it("once the card has a state, a failure is shown beside it and the next answer clears it", () => {
    const had = afterStarterAnswer(STARTER_CARD_START, view("pending"));
    expect(had.offered).toBe(true);
    const failed = afterStarterFailure(had, EXPIRED);
    expect(failed.error).toBe(EXPIRED);
    expect(failed.view?.state).toBe("pending");
    const h = html({ view: failed.view, error: failed.error });
    expect(h).toContain('role="alert"');
    expect(h).toContain("core sentence for pending");
    expect(afterStarterAnswer(failed, view("sent", { txHash: TX })).error).toBeNull();
  });
});

describe("the mounted card", () => {
  const roots: Root[] = [];
  afterEach(() => {
    for (const r of roots.splice(0)) act(() => r.unmount());
    vi.restoreAllMocks();
  });

  async function mount(invoke: (cmd: string) => Promise<StarterView>, account: string | null = ON_RECORD) {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    const calls: string[] = [];
    const x: StarterIo = {
      mode: "tauri",
      invoke: async <T,>(cmd: string) => {
        calls.push(cmd);
        return (await invoke(cmd)) as T;
      },
    };
    const el = document.createElement("div");
    const root = createRoot(el);
    roots.push(root);
    await act(async () => {
      root.render(<StarterSaltCard io={x} account={account} />);
    });
    await act(async () => {});
    return { el, calls };
  }
  const click = async (el: HTMLElement, id: string) => {
    const b = el.querySelector(`[data-testid="${id}"]`);
    expect(b, id).not.toBeNull();
    await act(async () => {
      (b as HTMLButtonElement).click();
    });
    await act(async () => {});
  };

  it("signed out on the first read: one read, no card, no alert", async () => {
    const log = vi.spyOn(console, "warn").mockImplementation(() => {});
    const { el, calls } = await mount(async () => {
      throw SIGNED_OUT;
    });
    expect(calls).toEqual(["starter_salt_status"]);
    expect(el.innerHTML).toBe("");
    expect(el.querySelector('[role="alert"]')).toBeNull();
    // The reason is kept for support, in the log only.
    expect(log).toHaveBeenCalledTimes(1);
  });

  it("an expired session on the first read: no card, no alert", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { el, calls } = await mount(async () => {
      throw new Error(EXPIRED);
    });
    expect(calls).toEqual(["starter_salt_status"]);
    expect(el.innerHTML).toBe("");
  });

  it("identity answers 404 for the route (core reports it as not offered): the card is absent", async () => {
    const { el, calls } = await mount(async () => view("unavailable", { amountWei: null, account: null, message: "Starter SALT is not available from Citrate's identity service right now." }));
    expect(calls).toEqual(["starter_salt_status"]);
    expect(el.innerHTML).toBe("");
  });

  it("offered, then the session expires on the claim: the alert is shown beside the state the card had", async () => {
    const { el, calls } = await mount(async (cmd) => {
      if (cmd === "starter_salt_claim") throw EXPIRED;
      return view("eligible", { account: null });
    });
    expect(el.querySelector('[data-testid="starter-salt-claim"]')).not.toBeNull();
    expect(el.querySelector('[role="alert"]')).toBeNull();
    await click(el, "starter-salt-claim");
    expect(calls).toEqual(["starter_salt_status", "starter_salt_claim"]);
    expect(el.querySelector('[role="alert"]')?.textContent).toBe(EXPIRED);
    expect(el.textContent).toContain("core sentence for eligible");
  });
});

describe("which account is paid", () => {
  it("short form of an account, and nothing to say when identity names none", () => {
    expect(shortAccount(ON_RECORD)).toBe("0xa1a1…a1a1");
    expect(starterAccountNote(view("eligible", { account: null }), ON_RECORD)).toBeNull();
    expect(starterAccountNote(view("unavailable", { account: null }), ON_RECORD)).toBeNull();
  });

  it("the account on record is the one this Wallet shows: the card says so, and a payment reads as received", () => {
    const n = starterAccountNote(view("sent", { txHash: TX }), ON_RECORD.toUpperCase().replace("0X", "0x"));
    expect(n?.where).toBe("here");
    expect(n?.text).toContain("0xa1a1…a1a1");
    expect(n?.text).toContain("this Wallet shows");
    const h = html({ view: view("sent", { txHash: TX }), memberAccount: ON_RECORD });
    expect(h).toContain("Starter SALT received");
    expect(h).toContain('data-testid="starter-salt-account"');
    expect(h).not.toContain("different member account");
  });

  it("another account is on record: both are named, and the card does not say received", () => {
    for (const s of ["pending", "sent"] as StarterState[]) {
      const v = view(s, s === "sent" ? { txHash: TX } : {});
      const n = starterAccountNote(v, OTHER);
      expect(n?.where, s).toBe("elsewhere");
      expect(n?.text, s).toContain("0xa1a1…a1a1");
      expect(n?.text, s).toContain("0xb2b2…b2b2");
      expect(n?.text, s).toContain("different member account");
      expect(n?.text, s).toContain("balance on this screen");
      const h = html({ view: v, memberAccount: OTHER });
      expect(h, s).toContain("0xb2b2…b2b2");
      expect(h, s).not.toContain("Starter SALT received");
    }
    expect(starterHeading(view("sent", { txHash: TX }), "elsewhere")).toBe("Starter SALT sent");
    expect(starterHeading(view("sent", { txHash: TX }), "here")).toBe("Starter SALT received");
  });

  it("the Wallet has no member account to compare: the account on record is still named, and nothing is called received here", () => {
    const n = starterAccountNote(view("sent", { txHash: TX }), null);
    expect(n?.where).toBe("unknown");
    expect(n?.text).toContain("0xa1a1…a1a1");
    expect(html({ view: view("sent", { txHash: TX }), memberAccount: null })).toContain("Starter SALT sent");
  });

  it("the payment is reported to the Wallet once, so the balance is read again", async () => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    let paid = 0;
    const x: StarterIo = { mode: "tauri", invoke: async <T,>() => view("sent", { txHash: TX }) as T };
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => {
      root.render(<StarterSaltCard io={x} account={OTHER} onPaid={() => (paid += 1)} />);
    });
    await act(async () => {});
    expect(paid).toBe(1);
    expect(el.textContent).toContain("different member account");
    act(() => root.unmount());
  });
});

describe("plain words", () => {
  it("the card's own source carries no status number and no raw code in a sentence", () => {
    const src = readFileSync("src/wallet/StarterSaltCard.tsx", "utf8") + readFileSync("src/wallet/starterSalt.ts", "utf8");
    for (const raw of ["answered ", "HTTP ", "auth:", "404", "503"]) expect(src, raw).not.toContain(raw);
  });
});
