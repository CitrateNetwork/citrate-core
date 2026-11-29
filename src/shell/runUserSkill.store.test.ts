// L0-WP08a (lift of L3-WP09): running a saved skill shows it in Agent › Chat. The chat moved from
// "hermes/chat" to "agent/chat"; the guard that skips a navigation when the member is already
// there compares against the new leaf, so it does not re-navigate (and re-save) on every run.
import { afterEach, describe, expect, it, vi } from "vitest";
import { store } from "./store";
import { bridge } from "../bridge";
import type { LocalSkill } from "../bridge/domains";

const SKILL: LocalSkill = { slug: "tidy-notes", name: "Tidy notes", description: "Tidies the notes." };

function arm() {
  store.setState({ localSkills: [SKILL] });
  vi.spyOn(bridge.agentSkills, "read").mockResolvedValue("Tidy my notes.\n");
  const send = vi.spyOn(store, "sendChat").mockResolvedValue(undefined);
  const go = vi.spyOn(store, "go");
  return { send, go };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("runUserSkill navigation (four places)", () => {
  it("already in Agent › Chat: sends the skill and does not navigate again", async () => {
    store.setState({ route: "agent/chat" });
    const { send, go } = arm();
    await store.runUserSkill(SKILL.slug);
    expect(send).toHaveBeenCalledTimes(1);
    expect(go).not.toHaveBeenCalled();
    expect(store.state.route).toBe("agent/chat");
  });

  it("from another place: opens Agent › Chat, then sends the skill", async () => {
    store.setState({ route: "node/status" });
    const { send, go } = arm();
    await store.runUserSkill(SKILL.slug);
    expect(go).toHaveBeenCalledWith("agent/chat");
    expect(store.state.route).toBe("agent/chat");
    expect(send).toHaveBeenCalledTimes(1);
  });
});
