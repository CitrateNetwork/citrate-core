// HUP-S0.2 — deadlines per command class. The 12 s backstop pre-empted legitimately long work:
// a local model turn (bounded Rust-side at AI_REQUEST_TIMEOUT = 300 s) and a catalog model
// download (drives its own progress) were rejected in the UI while Rust kept working, so replies
// were lost and a retry corrupted the download's .part file.
import { describe, it, expect } from "vitest";
import { deadlineFor, INVOKE_TIMEOUT_MS } from "./invoke";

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
