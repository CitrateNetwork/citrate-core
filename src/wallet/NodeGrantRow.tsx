// L0-WP28a: the node grant row of the Wallet (Staking) and Node (Validator) pages on a
// NodeGrantPool network. Data source: membership_node_grant_status (see ./nodeGrant.ts).
// UI-RECONCILE-066: read again every NODE_GRANT_POLL_MS while shown and right after every wallet
// refresh (walletRefreshed.ts), so a bond issued while the page is open shows without a reload.
import { useEffect, useState } from "react";
import { defaultNodeGrantIo, nodeGrantLine, readNodeGrant, type NodeGrantIo, type NodeGrantRead } from "./nodeGrant";
import { onWalletRefreshed } from "./walletRefreshed";

/** How often a shown node grant is read again (UI-RECONCILE-066: 30 to 60 s). */
export const NODE_GRANT_POLL_MS = 45_000;

/**
 * The node grant of `account`: read now, again every NODE_GRANT_POLL_MS and after each wallet
 * refresh. Starts as "reading"; a later read keeps the last answer on screen until it returns.
 */
export function useNodeGrant(account: string, io?: NodeGrantIo, pollMs: number = NODE_GRANT_POLL_MS): NodeGrantRead {
  const [read, setRead] = useState<NodeGrantRead>(account ? { kind: "reading" } : { kind: "no-account" });
  useEffect(() => {
    let live = true;
    let inFlight = false;
    setRead(account ? { kind: "reading" } : { kind: "no-account" });
    if (!account) return;
    const readNow = () => {
      if (!live || inFlight) return;
      inFlight = true;
      void (async () => {
        try {
          const r = await readNodeGrant(io ?? (await defaultNodeGrantIo()), account);
          if (live) setRead(r);
        } finally {
          inFlight = false;
        }
      })();
    };
    readNow();
    const timer = setInterval(readNow, pollMs);
    const off = onWalletRefreshed(readNow);
    return () => {
      live = false;
      clearInterval(timer);
      off();
    };
  }, [account, io, pollMs]);
  return read;
}

/** Wallet, Staking tab: the row that replaces "Membership grant · locked in your bond". */
export function NodeGrantRow({ read }: { read: NodeGrantRead }) {
  const line = nodeGrantLine(read);
  return (
    <div style={{ display: "flex", justifyContent: "space-between" }} data-testid="node-grant-row">
      <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Node grant · bonded in the node grant pool</span>
      <span className="mono tabular" style={{ fontSize: 13 }} title="NodeGrantPool.bondOf(MemberSBTv2.memberOf(member account))">
        {line.value}
      </span>
    </div>
  );
}

/** The sentence under the rows (Wallet) and on the Validator card (Node). */
export function NodeGrantNote({ read, testId = "node-grant-note" }: { read: NodeGrantRead; testId?: string }) {
  return (
    <p data-testid={testId} style={{ fontSize: 11.5, lineHeight: 1.55, color: "var(--tx-3)", margin: 0, overflowWrap: "anywhere" }}>
      {nodeGrantLine(read).note}
    </p>
  );
}
