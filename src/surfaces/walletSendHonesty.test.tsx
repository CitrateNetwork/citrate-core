// SEND-FIX (0.6.2): the Wallet's Send and Receive cards say what is true on a network that keeps
// value at member accounts (TOK1B).
//   B1  with no member account, Send says so (mint first) and is not usable; the balance tile
//       does not show the wallet key's figure as spendable.
//   B2  the hint never says gas is paid from this wallet there; it says sponsored for members.
//   B3  Receive shows an address only when value sent to it can arrive. The wallet key, and a
//       member account that is not on the network yet, are "not ready to receive yet" with the
//       reason, and no address to copy.
//   B8  a refusal is plain copy; the service's code is only under Details.
//   F-11 an earlier send with no confirmed outcome holds the form.
// Rendered in the packaged (tauri) mode. Data source of every state here: pq_call_account, folded
// by store.refreshWallet (pqRoute, pqAddr, pqUnresolved) and store.walletSend (sendNotice).
import { describe, it, expect, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

vi.mock("../bridge/mode", () => ({
  BRIDGE_MODE: "tauri" as const,
  assertSimAllowed: () => {},
}));

import { Wallet } from "./Wallet";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";

const KEY = "0x" + "77".repeat(20);
const MEMBER = "0x" + "a1".repeat(20);
const HASH = "0x" + "42".repeat(32);

const stubStore = {
  walletIsLinked: () => true,
  identity: () => ({ name: "Member", initials: "M", email: "member@example.com", sub: "sub-1", wallet: KEY, tier: "pilot", role: "member", org: null, real: true }),
} as unknown as Store;

function render(over: Partial<AppState>): string {
  const s = freshState("p1");
  s.wTab = "overview";
  s.signedIn = true;
  s.custodyAddr = KEY;
  s.walletAddr = KEY;
  return renderToStaticMarkup(<Wallet store={stubStore} s={{ ...s, ...over }} />);
}

/** The Send card's markup (from its title to the Receive card's title). */
const sendCard = (html: string) => html.slice(html.indexOf(">Send<"), html.indexOf(">Receive<"));
/** The Receive card's markup. */
const receiveCard = (html: string) => html.slice(html.indexOf(">Receive<"));

describe("Feature (B1): no member account on a member-account network", () => {
  const html = render({ pqRoute: "no-account", liquid: 0 });

  it("Send says the real reason and names the mint", () => {
    const card = sendCard(html);
    expect(card).toContain("Sending needs your member account, and this device does not have one yet.");
    expect(card).toContain("Mint your membership first");
    expect(card).not.toMatch(/Exceeds your liquid balance/);
  });

  it("the Review and sign button is disabled", () => {
    expect(sendCard(html)).toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
  });

  it("the balance tile shows no spendable figure for the wallet key", () => {
    expect(html).toContain("no member account yet · the wallet key holds no SALT on this network");
    expect(html).not.toMatch(/SALT · liquid<\/span><span[^>]*>0\.00</);
  });
});

describe("Feature (B2): the Send hint", () => {
  it("never says gas is paid from this wallet on a member-account network", () => {
    for (const pqRoute of ["no-account", "not-deployed", "ready", "unread"] as const) {
      const card = sendCard(render({ pqRoute, pqAddr: pqRoute === "ready" || pqRoute === "not-deployed" ? MEMBER : "" }));
      expect(card).not.toContain("gas is paid from this wallet");
    }
  });

  it("says the fee is sponsored for members", () => {
    for (const pqRoute of ["no-account", "not-deployed", "ready"] as const) {
      expect(sendCard(render({ pqRoute, pqAddr: MEMBER }))).toContain("the network fee is sponsored for members");
    }
  });

  it("still says the wallet pays gas where the wallet key is what sends", () => {
    expect(sendCard(render({ pqRoute: "none" }))).toContain("gas is paid from this wallet");
  });

  it("claims nothing before the wallet has been read on this network", () => {
    const card = sendCard(render({ pqRoute: "none", custodyAddr: "" }));
    expect(card).not.toContain("gas is paid from this wallet");
    expect(card).toContain("how this network sends is not read yet");
  });
});

describe("Feature (B3): Receive only shows an address that can receive", () => {
  it("the wallet key on a member-account network is not offered", () => {
    const card = receiveCard(render({ pqRoute: "no-account" }));
    expect(card).toContain("Not ready to receive yet");
    expect(card).toContain("this device has no member account yet");
    expect(card).toContain("The wallet key cannot receive SALT here");
    expect(card).not.toContain(KEY);
    expect(card).not.toContain("Copy address");
  });

  it("a member account that is not on the network yet is not offered", () => {
    const card = receiveCard(render({ pqRoute: "not-deployed", pqAddr: MEMBER }));
    expect(card).toContain("Not ready to receive yet");
    expect(card).toContain("Your member account is not on the network yet");
    expect(card).not.toContain(MEMBER);
    expect(card).not.toContain(KEY);
    expect(card).not.toContain("Copy address");
  });

  it("a member account on the network is shown, with Copy", () => {
    const card = receiveCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, eoaLiquid: 0 }));
    expect(card).toContain("Your member account");
    expect(card).toContain(MEMBER);
    expect(card).toContain("Copy address");
    expect(card).not.toContain("Not ready to receive yet");
  });

  it("a network without member accounts shows the wallet key, as before", () => {
    const card = receiveCard(render({ pqRoute: "none" }));
    expect(card).toContain("Wallet key on this device");
    expect(card).toContain(KEY);
    expect(card).toContain("Copy address");
  });

  it("a failed or missing read offers no address", () => {
    const card = receiveCard(render({ pqRoute: "unread" }));
    expect(card).not.toContain(KEY);
    expect(card).not.toContain("Copy address");
    expect(card).toContain("not read yet on this network");
  });
});

