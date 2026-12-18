// 0.6.3 AI-7: Full autonomy. BDD (AUTONOMY-REVIEW 3.9, held to what this build enforces):
//   Given the member picks Full autonomy, when they have not typed the phrase or picked an agent
//     with a signed profile, then Review stays off; an agent with no signed profile cannot be picked.
//   When they review, then core's consequences and what always asks show and nothing changes until
//     they confirm after the guard.
//   Given Full autonomy is on, the header banner shows the time left in the warning colour on every
//     place and Stop turns it off; when it ends, the banner says so once.
// Data sources (Rule 7): core's full_autonomy_status / _prepare / _confirm / _discard / _stop and
// runtime_profile_get, faked here in their shapes through FullAutonomyIo.
import { describe, expect, it } from "vitest";
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import type { RuntimeProfileView } from "../hicRuntimeProfile";
import { FullAutonomyPanel, FULL_CONFIRM_GUARD_MS } from "./FullAutonomyPanel";
import { FullAutonomyBanner } from "../../shell/FullAutonomyBanner";
import { Unavailable } from "../../bridge/types";
import { DEFAULT_FULL_HOURS, ENDED_NOTICE, FULL_HOURS, MESSAGES_UNAVAILABLE, OFF, TYPED_PHRASE, WARN_BODY, bannerText, leftText, pickable, typedOk, type FullAutonomyIo, type FullAutonomyRequest, type FullAutonomyView } from "./fullAutonomy";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = 1_800_000_000_000;
const H = 3_600_000;

const profile = (runtimeId: string, state: RuntimeProfileView["state"], mode: "auto_safe" | "ask_each_time" = "auto_safe"): RuntimeProfileView =>
  ({
    runtimeId,
    state,
    reason: null,
    current:
      state === "signed"
        ? { version: 1, terms: { runtimeId, profileId: "p", mode, folders: { kind: "granted", roots: ["/w"] }, commands: "any_in_folder", network: { kind: "open", hosts: [] }, installs: "ask", gitRemote: "ask", turnLimit: "long", stillAsks: [] }, termsHash: `0x${"a".repeat(64)}`, signedAtMs: 1, signedBy: "m", deviceId: "d", supersedes: null, revokedAtMs: null }
        : null,
    offered: {} as RuntimeProfileView["offered"],
    offersAuto: true,
  }) as RuntimeProfileView;

const onView = (ends = NOW + 2 * H): FullAutonomyView => ({ on: true, runtimes: [{ runtimeId: "goose", version: 1, termsHash: "0x" }], messages: false, startedAtMs: NOW, endsAtMs: ends, ended: [] });

function fakeIo(signed: string[] = ["goose"]) {
  const calls: string[] = [];
  const st: { view: FullAutonomyView; now: number; req: FullAutonomyRequest | null } = { view: OFF, now: NOW, req: null };
  const io: FullAutonomyIo = {
    status: async () => (calls.push("status"), st.view),
    prepare: async (r) => {
      calls.push(`prepare:${r.runtimes.join(",")}:${r.hours}:${r.messages}`);
      st.req = r;
      return { id: "fa-c1", runtimes: [], hours: r.hours, messages: r.messages, confirmByMs: NOW + 120_000, consequences: ["goose will act without asking you for 2 hours."], alwaysAsks: ["Signing anything or moving SALT or other value", "Pushing code or opening a pull request"] };
    },
    confirm: async (id) => {
      calls.push(`confirm:${id}`);
      st.view = onView();
      return st.view;
    },
    discard: async (id) => void calls.push(`discard:${id}`),
    stop: async () => {
      calls.push("stop");
      st.view = { ...OFF, ended: ["The member turned it off."] };
      return { view: st.view, recordError: null };
    },
    profile: async (id) => profile(id, signed.includes(id) ? "signed" : "none"),
    now: () => st.now,
  };
  return { io, calls, st };
}

async function render(node: ReactNode) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => root.render(node));
  await act(async () => {});
  return host;
}

