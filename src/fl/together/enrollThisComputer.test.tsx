// L8-WP11d: the three enrollment controls, from core's answers only (L8-WP05 commands faked in
// their Rust shapes). Each test names the source it reads.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { TogetherRounds, TrainTogetherDomain, WorkerBindingRequest, WorkerJoinFile, WorkerKeyStatus } from "../../bridge/lanes/l8";
import type { CeremonyView } from "../../bridge/types";
import { EnrollThisComputer } from "./EnrollThisComputer";
import { ENROLL_ORIGIN } from "./enroll";

const WALLET = "0x5b02" + "0".repeat(32) + "19fe";
const FRL = "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5";
const KEY: WorkerKeyStatus = { address: "0x" + "22".repeat(20), createdAt: 1 };
const B: WorkerBindingRequest = { chainId: 40204, market: "0x" + "11".repeat(20), device: KEY.address, wallet: WALLET, digest: "0x" + "ab".repeat(32) };
const VIEW: CeremonyView = { id: "7", origin: ENROLL_ORIGIN, kind: "personal_sign", chainId: 40204, decoded: { action: "Sign 32 raw bytes (binary message)", cost: "no funds moved", destination: ENROLL_ORIGIN }, requiresRawAck: false };
const CLUSTER = "0x" + "39".repeat(32);
const FILE: WorkerJoinFile = { v: 1, chain_id: 40204, ledger: FRL, cluster_id: CLUSTER, device: KEY.address, label: "Studio Mac", issued_at: 5, binding: { wallet: WALLET, market: B.market, signature: "0x" + "cd".repeat(65) }, signature: "0x" + "ef".repeat(65) };
const LISTED: TogetherRounds = {
  state: "listed",
  operator: "Citrate",
  coordinatorUrl: "https://fl.citrate.ai",
  issuedAt: 1,
  rounds: [{ roundId: "r1", title: "Public round 1", kind: "open", groupHash: null, baseModelSha256: "a", startAdapterSha256: "b", dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: CLUSTER, ordinal: 1, configHash: "c", terms: null }],
};

function tt(o: { key?: WorkerKeyStatus | null; rounds?: TogetherRounds; join?: () => Promise<WorkerJoinFile> } = {}) {
  let k = o.key === undefined ? null : o.key;
  return {
    rounds: vi.fn(async () => o.rounds ?? ({ state: "notPublished", reason: "the coordinator is not running" } as TogetherRounds)),
    workerKeyStatus: vi.fn(async () => k),
    workerKeyCreate: vi.fn(async () => (k = KEY)),
    workerBindingRequest: vi.fn(async () => B),
    workerJoinRequest: vi.fn(o.join ?? (async () => FILE)),
  };
}

