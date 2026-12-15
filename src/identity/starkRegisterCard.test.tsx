// MINT-062 follow-up (0.6.2): the live membership card around a registration. The poll ends on a
// sign-in or limit answer and says why; a register that outlives its deadline says it may or may
// not have been recorded and leaves Check again on offer; a successful poll read does not clear
// an unrelated error line.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { StarkIo } from "./starkMembership";
import { POLL_MS, REGISTER_UNSURE } from "./starkRegister";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Answer = (args?: Record<string, unknown>) => unknown;
const on: Record<string, Answer> = {};
const calls: string[] = [];
const io: StarkIo = {
  mode: "tauri",
  invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
    calls.push(cmd);
    const f = on[cmd];
    if (!f) throw new Error(`unexpected command ${cmd}`);
    return (await f(args)) as T;
  },
  listen: async () => () => {},
};

vi.mock("./starkMembership", async (orig) => ({
  ...(await orig<typeof import("./starkMembership")>()),
  defaultStarkIo: async () => io,
}));

const { StarkMembershipCard } = await import("./StarkMembershipCard");

const ATTESTOR = "0x" + "a7".repeat(20);
const view = (state: string, over: Record<string, unknown> = {}) => ({
  state,
  kycStatus: state === "none" ? null : "verified",
  kycExpiresAt: null,
  attestor: state === "none" ? null : ATTESTOR,
  leafIndex: null,
  mintReady: false,
  message: `standing: ${state}`,
  ...over,
});
const timeout = (cmd: string, ms: number) => Object.assign(new Error(`command "${cmd}" timed out after ${ms}ms`), { name: "InvokeTimeout", command: cmd, ms });

let root: Root | null = null;
let host: HTMLDivElement | null = null;
const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
};
async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<StarkMembershipCard />);
  });
  await flush();
}
const q = (id: string) => host?.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const count = (cmd: string) => calls.filter((c) => c === cmd).length;
async function tick(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
  await flush();
}

function script(over: Record<string, Answer>) {
  for (const k of Object.keys(on)) delete on[k];
  calls.length = 0;
  Object.assign(on, {
    membership_stark_identity: () => ({ commitment: "0x" + "ab".repeat(48) }),
    membership_pq_account: () => ({ address: null, guardians: 0 }),
    ...over,
  });
}

afterEach(async () => {
  await act(async () => {
    root?.unmount();
  });
  host?.remove();
  root = null;
  host = null;
  vi.useRealTimers();
});

describe("Feature (M2): the poll stops on an answer that will not change", () => {
  it.each([
    ["the sign-in has ended", { message: "Your Citrate sign-in has expired. Sign in again, then try again.", stop: "sign-in" }],
    ["the hourly limit is reached", { message: "Core has asked Citrate about your registration too many times this hour. Check again in an hour; nothing needs to be redone.", stop: "rate-limit" }],
  ])("Given a queued registration, when %s, then the card stops asking, says why, and offers Check again", async (_l, refusal) => {
    vi.useFakeTimers();
    let n = 0;
    script({
      membership_stark_registration: () => {
        n++;
        if (n === 1) return view("queued");
        throw refusal;
      },
    });
    await mount();
    expect(q("stark-registration-waiting")).toBeTruthy();
    expect(q("stark-check-again")).toBeNull();
    await tick(POLL_MS + 10);
    expect(count("membership_stark_registration")).toBe(2);
    expect(q("stark-registration-error")?.textContent).toBe(refusal.message);
    expect(q("stark-registration-stopped")).toBeTruthy();
    expect(q("stark-registration-waiting")).toBeNull();
    expect(q("stark-check-again")).toBeTruthy();
    // No further reads, however long the member stays.
    await tick(10 * POLL_MS);
    expect(count("membership_stark_registration")).toBe(2);
  });

  it("Given the poll was stopped, when the member checks again and identity answers, then the poll runs again", async () => {
    vi.useFakeTimers();
    let n = 0;
    script({
      membership_stark_registration: () => {
        n++;
        if (n === 2) throw { message: "Your Citrate sign-in has expired. Sign in again, then try again.", stop: "sign-in" };
        return view("queued");
      },
    });
    await mount();
    await tick(POLL_MS + 10);
    expect(q("stark-check-again")).toBeTruthy();
    await act(async () => {
      q("stark-check-again")?.click();
    });
    await flush();
    expect(count("membership_stark_registration")).toBe(3);
    expect(q("stark-registration-error")).toBeNull();
    expect(q("stark-registration-waiting")).toBeTruthy();
    expect(q("stark-check-again")).toBeNull();
    await tick(POLL_MS + 10);
    expect(count("membership_stark_registration")).toBe(4);
  });

  it("Given a failure that may pass by itself, then the poll goes on", async () => {
    vi.useFakeTimers();
    let n = 0;
    script({
      membership_stark_registration: () => {
        n++;
        if (n === 2) throw { message: "Citrate's membership service is starting up. Try again in a few minutes.", stop: null };
        return view("queued");
      },
    });
    await mount();
    await tick(POLL_MS + 10);
    expect(q("stark-registration-error")?.textContent).toContain("starting up");
    expect(q("stark-registration-stopped")).toBeNull();
    await tick(POLL_MS + 10);
    expect(count("membership_stark_registration")).toBe(3);
    // The next good read clears the registration's own line.
    expect(q("stark-registration-error")).toBeNull();
  });
});