const q = <T extends Element>(h: Element, id: string) => h.querySelector<T>(`[data-testid="${id}"]`);
async function click(el: Element | null) {
  await act(async () => (el as HTMLElement).click());
}
async function type(el: HTMLInputElement | null, v: string) {
  await act(async () => {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    set?.call(el, v);
    el?.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("full autonomy helpers", () => {
  it("defaults to two hours and offers at most eight", () => {
    expect(DEFAULT_FULL_HOURS).toBe(2);
    expect(Math.max(...FULL_HOURS)).toBe(8);
  });
  it("needs the exact phrase", () => {
    expect(typedOk(TYPED_PHRASE)).toBe(true);
    expect(typedOk("  Turn On Full Autonomy ")).toBe(true);
    expect(typedOk("turn on full")).toBe(false);
    expect(typedOk("")).toBe(false);
  });
  it("only a signed auto profile can be picked", () => {
    expect(pickable(profile("goose", "signed"))).toBe(true);
    expect(pickable(profile("goose", "none"))).toBe(false);
    expect(pickable(profile("goose", "unreadable"))).toBe(false);
    expect(pickable(profile("goose", "signed", "ask_each_time"))).toBe(false);
    expect(pickable(undefined)).toBe(false);
  });
  it("says the time left", () => {
    expect(leftText(NOW + H + 42 * 60_000, NOW)).toBe("1 h 42 m left");
    expect(leftText(NOW + 5 * 60_000, NOW)).toBe("5 m left");
    expect(bannerText(onView(NOW + H + 42 * 60_000), NOW)).toBe("Full autonomy is on. Your agent is acting without asking. 1 h 42 m left");
  });
  it("the warning says what always asks and that sends cannot be undone", () => {
    const w = WARN_BODY.join(" ");
    expect(w).toMatch(/cannot spend your SALT, sign anything, touch your keys, change its own permissions/);
    expect(w).toMatch(/push code and open pull requests/);
    expect(w).toMatch(/Things it sends or uploads cannot/);
    // Nothing undoes its changes for the member in this build (#1905): say so, never the reverse.
    expect(w).toMatch(/not undone automatically/);
    expect(w).toMatch(/Git or your backups/);
    expect(w).not.toMatch(/can be undone/);
    expect(w).not.toMatch(/—/);
  });
});

describe("FullAutonomyPanel", () => {
  it("review stays off until an agent with a signed profile is picked and the phrase is typed", async () => {
    const { io, calls } = fakeIo(["goose"]);
    const h = await render(<FullAutonomyPanel io={io} />);
    expect(q<HTMLInputElement>(h, "full-autonomy-runtime-codex")?.disabled).toBe(true);
    expect(h.textContent).toMatch(/sign its profile first/);
    const review = () => q<HTMLButtonElement>(h, "full-autonomy-review");
    expect(review()?.disabled).toBe(true);
    await click(q(h, "full-autonomy-runtime-goose"));
    expect(review()?.disabled).toBe(true);
    await type(q<HTMLInputElement>(h, "full-autonomy-typed"), "turn on full");
    expect(review()?.disabled).toBe(true);
    await type(q<HTMLInputElement>(h, "full-autonomy-typed"), TYPED_PHRASE);
    expect(review()?.disabled).toBe(false);
    expect(calls.some((c) => c.startsWith("prepare"))).toBe(false);
  });

  it("confirms only after review and the guard, and shows what always asks", async () => {
    const { io, calls, st } = fakeIo(["goose"]);
    const h = await render(<FullAutonomyPanel io={io} />);
    await click(q(h, "full-autonomy-runtime-goose"));
    // Sending as the member cannot be ticked in this build; the panel says so.
    expect(q(h, "full-autonomy-messages")).toBeNull();
    expect(q(h, "full-autonomy-messages-note")?.textContent).toBe(MESSAGES_UNAVAILABLE);
    await type(q<HTMLInputElement>(h, "full-autonomy-typed"), TYPED_PHRASE);
    await click(q(h, "full-autonomy-review"));
    expect(calls).toContain(`prepare:goose:${DEFAULT_FULL_HOURS}:false`);
    expect(st.req?.typed).toBe(TYPED_PHRASE);
    expect(q(h, "full-autonomy-always-asks")?.textContent).toMatch(/Signing/);
    expect(q(h, "full-autonomy-always-asks")?.textContent).toMatch(/pull request/);
    // Inside the guard nothing is confirmed.
    await click(q(h, "full-autonomy-confirm-btn"));
    expect(calls.some((c) => c.startsWith("confirm"))).toBe(false);
    st.now = NOW + FULL_CONFIRM_GUARD_MS;
    await click(q(h, "full-autonomy-confirm-btn"));
    expect(calls).toContain("confirm:fa-c1");
    expect(q(h, "full-autonomy-on")?.textContent).toMatch(/Full autonomy is on/);
    await click(q(h, "full-autonomy-stop"));
    expect(calls).toContain("stop");
    expect(q(h, "full-autonomy-on")).toBeNull();
  });

  it("cancel discards the prepared activation", async () => {
    const { io, calls } = fakeIo(["goose"]);
    const h = await render(<FullAutonomyPanel io={io} />);
    await click(q(h, "full-autonomy-runtime-goose"));
    await type(q<HTMLInputElement>(h, "full-autonomy-typed"), TYPED_PHRASE);
    await click(q(h, "full-autonomy-review"));
    const cancel = [...h.querySelectorAll("button")].find((b) => b.textContent === "Cancel");
    await click(cancel ?? null);
    expect(calls).toContain("discard:fa-c1");
    expect(q(h, "full-autonomy-confirm")).toBeNull();
  });
});

describe("FullAutonomyBanner", () => {
  it("shows the time left with Stop while on, and says once that it ended", async () => {
    const { io, calls, st } = fakeIo();
    st.view = onView(NOW + H + 42 * 60_000);
    const h = await render(<FullAutonomyBanner io={io} />);
    expect(q(h, "full-autonomy-banner")?.textContent).toMatch(/1 h 42 m left/);
    await click(q(h, "full-autonomy-banner-stop"));
    expect(calls).toContain("stop");
    expect(q(h, "full-autonomy-banner")).toBeNull();
    expect(q(h, "full-autonomy-ended")?.textContent).toMatch(ENDED_NOTICE);
  });

  it("shows nothing when off or when the status cannot be read", async () => {
    const { io } = fakeIo();
    const h = await render(<FullAutonomyBanner io={io} />);
    expect(h.textContent).toBe("");
    // "Cannot be read" here is a build with no Full autonomy at all (the bridge's Unavailable).
    // Any other read failure fails visible (review round 1): see the next test.
    const absent = await render(<FullAutonomyBanner io={{ ...io, status: () => Promise.reject(new Unavailable("hic", "fullAutonomyStatus")) }} />);
    expect(absent.textContent).toBe("");
    const broken = await render(<FullAutonomyBanner io={{ ...io, status: () => Promise.reject(new Error("down")) }} />);
    expect(broken.textContent).toMatch(/status unknown/);
  });

  it("stays visible with Stop when the status cannot be read", async () => {
    const { io, calls, st } = fakeIo();
    st.view = onView();
    const failing = { ...io, status: async () => { throw new Error("core did not answer"); } };
    const h = await render(<FullAutonomyBanner io={failing} />);
    expect(q(h, "full-autonomy-banner")?.textContent).toMatch(/status unknown/);
    await click(q(h, "full-autonomy-banner-stop"));
    expect(calls).toContain("stop");
  });

  it("the unknown state clears once core answers again", async () => {
    const { io } = fakeIo();
    let reads = 0;
    const flaky = { ...io, status: async () => { reads += 1; if (reads === 1) throw new Error("core did not answer"); return OFF; } };
    const h = await render(<FullAutonomyBanner io={flaky} />);
    expect(q(h, "full-autonomy-banner")?.textContent).toMatch(/status unknown/);
    await click(q(h, "full-autonomy-banner-stop"));
    expect(q(h, "full-autonomy-banner")).toBeNull();
  });

  it("shows nothing where this build has no Full autonomy", async () => {
    const { io } = fakeIo();
    const none = { ...io, status: async () => { throw new Unavailable("hic", "fullAutonomyStatus"); } };
    const h = await render(<FullAutonomyBanner io={none} />);
    expect(q(h, "full-autonomy-banner")).toBeNull();
  });
});
