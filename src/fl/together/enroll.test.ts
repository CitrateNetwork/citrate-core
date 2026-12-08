// L8-WP11d: enroll this computer for Train together. The wallet link signs core's 32-byte binding
// message through the SignatureCeremony only after the member approved one card that shows core's
// own fields; the join file is core's, byte for byte.
import { describe, expect, it, vi } from "vitest";
import type { CeremonyView, Signature } from "../../bridge/types";
import type { WorkerBindingRequest, WorkerJoinFile } from "../../bridge/lanes/l8";
import { ENROLL_ORIGIN, joinFileName, joinFileText, joinProblem, linkWallet, type LinkDeps } from "./enroll";

const WALLET = "0x5b02" + "0".repeat(32) + "19fe";
const B: WorkerBindingRequest = {
  chainId: 40204,
  market: "0x" + "11".repeat(20),
  device: "0x" + "22".repeat(20),
  wallet: WALLET,
  digest: "0x" + "ab".repeat(32),
};
const VIEW: CeremonyView = {
  id: "41",
  origin: ENROLL_ORIGIN,
  kind: "personal_sign",
  chainId: 40204,
  decoded: { action: "Sign 32 raw bytes (binary message)", cost: "no funds moved", destination: ENROLL_ORIGIN },
  requiresRawAck: false,
};
const SIG: Signature = { sigHex: "0x" + "cd".repeat(65), kind: "personal_sign" };

function deps(o: { answer?: string; binding?: () => Promise<WorkerBindingRequest>; view?: CeremonyView; approve?: () => Promise<Signature> } = {}) {
  const d = {
    enroll: { workerBindingRequest: vi.fn(o.binding ?? (async () => B)) },
    signing: {
      request: vi.fn(async () => o.view ?? VIEW),
      approve: vi.fn(o.approve ?? (async () => SIG)),
      reject: vi.fn(async () => {}),
    },
    requestSig: vi.fn(async () => o.answer ?? "approved"),
  };
  return d as typeof d & LinkDeps;
}