describe("Feature (M1): a register that outlives its deadline", () => {
  it("says it may or may not have been recorded, shows no internal text, and offers Check again", async () => {
    vi.useFakeTimers();
    let registered = false;
    script({
      membership_stark_registration: () => (registered ? view("queued") : view("none")),
      membership_stark_register: () => {
        // identity recorded it; the answer did not arrive in time.
        registered = true;
        throw timeout("membership_stark_register", 20000);
      },
    });
    await mount();
    await act(async () => {
      q("stark-register")?.click();
    });
    await flush();
    const line = q("stark-registration-error")?.textContent ?? "";
    expect(line).toBe(REGISTER_UNSURE);
    expect(host?.textContent).not.toContain("membership_stark_register");
    expect(host?.textContent).not.toContain("timed out after");
    expect(host?.textContent).not.toContain("Nothing was registered");
    expect(q("stark-check-again")).toBeTruthy();
    // Check again finds it was recorded.
    await act(async () => {
      q("stark-check-again")?.click();
    });
    await flush();
    expect(q("stark-registration-status")?.textContent).toBe("standing: queued");
    expect(q("stark-registration-error")).toBeNull();
    expect(q("stark-register")).toBeNull();
  });
});

describe("Feature (M5): a poll read does not clear an unrelated error", () => {
  it("Given the account read failed at mount, when the poll reads the standing, then the account's line is still shown", async () => {
    vi.useFakeTimers();
    script({
      membership_stark_registration: () => view("queued"),
      membership_pq_account: () => {
        throw new Error("Core could not read your member account.");
      },
    });
    await mount();
    expect(q("stark-error")?.textContent).toBe("Core could not read your member account.");
    await tick(POLL_MS + 10);
    expect(count("membership_stark_registration")).toBe(2);
    expect(q("stark-error")?.textContent).toBe("Core could not read your member account.");
    await tick(POLL_MS + 10);
    expect(q("stark-error")?.textContent).toBe("Core could not read your member account.");
  });

  it("Given the first registration read failed, then its line is the registration's own and Check again is offered", async () => {
    vi.useFakeTimers();
    script({
      membership_stark_registration: () => {
        throw { message: "Core could not reach Citrate's identity service. Check your connection and try again.", stop: null };
      },
    });
    await mount();
    expect(q("stark-registration-error")?.textContent).toContain("could not reach Citrate's identity service");
    expect(q("stark-error")).toBeNull();
    expect(q("stark-check-again")).toBeTruthy();
    expect(q("stark-register")).toBeNull();
  });
});
