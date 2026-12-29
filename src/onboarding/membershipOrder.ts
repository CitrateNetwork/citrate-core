// CORE-ONBOARD-064 (lead decision 2026-12-20, option 1): the member's current membership order,
// so the progress card says "Paid" right after payment instead of waiting for the bond on chain.
//
// Data source (Rule 7): `membership_order_current` (src-tauri lanes/l0/membership_order.rs), which
// asks core-membership `GET /api/orders/current` (core-membership#104) with the member's identity
// token, sent only to the pinned membership host. Only the order state and the issuance state come
// back. Anything else (web build, an older core-membership, no fresh token) is `null`: "not read",
// never "not paid" (Rule 1).

export interface MembershipOrder {
  kind: "order" | "none" | "unread";
  orderState: string | null;
  issuanceState: string | null;
  detail: string | null;
}

/** Order states that mean the membership was paid for (core-membership orders/machine.ts). */
export const PAID_ORDER_STATES: ReadonlySet<string> = new Set(["paid", "granting", "granted", "active", "renewed"]);

/** Whether `order` says the membership is paid. */
export function orderPaid(order: MembershipOrder | null): boolean {
  return order?.kind === "order" && order.orderState !== null && PAID_ORDER_STATES.has(order.orderState);
}

/** Whether `order` says the membership lapsed. */
export function orderLapsed(order: MembershipOrder | null): boolean {
  return order?.kind === "order" && order.orderState === "lapsed";
}

export interface MembershipOrderIo {
  invoke<T>(cmd: string): Promise<T>;
}

const desktopIo: MembershipOrderIo = {
  invoke: async <T,>(cmd: string) => {
    const { invoke } = await import("../bridge/tauri/invoke");
    return invoke<T>(cmd);
  },
};

/** The member's order, or null when it could not be read. Never throws. */
export async function readMembershipOrder(io: MembershipOrderIo = desktopIo): Promise<MembershipOrder | null> {
  try {
    const o = await io.invoke<MembershipOrder>("membership_order_current");
    return o && (o.kind === "order" || o.kind === "none") ? o : null;
  } catch {
    return null;
  }
}