async function mount(o: { tt?: ReturnType<typeof tt>; wallet?: string; ledger?: string | null; answer?: string } = {}) {
  const d = o.tt ?? tt();
  const signing = { request: vi.fn(async () => VIEW), approve: vi.fn(async () => ({ sigHex: FILE.binding.signature, kind: "personal_sign" as const })), reject: vi.fn(async () => {}) };
  const requestSig = vi.fn(async () => o.answer ?? "approved");
  const save = vi.fn(async (name: string) => `Saved ${name} to Downloads`);
  const copy = vi.fn(async () => {});
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () =>
    root.render(
      <EnrollThisComputer tt={d as unknown as TrainTogetherDomain} signing={signing} requestSig={requestSig} wallet={o.wallet ?? WALLET} ledger={o.ledger === undefined ? FRL : o.ledger} save={save} copy={copy} />,
    ),
  );
  const button = (t: string) => [...el.querySelectorAll("button")].find((x) => x.textContent?.trim() === t) as HTMLButtonElement | undefined;
  const click = async (t: string) => {
    const b = button(t);
    if (!b) throw new Error("no button " + t);
    await act(async () => b.click());
  };
  const type = async (aria: string, v: string) => {
    const i = el.querySelector(`[aria-label="${aria}"]`) as HTMLInputElement;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      set.call(i, v);
      i.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  return { el, d, signing, requestSig, save, copy, button, click, type, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("EnrollThisComputer (L8-WP11d)", () => {
  it("set_up_shows_address_only: fl_worker_key_create, then the address core gave", async () => {
    const m = await mount();
    expect(m.el.querySelector('[data-testid="enroll-address"]')).toBeNull();
    expect(m.button("Link your wallet")).toBeUndefined();
    await m.click("Set up this computer for training");
    expect(m.d.workerKeyCreate).toHaveBeenCalledTimes(1);
    expect(m.el.querySelector('[data-testid="enroll-address"]')!.textContent).toContain("0x22222222");
    expect(m.button("Set up this computer for training")).toBeUndefined();
    m.done();
  });

  it("an existing key is read, never made again", async () => {
    const m = await mount({ tt: tt({ key: KEY }) });
    expect(m.button("Set up this computer for training")).toBeUndefined();
    expect(m.d.workerKeyCreate).not.toHaveBeenCalled();
    m.done();
  });

  it("a failed key read says why (browser preview, store error)", async () => {
    const d = tt();
    d.workerKeyStatus.mockRejectedValueOnce(new Error("the browser preview has no sealed FL worker key store"));
    const m = await mount({ tt: d });
    expect(m.el.textContent).toContain("the browser preview has no sealed FL worker key store");
    expect(m.button("Set up this computer for training")).toBeUndefined();
    m.done();
  });

  it("link_goes_through_one_card_then_the_ceremony", async () => {
    const m = await mount({ tt: tt({ key: KEY }) });
    await m.click("Link your wallet");
    expect(m.d.workerBindingRequest).toHaveBeenCalledWith(WALLET);
    expect(m.requestSig).toHaveBeenCalledTimes(1);
    expect(m.signing.approve).toHaveBeenCalledWith("7", false);
    expect(m.el.querySelector('[data-testid="enroll-linked"]')).not.toBeNull();
    m.done();
  });

  it("a declined card signs nothing and says so", async () => {
    const m = await mount({ tt: tt({ key: KEY }), answer: "rejected" });
    await m.click("Link your wallet");
    expect(m.signing.approve).not.toHaveBeenCalled();
    expect(m.el.querySelector('[data-testid="enroll-declined"]')!.textContent).toContain("Nothing was signed");
    expect(m.button("Make my join file")).toBeUndefined();
    m.done();
  });

  it("no wallet: the link control is off", async () => {
    const m = await mount({ tt: tt({ key: KEY }), wallet: "" });
    expect(m.button("Link your wallet")!.disabled).toBe(true);
    m.done();
  });

  it("join_uses_the_listed_rounds_cluster: no cluster field while a round is listed", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED }) });
    await m.click("Link your wallet");
    expect(m.el.querySelector('[data-testid="enroll-cluster-field"]')).toBeNull();
    await m.type("Name this computer", "Studio Mac");
    await m.click("Make my join file");
    expect(m.d.workerJoinRequest).toHaveBeenCalledWith({ chainId: 40204, ledger: FRL, clusterId: CLUSTER, label: "Studio Mac", wallet: WALLET, bindingSignature: FILE.binding.signature });
    m.done();
  });

  it("cluster_field_only_while_no_round_is_listed (round 1 on the new chain), with the reason", async () => {
    const m = await mount({ tt: tt({ key: KEY }) });
    await m.click("Link your wallet");
    const field = m.el.querySelector('[data-testid="enroll-cluster-field"]')!;
    expect(field.textContent).toContain("the coordinator is not running");
    await m.type("Name this computer", "Studio Mac");
    expect(m.button("Make my join file")!.disabled).toBe(true);
    await m.type("Cluster id", CLUSTER.toUpperCase().replace("0X", "0x"));
    expect(m.button("Make my join file")!.disabled).toBe(false);
    await m.click("Make my join file");
    expect(m.d.workerJoinRequest.mock.calls[0][0].clusterId).toBe(CLUSTER);
    m.done();
  });

  // SEC6-10 (lead decision 2026-11-30): the operator sees this name next to the wallet, so the field
  // says so and starts with a random name that does not identify the member.
  it("the computer name says the operator sees it and starts random, not identifying", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED }) });
    await m.click("Link your wallet");
    const input = m.el.querySelector('[aria-label="Name this computer"]') as HTMLInputElement;
    expect(input.value).toMatch(/^Computer [0-9a-f]{6}$/);
    const hint = m.el.querySelector('[data-testid="enroll-label-hint"]')!.textContent!;
    expect(hint).toContain("The round's operator sees this name with your wallet");
    expect(hint).toContain("does not identify you");
    // The default is enough to make the join file, and it is what core receives.
    await m.click("Make my join file");
    expect(m.d.workerJoinRequest.mock.calls[0][0].label).toBe(input.value);
    m.done();
  });

  it("no ledger in the book: no join file, and why", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED }), ledger: null });
    await m.click("Link your wallet");
    await m.type("Name this computer", "Studio Mac");
    expect(m.el.querySelector('[data-testid="enroll-join-problem"]')!.textContent).toContain("FederatedRoundLedger");
    expect(m.button("Make my join file")!.disabled).toBe(true);
    m.done();
  });

  it("join_file_shown_saved_and_copied_exactly_as_core_returned_it", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED }) });
    await m.click("Link your wallet");
    await m.type("Name this computer", "Studio Mac");
    await m.click("Make my join file");
    const shown = m.el.querySelector('[data-testid="enroll-join-json"]')!.textContent!;
    expect(JSON.parse(shown)).toEqual(FILE);
    await m.click("Save");
    expect(m.save).toHaveBeenCalledWith("join-studio-mac.json", shown);
    await m.click("Copy");
    expect(m.copy).toHaveBeenCalledWith(shown);
    expect(m.el.textContent).toContain("It holds no secret.");
    m.done();
  });

  it("core's refusal of a join file is said, no file shown", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED, join: () => Promise.reject(new Error("the binding is not signed by that wallet for this computer")) }) });
    await m.click("Link your wallet");
    await m.type("Name this computer", "Studio Mac");
    await m.click("Make my join file");
    expect(m.el.textContent).toContain("the binding is not signed by that wallet for this computer");
    expect(m.el.querySelector('[data-testid="enroll-join-json"]')).toBeNull();
    m.done();
  });

  it("no_banned_copy: no earn, rewards, USD or amounts", async () => {
    const m = await mount({ tt: tt({ key: KEY, rounds: LISTED }) });
    await m.click("Link your wallet");
    expect(m.el.textContent).not.toMatch(/\bearn|reward|USD|\$|\d\s*SALT/i);
    m.done();
  });
});
