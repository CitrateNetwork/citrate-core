// L0-WP26a: the node grant read's wire call and the row the Wallet and Node pages show.
import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { DESKTOP_ONLY, nodeGrantLine, nodeGrantNetwork, readNodeGrant, type NodeGrantIo, type NodeGrantStatus } from "./nodeGrant";
import { NodeGrantNote, NodeGrantRow } from "./NodeGrantRow";
import shipped from "../../src-tauri/addresses/40204.json";

const ACCOUNT = "0x" + "a1".repeat(20);
const SALT = 10n ** 18n;
const base: NodeGrantStatus = {
  available: true,
  reason: null,
  pool: "0xb5033704675414a784e0b82a4d8dba7e18b635cb",
  tokenId: "7",
  memberStatus: 1,
  bondStatus: "none",
  grantedWei: "0",
  selfStakeWei: "0",
  unbondAt: 0,
  bondOwner: null,
  bondRequirementWei: (200n * SALT).toString(),
};
const read = (over: Partial<NodeGrantStatus>) => ({ kind: "read" as const, status: { ...base, ...over } });

function io(mode: "sim" | "tauri", answer: () => unknown) {
  const calls: [string, Record<string, unknown> | undefined][] = [];
  const x: NodeGrantIo = {
    mode,
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push([cmd, args]);
      return answer() as T;
    },
  };
  return { x, calls };
}

describe("which network shows the node grant rows", () => {
  it("the shipped book (no MembershipStakeVault) does", () => {
    expect(nodeGrantNetwork()).toBe(true);
    expect((shipped.addresses as Record<string, string | undefined>).MembershipStakeVault).toBeUndefined();
  });
  it("an r1007 book keeps the r1007 rows", () => {
    expect(nodeGrantNetwork({ addresses: { MembershipStakeVault: "0x" + "d6".repeat(20), CitrateMemberSBT: "0x" + "88".repeat(20) } })).toBe(false);
  });
});

describe("readNodeGrant", () => {
  it("asks core about the member account and returns what it read", async () => {
    const { x, calls } = io("tauri", () => base);
    expect(await readNodeGrant(x, ACCOUNT)).toEqual({ kind: "read", status: base });
    expect(calls).toEqual([["membership_node_grant_status", { account: ACCOUNT }]]);
  });
  it("sends nothing without a member account", async () => {
    const { x, calls } = io("tauri", () => base);
    expect(await readNodeGrant(x, "")).toEqual({ kind: "no-account" });
    expect(calls).toEqual([]);
  });
  it("is a failed read outside the desktop app, never an invented grant", async () => {
    const { x, calls } = io("sim", () => base);
    expect(await readNodeGrant(x, ACCOUNT)).toEqual({ kind: "failed", message: DESKTOP_ONLY });
    expect(calls).toEqual([]);
  });
  it("turns a refused command into a failed read with its reason", async () => {
    const { x } = io("tauri", () => {
      throw new Error("node grant: the network read failed: timeout");
    });
    expect(await readNodeGrant(x, ACCOUNT)).toEqual({ kind: "failed", message: "node grant: the network read failed: timeout" });
  });
});

describe("nodeGrantLine", () => {
  it("no grant: says so, with the grant size the pool reports", () => {
    const l = nodeGrantLine(read({}));
    expect(l.value).toBe("No node grant");
    expect(l.note).toContain("200 SALT");
    expect(l.note).toContain("Membership #7 has none");
    expect(l.bonded).toBe(false);
  });
  it("no membership token: no grant, and why", () => {
    const l = nodeGrantLine(read({ tokenId: null, memberStatus: 0 }));
    expect(l.value).toBe("No node grant");
    expect(l.note).toContain("no membership token");
  });
  it("an active bond is bonded, never spendable", () => {
    const l = nodeGrantLine(read({ bondStatus: "active", grantedWei: (200n * SALT).toString(), bondOwner: ACCOUNT }));
    expect(l.value).toBe("200 SALT bonded");
    expect(l.note).toContain("not part of your spendable balance");
    expect(l.bonded).toBe(true);
  });
  it("shows the member's own stake when there is one", () => {
    const l = nodeGrantLine(read({ bondStatus: "active", grantedWei: (200n * SALT).toString(), selfStakeWei: (5n * SALT).toString() }));
    expect(l.note).toContain("Your own stake in the bond: 5 SALT.");
  });
  it("unbonding, suspended and exited are named", () => {
    expect(nodeGrantLine(read({ bondStatus: "unbonding", grantedWei: (200n * SALT).toString(), unbondAt: 1_800_000_000 })).value).toBe("200 SALT bonded · unbonding");
    expect(nodeGrantLine(read({ bondStatus: "unbonding", grantedWei: (200n * SALT).toString(), unbondAt: 1_800_000_000 })).note).toContain("until 2027-01-15 08:00 UTC");
    expect(nodeGrantLine(read({ bondStatus: "suspended", grantedWei: (200n * SALT).toString() })).value).toBe("200 SALT bonded · suspended");
    const exited = nodeGrantLine(read({ bondStatus: "exited" }));
    expect(exited.value).toBe("No active bond · exited");
    expect(exited.bonded).toBe(false);
  });
  it("an unknown grant is never shown as no grant", () => {
    for (const l of [
      nodeGrantLine({ kind: "failed", message: "node grant: the network read failed: timeout" }),
      nodeGrantLine(read({ available: false, reason: "This version does not have the node grant contract for this network, so it cannot read a node grant.", pool: null, tokenId: null })),
      nodeGrantLine(read({ bondStatus: "other" as never })),
    ]) {
      expect(l.value).toBe("— · not read");
      expect(l.value).not.toContain("No node grant");
      expect(l.note.length).toBeGreaterThan(10);
      expect(l.bonded).toBe(false);
    }
    expect(nodeGrantLine({ kind: "reading" }).value).toBe("reading");
    expect(nodeGrantLine({ kind: "no-account" }).value).toBe("—");
  });
  it("no line carries an em-dash sentence break or the r1007 words", () => {
    const all = [
      nodeGrantLine({ kind: "no-account" }),
      nodeGrantLine({ kind: "reading" }),
      nodeGrantLine(read({})),
      nodeGrantLine(read({ tokenId: null })),
      nodeGrantLine(read({ bondStatus: "active", grantedWei: (200n * SALT).toString() })),
      nodeGrantLine(read({ bondStatus: "exited" })),
    ];
    for (const l of all) {
      expect(l.note).not.toContain("—");
      expect(l.note + l.value).not.toMatch(/MembershipStakeVault|MemberBond|treasury grant|membership grant/i);
    }
  });
});

describe("the rows", () => {
  it("render the label, the value and the note", () => {
    const r = read({ bondStatus: "active", grantedWei: (200n * SALT).toString() });
    const row = renderToStaticMarkup(<NodeGrantRow read={r} />);
    expect(row).toContain("Node grant · bonded in the node grant pool");
    expect(row).toContain("200 SALT bonded");
    expect(renderToStaticMarkup(<NodeGrantNote read={r} />)).toContain("not part of your spendable balance");
  });
});
