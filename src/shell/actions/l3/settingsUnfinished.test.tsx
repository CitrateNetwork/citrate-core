// L3-WP18 (AR-E12 on L3 surfaces): two "not available in this build" spots in Settings either read
// a real source or are gone (lanes/L3 section L3-WP18).
//   - API: "Gateway key · inference" with disabled Issue / Rotate / Revoke. The app itself has no
//     path to mint, rotate or revoke a key; the member gets one on the membership site
//     (core-membership's gateway page) and pastes it in the AI providers list. The card is
//     removed, not faked, and the provider row says where the key comes from.
//   - Keys & security: "Machine attestation ... not available in this build". The row showed
//     s.deviceId, which state/core.ts derives from the profile name; it says what that is now.
import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Settings } from "../../../surfaces/Settings";
import { freshState, type AppState } from "../../state";
import type { Store } from "../../store";

const store = {
  identity: () => ({ name: "Member", initials: "M", email: "m@example.org", sub: "s", wallet: "0x1", tier: "pilot", role: "member", org: null, real: true }),
} as unknown as Store;

const html = (sSec: AppState["sSec"]) => {
  const s = { ...freshState("p1"), sSec, signedIn: true, tier: "pilot", entitlement: "active" } as AppState;
  return { s, out: renderToStaticMarkup(<Settings store={store} s={s} />).replace(/<!-- -->/g, "") };
};

describe("L3-WP18 Settings unfinished spots", () => {
  it("gateway_key_reads_real_source_or_is_absent", () => {
    const { out } = html("api");
    expect(out).not.toContain("Gateway key · inference");
    expect(out).not.toContain("Issue key");
    expect(out).not.toMatch(/not available in this build/i);
  });

  it("gateway_provider_row_says_where_the_key_comes_from", () => {
    const { out } = html("ai");
    expect(out).toContain("Get a cgk_ key on the gateway page of your membership site, then add it here.");
  });

  it("device_attestation_reads_real_source_or_is_absent", () => {
    const { s, out } = html("keys");
    expect(out).not.toMatch(/attestation is not available/i);
    expect(out).not.toContain("Machine attestation");
    // The row says what the id is: a label this app makes from the profile, not a hardware proof.
    expect(out).toContain(s.deviceId);
    expect(out).toContain("Device label");
    expect(out).toMatch(/not a hardware attestation/);
  });
});
