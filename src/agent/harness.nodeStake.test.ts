// HERMES-TOOLS-066 (lead, Core 0.6.6): on a NodeGrantPool network (TOK1B) the agent answers stake
// questions from the node bond stake, NodeGrantPool.stakeOf(tokenId) (the node grant read the Wallet
// shows since UI-RECONCILE-066), labelled as the node bond stake. The r1007 ValidatorRegistry has no
// contract there, so it is never named or read for the figure. Unknown stays "not read yet".
import { afterEach, describe, expect, it } from "vitest";
import { agentStake, createDemoProvider, stakeLabel, type AgentContext, type ToolCall } from "./harness";
import { store } from "../shell/store";
import { nodeBondStakeSalt, readNodeBondStake } from "../wallet/nodeBondStake";
import { nodeGrantNetwork, type NodeGrantIo, type NodeGrantStatus } from "../wallet/nodeGrant";

const base: AgentContext = {
  height: 870_100,
  peers: 6,
  nodeState: "synced",
  staked: null,
  liquid: 1.5,
  claimable: null,
  rewardsTotal: null,
  walletAddr: "0xabc0000000000000000000000000000000000def",
  tier: "member",
};

async function ask(ctx: AgentContext, prompt: string): Promise<string> {
  const provider = createDemoProvider(() => ctx);
  let streamed = "";
  await provider.send({
    messages: [{ role: "user", content: prompt }],
    callbacks: { onStatus: () => {}, onToken: (t: string) => (streamed += t), onToolCall: async (_c: ToolCall) => "ok" },
  });
  return streamed;
}

const status = (stakeWei: string | null): NodeGrantStatus => ({
  available: true,
  reason: null,
  pool: "0x1111111111111111111111111111111111111111",
  tokenId: "7",
  memberStatus: 1,
  bondStatus: "active",
  grantedWei: "32000000000000000000000",
  ownStakeWei: "0",
  unbondAt: 0,
  bondOwner: null,
  bondRequirementWei: "32000000000000000000000",
  stakeWei,
});

const io = (r: NodeGrantStatus | Error): NodeGrantIo => ({
  mode: "tauri",
  invoke: async <T,>(cmd: string): Promise<T> => {
    expect(cmd).toBe("membership_node_grant_status");
    if (r instanceof Error) throw r;
    return r as T;
  },
});

describe("the agent's staked figure is named by its source", () => {
  it("TOK1B uses the node bond stake; r1007 the ValidatorRegistry; unknown stays null", () => {
    expect(agentStake({ nodeGrantNetwork: true, nodeBondStakeSalt: 32000, validatorStakeSalt: 5 })).toEqual({ staked: 32000, stakeSource: "node-bond" });
    expect(agentStake({ nodeGrantNetwork: true, nodeBondStakeSalt: null, validatorStakeSalt: 5 })).toEqual({ staked: null, stakeSource: "node-bond" });
    expect(agentStake({ nodeGrantNetwork: false, nodeBondStakeSalt: 32000, validatorStakeSalt: 5 })).toEqual({ staked: 5, stakeSource: "validator-registry" });
    expect(stakeLabel("node-bond")).toBe("Node bond stake (NodeGrantPool.stakeOf)");
    expect(stakeLabel(undefined)).toBe("Staked in the ValidatorRegistry");
  });

  it("a TOK1B stake question answers with the node bond stake, never the ValidatorRegistry", async () => {
    const text = await ask({ ...base, staked: 32000, stakeSource: "node-bond", grant: null }, "what is my stake?");
    expect(text).toContain("Node bond stake (NodeGrantPool.stakeOf): **32,000 SALT**");
    expect(text).not.toContain("ValidatorRegistry");
  }, 10_000);

  it("an unread TOK1B stake says not read yet, never 0", async () => {
    const text = await ask({ ...base, staked: null, stakeSource: "node-bond" }, "how much is staked?");
    expect(text).toContain("node bond stake (NodeGrantPool.stakeOf) is not read yet");
    expect(text).not.toMatch(/\b0 SALT\b|ValidatorRegistry/);
  }, 10_000);

  it("a TOK1B balance question labels the stake as the node bond stake", async () => {
    const text = await ask({ ...base, staked: 32000, stakeSource: "node-bond" }, "what's my wallet balance?");
    expect(text).toContain("Node bond stake (NodeGrantPool.stakeOf): **32,000 SALT**");
    expect(text).not.toContain("ValidatorRegistry");
  }, 10_000);

  it("an r1007 context keeps the ValidatorRegistry wording", async () => {
    const text = await ask({ ...base, staked: 10, grant: null }, "what is my stake?");
    expect(text).toContain("Staked in the ValidatorRegistry: **10 SALT**");
  }, 10_000);
});

describe("the store's snapshot reads NodeGrantPool.stakeOf on TOK1B", () => {
  afterEach(() => store.setState({ pqAddr: "" }));

  it("the bundled book is a NodeGrantPool network", () => {
    expect(nodeGrantNetwork()).toBe(true);
  });

  it("a stakeOf read becomes the snapshot's staked figure, named node-bond", async () => {
    store.setState({ pqAddr: "0x2222222222222222222222222222222222222222" });
    await readNodeBondStake(store.state.pqAddr, io(status("32000000000000000000000")));
    const snap = store.snapshot();
    expect(snap.staked).toBe(32000);
    expect(snap.stakeSource).toBe("node-bond");
    expect(snap.membership.validatorBonded).toBe("node bond stake, NodeGrantPool.stakeOf");
  });

  it("a failed or missing stakeOf read is not read yet, never zero", async () => {
    store.setState({ pqAddr: "0x2222222222222222222222222222222222222222" });
    await readNodeBondStake(store.state.pqAddr, io(new Error("rpc down")));
    expect(store.snapshot().staked).toBeNull();
    await readNodeBondStake(store.state.pqAddr, io(status(null)));
    expect(store.snapshot().staked).toBeNull();
    expect(store.snapshot().membership.validatorBonded).toBe("not read yet (node bond stake, NodeGrantPool.stakeOf)");
  });

  it("no member account reads nothing and leaves it unread", async () => {
    store.setState({ pqAddr: "" });
    await readNodeBondStake(store.state.pqAddr, io(status("1")));
    expect(store.snapshot().staked).toBeNull();
  });

  it("a stake read for one account is not shown for another", async () => {
    await readNodeBondStake("0x2222222222222222222222222222222222222222", io(status("32000000000000000000000")));
    expect(nodeBondStakeSalt("0x2222222222222222222222222222222222222222")).toBe(32000);
    expect(nodeBondStakeSalt("0x3333333333333333333333333333333333333333")).toBeNull();
    store.setState({ pqAddr: "0x3333333333333333333333333333333333333333" });
    expect(store.snapshot().staked).toBeNull();
  });

  it("the store's public surface is unchanged: the read lives beside it, not on it", () => {
    expect("readNodeBondStake" in store).toBe(false);
  });
});
