// L8-WP11a: the Train together view. Each honest state renders from the slice's two reads, with
// its source named; rounds are listed public round first.
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { PAYOUT_STATES, ROUND_STATES, TERMS, entry, listed } from "../fixtures/trainTogether";
import { TrainTogetherPanel } from "./TrainTogetherView";
import type { TrainTogetherState } from "./trainTogetherSlice";

const html = (rounds: TrainTogetherState["rounds"], payouts = PAYOUT_STATES.dark) => renderToStaticMarkup(<TrainTogetherPanel state={{ rounds, payouts }} />);
const text = (h: string) => h.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&").replace(/\s+/g, " ");

describe("Train together view", () => {
  it("not published: says so with the profile's reason", () => {
    const t = text(html(ROUND_STATES.notPublished));
    expect(t).toContain("Citrate's coordinator for this network is not published yet.");
    expect(t).toContain("the r1007 profile names no flCoordinator yet");
  });

  it("network not ready, with the reason", () => {
    const t = text(html(ROUND_STATES.networkNotReady));
    expect(t).toMatch(/network is not ready yet/);
    expect(t).toContain("no active network profile");
  });

  it("unreachable: names the operator and the reason", () => {
    const t = text(html(ROUND_STATES.unreachable));
    expect(t).toMatch(/coordinator \(Citrate\) did not answer/);
    expect(t).toContain("could not reach the coordinator (timed out)");
  });

  it("not trusted: the list is not signed by Citrate's key, and lists no round", () => {
    const h = html(ROUND_STATES.notTrusted);
    expect(text(h)).toContain("The coordinator's list is not signed by Citrate's key for this network.");
    expect(text(h)).toContain("the list is signed by another key");
    expect(h).not.toContain('data-testid="tt-round"');
  });

  it("listed with no open round: says no open round yet and still lists the others", () => {
    const h = html(ROUND_STATES.noOpenRound);
    expect(text(h)).toContain("No open round yet.");
    expect(h.match(/data-testid="tt-round"/g)).toHaveLength(1);
  });

  it("open round, terms not published yet: no terms link", () => {
    const h = html(ROUND_STATES.openNoTerms);
    expect(text(h)).toContain("Terms not published yet.");
    expect(h).not.toContain("href=");
  });

  it("open round with published terms: links terms.url, labelled as the round's published terms", () => {
    const h = html(ROUND_STATES.openTerms);
    expect(text(h)).toContain("The round's published terms:");
    expect(h).toContain(`href="${TERMS.url}"`);
    expect(text(h)).not.toContain("Terms not published yet.");
  });

  it("lists the public round first", () => {
    const h = html({ status: "ready", value: listed([entry({ roundId: "c", title: "Coop round", kind: "cooperative" }), entry({ roundId: "o", title: "Public one" })]) });
    const ids = [...h.matchAll(/data-round-id="([^"]+)"/g)].map((m) => m[1]);
    expect(ids).toEqual(["o", "c"]);
    expect(text(h)).toMatch(/Public round.*Public one/);
  });

  it("not read and loading: says it is reading, no round", () => {
    for (const r of [ROUND_STATES.notRead, ROUND_STATES.loading]) {
      expect(text(html(r))).toMatch(/Reading the round list/);
    }
  });

  it("a failed read (the browser preview) shows the reason", () => {
    expect(text(html(ROUND_STATES.failed))).toContain("The round list could not be read: the browser preview cannot read or verify a coordinator's signed round list");
  });

  it("payouts not open yet, from the payouts read, with its reason", () => {
    const t = text(html(ROUND_STATES.openNoTerms, PAYOUT_STATES.dark));
    expect(t).toContain("Payouts are not open on this network yet.");
    expect(t).toContain("this network's profile does not open payouts");
  });

  it("payouts read failed or open: says what the read said", () => {
    expect(text(html(ROUND_STATES.openNoTerms, PAYOUT_STATES.failed))).toContain("Whether payouts are open could not be read: the payouts gate is read by the desktop app");
    expect(text(html(ROUND_STATES.openNoTerms, PAYOUT_STATES.open))).toContain("Payouts are open on this network.");
  });

  it("names both data sources", () => {
    const h = html(ROUND_STATES.openNoTerms);
    expect(h).toContain("fl_together_rounds");
    expect(h).toContain("fl_payouts_status");
  });
});

describe("Train together view, list values it cannot read", () => {
  it("a round time that is not a date renders as not readable, not a crash", () => {
    const t = text(html({ status: "ready", value: listed([entry({ opensAt: Number.MAX_VALUE })]) }));
    expect(t).toContain("Opens (date not readable).");
  });
});
