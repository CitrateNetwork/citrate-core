// SEND-FIX2 S1 (0.6.2): settlement of a held send does not depend on the Send form. While a hold
// is shown the Wallet asks core on a timer, once more at the hold's stated end, and whenever the
// member presses "Check again"; at the stated end the form is usable again even if core keeps
// listing the call.
import { describe, it, expect, vi, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { usePqHold } from "./usePqHold";
import { PQ_HOLD_CHECK_MS, holdLine, type PqHold } from "./pqHold";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const HASH = "0x" + "42".repeat(32);
const MEMBER = "0x" + "a1".repeat(20);
const NET = "0x" + "e3".repeat(32);

interface Shown {
  pqUnresolved: PqHold | null;
  netKey: string;
  pqAddr: string;
}

/** The Send card's hold part, as Wallet.tsx draws it. */
function Card({ store, s }: { store: { refreshWallet: () => Promise<void> }; s: Shown }) {
  const h = usePqHold(store, s, true);
  return (
    <div>
      {h.hold && <p data-testid="send-blocked">{holdLine(h.hold, h.now)}</p>}
      {h.hold && (
        <button data-testid="send-check-again" onClick={h.checkAgain} disabled={h.checking}>
          {h.checking ? "Checking…" : "Check again"}
        </button>
      )}
      <button data-testid="review" disabled={!!h.hold}>
        Review
      </button>
    </div>
  );
}

let root: Root | null = null;
let host: HTMLDivElement | null = null;
async function mount(el: React.ReactElement): Promise<HTMLDivElement> {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(el);
  });
  return host;
}
const q = (id: string) => host?.querySelector(`[data-testid="${id}"]`) as HTMLButtonElement | null;

afterEach(async () => {
  await act(async () => {
    root?.unmount();
  });
  host?.remove();
  root = null;
  host = null;
  vi.useRealTimers();
});

const state = (hold: Partial<PqHold> | null): Shown => ({
  pqUnresolved: hold ? { hash: HASH, to: MEMBER, valueWei: "1", label: "send of 1 SALT", sentAtMs: Date.now(), fromCore: true, net: NET, account: MEMBER, ...hold } : null,
  netKey: NET,
  pqAddr: MEMBER,
});

describe("Feature: a held send is settled without the Send form", () => {
  it("Given a hold is shown, then core is asked on a timer with nobody pressing anything", async () => {
    vi.useFakeTimers();
    const refreshWallet = vi.fn(async () => {});
    await mount(<Card store={{ refreshWallet }} s={state({ endsAtMs: Date.now() + 10 * 60_000 })} />);
    expect(q("review")?.disabled).toBe(true);
    expect(refreshWallet).toHaveBeenCalledTimes(0);
    await act(async () => {
      vi.advanceTimersByTime(PQ_HOLD_CHECK_MS + 10);
    });
    expect(refreshWallet).toHaveBeenCalledTimes(1);
    await act(async () => {
      vi.advanceTimersByTime(2 * PQ_HOLD_CHECK_MS);
    });
    expect(refreshWallet).toHaveBeenCalledTimes(3);
  });

  it("Given the stated end arrives and core still lists the call, then the form is usable again and core is asked once more", async () => {
    vi.useFakeTimers();
    const refreshWallet = vi.fn(async () => {});
    // Core keeps listing the record (the store keeps the same hold): only the clock moves.
    await mount(<Card store={{ refreshWallet }} s={state({ endsAtMs: Date.now() + 20_000 })} />);
    expect(q("review")?.disabled).toBe(true);
    expect(q("send-blocked")?.textContent).toContain("The wait ends by ");
    await act(async () => {
      vi.advanceTimersByTime(20_000 + 300);
    });
    expect(refreshWallet).toHaveBeenCalledTimes(1);
    expect(q("review")?.disabled).toBe(false);
    expect(q("send-blocked")).toBeNull();
    expect(q("send-check-again")).toBeNull();
  });

  it("Given the member presses Check again, then core is asked at once and the button says it is checking", async () => {
    vi.useFakeTimers();
    let done: () => void = () => {};
    const refreshWallet = vi.fn(() => new Promise<void>((res) => (done = res)));
    await mount(<Card store={{ refreshWallet }} s={state({ endsAtMs: Date.now() + 10 * 60_000 })} />);
    const again = q("send-check-again");
    expect(again?.textContent).toBe("Check again");
    await act(async () => {
      again?.click();
    });
    expect(refreshWallet).toHaveBeenCalledTimes(1);
    expect(q("send-check-again")?.textContent).toBe("Checking…");
    expect(q("send-check-again")?.disabled).toBe(true);
    await act(async () => {
      done();
    });
    expect(q("send-check-again")?.textContent).toBe("Check again");
  });

  it("Given a read that fails, then the timer goes on and nothing is thrown", async () => {
    vi.useFakeTimers();
    const refreshWallet = vi.fn(async () => {
      throw new Error("the network is down");
    });
    await mount(<Card store={{ refreshWallet }} s={state({ endsAtMs: Date.now() + 10 * 60_000 })} />);
    await act(async () => {
      vi.advanceTimersByTime(2 * PQ_HOLD_CHECK_MS + 10);
    });
    expect(refreshWallet).toHaveBeenCalledTimes(2);
    expect(q("review")?.disabled).toBe(true);
  });

  it("Given nothing is held, or the hold is another network's, then nothing is asked and the form is open", async () => {
    vi.useFakeTimers();
    const refreshWallet = vi.fn(async () => {});
    await mount(<Card store={{ refreshWallet }} s={state(null)} />);
    await act(async () => {
      vi.advanceTimersByTime(3 * PQ_HOLD_CHECK_MS);
    });
    expect(refreshWallet).not.toHaveBeenCalled();
    expect(q("review")?.disabled).toBe(false);
    await act(async () => {
      root?.render(<Card store={{ refreshWallet }} s={{ ...state({ endsAtMs: Date.now() + 10 * 60_000 }), netKey: "0x" + "bb".repeat(32) }} />);
    });
    expect(q("review")?.disabled).toBe(false);
    expect(q("send-blocked")).toBeNull();
  });
});
