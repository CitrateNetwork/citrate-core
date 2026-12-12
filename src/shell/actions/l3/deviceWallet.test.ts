// 0.6.0 fresh-install fix: the device wallet is provisioned with no user action, at launch and on
// entering onboarding S4, not only inside the membership checkout's wallet link.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { readFileSync } from "node:fs";
import { store } from "../../store";
import { bridge } from "../../../bridge";
import { ensureDeviceWallet } from "./deviceWallet";

const EOA = "0x" + "ef".repeat(20);

describe("device wallet provisioning — no user action", () => {
  beforeEach(() => {
    store.setState({ stage: "s3", custodyAddr: "", walletReview: null, toast: null });
  });
  afterEach(() => {
    vi.restoreAllMocks();
    store.setState({ stage: "s0", custodyAddr: "", walletReview: null, toast: null });
  });

  it("a fresh store with no wallet reaching S4 provisions it once and sets custodyAddr", async () => {
    const ensureSpy = vi.spyOn(bridge.wallet, "ensureReady").mockResolvedValue({ address: EOA, created: true });
    const linkSpy = vi.spyOn(bridge.wallet, "linkRequest");
    expect(store.state.custodyAddr).toBe("");

    store.setState({ stage: "s4" });
    // Entering S4 itself asks for the wallet, synchronously, before anything else calls the helper.
    expect(ensureSpy).toHaveBeenCalledTimes(1);
    // A repeated patch while already on S4 is not a second entry.
    store.setState({ stage: "s4" });
    expect(ensureSpy).toHaveBeenCalledTimes(1);
    await vi.waitFor(() => expect(store.state.custodyAddr).toBe(EOA));
    expect(ensureSpy).toHaveBeenCalledTimes(1);
    // Provisioning is not linking: no signing ceremony opens.
    expect(linkSpy).not.toHaveBeenCalled();
    expect(store.state.walletReview).toBeNull();
    expect(store.state.toast).toBeFalsy();
  });

  it("other stage changes do not provision", () => {
    const ensureSpy = vi.spyOn(bridge.wallet, "ensureReady").mockResolvedValue({ address: EOA, created: false });
    store.setState({ stage: "s5" });
    store.setState({ custodyAddr: "" });
    expect(ensureSpy).not.toHaveBeenCalled();
  });

  it("a device that already has a wallet reads it back (created:false): same address, no toast", async () => {
    store.setState({ custodyAddr: EOA });
    const ensureSpy = vi.spyOn(bridge.wallet, "ensureReady").mockResolvedValue({ address: EOA, created: false });
    expect(await ensureDeviceWallet(store)).toBe(true);
    expect(ensureSpy).toHaveBeenCalledTimes(1);
    expect(store.state.custodyAddr).toBe(EOA);
    expect(store.state.toast).toBeFalsy();
  });

  it("overlapping calls share one request; a later call asks again", async () => {
    let resolve: (v: { address: string; created: boolean }) => void = () => {};
    const ensureSpy = vi.spyOn(bridge.wallet, "ensureReady").mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    );
    const a = ensureDeviceWallet(store);
    const b = ensureDeviceWallet(store);
    expect(a).toBe(b);
    resolve({ address: EOA, created: true });
    expect(await a).toBe(true);
    expect(ensureSpy).toHaveBeenCalledTimes(1);
    ensureSpy.mockResolvedValueOnce({ address: EOA, created: false });
    expect(await ensureDeviceWallet(store)).toBe(true);
    expect(ensureSpy).toHaveBeenCalledTimes(2);
  });

  it("a failure is said as a toast, invents no address and resolves false", async () => {
    vi.spyOn(bridge.wallet, "ensureReady").mockRejectedValue(new Error("keyring unavailable"));
    expect(await ensureDeviceWallet(store)).toBe(false);
    expect(store.state.custodyAddr).toBe("");
    expect(String(store.getSnapshot().toast ?? "")).toMatch(/^Wallet setup unavailable: .*keyring unavailable/);
  });
});

describe("launch provisions the device wallet (store.start, desktop app)", () => {
  // store.start() runs its Tauri block only in the packaged app, so its order is read from source,
  // as the L3-WP00 launch characterization does.
  const STORE = readFileSync("src/shell/store.ts", "utf8");
  const open = STORE.indexOf("\n  start(): void {\n");
  const body = STORE.slice(open, STORE.indexOf("\n  }\n", open + 1)).replace(/\s+/g, " ");

  it("after the device-bound unlock, once, and before the wallet reads", () => {
    const unlock = body.indexOf("void this.custodyEnsureUnlocked().finally(() => {");
    const provision = body.indexOf("void ensureDeviceWallet(this).finally(() => {");
    const balances = body.indexOf("void this.refreshWallet();");
    expect(unlock).toBeGreaterThan(0);
    expect(provision).toBeGreaterThan(unlock);
    expect(balances).toBeGreaterThan(provision);
    expect(body.split("ensureDeviceWallet(").length - 1).toBe(1);
  });
});
