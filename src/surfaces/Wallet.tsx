// =====================================================================
// citrate-core — Wallet surface (1:1 from design/CitrateCore.dc.html)
// Sub-tabs: Overview / Staking / Activity / Identity. All mutations go
// through store.setState against existing AppState fields; every signature
// goes through store.requestSig(...) (the ceremony) — no signing invented
// here. Data-source captions are verbatim.
//
// Data source — `liquid` (native eth_getBalance) and `claimable`
// (ContributionAccounting) are REAL 40204 reads via store.refreshWallet();
// `activity` is the REAL indexed tx history from the CitrateScan `txlist` endpoint
// via store.refreshActivity() (item 4). Staked is the attributed membership grant;
// there is no self-stake (D-9 retired the liquid staking pool): staking is
// through the member's validator bond. Wiring replaces the sim, not the UI (Rule 1).
// =====================================================================
import { useRef, useEffect, useState } from "react";
import { SurfaceProps } from "./shared";
import { makeAddr, short, PERSONAS, fmtSaltFromWei } from "../shell/state";
import { UNKNOWN_GLYPH } from "../fl/primitives";
import { scanTxUrl, scanAddrUrl } from "../data/links";
import { shortNet } from "../shell/netScope";
import { OnChainSbtEmblem } from "../identity/SbtEmblem";
import { BRIDGE_MODE } from "../bridge/mode";
import { RegisteredAgents } from "../onboarding/AgentIdentityStep";
import { StarkMembershipCard } from "../identity/StarkMembershipCard";
import { GuardiansCard } from "../wallet/GuardiansCard";
import { StarterSaltCard } from "../wallet/StarterSaltCard";
import { readStakeSalt, readsValidatorRewards, saltFromWei, STAKE_NOT_READ, validatorDash } from "../shell/chainTruth";
import { memberKeyRuleKey } from "../shell/store";
import { rpcHost, CHAIN_ID_TEXT } from "../network/profile";
import { grantExplanation } from "../data/grantCopy";
import { nodeGrantNetwork, tok1bStakedSalt } from "../wallet/nodeGrant";
import { NodeGrantNote, NodeGrantRow, useNodeGrant } from "../wallet/NodeGrantRow";
import { holdLine } from "../wallet/pqHold";
import { usePqHold } from "../wallet/usePqHold";
import { payerBalance, receiveView, routeShown, sendBlocker, sendHint } from "../wallet/pqCall";

const fmtI = (n: number) => Math.round(n).toLocaleString("en-US");
const fmt2 = (n: number) => n.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const rel = (ts: number) => {
  const m = (Date.now() - ts) / 60000;
  if (m < 1) return "now";
  if (m < 60) return (m | 0) + "m";
  const h = m / 60;
  if (h < 24) return (h | 0) + "h";
  return ((h / 24) | 0) + "d";
};

const WTABS: [string, string][] = [
  ["overview", "Overview"],
  ["staking", "Staking"],
  ["activity", "Activity"],
  ["identity", "Identity"],
];

