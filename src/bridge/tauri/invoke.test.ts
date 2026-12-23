// HUP-S0.2 — deadlines per command class. The 12 s backstop pre-empted legitimately long work:
// a local model turn (bounded Rust-side at AI_REQUEST_TIMEOUT = 300 s) and a catalog model
// download (drives its own progress) were rejected in the UI while Rust kept working, so replies
// were lost and a retry corrupted the download's .part file.
import { describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import {
  AUTH_LOGOUT_DEADLINE_MS,
  AUTH_LOGOUT_HTTP_CALLS,
  AUTH_LOGOUT_VAULT_ALLOWANCE_MS,
  deadlineFor,
  invoke,
  INVOKE_TIMEOUT_MS,
  OIDC_HTTP_TIMEOUT_MS,
} from "./invoke";

describe("HUP-S0.2 invoke deadlines", () => {
  it("chat turns get a deadline ABOVE the Rust-side 300 s request bound", () => {
    for (const c of ["ai_chat", "ai_chat_tools", "ai_chat_local", "ai_chat_local_tools"]) {
      expect(deadlineFor(c)).toBeGreaterThan(300_000);
      expect(Number.isFinite(deadlineFor(c))).toBe(true);
    }
  });

  it("catalog downloads and large file work are never pre-empted", () => {
    for (const c of ["model_catalog_download", "model_download", "storage_add", "storage_retrieve"]) {
      expect(deadlineFor(c)).toBe(Infinity);
    }
  });

  it("media intake is never pre-empted, removing a blob keeps the backstop (L4 #1170 seam)", () => {
    // media_intake_put hashes a picked file of any size (a file over the 512 MB copy limit is still
    // hashed, then kept by reference), and media_intake_get returns a blob up to that limit: past
    // 12 s the chip would read failed while Rust still seals it. Delete is one unlink.
    for (const c of ["media_intake_put", "media_intake_get"]) {
      expect(deadlineFor(c)).toBe(Infinity);
    }
    expect(deadlineFor("media_intake_delete")).toBe(INVOKE_TIMEOUT_MS);
  });

  it("the Rust file picker waits on the member, never the backstop (L4 #1170 review B1)", () => {
    // media_pick opens the OS dialog from Rust and answers when the member chooses: a 12 s deadline
    // would reject while the dialog is still open, and the files chosen after it would be dropped.
    expect(deadlineFor("media_pick")).toBe(Infinity);
  });

  it("Hermes control calls outlive the Rust-side 30 s control bound", () => {
    for (const c of ["hermes_status", "hermes_run_skill", "hermes_resolve"]) {
      expect(deadlineFor(c)).toBeGreaterThan(30_000);
    }
  });

  it("everything else keeps the 12 s backstop", () => {
    expect(deadlineFor("node_status")).toBe(INVOKE_TIMEOUT_MS);
    expect(deadlineFor("groups_list")).toBe(INVOKE_TIMEOUT_MS);
  });
});

describe("HUP-S0.1b deadlines for the newly-async signing and stop commands", () => {
  it("broadcast outlives its 60 s receipt poll (a timeout mid-broadcast would misreport a sent tx)", () => {
    expect(deadlineFor("sign_and_broadcast")).toBeGreaterThan(60_000);
  });
  it("stop commands outlive their 10 s graceful-shutdown wait", () => {
    for (const c of ["node_stop", "memory_stop", "model_serve_stop", "agent_stop"]) {
      expect(deadlineFor(c)).toBeGreaterThan(10_000);
    }
  });
});

// AR-L0-WP29b: a sign-out revokes at the authority before it returns. Core bounds each HTTP call it
// makes (kit oidc.rs OIDC_HTTP_TIMEOUT) and may first open the vault through the system keychain.
// Under the 12 s backstop a slow authority made the app report a failed sign-out while core went on
// and signed out. The deadline is derived from the kit's own bounds, read here from its source.
describe("AR-L0-WP29b the sign-out deadline covers core's worst case", () => {
  const KIT = readFileSync("kit/src/oidc.rs", "utf8");

  /** The text of the kit function `name`, from its signature to its closing brace. */
  function kitFn(name: string): string | null {
    const start = KIT.indexOf("fn " + name + "(");
    if (start < 0) return null;
    let depth = 0;
    for (let i = KIT.indexOf("{", start); i >= 0 && i < KIT.length; i++) {
      if (KIT[i] === "{") depth++;
      else if (KIT[i] === "}" && --depth === 0) return KIT.slice(start, i + 1);
    }
    return null;
  }
  const count = (text: string | null, needle: string) => (text ? text.split(needle).length - 1 : 0);

  /** HTTP calls one sign-out can make: its own, those of the erase helper it calls when the kit
   *  has one, and one discovery fetch per `self.discover()`. */
  function kitSignOutHttpCalls(): number {
    const bodies = [kitFn("logout"), kitFn("erase_sealed_session")];
    const perDiscover = count(kitFn("discover"), "self.http.");
    let calls = 0;
    for (const b of bodies) calls += count(b, "self.http.") + count(b, "self.discover()") * perDiscover;
    return calls;
  }

  it("the_http_bound_is_the_kits", () => {
    const m = /const OIDC_HTTP_TIMEOUT: Duration = Duration::from_secs\((\d+)\);/.exec(KIT);
    expect(m, "kit oidc.rs declares OIDC_HTTP_TIMEOUT in whole seconds").not.toBeNull();
    expect(OIDC_HTTP_TIMEOUT_MS).toBe(Number(m![1]) * 1000);
  });

  it("the_call_count_is_the_kits", () => {
    expect(kitFn("logout"), "kit oidc.rs has AuthManager::logout").not.toBeNull();
    expect(count(kitFn("discover"), "self.http.")).toBeGreaterThan(0);
    expect(kitSignOutHttpCalls()).toBe(AUTH_LOGOUT_HTTP_CALLS);
  });

  it("auth_logout_outlives_every_bounded_call_plus_the_vault_allowance", () => {
    const network = kitSignOutHttpCalls() * OIDC_HTTP_TIMEOUT_MS;
    expect(AUTH_LOGOUT_VAULT_ALLOWANCE_MS).toBeGreaterThanOrEqual(30_000);
    expect(AUTH_LOGOUT_DEADLINE_MS).toBe(network + AUTH_LOGOUT_VAULT_ALLOWANCE_MS);
    expect(deadlineFor("auth_logout")).toBe(AUTH_LOGOUT_DEADLINE_MS);
    expect(deadlineFor("auth_logout")).toBeGreaterThan(network);
    expect(deadlineFor("auth_logout")).toBeGreaterThan(INVOKE_TIMEOUT_MS);
    // Bounded all the same: a sign-out that never answers must not hold the button busy for good.
    expect(Number.isFinite(deadlineFor("auth_logout"))).toBe(true);
  });
});

// 0.6.2 hotfix: every ACP agent turn past 12 s failed with `command "agent_session_prompt" timed
// out after 12000ms` while core went on running it. The bounds below are read from core's source.
describe("ACP session commands are not cut off before core's own bounds", () => {
  const HOST = readFileSync("src-tauri/src/agent_runtime_ipc.rs", "utf8");
  const ACP_CHAT = readFileSync("src-tauri/src/lanes/l1/acp_chat.rs", "utf8");
  const secs = (field: string) => {
    const m = new RegExp(`${field}: Duration::from_secs\\((\\d+)\\)`).exec(HOST);
    expect(m, `agent_runtime_ipc.rs host_config sets ${field} in whole seconds`).not.toBeNull();
    return Number(m![1]) * 1000;
  };

  it("an agent turn is never pre-empted: Stop, the agent's exit and close end it", () => {
    expect(deadlineFor("agent_session_prompt")).toBe(Infinity);
  });

  it("the invoke of agent_session_prompt is still pending after 12 s", async () => {
    vi.useFakeTimers();
    try {
      invokeMock.mockReset();
      invokeMock.mockImplementation(() => new Promise((r) => setTimeout(() => r({ stopReason: "end_turn" }), 60_000)));
      let settled: unknown = "pending";
      const p = invoke("agent_session_prompt", { sessionId: "codex:s1", text: "a long task" }).then(
        (v) => (settled = v),
        (e: unknown) => (settled = e),
      );
      await vi.advanceTimersByTimeAsync(INVOKE_TIMEOUT_MS + 1_000);
      expect(settled).toBe("pending");
      await vi.advanceTimersByTimeAsync(60_000);
      await p;
      expect(settled).toEqual({ stopReason: "end_turn" });
    } finally {
      vi.useRealTimers();
    }
  });

  it("starting an agent outlives the host's init timeout, and stays bounded", () => {
    expect(deadlineFor("agent_session_new")).toBeGreaterThan(secs("init_timeout"));
    expect(Number.isFinite(deadlineFor("agent_session_new"))).toBe(true);
  });

  it("the events long-poll outlives its Rust cap", () => {
    const m = /pub const MAX_EVENTS_WAIT_MS: u64 = ([\d_]+);/.exec(ACP_CHAT);
    expect(m, "acp_chat.rs declares MAX_EVENTS_WAIT_MS").not.toBeNull();
    expect(deadlineFor("agent_session_events")).toBeGreaterThan(Number(m![1].replace(/_/g, "")));
  });

  it("Stop answers within the cancel grace, under the backstop", () => {
    expect(secs("cancel_grace")).toBeLessThan(INVOKE_TIMEOUT_MS);
    expect(deadlineFor("agent_session_cancel")).toBe(INVOKE_TIMEOUT_MS);
  });

  it("the Hermes daemon open and close outlive the 30 s loopback control bound", () => {
    for (const c of ["hermes_session_open_unattended", "hermes_session_close"]) {
      expect(deadlineFor(c)).toBeGreaterThan(30_000);
    }
  });
});

describe("SEND-FIX (LASTWORK F-11) deadlines for member-account operations", () => {
  it("a submit outlives the bundler's 60 s send bound (a webview timeout mid-send would report a sent call as failed)", () => {
    expect(deadlineFor("pq_call_submit")).toBeGreaterThan(60_000);
    expect(deadlineFor("membership_pq_mint_submit")).toBeGreaterThan(60_000);
    expect(deadlineFor("membership_pq_bind_submit")).toBeGreaterThan(60_000);
  });
  it("a prepare outlives the sponsor and bundler bounds it runs inside", () => {
    // entry points 60 s + stub 30 s + estimate 60 s + sponsor signature 30 s
    expect(deadlineFor("pq_call_prepare")).toBeGreaterThan(180_000);
    expect(deadlineFor("membership_pq_mint_prepare")).toBeGreaterThan(180_000);
  });
  it("reads keep a bound above their Rust-side timeout", () => {
    expect(deadlineFor("pq_call_status")).toBeGreaterThan(10_000);
    expect(deadlineFor("pq_call_account")).toBeGreaterThan(INVOKE_TIMEOUT_MS);
  });
});

describe("SEND-FIX2 S4: member-account deadlines keep real headroom over their Rust bounds", () => {
  it("a prepare has more than a minute over the sum of the bounds it runs inside", () => {
    // entry points 60 + stub 30 + estimate 60 + sponsor signature 30 + about eight chain reads at
    // 6 + settling earlier calls (20, plus one check in flight: 10 + 6 + 6)
    const rustBounds = (60 + 30 + 60 + 30 + 8 * 6 + 20 + 22) * 1000;
    expect(deadlineFor("pq_call_prepare")).toBeGreaterThanOrEqual(rustBounds + 60_000);
  });
  it("the account read, which now settles earlier calls, has headroom too", () => {
    // code and balance reads 12 + settling 20 + one check in flight 22
    expect(deadlineFor("pq_call_account")).toBeGreaterThanOrEqual((12 + 20 + 22) * 1000 + 15_000);
  });
});

describe("Node transitions in the app and background service", () => {
  const commands = ["node_arm_mining", "node_stop", "node_follow", "node_start"] as const;

  it("leaves room for the supervisor stop receipt, join and service response", () => {
    const node = readFileSync("src-tauri/src/node.rs", "utf8");
    const supervisor = readFileSync("kit/src/supervisor.rs", "utf8");
    const service = readFileSync("src-tauri/src/lanes/l0/svc.rs", "utf8");
    const ms = (src: string, re: RegExp) => {
      const match = re.exec(src);
      expect(match, re.source).not.toBeNull();
      return Number(match![1]) * 1000;
    };
    const grace = ms(node, /const NODE_STOP_GRACE: Duration = Duration::from_secs\((\d+)\)/);
    const join = ms(node, /const NODE_JOIN_TIMEOUT: Duration = Duration::from_secs\((\d+)\)/);
    const receipt = ms(supervisor, /pub fn stop\(&self\) \{\s*let deadline = .*?Duration::from_secs\((\d+)\)/);
    const socket = ms(service, /const REQUEST_TIMEOUT: Duration = Duration::from_secs\((\d+)\)/);
    for (const command of commands) {
      expect(deadlineFor(command)).toBeGreaterThan(Math.max(grace, receipt + join, socket));
      expect(Number.isFinite(deadlineFor(command))).toBe(true);
    }
    expect(deadlineFor("node_start")).toBeGreaterThan(2 * socket);
    expect(deadlineFor("node_follow")).toBeGreaterThan(receipt + join + socket);
    expect(deadlineFor("node_status")).toBe(12_000);
    for (const command of ["memory_stop", "model_serve_stop", "agent_stop"]) {
      expect(deadlineFor(command)).toBe(20_000);
    }
  });

  it.each(commands)("keeps %s pending through a slow shutdown and returns the original result", async (command) => {
    vi.useFakeTimers();
    try {
      const result = command === "node_arm_mining" ? true : undefined;
      invokeMock.mockReset().mockImplementationOnce(() => new Promise((resolve) => setTimeout(() => resolve(result), 31_000)));
      let settled = false;
      const answer = invoke(command).then(
        (value) => { settled = true; return value; },
        (error: unknown) => { settled = true; return error; },
      );
      await vi.advanceTimersByTimeAsync(30_000);
      expect(settled).toBe(false);
      await vi.advanceTimersByTimeAsync(1_000);
      expect(await answer).toBe(result);
      expect(invokeMock).toHaveBeenCalledTimes(1);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reports the service error instead of replacing it with a UI timeout", async () => {
    vi.useFakeTimers();
    try {
      const error = "read: operation would block";
      invokeMock.mockReset().mockImplementationOnce(() => new Promise((_, reject) => setTimeout(() => reject(error), 45_000)));
      const answer = invoke("node_follow").catch((e: unknown) => e);
      await vi.advanceTimersByTimeAsync(45_000);
      expect(await answer).toBe(error);
      await expect(invoke("node_follow")).rejects.toBe(error);
      expect(invokeMock).toHaveBeenCalledTimes(1);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(commands)("does not duplicate %s while pending, after a timeout or after a late result", async (command) => {
    vi.useFakeTimers();
    try {
      vi.resetModules(); // each case is a fresh webview session
      const { invoke: send } = await import("./invoke");
      const ms = deadlineFor(command);
      invokeMock.mockReset().mockImplementationOnce(() => new Promise((resolve) => setTimeout(resolve, ms + 500)));
      const first = send(command);
      const answer = first.catch((e: unknown) => e);
      expect(send(command)).toBe(first);
      await vi.advanceTimersByTimeAsync(ms);
      expect(await answer).toMatchObject({ name: "InvokeTimeout", command, ms });
      expect(send(command)).toBe(first);
      await vi.advanceTimersByTimeAsync(500);
      expect(send(command)).toBe(first);
      expect(invokeMock).toHaveBeenCalledTimes(1);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("allows a fresh request after a definite refusal and keeps reads independent", async () => {
    vi.resetModules();
    const { invoke: send } = await import("./invoke");
    invokeMock.mockReset().mockRejectedValueOnce("service refused").mockResolvedValueOnce(undefined);
    await expect(send("node_stop")).rejects.toBe("service refused");
    await expect(send("node_stop")).resolves.toBeUndefined();
    await Promise.all([send("node_status"), send("node_status")]);
    expect(invokeMock).toHaveBeenCalledTimes(4);
  });
});
