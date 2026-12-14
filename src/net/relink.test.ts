// L7-WP03: when a shown pairing link no longer matches this machine's private addresses.
import { describe, it, expect } from "vitest";
import { addressesChanged, hintIps } from "./relink";

describe("relink", () => {
  it("reads the address out of v4 and bracketed v6 hints", () => {
    expect(hintIps(["192.168.1.20:4210", "[fd7a:115c:a1e0::9]:4210", "100.64.0.1:51234"])).toEqual(["192.168.1.20", "fd7a:115c:a1e0::9", "100.64.0.1"]);
  });

  it("the same addresses in any order are no change; one more, one fewer or another is", () => {
    const hints = ["192.168.1.20:4210", "100.101.102.103:4210"];
    expect(addressesChanged(["100.101.102.103", "192.168.1.20"], hints)).toBe(false);
    expect(addressesChanged(["192.168.1.20"], hints)).toBe(true);
    expect(addressesChanged(["192.168.1.20", "100.101.102.103", "10.0.0.9"], hints)).toBe(true);
    expect(addressesChanged(["192.168.1.21", "100.101.102.103"], hints)).toBe(true);
    // A port that fell back is still the same address.
    expect(addressesChanged(["192.168.1.20"], ["192.168.1.20:51234"])).toBe(false);
  });
});