describe("Feature (B8): a refusal in the Send card", () => {
  const html = render({
    pqRoute: "ready",
    pqAddr: MEMBER,
    liquid: 2.5,
    sendNotice: { text: "Send unavailable: Citrate's sponsor pays for this only for a member whose identity check (KYC) is current. Nothing was signed or sent.", detail: "sponsor: -32001 kyc_refused" },
  });

  it("shows the plain sentence", () => {
    expect(sendCard(html)).toContain("identity check (KYC) is current. Nothing was signed or sent.");
  });

  it("keeps the service's code inside a closed Details element, never in the sentence", () => {
    const card = sendCard(html);
    const details = card.slice(card.indexOf("<details"), card.indexOf("</details>"));
    expect(details).toContain("sponsor: -32001 kyc_refused");
    expect(details).not.toMatch(/<details[^>]*open/);
    expect(card.replace(details, "")).not.toMatch(/-32001|kyc_refused/);
  });

  it("shows no Details when there is no code", () => {
    expect(sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, sendNotice: { text: "Send SALT included in block 42.", detail: null } }))).not.toContain("<details");
  });
});

describe("Feature (F-11): an earlier send with no confirmed outcome", () => {
  const NET = freshState("p1").netKey;
  const hold = (over: Record<string, unknown> = {}) => ({ hash: HASH, to: MEMBER, valueWei: "1", label: "send of 1 SALT", sentAtMs: Date.now(), fromCore: true, endsAtMs: Date.now() + 9 * 60_000, net: NET, account: MEMBER, ...over });

  it("holds the form and names the operation", () => {
    const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, pqUnresolved: hold() }));
    expect(card).toContain(HASH);
    expect(card).toContain("has no confirmed outcome yet");
    expect(card).toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
  });

  it("a ready account with nothing outstanding can send", () => {
    const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5 }));
    expect(card).not.toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
    expect(card).not.toContain("send-blocked");
  });

  // SEND-FIX2 S1: the hold has a visible way out and a stated end.
  it("says when the wait ends at the latest and offers Check again", () => {
    const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, pqUnresolved: hold() }));
    expect(card).toContain("The wait ends by ");
    expect(card).toContain("(about 9 min from now)");
    expect(card).toContain('data-testid="send-check-again"');
    expect(card).toContain("Check again");
  });

  it("a hold past its stated end no longer closes the form (a call sent in 1970 holds nothing)", () => {
    for (const pqUnresolved of [hold({ sentAtMs: 0, endsAtMs: undefined }), hold({ endsAtMs: Date.now() - 1 }), hold({ fromCore: false, sentAtMs: Date.now() - 63 * 60_000, endsAtMs: undefined })]) {
      const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, pqUnresolved }));
      expect(card).not.toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
      expect(card).not.toContain("send-blocked");
      expect(card).not.toContain("send-check-again");
    }
  });

  it("a hold made on another network, or for another account, does not close this form", () => {
    for (const pqUnresolved of [hold({ net: "0x" + "bb".repeat(32) }), hold({ account: "0x" + "c2".repeat(20) })]) {
      const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, pqUnresolved }));
      expect(card).not.toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
      expect(card).not.toContain(HASH);
    }
  });

  it("an accepted send is said to be waiting for a block", () => {
    const card = sendCard(render({ pqRoute: "ready", pqAddr: MEMBER, liquid: 2.5, pqUnresolved: hold({ accepted: true }) }));
    expect(card).toContain("was accepted and is waiting for a block");
    expect(card).toMatch(/<button[^>]*disabled[^>]*>\s*Review/);
  });
});

describe("Feature (SEND-FIX2 S5): the route starts as unread", () => {
  it("a fresh state assumes nothing about who pays: not the wallet key", () => {
    expect(freshState("p1").pqRoute).toBe("unread");
    // Drawn without any read, the card makes no claim about gas and shows no receive address.
    const html = render({});
    expect(sendCard(html)).not.toContain("gas is paid from this wallet");
    expect(receiveCard(html)).not.toContain("receive-address");
  });
});

describe("copy rules for the new lines", () => {
  it("no em-dash in the new Send and Receive states", () => {
    for (const pqRoute of ["no-account", "not-deployed"] as const) {
      const html = render({ pqRoute, pqAddr: MEMBER });
      const blocked = html.slice(html.indexOf('data-testid="send-blocked"'), html.indexOf("Review"));
      const notReady = html.slice(html.indexOf('data-testid="receive-not-ready"'), html.indexOf("</p>", html.indexOf('data-testid="receive-not-ready"')));
      expect(blocked + notReady).not.toContain("—");
    }
  });
});
