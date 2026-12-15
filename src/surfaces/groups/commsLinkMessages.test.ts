// L4-WP08c: the group identity link rides the relay as a hidden `\u0001clink1:` control message.
// A thread ingests every link BEFORE any social binding, so a binding sent from a linked group
// identity finds its link (WP08b resolves the sender through it). Red first.
import { describe, expect, it } from "vitest";
import { COMMS_LINK_MSG_PREFIX, COMMS_UNLINK_MSG_PREFIX, isControlMessage } from "../groupControlMessages";
import { commsLinkMessage, commsUnlinkMessage, ingestControlMessages, parseCommsLinkMessage } from "./commsLinkMessages";
import { SOCIAL_BINDING_MSG_PREFIX } from "../../bridge/domains";

const P = {
  wallet: "0x" + "11".repeat(20),
  comms: "0x" + "22".repeat(20),
  chainId: 40204,
  nonce: "1796000000000." + "a".repeat(32),
  issuedAtMs: 1796000000000,
  signature: "0x" + "33".repeat(65),
};

describe("clink1 control messages", () => {
  it("uses the frozen prefix and is never shown in the conversation", () => {
    expect(COMMS_LINK_MSG_PREFIX).toBe("\u0001clink1:");
    expect(isControlMessage(commsLinkMessage(P))).toBe(true);
  });

  it("round-trips the frozen payload shape", () => {
    expect(parseCommsLinkMessage(commsLinkMessage(P))).toEqual(P);
  });

  it("refuses anything else: no prefix, bad JSON, wrong types, extra or missing fields", () => {
    for (const body of [
      JSON.stringify(P),
      COMMS_LINK_MSG_PREFIX + "{",
      COMMS_LINK_MSG_PREFIX + JSON.stringify({ ...P, chainId: "40204" }),
      COMMS_LINK_MSG_PREFIX + JSON.stringify({ ...P, issuedAtMs: -1 }),
      COMMS_LINK_MSG_PREFIX + JSON.stringify({ ...P, extra: 1 }),
      COMMS_LINK_MSG_PREFIX + JSON.stringify({ wallet: P.wallet }),
      COMMS_LINK_MSG_PREFIX + "null",
    ]) {
      expect(parseCommsLinkMessage(body)).toBeNull();
    }
  });
});

describe("ingestControlMessages", () => {
  it("ingests every link before any binding, whatever the message order", async () => {
    const order: string[] = [];
    let release!: () => void;
    const slow = new Promise<void>((r) => (release = r));
    const deps = {
      ingestLink: async (sender: string) => {
        order.push("link:" + sender);
        await slow;
        return true;
      },
      ingestBinding: async (sender: string) => {
        order.push("bind:" + sender);
      },
    };
    const msgs = [
      { sender: "0xa", body: SOCIAL_BINDING_MSG_PREFIX + JSON.stringify({ n: 1 }) },
      { sender: "0xb", body: commsLinkMessage(P) },
      { sender: "0xc", body: "hello" },
    ];
    const done = ingestControlMessages(msgs, deps);
    await Promise.resolve();
    expect(order).toEqual(["link:0xb"]);
    release();
    await done;
    expect(order).toEqual(["link:0xb", "bind:0xa"]);
  });

  it("a failed or malformed link never stops the bindings", async () => {
    const seen: string[] = [];
    await ingestControlMessages(
      [
        { sender: "0xb", body: commsLinkMessage(P) },
        { sender: "0xd", body: COMMS_LINK_MSG_PREFIX + "{" },
        { sender: "0xa", body: SOCIAL_BINDING_MSG_PREFIX + "{bad" },
        { sender: "0xe", body: SOCIAL_BINDING_MSG_PREFIX + JSON.stringify({ n: 2 }) },
      ],
      {
        ingestLink: async () => {
          throw new Error("refused");
        },
        ingestBinding: async (s) => {
          seen.push(s);
        },
      },
    );
    expect(seen).toEqual(["0xe"]);
  });
});

// L4-WP08d: a signed unlink rides as `\u0001cunlink1:`; a thread ingests links, then unlinks, then
// bindings, so an unlink in the same batch as the link it ends wins.

describe("cunlink1 control messages", () => {
  it("uses its own prefix, hidden, never parsed as a link", () => {
    expect(COMMS_UNLINK_MSG_PREFIX).toBe("\u0001cunlink1:");
    expect(isControlMessage(commsUnlinkMessage(P))).toBe(true);
    expect(parseCommsLinkMessage(commsUnlinkMessage(P))).toBeNull();
  });

  it("links, then unlinks, then bindings", async () => {
    const order: string[] = [];
    await ingestControlMessages(
      [
        { sender: "0xu", body: commsUnlinkMessage(P) },
        { sender: "0xa", body: SOCIAL_BINDING_MSG_PREFIX + JSON.stringify({ n: 1 }) },
        { sender: "0xl", body: commsLinkMessage(P) },
      ],
      {
        ingestLink: async (s) => (order.push("link:" + s), true),
        ingestUnlink: async (s) => (order.push("unlink:" + s), true),
        ingestBinding: async (s) => {
          order.push("bind:" + s);
        },
      },
    );
    expect(order).toEqual(["link:0xl", "unlink:0xu", "bind:0xa"]);
  });
});