describe("linkWallet (L8-WP11d)", () => {
  it("ceremony_opened_over_cores_digest: personal_sign of core's message, never one the webview built", async () => {
    const d = deps();
    await linkWallet(d, WALLET);
    expect(d.enroll.workerBindingRequest).toHaveBeenCalledWith(WALLET);
    expect(d.signing.request).toHaveBeenCalledWith({ origin: ENROLL_ORIGIN, kind: "personal_sign", chainId: 40204, raw: B.digest });
  });

  it("card_rows_are_cores_decoded_fields: chain, WorkMarket, this computer, wallet, the ceremony's action and id", async () => {
    const d = deps();
    await linkWallet(d, WALLET);
    const spec = d.requestSig.mock.calls[0][0] as unknown as { rows: { k: string; v: string }[]; cost: string; chainless: boolean };
    const row = (k: string) => spec.rows.find((r) => r.k === k)?.v;
    expect(row("Chain")).toBe("40204");
    expect(row("WorkMarket")).toBe(B.market);
    expect(row("This computer")).toBe(B.device);
    expect(row("Wallet")).toBe(WALLET);
    expect(row("Message")).toBe(B.digest);
    expect(row("Your wallet signs")).toContain("Sign 32 raw bytes (binary message)");
    expect(row("Your wallet signs")).toContain("ceremony 41");
    expect(spec.cost).toMatch(/no funds move/);
    expect(spec.chainless).toBe(true);
    expect(JSON.stringify(spec)).not.toMatch(/\bearn|reward|USD|\$/i);
  });

  it("approve_only_on_approved: one approval of that ceremony id, never raw-acked", async () => {
    const d = deps();
    const out = await linkWallet(d, WALLET);
    expect(d.signing.approve).toHaveBeenCalledTimes(1);
    expect(d.signing.approve).toHaveBeenCalledWith("41", false);
    expect(d.signing.reject).not.toHaveBeenCalled();
    expect(out).toEqual({ kind: "linked", binding: B, signature: SIG.sigHex });
  });

  it.each(["rejected", "expired", ""])("declined_rejects_the_ceremony (%s): nothing is signed", async (answer) => {
    const d = deps({ answer });
    const out = await linkWallet(d, WALLET);
    expect(out).toEqual({ kind: "declined" });
    expect(d.signing.approve).not.toHaveBeenCalled();
    expect(d.signing.reject).toHaveBeenCalledWith("41");
  });

  it("no_wallet_fails_before_core: no binding asked, no ceremony opened", async () => {
    const d = deps();
    const out = await linkWallet(d, "");
    expect(out.kind).toBe("failed");
    expect(d.enroll.workerBindingRequest).not.toHaveBeenCalled();
    expect(d.signing.request).not.toHaveBeenCalled();
  });

  it("cores_reason_when_no_workmarket: shown as said, no ceremony", async () => {
    const d = deps({ binding: () => Promise.reject(new Error("this network has no WorkMarket in the address book yet, so a wallet binding cannot be made")) });
    const out = await linkWallet(d, WALLET);
    expect(out).toEqual({ kind: "failed", reason: "this network has no WorkMarket in the address book yet, so a wallet binding cannot be made" });
    expect(d.signing.request).not.toHaveBeenCalled();
  });

  it("an answer for another wallet or a malformed message is refused before any ceremony", async () => {
    for (const bad of [{ ...B, wallet: "0x" + "99".repeat(20) }, { ...B, digest: "0xabc" }, { ...B, device: "nope" }]) {
      const d = deps({ binding: async () => bad });
      const out = await linkWallet(d, WALLET);
      expect(out.kind).toBe("failed");
      expect(d.signing.request).not.toHaveBeenCalled();
    }
  });

  it("a raw-gated ceremony is rejected, never raw-acked", async () => {
    const d = deps({ view: { ...VIEW, requiresRawAck: true } });
    const out = await linkWallet(d, WALLET);
    expect(out.kind).toBe("failed");
    expect(d.requestSig).not.toHaveBeenCalled();
    expect(d.signing.approve).not.toHaveBeenCalled();
    expect(d.signing.reject).toHaveBeenCalledWith("41");
  });

  it("a signer failure after approval is said, with no signature", async () => {
    const d = deps({ approve: () => Promise.reject(new Error("the vault is locked")) });
    const out = await linkWallet(d, WALLET);
    expect(out).toEqual({ kind: "failed", reason: "the vault is locked" });
  });
});

describe("the join file (L8-WP11d)", () => {
  const F: WorkerJoinFile = {
    v: 1,
    chain_id: 40204,
    ledger: "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5",
    cluster_id: "0x" + "39".repeat(32),
    device: B.device,
    label: "Studio Mac",
    issued_at: 1796011588,
    binding: { wallet: WALLET, market: B.market, signature: SIG.sigHex },
    signature: "0x" + "ef".repeat(65),
  };

  it("join_file_text_is_cores_json: same fields, same values, nothing added", () => {
    const text = joinFileText(F);
    expect(JSON.parse(text)).toEqual(F);
    expect(text.endsWith("\n")).toBe(true);
  });

  it("join_file_name_is_safe", () => {
    expect(joinFileName("Studio Mac")).toBe("join-studio-mac.json");
    expect(joinFileName("../../etc/x")).toBe("join-etc-x.json");
    expect(joinFileName("  ")).toBe("join-this-computer.json");
  });

  it("join_problem names what is missing", () => {
    const ok = { ledger: F.ledger, clusterId: F.cluster_id, label: "Studio Mac" };
    expect(joinProblem(ok)).toBeNull();
    expect(joinProblem({ ...ok, ledger: null })).toMatch(/FederatedRoundLedger/);
    expect(joinProblem({ ...ok, clusterId: "0x1234" })).toMatch(/cluster id/);
    expect(joinProblem({ ...ok, clusterId: "0x" + "0".repeat(64) })).toMatch(/cluster id/);
    expect(joinProblem({ ...ok, label: "" })).toMatch(/name/);
    expect(joinProblem({ ...ok, label: "x".repeat(65) })).toMatch(/name/);
  });
});
