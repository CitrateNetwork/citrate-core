// L1-WP20 part c (planset v060): `bridge.acp` avatar members and the profile's keep step. The tauri
// impl invokes exactly the two registered L1 commands; the browser preview answers `Unavailable`
// (no picture store there, Rule 1); a picture is checked before it is sent and the profile keeps
// only the name core answered.
import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.doUnmock("../../../bridge/tauri/invoke");
  vi.resetModules();
});

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]);
const SHA = "a".repeat(64);

describe("L1-WP20c bridge.acp agent avatar", () => {
  it("tauri_impl_invokes_the_registered_commands", async () => {
    const calls: Array<{ cmd: string; args: unknown }> = [];
    vi.doMock("../../../bridge/tauri/invoke", () => ({
      invoke: async (cmd: string, args?: unknown) => {
        calls.push({ cmd, args });
        return cmd === "agent_avatar_save" ? SHA : "data:image/png;base64,iVBO";
      },
    }));
    const { tauriAcp } = await import("../../../bridge/tauri/l1");
    expect(await tauriAcp.avatarSave("iVBO")).toBe(SHA);
    expect(await tauriAcp.avatarRead(SHA)).toBe("data:image/png;base64,iVBO");
    expect(calls).toEqual([
      { cmd: "agent_avatar_save", args: { dataBase64: "iVBO" } },
      { cmd: "agent_avatar_read", args: { sha256: SHA } },
    ]);
  });

  it("sim_impl_answers_unavailable", async () => {
    const { simAcp } = await import("../../../bridge/sim/l1");
    const { isUnavailable } = await import("../../../bridge/types");
    const acp = simAcp({} as never);
    for (const call of [() => acp.avatarSave("iVBO"), () => acp.avatarRead(SHA)]) {
      const err = await call().then(
        () => null,
        (e: unknown) => e,
      );
      expect(isUnavailable(err)).toBe(true);
    }
  });

  it("the_registered_commands_and_the_l1_acl_agree_with_the_bridge", async () => {
    const { readFileSync } = await import("node:fs");
    const { join, dirname } = await import("node:path");
    const { fileURLToPath } = await import("node:url");
    const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "..");
    const list = readFileSync(join(root, "src-tauri/src/commands/l1.rs"), "utf8");
    const acl = readFileSync(join(root, "src-tauri/permissions/l1-commands.toml"), "utf8");
    for (const cmd of ["agent_avatar_save", "agent_avatar_read"]) {
      expect(list).toContain(`lanes::l1::agent_avatar::${cmd},`);
      expect(acl).toContain(`"${cmd}",`);
    }
  });

  it("keep_checks_the_picture_first_and_stores_only_cores_name", async () => {
    const { keepAgentAvatar, agentProfile, resetAgentProfile } = await import("../../../agent/agentProfile");
    resetAgentProfile();
    const sent: string[] = [];
    const save = async (b64: string) => {
      sent.push(b64);
      return SHA;
    };
    // Not a picture: refused here, nothing sent, the profile unchanged.
    expect(await keepAgentAvatar(new TextEncoder().encode("<svg/>"), save)).toMatch(/PNG, JPEG or WebP/);
    expect(sent).toEqual([]);
    expect(agentProfile().avatar).toEqual({ kind: "builtin", id: "default" });
    // A picture: sent as base64, and the profile keeps core's sha256 name.
    expect(await keepAgentAvatar(PNG, save)).toBeNull();
    expect(sent).toEqual([btoa(String.fromCharCode(...PNG))]);
    expect(agentProfile().avatar).toEqual({ kind: "file", sha256: SHA });
    // Core refusing, or answering something that is not a name, leaves the profile as it was.
    resetAgentProfile();
    expect(await keepAgentAvatar(PNG, async () => Promise.reject(new Error("could not keep the picture")))).toMatch(/could not keep/);
    expect(await keepAgentAvatar(PNG, async () => "../x")).toMatch(/kept on this device/);
    expect(agentProfile().avatar).toEqual({ kind: "builtin", id: "default" });
  });
});
