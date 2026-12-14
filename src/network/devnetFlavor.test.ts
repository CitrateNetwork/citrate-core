import { describe, it, expect } from "vitest";
import { endpointOk, IS_DEVNET_BUILD } from "./profile";

// Devnet QA flavour (kit/src/flavor.rs, VITE_CITRATE_FLAVOR=devnet): the webview accepts the
// loopback devnet tunnel in plain http only in a devnet build, the same rule as Rust ready().
describe("devnet flavour endpoints", () => {
  it("a release build is not a devnet build unless the flavour says so", () => {
    expect(IS_DEVNET_BUILD).toBe(import.meta.env.VITE_CITRATE_FLAVOR === "devnet");
  });

  it("https is accepted in every flavour", () => {
    expect(endpointOk("https://rpc.citrate.ai", false)).toBe(true);
    expect(endpointOk("https://rpc.citrate.ai", true)).toBe(true);
    expect(endpointOk("https://", true)).toBe(false);
  });

  it("plain http to loopback only in a devnet build", () => {
    expect(endpointOk("http://127.0.0.1:18545", false)).toBe(false);
    expect(endpointOk("http://127.0.0.1:18545", true)).toBe(true);
    expect(endpointOk("http://127.0.0.1:18545/", true)).toBe(true);
  });

  it("plain http anywhere else is refused in every flavour", () => {
    for (const v of ["http://rpc.example.org", "http://127.0.0.1.example.org:18545", "http://127.0.0.1:", "http://127.0.0.1:0", "http://127.0.0.1:99999", "http://localhost:18545"]) {
      expect(endpointOk(v, true)).toBe(false);
      expect(endpointOk(v, false)).toBe(false);
    }
  });
});
