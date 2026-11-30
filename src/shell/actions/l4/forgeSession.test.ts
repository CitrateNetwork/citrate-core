// L2-WP14 follow-up (IR to the Agent surface, after #1280): the forge panel's gate runs on the Hermes
// conversation the member has open, never a pasted id. That conversation is the sidecar session the
// app keeps for reattach (src/agent/sidecarProvider.ts localSessionStore). Red first: written before
// agentForgeSession.ts.
// Data source (Rule 7): the saved sidecar session (localStorage citrate.hermes.sidecarSession.v1).
import { describe, expect, it } from "vitest";
import { openHermesSession } from "./agentForgeSession";
import type { SavedSidecarSession, SidecarSessionStore } from "../agent/sidecarProvider";

const mem = (v: SavedSidecarSession | null): SidecarSessionStore => ({ load: () => v, save: () => {} });

describe("the open Hermes session for the forge panel", () => {
  it("is the saved sidecar session", () => {
    expect(openHermesSession(mem({ v: 1, id: "s1-ab", lastSeq: 3, inFlight: [] }))).toBe("s1-ab");
  });
  it("is null when no conversation is open, so the panel says to open one", () => {
    expect(openHermesSession(mem(null))).toBeNull();
  });
  it("a store that throws reads as no conversation", () => {
    expect(openHermesSession({ load: () => { throw new Error("storage off"); }, save: () => {} })).toBeNull();
  });
  it("reads the app's own store by default", () => {
    localStorage.setItem("citrate.hermes.sidecarSession.v1", JSON.stringify({ v: 1, id: "s9-cd", lastSeq: 0, inFlight: [] }));
    expect(openHermesSession()).toBe("s9-cd");
    localStorage.removeItem("citrate.hermes.sidecarSession.v1");
    expect(openHermesSession()).toBeNull();
  });
});