export function Wallet({ store, s }: SurfaceProps) {
  const P = PERSONAS[s.persona] || PERSONAS.p1;
  // Q-A.4b item 7 — the vaulted membership grant is the REAL attributed stake
  // (MembershipStakeVault.attributedStake → s5StakeWei), NOT a hardcoded 32,000.
  // fmtSaltFromWei formats wei→whole SALT (or "—" when the read is absent). The
  // numeric grant (for the staked total) parses the same wei; a granted member
  // with no folded read contributes 0 rather than a fabricated 32,000 (Rule 1).
  const grantSaltStr = s.hasGrant ? fmtSaltFromWei(s.s5StakeWei) : "—";
  // C1-V V7: the ONE "staked" figure is ValidatorRegistry.stakeOf(pubkey) (UI truth contract §2),
  // folded as `bondedStake`. The grant in a locked bond is not staked until the bond is activated.
  // Unknown is not zero (rule 2): null until a stakeOf read returns this session.
  const stakeRead = readStakeSalt(s);
  const staked = s.bondedStake;
  // L0-WP28a: on a network whose grant is a NodeGrantPool bond (no MembershipStakeVault in the
  // book) the grant rows read that pool for the member account. Display only: it is not folded
  // into hasGrant / bondedStake.
  const nodeGrantRows = nodeGrantNetwork();
  const nodeGrant = useNodeGrant(nodeGrantRows ? s.pqAddr : "");
  // #348 review: the bond-locked word needs MemberBond.activated() = false; otherwise the one
  // validator state gives the word or "— · <reason>".
  const validatorStateText = validatorDash(staked, s.validatorActivation, s.hasGrant, s.bondActivated, s.bondUnlocked);
  // C1-V V9: every Wallet read (balance, validator stake and rewards) goes to the public RPC
  // through the Rust RpcClient, whether or not the local node runs.
  const src = rpcHost() ?? "public RPC not set";
  const minStake = saltFromWei(s.minStakeWei);
  const rewardsTotal = s.rewards ? saltFromWei(s.rewards.totalWei) : null;
  // BC-5.3 — which SBT-art source is rendered, for an honest caption. The
  // OnChainSbtEmblem reports "onchain" when the authoritative tokenURI art loaded,
  // else "local" (the deterministic offline preview). Starts null (still resolving).
  const memberSub = store.identity().sub;
  const [sbtSource, setSbtSource] = useState<"onchain" | "local" | null>(null);

  // Fold the REAL liquid (eth_getBalance) + claimable balances on mount. In a Tauri
  // build these read live 40204; in web-dev the sim adapter echoes state.
  useEffect(() => {
    void store.refreshWallet();
    // C1-V V6/V7: the measured block time (for durations) and ValidatorRegistry.minStake.
    void store.refreshChainParams();
    // Item 4 — the REAL indexed 40204 tx history (CitrateScan txlist). In a Tauri
    // build this replaces the sim seed with the member's real history; in web-dev
    // the sim adapter echoes state.activity (unchanged).
    void store.refreshActivity();
  }, [store]);
  // #348 review: the Staking tab shows ValidatorRegistry.rewardsOf, so read it here too, and again
  // once the node poll has reconciled the stake / bond after mount.
  const readsRewards = readsValidatorRewards(s.bondedStake, s.bondActivated);
  // fxEARN (Codex P2): the key the rewards are read for (memberKeyRule); a key that resolves after
  // mount re-reads them.
  const rewardsKey = memberKeyRuleKey(s);
  useEffect(() => {
    void store.refreshEarnings();
  }, [store, readsRewards, rewardsKey]);

  // input refs (imperative, matching the design's sendToEl/… element refs)
  const sendToEl = useRef<HTMLInputElement | null>(null);
  const sendAmtEl = useRef<HTMLInputElement | null>(null);

  // Q-A.4b item 5 — the Paymaster/sponsorship bar is a FABRICATED `sponsorUnits`
  // with no chain source (40204 has no paymaster read). In the packaged build the
  // whole Paymaster card is HIDDEN and the Send hint drops the invented "X of 5
  // units" (an honest neutral line stands in). The web-dev sim keeps it as a
  // labelled preview only (never shown to a packaged member).
  // SEND-FIX: how this network sends for this device (pq_call_account, folded as pqRoute), used
  // only once the wallet has been read on this network.
  const route = routeShown(s.pqRoute, !!s.custodyAddr && !s.netUnread.includes("balances"));
  // SEND-FIX B2: in the desktop app the line follows the route. It says an EOA pays gas only
  // where that is true.
  const sponsTxt =
    BRIDGE_MODE === "tauri"
      ? sendHint(route)
      : s.sponsorUnits > 0
        ? "gas sponsored — " + s.sponsorUnits + " of 5 daily units left"
        : "you pay gas — daily sponsorship budget exhausted";
  const sponsorLine = s.sponsorUnits + " of 5 units · resets 00:00 UTC · category standard";
  const sponsorBarW = (s.sponsorUnits / 5) * 100 + "%";
  const sponsorBarColor = s.sponsorUnits > 1 ? "var(--accent)" : "var(--warn)";

  // RC52: after a genesis switch a value waits for its first read on the new chain. Until then it
  // shows "not read yet", never the previous network's figure or a zero.
  const NOT_READ = "not read yet on this network";
  const grantUnread = s.netUnread.includes("grant");
  const balancesUnread = s.netUnread.includes("balances");
  const activityUnread = s.netUnread.includes("activity");
  // The one staked figure (stakeOf, folded as `bondedStake`) comes from the grant read, and is
  // shown only once that read has returned this session (readStakeSalt).
  const stakeUnread = grantUnread;
  // SEND-FIX B1: with no member account on a member-account network there is no spendable
  // balance to show; the wallet key's own figure is not it. Unknown is not zero.
  const noMemberAccount = BRIDGE_MODE === "tauri" && route === "no-account";
  const saltStr = balancesUnread || noMemberAccount ? UNKNOWN_GLYPH : fmt2(s.liquid);
  // UI-RECONCILE-066: on a NodeGrantPool network (TOK1B) the one staked figure is
  // NodeGrantPool.stakeOf(tokenId) from the node grant read; the r1007 ValidatorRegistry has no
  // contract there. Unknown is not zero.
  const tok1bStake = nodeGrantRows ? tok1bStakedSalt(nodeGrant) : null;
  const stakedStr = nodeGrantRows ? (tok1bStake == null ? UNKNOWN_GLYPH : fmtI(tok1bStake)) : stakeRead == null ? UNKNOWN_GLYPH : fmtI(stakeRead);
  // UI truth contract rules 1 and 2: the number catalog has no wSALT entry and nothing reads a
  // wSALT balance, so the tile shows the unavailable state. Unknown is not zero.
  const wsaltStr = "—";
  const stakedSub = nodeGrantRows
    ? tok1bStake == null
      ? "not read yet · NodeGrantPool.stakeOf"
      : "NodeGrantPool.stakeOf"
    : stakeRead == null
      ? stakeUnread
        ? NOT_READ
        : STAKE_NOT_READ
      : stakeRead > 0
        ? "ValidatorRegistry.stakeOf"
        : validatorStateText;
  const bondSizeSalt = nodeGrant.kind === "read" && nodeGrant.status.available ? saltFromWei(nodeGrant.status.bondRequirementWei) : null;
  // C1-V V8: validator rewards are ValidatorRegistry.rewardsOf(pubkey).total, or "—".
  // #391: unknown rewards say why (not the member's validator key, or the read failed).
  const rewardsStr = rewardsTotal == null ? (s.rewardsError ? "— · " + s.rewardsError : "—") : fmt2(rewardsTotal);
  const grantStr = grantUnread ? NOT_READ : s.hasGrant ? grantSaltStr + " SALT" : "—";

  // core#425 — Receive shows the wallet this app signs with: the device key in the custody vault
  // (custodyAddr), never the identity's wallet_address claim, which until the two are linked is a
  // different address this key cannot spend from. Unread is "—" (unknown is not an address).
  const walletKey = s.custodyAddr || (!s.signedIn ? s.walletAddr : "");
  const deviceKeyLinked = store.walletIsLinked();
  // PQ-SEND (0.6.1): where the network keeps value at member accounts (TOK1B), SALT is received
  // at, and sent from, the member's post-quantum account (pqAddr), not the wallet key itself, so
  // the address Receive shows is that account; elsewhere it is the wallet key.
  // SEND-FIX B3: an address is shown only when value sent to it can arrive. The wallet key on a
  // member-account network, and a member account that is not on the network yet, are named as
  // not ready, with the reason, and no address to copy. The sim (web-dev) has no such network.
  const receive = BRIDGE_MODE === "tauri" ? receiveView(route, s.pqAddr, walletKey) : receiveView("none", "", walletKey);
  const onCopyAddr = () => {
    if (receive.kind === "address") store.copy(receive.address, "Address copied");
  };
  // SEND-FIX B1 and F-11: why Send cannot be used right now (no member account yet, or an
  // earlier send with no confirmed outcome), said in the card itself.
  // SEND-FIX2 S1: a hold is this network's and this account's, it ends at a stated time, and
  // while it is shown the Wallet asks core to settle it (timer, and "Check again").
  const pqHold = usePqHold(store, s, BRIDGE_MODE === "tauri");
  const sendBlocked = BRIDGE_MODE === "tauri" ? (pqHold.hold ? holdLine(pqHold.hold, pqHold.now) : sendBlocker(route, null)) : null;
  const eoaStr = s.eoaLiquid == null ? UNKNOWN_GLYPH : fmt2(s.eoaLiquid);

  // Send is a REAL native SALT transfer: build the pending ceremony + broadcast
  // the real 40204 tx (store.walletSend → bridge.wallet.send + signing.broadcast).
  // No local balance mutation, no fabricated hash — the balance re-reads from
  // chain after settle. Amount is converted to wei (18 decimals) for the command.
  const onSendTx = () => {
    const to = sendToEl.current ? sendToEl.current.value.trim() : "";
    const amtRaw = sendAmtEl.current ? sendAmtEl.current.value.trim() : "";
    if (!/^0x[0-9a-fA-F]{40}$/.test(to)) return store.toast("Enter a valid destination address (0x + 40 hex)");
    // STRICT plain-decimal only — must match the BigInt wei path exactly. Rejects
    // scientific ("1e3"), separators ("1,000"), multi-dot ("1.2.3"), "Infinity",
    // etc. (which pass parseFloat but throw in BigInt → a silent no-op).
    if (!/^(\d+\.?\d*|\.\d+)$/.test(amtRaw)) return store.toast("Enter a valid amount (e.g. 1.5)");
    const amt = parseFloat(amtRaw);
    if (!(amt > 0)) return store.toast("Enter an amount greater than zero");
    // SEND-FIX B1: the real reason first. A member with no member account is not "over a
    // balance"; and the amount is compared with the balance of the account that will pay.
    if (sendBlocked) return store.toast(sendBlocked);
    const payer = BRIDGE_MODE === "tauri" ? payerBalance(route, s.liquid) : s.liquid;
    if (payer !== null && amt > payer) {
      return store.toast(route === "ready" ? "More than your member account holds" : "Exceeds your liquid balance");
    }
    // Decimal SALT → wei (18 dp) via BigInt (no float error). Excess precision is
    // TRUNCATED (never rounded up) so we can never send more than typed.
    let wei: string;
    try {
      const [whole, frac = ""] = amtRaw.split(".");
      wei = (BigInt(whole || "0") * 10n ** 18n + BigInt((frac + "0".repeat(18)).slice(0, 18))).toString();
    } catch {
      return store.toast("Enter a valid amount (e.g. 1.5)");
    }
    if (wei === "0") return store.toast("Enter an amount greater than zero");
    void store.walletSend(to, wei).then(() => {
      if (sendToEl.current) sendToEl.current.value = "";
      if (sendAmtEl.current) sendAmtEl.current.value = "";
    });
  };

  // Q-E.2 (C-5) — the REAL receipt status per row (from the indexer, passed through
  // the bridge): 0 = reverted/failed, 1 = success, null/undefined = pending. A
  // failed tx used to render identically to a success; now it carries a marker.
  const activityRows = s.activity.map((a, i) => {
    const txState: "failed" | "pending" | "ok" = a.status === 0 ? "failed" : a.status == null ? "pending" : "ok";
    // Pre-upgrade lost-answer rows carry only an operation hash and the unconfirmed label.
    const operation = a.status == null && (a.userOpHash === a.hash || a.kind.endsWith(" · unconfirmed"));
    return {
      kind: a.kind,
      hash: a.hash,
      hashShort: (operation ? "Op " : "") + short(a.hash),
      url: operation ? null : scanTxUrl(a.hash),
      time: rel(a.ts),
      amount: a.amount,
      txState,
      amtColor: txState === "failed" ? "var(--warn)" : a.amount && a.amount.indexOf("−") === 0 ? "var(--tx-1)" : "var(--accent-text)",
      rowClass: i === 0 && s.justSigned ? "cc-row-stroke" : "",
    };
  });
  const txEmpty = activityRows.length === 0;
  const addrUrl = scanAddrUrl(s.walletAddr);
  // RC52: the previous networks' history, archived at the switch. Kept and shown as theirs, never
  // as current, and with no explorer link (this build does not know that network's explorer).
  const previousNetworks = s.netArchived
    .map((a) => ({
      genesis: shortNet(a.genesis),
      rows: (Array.isArray(a.values.activity) ? (a.values.activity as typeof s.activity) : []).map((r) => ({
        kind: String(r.kind ?? ""),
        hashShort: typeof r.hash === "string" ? short(r.hash) : "—",
        amount: String(r.amount ?? ""),
        time: typeof r.ts === "number" ? rel(r.ts) : "—",
      })),
    }))
    .filter((p) => p.rows.length > 0);

  // Primary is the REAL claim wallet. The extra linked wallet + agent SBT are
  // sim-persona cosmetics only — never shown to a real signed-in user (Rule 1).
  const linkedWallets = [{ addr: short(s.walletAddr), label: deviceKeyLinked ? "key on this device · primary" : "identity wallet · not this device's key yet" }].concat(
    !s.signedIn && s.persona !== "p1" ? [{ addr: short(makeAddr(P.name + "x")), label: "linked · SIWE proof" }] : [],
  );
  const agents = !s.signedIn && s.persona === "p3" ? [{ name: "research-runner", id: "AgentSBT #221 · parent #4187" }] : [];
  const agentsEmpty = agents.length === 0;

  const uc = { fontSize: 9.5, letterSpacing: ".13em", textTransform: "uppercase" as const, color: "var(--tx-3)" };

  return (
    <div style={{ padding: "20px 26px 24px", display: "flex", flexDirection: "column", gap: 16 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 18 }}>
        <span style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 24 }}>Wallet</span>
        <span style={{ display: "flex", gap: 2, background: "var(--srf-1)", border: "1px solid var(--line-1)", borderRadius: "var(--r-1)", padding: 2 }}>
          {WTABS.map(([id, label]) => (
            <button
              key={id}
              onClick={() => {
                store.setState({ wTab: id });
                store.save();
              }}
              style={{
                fontFamily: "var(--font-sans)",
                fontSize: 12,
                fontWeight: s.wTab === id ? 500 : 400,
                padding: "5px 12px",
                border: "none",
                borderRadius: 5,
                cursor: "pointer",
                background: s.wTab === id ? "var(--srf-2)" : "transparent",
                color: s.wTab === id ? "var(--tx-1)" : "var(--tx-3)",
              }}
            >
              {label}
            </button>
          ))}
        </span>
        <span className="mono" style={{ marginLeft: "auto", fontSize: 10, letterSpacing: ".08em", color: "var(--tx-3)" }}>
          source · {src}
        </span>
      </div>
      {/* SETUP-BADGE-066 (#1979): the membership setup steps (CORE-ONBOARD-064, with the L0-WP29
          standing in the token step) are the shell's corner badge on every page (App.tsx,
          onboarding/SetupBadge.tsx), so the Wallet no longer carries its own full copy. */}

      {/* ---------------- Overview ---------------- */}
      {s.wTab === "overview" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(3,1fr)", gap: 12 }}>
            <div className="surface" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 4 }}>
              <span className="eyebrow">SALT · liquid</span>
              <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 30 }}>
                {saltStr}
              </span>
              <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
                {balancesUnread
                  ? NOT_READ
                  : noMemberAccount
                    ? "no member account yet · the wallet key holds no SALT on this network"
                    : s.pqAddr
                      ? "member account " + short(s.pqAddr) + " · eth_getBalance · latest"
                      : "eth_getBalance · latest"}
              </span>
              {s.pqAddr && !balancesUnread && (
                <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
                  wallet key {short(walletKey)}: {eoaStr} SALT
                </span>
              )}
            </div>
            <div className="surface" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 4 }}>
              <span className="eyebrow">Staked</span>
              <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 30 }}>
                {stakedStr}
              </span>
              <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
                {stakedSub}
              </span>
            </div>
            <div className="surface" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 4 }}>
              <span className="eyebrow">wSALT</span>
              <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 30 }}>
                {wsaltStr}
              </span>
              <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
                not available yet · no wSALT balance read
              </span>
            </div>
          </div>

          {BRIDGE_MODE !== "tauri" && (
            <div className="surface" style={{ padding: "12px 18px", display: "flex", alignItems: "center", gap: 16 }}>
              <span className="eyebrow" style={{ whiteSpace: "nowrap" }}>
                Paymaster
              </span>
              <div style={{ flex: 1, height: 5, background: "var(--srf-inset)", borderRadius: 999, overflow: "hidden", border: "1px solid var(--line-1)" }}>
                <div style={{ height: "100%", background: sponsorBarColor, width: sponsorBarW, transition: "width var(--dur-base) var(--ease-standard)" }}></div>
              </div>
              <span className="mono tabular" style={{ fontSize: 11, color: "var(--tx-2)", whiteSpace: "nowrap" }}>
                {sponsorLine} · preview
              </span>
            </div>
          )}

          {BRIDGE_MODE === "tauri" && s.signedIn && <StarterSaltCard account={s.pqAddr || null} onPaid={() => void store.refreshWallet()} onOpen={(url) => void store.openExternal(url)} />}

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
            <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 12 }}>
              <span style={{ fontSize: 14, fontWeight: 500 }}>Send</span>
              <span>
                <span className="lbl">To address</span>
                <input ref={sendToEl} className="input mono" placeholder="0x…" />
              </span>
              <span>
                <span className="lbl">Amount · SALT</span>
                <input ref={sendAmtEl} className="input mono" placeholder="0.00" type="number" />
              </span>
              {sendBlocked && (
                <p role="status" data-testid="send-blocked" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--tx-2)", margin: 0 }}>
                  {sendBlocked}
                </p>
              )}
              {pqHold.hold && (
                <span>
                  <button className="btn btn-ghost btn-sm" data-testid="send-check-again" onClick={pqHold.checkAgain} disabled={pqHold.checking}>
                    {pqHold.checking ? "Checking…" : "Check again"}
                  </button>
                </span>
              )}
              <span style={{ display: "flex", alignItems: "center", gap: 10 }}>
                <button className="btn btn-secondary" onClick={onSendTx} disabled={!!sendBlocked}>
                  Review &amp; sign
                </button>
                <span className="mono" style={{ fontSize: 10, color: "var(--tx-3)" }}>
                  {sponsTxt}
                </span>
              </span>
              {s.sendNotice && (
                <div role="status" data-testid="send-notice" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--tx-2)", display: "flex", flexDirection: "column", gap: 4 }}>
                  <span style={{ wordBreak: "break-word" }}>{s.sendNotice.text}</span>
                  {s.sendNotice.detail && (
                    <details>
                      <summary style={{ fontSize: 11, color: "var(--tx-3)", cursor: "pointer" }}>Details for support</summary>
                      <code className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)", wordBreak: "break-all" }}>
                        {s.sendNotice.detail}
                      </code>
                    </details>
                  )}
                </div>
              )}
            </div>
            <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 12 }}>
              <span style={{ fontSize: 14, fontWeight: 500 }}>Receive</span>
              {receive.kind === "address" ? (
                <>
                  <span className="lbl">
                    {receive.label} · chain {CHAIN_ID_TEXT}
                  </span>
                  <span data-testid="receive-address" className="mono" style={{ fontSize: 12.5, wordBreak: "break-all", background: "var(--srf-inset)", border: "1px solid var(--line-1)", borderRadius: "var(--r-1)", padding: "10px 12px" }}>
                    {receive.address}
                  </span>
                  <span style={{ display: "flex", gap: 8 }}>
                    <button className="btn btn-ghost btn-sm" onClick={onCopyAddr}>
                      Copy address
                    </button>
                  </span>
                </>
              ) : receive.kind === "not-ready" ? (
                <>
                  <span className="lbl">Not ready to receive yet · chain {CHAIN_ID_TEXT}</span>
                  <p role="status" data-testid="receive-not-ready" style={{ fontSize: 12, lineHeight: 1.5, color: "var(--tx-2)", margin: 0, background: "var(--srf-inset)", border: "1px solid var(--line-1)", borderRadius: "var(--r-1)", padding: "10px 12px" }}>
                    {receive.reason}
                  </p>
                </>
              ) : (
                <>
                  <span className="lbl">Receive address · chain {CHAIN_ID_TEXT}</span>
                  <span className="mono" style={{ fontSize: 12.5, wordBreak: "break-all", background: "var(--srf-inset)", border: "1px solid var(--line-1)", borderRadius: "var(--r-1)", padding: "10px 12px" }}>
                    {UNKNOWN_GLYPH + (walletKey ? " · not read yet on this network" : " · device key not read yet")}
                  </span>
                </>
              )}
              <p style={{ fontSize: 11.5, lineHeight: 1.5, color: "var(--tx-3)", margin: 0 }}>
                {walletKey && !deviceKeyLinked ? "Not linked to your identity yet. " : ""}This key is only on this device and has no recovery in this version: if the device or its keychain is
                lost, the wallet and everything in it is lost with it.
              </p>
            </div>
          </div>
        </div>
      )}

      {/* ---------------- Staking ---------------- */}
      {s.wTab === "staking" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 14 }}>
            <div style={{ display: "flex", alignItems: "baseline", gap: 14 }}>
              <span className="tabular" style={{ fontFamily: "var(--font-display)", fontWeight: 400, fontSize: 34 }}>
                {stakedStr}
              </span>
              <span className="eyebrow" style={{ color: "var(--accent-text)" }}>
                SALT staked
              </span>
              <span className="mono tabular" style={{ marginLeft: "auto", fontSize: 12, color: "var(--tx-2)" }}>
                validator rewards · {rewardsStr}{rewardsTotal == null ? "" : " SALT"}
              </span>
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 8, borderTop: "1px solid var(--line-1)", paddingTop: 12 }}>
              {nodeGrantRows ? (
                <NodeGrantRow read={nodeGrant} />
              ) : (
                <div style={{ display: "flex", justifyContent: "space-between" }}>
                  <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Membership grant · locked in your bond</span>
                  <span className="mono tabular" style={{ fontSize: 13 }}>
                    {grantStr}
                  </span>
                </div>
              )}
              {nodeGrantRows ? (
                <>
                  <div style={{ display: "flex", justifyContent: "space-between" }} data-testid="node-stake-row">
                    <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Node stake · NodeGrantPool.stakeOf</span>
                    <span className="mono tabular" style={{ fontSize: 13 }}>
                      {tok1bStake == null ? `${UNKNOWN_GLYPH} · not read yet` : fmtI(tok1bStake) + " SALT"}
                    </span>
                  </div>
                  <div style={{ display: "flex", justifyContent: "space-between" }}>
                    <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Node bond size</span>
                    <span className="mono tabular" style={{ fontSize: 13 }} title="NodeGrantPool.bondRequirement()">
                      {bondSizeSalt == null ? `${UNKNOWN_GLYPH} · not read yet` : fmtI(bondSizeSalt) + " SALT"}
                    </span>
                  </div>
                </>
              ) : (
                <>
                  <div style={{ display: "flex", justifyContent: "space-between" }}>
                    <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Validator stake · ValidatorRegistry.stakeOf</span>
                    <span className="mono tabular" style={{ fontSize: 13 }}>
                      {staked > 0 ? fmtI(staked) + " SALT" : validatorStateText}
                    </span>
                  </div>
                  <div style={{ display: "flex", justifyContent: "space-between" }}>
                    <span style={{ fontSize: 13, color: "var(--tx-2)" }}>Validator minimum</span>
                    <span className="mono tabular" style={{ fontSize: 13 }} title="ValidatorRegistry.minStake()">
                      {minStake == null ? `${UNKNOWN_GLYPH} · reading minStake` : fmtI(minStake) + " SALT"}
                    </span>
                  </div>
                </>
              )}
            </div>
            {nodeGrantRows ? (
              <NodeGrantNote read={nodeGrant} />
            ) : (
              <p style={{ fontSize: 11.5, lineHeight: 1.55, color: "var(--tx-3)", margin: 0 }}>
                {/* C1-V V5: the one grant-custody explanation (UI truth contract §5.4). */}
                {s.hasGrant
                  ? grantExplanation({ amountSalt: grantSaltStr, unlockBlock: s.s5UnlockBlock, staked: s.bondedStake > 0, granted: true, activated: s.bondActivated })
                  : "No membership grant on this wallet."}
              </p>
            )}
          </div>
          {/* D-9: the liquid staking pool is retired. There is no self-stake to add or withdraw;
              the only stake that makes a validator is the registry bond (truth contract §1). */}
          <div className="surface" style={{ padding: 18, display: "flex", flexDirection: "column", gap: 6 }}>
            <span style={{ fontSize: 14, fontWeight: 500 }}>Staking is through your validator bond</span>
            <p style={{ fontSize: 12, lineHeight: 1.55, color: "var(--tx-3)", margin: 0 }}>
              There is no separate stake to add or withdraw here. Your bond&apos;s state and its activation are on Node.
            </p>
          </div>
        </div>
      )}

      {/* ---------------- Activity ---------------- */}
      {s.wTab === "activity" && (
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr .8fr .8fr", gap: 12, padding: "10px 16px", borderBottom: "1px solid var(--line-strong)" }}>
            <span className="mono" style={uc}>
              Action
            </span>
            <span className="mono" style={uc}>
              Transaction
            </span>
            <span className="mono" style={uc}>
              Amount
            </span>
            <span className="mono" style={{ ...uc, textAlign: "right" }}>
              When
            </span>
          </div>
          {txEmpty && (
            <p style={{ fontSize: 12.5, color: "var(--tx-3)", margin: 0, padding: 16 }}>
              {activityUnread
                ? "History not read yet on this network. It is read from this network's explorer, and a previous network's history is never shown as current."
                : BRIDGE_MODE === "tauri"
                ? "No transactions yet. This is your real indexed 40204 history from CitrateScan — a fresh wallet shows nothing until it sends or receives (or the indexer is still syncing). Each row links out to CitrateScan."
                : "No signed actions yet. This is a client-side ledger of your signatures — per-transaction chain detail links out to CitrateScan."}
            </p>
          )}
          {activityRows.map((tx, i) => (
            <div key={i} className={tx.rowClass} style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr .8fr .8fr", gap: 12, padding: "11px 16px", borderBottom: "1px solid var(--line-1)", alignItems: "center" }}>
              <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <span style={{ fontSize: 12.5, fontWeight: 500 }}>{tx.kind}</span>
                {/* Q-E.2 — a failed (reverted) or pending tx is marked so it can no
                    longer be mistaken for a settled success. A confirmed success
                    carries no badge (the default, uncluttered row). */}
                {tx.txState === "failed" && (
                  <span data-tx-status="failed" title="This call reverted on-chain" className="mono" style={{ fontSize: 9, letterSpacing: ".08em", textTransform: "uppercase", padding: "1px 6px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", background: "var(--warn-bg)" }}>
                    failed
                  </span>
                )}
                {tx.txState === "pending" && (
                  <span data-tx-status="pending" title="Awaiting confirmation" className="mono" style={{ fontSize: 9, letterSpacing: ".08em", textTransform: "uppercase", padding: "1px 6px", borderRadius: 999, border: "1px solid var(--line-2)", color: "var(--tx-3)" }}>
                    pending
                  </span>
                )}
              </span>
              {tx.url ? (
                <button
                  className="mono"
                  onClick={() => void store.openExternal(tx.url as string)}
                  title="Open on CitrateScan"
                  style={{ fontSize: 11, color: "var(--accent-text)", cursor: "pointer", background: "none", border: "none", padding: 0, textAlign: "left" }}
                >
                  {tx.hashShort} ↗
                </button>
              ) : (
                <span className="mono" title={tx.hash} style={{ fontSize: 11, color: "var(--tx-3)" }}>
                  {tx.hashShort}
                </span>
              )}
              <span className="mono tabular" style={{ fontSize: 12, color: tx.amtColor }}>
                {tx.amount}
              </span>
              <span className="mono tabular" style={{ fontSize: 11, color: "var(--tx-3)", textAlign: "right" }}>
                {tx.time}
              </span>
            </div>
          ))}
          {previousNetworks.map((p) => (
            <div key={p.genesis} data-previous-network={p.genesis} style={{ display: "flex", flexDirection: "column", borderTop: "1px solid var(--line-strong)" }}>
              <p className="mono" style={{ fontSize: 11, color: "var(--tx-3)", margin: 0, padding: "10px 16px" }}>
                Previous network · genesis {p.genesis} · kept on this device, not on the current chain
              </p>
              {p.rows.map((r, i) => (
                <div key={i} style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr .8fr .8fr", gap: 12, padding: "9px 16px", borderBottom: "1px solid var(--line-1)", alignItems: "center", color: "var(--tx-3)" }}>
                  <span style={{ fontSize: 12.5 }}>{r.kind}</span>
                  <span className="mono" style={{ fontSize: 11 }}>
                    {r.hashShort}
                  </span>
                  <span className="mono tabular" style={{ fontSize: 12 }}>
                    {r.amount}
                  </span>
                  <span className="mono tabular" style={{ fontSize: 11, textAlign: "right" }}>
                    {r.time}
                  </span>
                </div>
              ))}
            </div>
          ))}
        </div>
      )}

      {/* ---------------- Identity ---------------- */}
      {s.wTab === "identity" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
          {s.hasSbt ? (
            <div className="surface" style={{ padding: 18, display: "flex", gap: 18, alignItems: "center" }}>
              {/* BC-5.3 — the AUTHORITATIVE wholly-on-chain emblem (CitrateMemberSBT
                  tokenURI, resolved from keccak256(sub)) when available; the local
                  deterministic emblem (seeded from the wallet address) is the honest
                  labelled offline fallback. The caption below names which is shown. */}
              <OnChainSbtEmblem sub={memberSub} seed={s.walletAddr} size={44} title="Your membership identity emblem" onResolved={setSbtSource} />
              <span style={{ flex: 1, minWidth: 0 }}>
                <span style={{ display: "block", fontSize: 15, fontWeight: 500 }}>CitrateMemberSBT</span>
                <span className="mono" style={{ display: "block", fontSize: 11, color: "var(--tx-3)", marginTop: 2 }}>
                  non-transferable · bound to your sub-hash
                </span>
                <span className="mono" style={{ display: "block", fontSize: 10, color: "var(--tx-3)", marginTop: 2 }}>
                  {sbtSource === "onchain"
                    ? "emblem: on-chain art (tokenURI)"
                    : sbtSource === "local"
                      ? "emblem: local preview (on-chain art unavailable)"
                      : "emblem: reading on-chain art…"}
                </span>
              </span>
              <button
                className="mono"
                onClick={() => {
                  if (addrUrl) void store.openExternal(addrUrl);
                }}
                disabled={addrUrl === null}
                title="Open your address on CitrateScan"
                style={{ fontSize: 11, color: "var(--accent-text)", cursor: "pointer", background: "none", border: "none", padding: 0 }}
              >
                chain proof ↗
              </button>
            </div>
          ) : (
            <div className="surface" style={{ padding: 18 }}>
              <p style={{ fontSize: 13, color: "var(--tx-3)", margin: 0 }}>No membership SBT — it mints with a paid membership at the grant ceremony.</p>
            </div>
          )}

          <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
            <div style={{ padding: "12px 16px", borderBottom: "1px solid var(--line-1)", fontSize: 13.5, fontWeight: 500 }}>Linked wallets</div>
            {linkedWallets.map((lw, i) => (
              <div key={i} style={{ display: "flex", alignItems: "center", gap: 12, padding: "11px 16px", borderBottom: "1px solid var(--line-1)" }}>
                <span className="mono" style={{ fontSize: 12, flex: 1 }}>
                  {lw.addr}
                </span>
                <span className="mono" style={{ fontSize: 10, letterSpacing: ".08em", textTransform: "uppercase", color: "var(--tx-3)" }}>
                  {lw.label}
                </span>
              </div>
            ))}
            <div style={{ padding: "10px 16px" }}>
              <span className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }}>
                Link another wallet with a SIWE proof — identity registry list / link / unlink.
              </span>
            </div>
          </div>

          {/* TOK1B B21: the membership identity and STARK mint (core proves on this device). */}
          {BRIDGE_MODE === "tauri" && s.signedIn && <StarkMembershipCard key={JSON.stringify([s.authSub, s.netKey, s.custodyAddr, s.pqAddr])} />}
          {/* GUARDIANS-064: optional recovery guardians for the member account (never in onboarding). */}
          {BRIDGE_MODE === "tauri" && s.signedIn && <GuardiansCard />}

          <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
            <div style={{ padding: "12px 16px", borderBottom: "1px solid var(--line-1)", fontSize: 13.5, fontWeight: 500 }}>Registered agents</div>
            {/* HUP-S7.4 (US-7.1 AC2) — a real member sees the AgentSBTs read from chain 40204. */}
            {agentsEmpty && BRIDGE_MODE === "tauri" && s.signedIn && <RegisteredAgents />}
            {agentsEmpty && !(BRIDGE_MODE === "tauri" && s.signedIn) && (
              <p style={{ fontSize: 12.5, color: "var(--tx-3)", margin: 0, padding: "14px 16px" }}>
                No agents registered. AgentSBTs parent to your member SBT — the on-chain primitive others can build on.
              </p>
            )}
            {agents.map((ag, i) => (
              <div key={i} style={{ display: "flex", alignItems: "center", gap: 12, padding: "11px 16px", borderBottom: "1px solid var(--line-1)" }}>
                <span style={{ fontSize: 12.5, fontWeight: 500, flex: 1 }}>{ag.name}</span>
                <span className="mono" style={{ fontSize: 11, color: "var(--tx-3)" }}>
                  {ag.id}
                </span>
              </div>
            ))}
          </div>

          <div style={{ border: "1px dashed var(--line-2)", borderRadius: "var(--r-2)", padding: "16px 18px", display: "flex", flexDirection: "column", gap: 6 }}>
            <span className="eyebrow">Verifiable identity proofs</span>
            <p style={{ fontSize: 12.5, lineHeight: 1.55, color: "var(--tx-3)", margin: 0 }}>
              ZK identity checkpoints are in development — the verify precompile is live on {CHAIN_ID_TEXT}; the identity-checkpoint circuit is not. Nothing to click yet; this page will say so until it&apos;s real.
            </p>
          </div>
        </div>
      )}
    </div>
  );
}
