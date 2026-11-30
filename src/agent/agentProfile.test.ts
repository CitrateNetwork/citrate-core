// L1-WP20 part a (planset v060, lanes/L1_AGENT_RUNTIME.md WP20): the member's agent profile. The
// member names the agent and picks an avatar; the place label follows the name; Hermes stays the
// harness. The harness picker (agent_runtimes_list) and the avatar file store are later parts.
import { describe, it, expect, beforeEach } from "vitest";
import {
  AGENT_PROFILE_STORAGE_KEY,
  DEFAULT_AGENT_NAME,
  MAX_AGENT_NAME,
  MAX_AVATAR_BYTES,
  agentPlaceLabel,
  agentProfile,
  checkAvatarFile,
  resetAgentProfile,
  sanitizeAgentName,
  setAgentName,
  setAgentAvatar,
} from "./agentProfile";

beforeEach(() => resetAgentProfile());

const png = (n: number) => {
  const b = new Uint8Array(n);
  b.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  return b;
};

describe("L1-WP20a agent profile", () => {
  it("default_name_is_agent_harness_hermes", () => {
    const p = agentProfile();
    expect(p.name).toBe(DEFAULT_AGENT_NAME);
    expect(DEFAULT_AGENT_NAME).toBe("Agent");
    expect(p.harness).toBe("hermes");
    expect(p.avatar).toEqual({ kind: "builtin", id: "default" });
  });

  it("agent_place_label_follows_profile_name", () => {
    expect(agentPlaceLabel()).toBe("Agent");
    expect(setAgentName("Juniper")).toBeNull();
    expect(agentPlaceLabel()).toBe("Juniper");
    expect(agentProfile().harness).toBe("hermes");
    setAgentName("   ");
    expect(agentPlaceLabel()).toBe("Agent");
  });

  it("name_is_sanitized_and_bounded (property over hostile input)", () => {
    const hostile = [
      "  Juniper  ",
      "Ju\u0000ni\u0007per",
      "a".repeat(500),
      "line\nbreak\ttab",
      "‮evil‬",
      "<script>x</script>",
      "zero​width",
      "",
    ];
    for (let seed = 0; seed < 200; seed++) {
      const chars = Array.from({ length: (seed * 7) % 90 }, (_, i) => String.fromCodePoint(((seed + 1) * (i + 3) * 2654435761) % 0x2fff));
      hostile.push(chars.join(""));
    }
    for (const raw of hostile) {
      const s = sanitizeAgentName(raw);
      expect([...s].length).toBeLessThanOrEqual(MAX_AGENT_NAME);
      expect(s).toBe(s.trim());
      // No control, format (bidi, zero-width) or line-separator characters survive.
      expect(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(s)).toBe(false);
      expect(s).not.toMatch(/ {2}/);
      expect(sanitizeAgentName(s)).toBe(s);
    }
    expect(sanitizeAgentName("  Ju\u0000ni  per ")).toBe("Juni per");
  });

  it("avatar_rejects_non_image_and_over_1mb", () => {
    expect(MAX_AVATAR_BYTES).toBe(1024 * 1024);
    expect(checkAvatarFile(png(1024))).toEqual({ ok: true, type: "image/png" });
    const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0]);
    expect(checkAvatarFile(jpeg)).toEqual({ ok: true, type: "image/jpeg" });
    const webp = new TextEncoder().encode("RIFF\u0000\u0000\u0000\u0000WEBPVP8 ");
    expect(checkAvatarFile(webp)).toEqual({ ok: true, type: "image/webp" });
    const svg = new TextEncoder().encode("<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>");
    expect(checkAvatarFile(svg).ok).toBe(false);
    expect(checkAvatarFile(new TextEncoder().encode("GIF89a")).ok).toBe(false);
    expect(checkAvatarFile(new Uint8Array(0)).ok).toBe(false);
    const big = checkAvatarFile(png(MAX_AVATAR_BYTES + 1));
    expect(big.ok).toBe(false);
    if (!big.ok) expect(big.reason).toMatch(/1 MB/);
  });

  it("an avatar is a built-in id or a file named by its sha256, nothing else", () => {
    expect(setAgentAvatar({ kind: "builtin", id: "fox" })).toBeNull();
    expect(agentProfile().avatar).toEqual({ kind: "builtin", id: "fox" });
    const sha = "ab".repeat(32);
    expect(setAgentAvatar({ kind: "file", sha256: sha })).toBeNull();
    expect(agentProfile().avatar).toEqual({ kind: "file", sha256: sha });
    for (const bad of [
      { kind: "file", sha256: "../../etc/passwd" },
      { kind: "file", sha256: "AB".repeat(32) },
      { kind: "builtin", id: "../x" },
      { kind: "url", href: "https://example.com/a.png" },
    ]) {
      expect(setAgentAvatar(bad as never)).not.toBeNull();
    }
    expect(agentProfile().avatar).toEqual({ kind: "file", sha256: sha });
  });

  it("the profile is kept on this device under its own v60 key, and a bad saved value reads as the default", () => {
    expect(AGENT_PROFILE_STORAGE_KEY).toBe("citrate-core.v60.l1.agent-profile");
    setAgentName("Juniper");
    const saved = JSON.parse(localStorage.getItem(AGENT_PROFILE_STORAGE_KEY) ?? "{}");
    expect(saved.name).toBe("Juniper");
    resetAgentProfile({ name: "\u0000".repeat(3), avatar: { kind: "url" }, harness: 7 } as never);
    expect(agentProfile()).toEqual({ name: "Agent", avatar: { kind: "builtin", id: "default" }, harness: "hermes" });
  });
});
