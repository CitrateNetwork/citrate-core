// HUP-S8.2: a `citrate://pair?…` link opened from a QR or another app lands in the fleet wizard
// with the link filled in. It pairs nothing by itself: the member presses "Pair". Before this, the
// pairing link fell through to the join-invite parser and showed up as a bogus group invite.
import { beforeEach, describe, expect, it } from "vitest";
import { store } from "./store";

const PAIR = "citrate://pair?c=eyJ2IjoxfQ&s=AAAA";

describe("citrate://pair deep link", () => {
  beforeEach(() => {
    store.setState({ inviteLink: null, pendingPairLink: null, route: "home" });
  });

  it("goes to the Cluster surface with the link pending, and is not read as a group invite", () => {
    store.handleDeepLink(PAIR);
    expect(store.state.pendingPairLink).toBe(PAIR);
    expect(store.state.inviteLink).toBeNull();
    // Four places (L3-WP09): the old "cluster" id opens Node › Machines, the cluster view.
    expect(store.state.route).toBe("node/machines");
  });

  it("is cleared once the wizard has taken it", () => {
    store.handleDeepLink(PAIR);
    store.clearPendingPairLink();
    expect(store.state.pendingPairLink).toBeNull();
  });

  it("an oversized pairing link is ignored", () => {
    store.handleDeepLink(`citrate://pair?c=${"A".repeat(3000)}&s=x`);
    expect(store.state.pendingPairLink).toBeNull();
    expect(store.state.inviteLink).toBeNull();
  });
});

describe("Grove navigation", () => {
  it("opens Community without preparing a transaction", () => {
    store.setState({ route: "home", pendingPairLink: null });
    store.handleDeepLink("citrate://grove");
    expect(store.state.route).toBe("groups/community");
    expect(store.state.pendingPairLink).toBeNull();
  });
});
