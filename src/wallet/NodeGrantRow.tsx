// L0-WP28a: the node grant row of the Wallet (Staking) and Node (Validator) pages on a
// NodeGrantPool network. Data source: membership_node_grant_status (see ./nodeGrant.ts).
import { useEffect, useState } from "react";
import { defaultNodeGrantIo, nodeGrantLine, readNodeGrant, type NodeGrantIo, type NodeGrantRead } from "./nodeGrant";

/** The node grant of `account`, re-read when the account changes. Starts as "reading". */
export function useNodeGrant(account: string, io?: NodeGrantIo): NodeGrantRead {
  const [read, setRead] = useState<NodeGrantRead>(account ? { kind: "reading" } : { kind: "no-account" });
  useEffect(() => {
    let live = true;
    setRead(account ? { kind: "reading" } : { kind: "no-account" });
    if (!account) return;
    void (async () => {
      const r = await readNodeGrant(io ?? (await defaultNodeGrantIo()), account);
      if (live) setRead(r);
    })();
    return () => {
      live = false;
    };
  }, [account, io]);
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
