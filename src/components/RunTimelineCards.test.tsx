// L4-WP16 (AR-E6.3, F-15, F-9): collapsible tool-step cards. A finished run is one quiet line that
// names its steps in order and starts collapsed; a live run stays open with its running step
// pulsing; a step with detail is its own card; a refused or failed step is never hidden.
//
// Data source (Rule 7): the reply's RunRecord, built here with the same helpers the send path uses.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { RunTimeline } from "./RunTimeline";
import { newRun, runEnd, runThink, runToolEnd, runToolStart, type RunRecord } from "../agent/runTimeline";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function fiveSteps(): RunRecord {
  let r = runThink(newRun(0), 100, 1);
  r = runToolStart(r, "c1", "node_status", 200, "core");
  r = runToolEnd(r, "c1", "node_status", "ok", "{}", 300);
  r = runToolStart(r, "c2", "staking_status", 400, "core");
  r = runToolEnd(r, "c2", "staking_status", "ok", "{}", 500);
  r = runToolStart(r, "c3", "fl_round_plan", 600, "core");
  r = runToolEnd(r, "c3", "fl_round_plan", "denied", "declined: the member said no", 700);
  r = runThink(r, 800, 2);
  return r;
}

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});
const render = (run: RunRecord) => act(() => root.render(<RunTimeline run={run} onStop={() => {}} />));
const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const qa = (id: string) => [...host.querySelectorAll(`[data-testid="${id}"]`)] as HTMLElement[];
const inFold = () => host.querySelector('ol[aria-label="Steps"]');

describe("L4-WP16: collapsible tool-step cards", () => {
  it("finished_run_collapsed_by_default", () => {
    render(runEnd(fiveSteps(), "answered", 1000));
    const toggle = q("run-toggle")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.textContent).toBe("Show steps");
    expect(inFold()).toBeNull();
    act(() => toggle.click());
    expect(inFold()?.querySelectorAll("[data-testid=run-step]")).toHaveLength(5);
  });

  it("live_run_open", () => {
    const live = fiveSteps();
    render(live);
    expect(inFold()?.querySelectorAll("[data-testid=run-step]")).toHaveLength(5);
    expect(q("run-toggle")).toBeNull();
    const running = qa("run-step").find((s) => s.dataset.state === "running")!;
    expect(running.querySelector(".run-pulse")).not.toBeNull();
    // When the run ends while on screen, it folds into its quiet line.
    render(runEnd(live, "answered", 1000));
    expect(inFold()).toBeNull();
    expect(q("run-toggle")!.getAttribute("aria-expanded")).toBe("false");
  });

  it("summary_names_steps_in_order", () => {
    render(runEnd(fiveSteps(), "answered", 1000));
    const line = q("run-summary")!.textContent ?? "";
    expect(line.startsWith("5 steps · ")).toBe(true);
    const a = line.indexOf("Read this node's status");
    const b = line.indexOf("Read your staking position");
    expect(a).toBeGreaterThan(-1);
    expect(b).toBeGreaterThan(a);
    // Three names, then an ellipsis for the rest.
    expect(line.endsWith(", …")).toBe(true);
  });

  it("step_card_toggles_detail", () => {
    render(runEnd(fiveSteps(), "answered", 1000));
    act(() => q("run-toggle")!.click());
    const card = inFold()!.querySelector("[data-testid=run-step][data-state=refused] details") as HTMLDetailsElement;
    expect(card).not.toBeNull();
    expect(card.open).toBe(false);
    expect(card.querySelector("summary")?.textContent).toContain("refused");
    act(() => {
      card.open = true;
      card.dispatchEvent(new Event("toggle"));
    });
    expect(card.textContent).toContain("the member said no");
    // A step without detail stays a plain row.
    const plain = inFold()!.querySelector("[data-testid=run-step][data-state=done]") as HTMLElement;
    expect(plain.querySelector("details")).toBeNull();
  });

  it("refused_or_failed_step_visible_when_collapsed", () => {
    render(runEnd(fiveSteps(), "answered", 1000));
    expect(inFold()).toBeNull();
    const problems = q("run-problems")!;
    const rows = [...problems.querySelectorAll("[data-testid=run-step]")] as HTMLElement[];
    expect(rows.map((r) => r.dataset.state)).toEqual(["refused"]);
    expect(problems.textContent).toContain("the member said no");
    // Open, the step is in the list once (not twice).
    act(() => q("run-toggle")!.click());
    expect(q("run-problems")).toBeNull();
    expect(qa("run-step").filter((r) => r.dataset.state === "refused")).toHaveLength(1);
  });

  it("step_detail_renders_code_via_markdown_codeblock", () => {
    const r = runEnd(fiveSteps(), "answered", 1000);
    const withCode: RunRecord = { ...r, steps: r.steps.map((s) => (s.state === "refused" ? { ...s, detail: "Refused:\n```sh\nrm -rf build\n```" } : s)) };
    render(withCode);
    act(() => q("run-toggle")!.click());
    const card = inFold()!.querySelector("[data-testid=run-step][data-state=refused] details") as HTMLElement;
    const code = card.querySelector("pre code, pre");
    expect(code?.textContent).toContain("rm -rf build");
  });

  it("untrusted_step_detail_never_becomes_an_unsafe_link", () => {
    // Step detail can be tool output (an MCP server's text): Markdown renders elements only and
    // links http(s) and mailto only.
    const r = runEnd(fiveSteps(), "answered", 1000);
    const hostile: RunRecord = { ...r, steps: r.steps.map((s) => (s.state === "refused" ? { ...s, detail: "[x](javascript:alert(1)) <img src=x onerror=alert(1)> data:text/html,x" } : s)) };
    render(hostile);
    expect(host.querySelector('a[href^="javascript:"], a[href^="data:"]')).toBeNull();
    expect(host.querySelector("img")).toBeNull();
    // The markup is shown as text, never parsed: no element carries an event handler attribute.
    expect(host.querySelectorAll("[onerror]")).toHaveLength(0);
    expect(q("run-problems")!.textContent).toContain("<img src=x onerror=alert(1)>");
  });
});
