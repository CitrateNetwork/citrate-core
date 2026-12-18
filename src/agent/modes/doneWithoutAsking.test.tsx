// AUTONOMY-REVIEW 3.9 "Auto for safe actions keeps editing": the action "appears in Activity under
// Done without asking". Data source (Rule 7): core's hic_records_list, faked in its shape.
import { describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { HicRecordRow } from "../../surfaces/hermes/ControlsRecords";
import { DONE_RECORDS_LIMIT, DONE_SHOWN, DoneWithoutAsking, doneWithoutAsking } from "./DoneWithoutAsking";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const row = (recordId: number, kind: string, decision: string, subject = `action ${recordId}`): HicRecordRow => ({
  recordId,
  atMs: 1_800_000_000_000 + recordId,
  prevHash: "0x0",
  hash: "0x1",
  event: { kind, decision, subject, reason: "", outcome: null, outcomeDetail: null },
});

async function mount(records: ((limit: number) => Promise<HicRecordRow[]>) | null) {
  const host = document.createElement("div");
  const root = createRoot(host);
  await act(async () => root.render(<DoneWithoutAsking records={records} />));
  for (let i = 0; i < 5; i++) await act(async () => Promise.resolve());
  return { host, root, q: (sel: string) => host.querySelector(sel) };
}

describe("Done without asking", () => {
  it("keeps_only_actions_allowed_without_a_card_newest_first", () => {
    const got = doneWithoutAsking([
      row(1, "hic.decision", "auto_within_budget"),
      row(2, "hic.decision", "auto_read_only"),
      row(3, "hic.decision", "approved"),
      row(4, "hic.envelope_used", "auto_within_budget"),
      row(5, "hic.decision", "auto_in_sandbox"),
      row(6, "agent.tool_approval", "approved"),
    ]);
    expect(got.map((r) => r.recordId)).toEqual([5, 1]);
  });

  it("keeps_spending_done_without_asking", () => {
    const got = doneWithoutAsking([
      row(1, "escalation.spend", "auto_within_budget"),
      row(2, "escalation.spend", "approved"),
      row(3, "faucet.topup", "auto_within_budget"),
      row(4, "faucet.topup", "approved"),
      row(5, "faucet.budget_granted", "approved"),
    ]);
    expect(got.map((r) => r.recordId)).toEqual([3, 1]);
  });

  it("spending_is_listed_as_within_the_spend_budget", async () => {
    const m = await mount(async () => [row(8, "escalation.spend", "auto_within_budget", "model call: 0.02 USD")]);
    const t = m.host.querySelector("[data-testid=done-without-asking]")?.textContent ?? "";
    expect(t).toContain("model call: 0.02 USD");
    expect(t).toContain("within your spend budget");
    m.root.unmount();
  });

  it("reads_the_most_one_call_returns", async () => {
    let asked = 0;
    const m = await mount(async (limit) => {
      asked = limit;
      return [];
    });
    expect(DONE_RECORDS_LIMIT).toBe(500);
    expect(asked).toBe(DONE_RECORDS_LIMIT);
    m.root.unmount();
  });

  it("a_full_window_says_older_records_are_not_shown", async () => {
    const full = Array.from({ length: DONE_RECORDS_LIMIT }, (_, i) => row(i + 1, "hic.envelope_used", "auto_within_budget"));
    full[0] = row(1, "hic.decision", "auto_within_budget");
    const m = await mount(async () => full);
    expect(m.q("[data-testid=done-older]")?.textContent).toContain("Older records are not shown");
    m.root.unmount();
    const few = await mount(async () => full.slice(0, DONE_RECORDS_LIMIT - 1));
    expect(few.q("[data-testid=done-older]")).toBeNull();
    few.root.unmount();
  });

  it("a_full_window_with_nothing_found_still_says_older_records_are_not_shown", async () => {
    const full = Array.from({ length: DONE_RECORDS_LIMIT }, (_, i) => row(i + 1, "hic.envelope_used", "auto_within_budget"));
    const m = await mount(async () => full);
    expect(m.q("[data-testid=done-older]")?.textContent).toContain("Older records are not shown");
    m.root.unmount();
  });

  it("more_than_shown_says_how_many_were_found", async () => {
    const many = Array.from({ length: DONE_SHOWN + 10 }, (_, i) => row(i + 1, "hic.decision", "auto_within_budget"));
    const m = await mount(async () => many);
    expect(m.q("[data-testid=done-count]")?.textContent).toContain(`newest ${DONE_SHOWN} of ${DONE_SHOWN + 10}`);
    m.root.unmount();
    const one = await mount(async () => many.slice(0, 1));
    expect(one.q("[data-testid=done-count]")).toBeNull();
    one.root.unmount();
  });

  it("shows_at_most_the_newest_fifty", () => {
    const many = Array.from({ length: DONE_SHOWN + 10 }, (_, i) => row(i + 1, "hic.decision", "auto_within_budget"));
    const got = doneWithoutAsking(many);
    expect(got.length).toBe(DONE_SHOWN);
    expect(got[0].recordId).toBe(DONE_SHOWN + 10);
  });

  it("lists_each_with_its_subject_and_basis", async () => {
    const m = await mount(async () => [row(7, "hic.decision", "auto_within_budget", "hermes: fs_edit /home/m/work/a.ts")]);
    const t = m.host.querySelector("[data-testid=done-without-asking]")?.textContent ?? "";
    expect(t).toContain("hermes: fs_edit /home/m/work/a.ts");
    expect(t).toContain("inside your limits");
    m.root.unmount();
  });

  it("a_failed_read_says_so_and_names_the_call", async () => {
    const m = await mount(async () => {
      throw new Error("chain does not verify");
    });
    expect(m.host.querySelector("[role=alert]")?.textContent).toContain("hic_records_list");
    m.root.unmount();
  });

  it("outside_the_desktop_app_it_says_where_the_records_live", async () => {
    const m = await mount(null);
    expect(m.host.textContent).toContain("desktop app");
    m.root.unmount();
  });
});
