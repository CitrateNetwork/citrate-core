import { describe, expect, it } from "vitest";
import { createNodeEnrollment, enrollOfferKey, enrollProgress, enrollReviewLabel, hookPhaseOf, mayArm, nextEnrollCall, readEnrollStatus, type EnrollHost, type EnrollStatus } from "./nodeEnroll";

const base: EnrollStatus = {
  state: "register-node",
  sentence: "Ready to produce: approve once to register this node as your producer (step 1 of 2).",
  step: "registerNode",
  holder: "0x" + "a1".repeat(20),
  tokenId: "0x" + "00".repeat(31) + "05",
  edKey: "0x" + "33".repeat(32),
  nodeId: "0x" + "98".repeat(32),
  verifierDeployed: true,
};

describe("L0-WP36 node enrollment (app side)", () => {
  it("offers each approval once per token, node and step", () => {
    expect(enrollOfferKey(base)).toBe(`${base.tokenId}:${base.nodeId}:registerNode`);
    expect(enrollOfferKey({ ...base, state: "bind-keys", step: "bindKeys" })).toBe(`${base.tokenId}:${base.nodeId}:bindKeys`);
    expect(enrollOfferKey({ ...base, state: "enrolled", step: null })).toBeNull();
    expect(enrollOfferKey({ ...base, tokenId: null })).toBeNull();
  });

  it("arms only an enrolled node", () => {
    expect(mayArm({ ...base, state: "enrolled", step: null })).toBe(true);
    for (const state of ["register-node", "bind-keys", "no-member-token", "token-not-live", "keys-on-another-node"] as const) {
      expect(mayArm({ ...base, state })).toBe(false);
    }
    expect(mayArm(null)).toBe(false);
  });

  it("maps states to progress words (token, enrolling, enrolled)", () => {
    expect(enrollProgress(null)).toBe("unknown");
    expect(enrollProgress({ ...base, state: "no-member-token" })).toBe("no-token");
    expect(enrollProgress({ ...base, state: "network-not-open" })).toBe("enrolling");
    expect(enrollProgress({ ...base, state: "enrolled" })).toBe("enrolled");
    expect(enrollProgress({ ...base, state: "keys-on-another-node" })).toBe("blocked");
  });

  it("labels the two registry calls", () => {
    expect(enrollReviewLabel("registerNode")).toMatch(/register this node/);
    expect(enrollReviewLabel("bindKeys")).toMatch(/bind this node's keys/);
  });

  it("calls the two core commands by name, with no arguments", async () => {
    const seen: Array<[string, unknown]> = [];
    const io = {
      invoke: async <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
        seen.push([cmd, args]);
        return (cmd === "node_enroll_status" ? base : { step: "registerNode", to: "0x00", valueWei: "0", data: "0xb8cdbcfe" }) as T;
      },
    };
    await readEnrollStatus(io);
    const call = await nextEnrollCall(io);
    expect(seen).toEqual([
      ["node_enroll_status", undefined],
      ["node_enroll_next_call", undefined],
    ]);
    expect(call.valueWei).toBe("0");
  });
});


function host(status: EnrollStatus, over: Partial<EnrollHost> = {}) {
  const log: string[] = [];
  let reviewOpen = false;
  let armed = false;
  let clock = 0;
  const io = {
    invoke: async <T,>(cmd: string): Promise<T> => {
      log.push(cmd);
      return (cmd === "node_enroll_status" ? status : { step: status.step ?? "", to: "0xreg", valueWei: "0", data: "0xb8cdbcfe" }) as T;
    },
  };
  const h: EnrollHost = {
    pqIo: async () => io,
    earlierBlocks: async () => null,
    prepare: async (_io, call) => {
      log.push("prepare:" + call.data.slice(0, 10));
      return { ready: true };
    },
    openReview: (label) => {
      log.push("review:" + label);
      reviewOpen = true;
    },
    reviewOpen: () => reviewOpen,
    armed: () => armed,
    arm: async () => {
      log.push("arm");
      armed = true;
      return true;
    },
    now: () => clock,
    ...over,
  };
  return { h, log, close: () => (reviewOpen = false), advance: (ms: number) => (clock += ms) };
}

describe("L0-WP36 enrollment driver", () => {
  it("opens the registerNode review once in auto mode and again on a direct call", async () => {
    const t = host(base);
    const e = createNodeEnrollment(t.h);
    await e.tick();
    expect(t.log).toEqual(["node_enroll_status", "node_enroll_next_call", "prepare:0xb8cdbcfe", "review:Producer enrollment · register this node (1 of 2)"]);
    t.close();
    t.advance(60_000);
    await e.tick();
    expect(t.log.filter((l) => l.startsWith("review")).length).toBe(1);
    await e.enrollNodeIfReady();
    expect(t.log.filter((l) => l.startsWith("review")).length).toBe(2);
  });

  it("never opens a review over another one, and waits for an earlier call", async () => {
    const t = host(base, { reviewOpen: () => true });
    await createNodeEnrollment(t.h).tick();
    expect(t.log).toEqual(["node_enroll_status"]);
    const u = host(base, { earlierBlocks: async () => "an earlier call is pending" });
    await createNodeEnrollment(u.h).enrollNodeIfReady();
    expect(u.log).toEqual(["node_enroll_status"]);
  });

  it("arms an enrolled node and asks nothing", async () => {
    const t = host({ ...base, state: "enrolled", step: null });
    await createNodeEnrollment(t.h).enrollNodeIfReady({ auto: true });
    expect(t.log).toEqual(["node_enroll_status", "arm"]);
  });

  it("does nothing off a member-account network", async () => {
    const t = host(base, { pqIo: async () => null });
    const e = createNodeEnrollment(t.h);
    expect(await e.enrollNodeIfReady()).toBeNull();
    expect((await e.hook.read()).phase).toBe("unavailable");
    expect(t.log).toEqual([]);
  });

  it("the onboarding hook reads idle, then needs-approval while its review is open, then done", async () => {
    let status: EnrollStatus = base;
    const t = host(base, {});
    t.h.pqIo = async () => ({
      invoke: async <T,>(cmd: string): Promise<T> => (cmd === "node_enroll_status" ? status : { step: "registerNode", to: "0xreg", valueWei: "0", data: "0xb8cdbcfe" }) as T,
    });
    const e = createNodeEnrollment(t.h);
    expect((await e.hook.read()).phase).toBe("idle");
    await e.hook.run();
    expect(await e.hook.read()).toEqual({ phase: "needs-approval", text: base.sentence });
    status = { ...base, state: "enrolled", step: null, sentence: "Enrolled" };
    expect((await e.hook.read()).phase).toBe("done");
  });

  it("maps every state to a hook phase", () => {
    expect(hookPhaseOf({ ...base, state: "no-member-token" }, false)).toBe("idle");
    expect(hookPhaseOf({ ...base, state: "network-not-open" }, false)).toBe("running");
    expect(hookPhaseOf({ ...base, state: "not-this-network" }, false)).toBe("unavailable");
    expect(hookPhaseOf({ ...base, state: "keys-on-another-node" }, false)).toBe("failed");
    expect(hookPhaseOf({ ...base, state: "bind-keys" }, true)).toBe("needs-approval");
  });
});
