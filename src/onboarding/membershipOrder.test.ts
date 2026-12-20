// CORE-ONBOARD-064: the member's order read (membership_order_current) never throws and never
// turns a failure into "not paid".
import { describe, expect, it } from "vitest";
import { orderLapsed, orderPaid, readMembershipOrder, type MembershipOrder } from "./membershipOrder";

const io = (answer: unknown, fail = false) => ({
  invoke: async <T,>(cmd: string): Promise<T> => {
    expect(cmd).toBe("membership_order_current");
    if (fail) throw new Error("no tauri");
    return answer as T;
  },
});

const order = (orderState: string): MembershipOrder => ({ kind: "order", orderState, issuanceState: null, detail: null });

describe("readMembershipOrder", () => {
  it("passes an order or no-order through", async () => {
    expect(await readMembershipOrder(io(order("paid")))).toEqual(order("paid"));
    const none = { kind: "none", orderState: null, issuanceState: null, detail: null };
    expect(await readMembershipOrder(io(none))).toEqual(none);
  });

  it("is null for unread, a malformed answer, or a failed invoke", async () => {
    expect(await readMembershipOrder(io({ kind: "unread", orderState: null, issuanceState: null, detail: "x" }))).toBeNull();
    expect(await readMembershipOrder(io(null))).toBeNull();
    expect(await readMembershipOrder(io({ kind: "paid" }))).toBeNull();
    expect(await readMembershipOrder(io(null, true))).toBeNull();
  });
});

describe("orderPaid / orderLapsed", () => {
  it("paid covers paid through renewed; nothing else", () => {
    for (const s of ["paid", "granting", "granted", "active", "renewed"]) expect(orderPaid(order(s)), s).toBe(true);
    for (const s of ["draft", "lapsed", "refunded", "cancelled"]) expect(orderPaid(order(s)), s).toBe(false);
    expect(orderPaid(null)).toBe(false);
    expect(orderPaid({ kind: "none", orderState: null, issuanceState: null, detail: null })).toBe(false);
    expect(orderLapsed(order("lapsed"))).toBe(true);
    expect(orderLapsed(order("active"))).toBe(false);
  });
});
