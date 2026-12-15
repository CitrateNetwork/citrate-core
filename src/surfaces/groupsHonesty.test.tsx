// CX-S3.4 — Groups surface copy + honesty tripwires (Rule 1 / RT-6 reach scoping / copy-lint).
//
// The chat surface must (1) scope reach to "your Groups", never blanket message-anyone reach (RT-6:
// the web<->native bridge isn't delivered), (2) render honest EMPTY states with no fabricated room,
// roster, or message on a fresh mount (effects don't fire in static markup, so this is the pre-load
// state), and (3) be truthful about who checks roles: since GC-2, every member checks a signed role grant (membership changes are still checked by the relay). Red-then-green:
// these fail if the forbidden phrasing renders or a fake conversation is drawn.
import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { Groups } from "./Groups";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";
import { groupsSlice } from "../shell/slices/groups";

const stubStore = { toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store;
const html = renderToStaticMarkup(<Groups store={stubStore} s={freshState("p1")} />);

describe("Groups honesty — scoped reach, honest-empty, relay-enforced RBAC", () => {
  it("scopes reach to your Groups, never claiming blanket message-anyone reach (RT-6)", () => {
    // NB: \s+ (not " +") so this assertion's own source doesn't trip the space-based copy-lint.
    expect(html).not.toMatch(/message\s+anyone\s+on\s+citrate/i);
    expect(html.toLowerCase()).toContain("in your groups");
  });

  it("renders honest empty states with no fabricated room or message (Rule 1)", () => {
    // Fresh mount, before any bridge load: the group list + main pane are empty prompts.
    expect(html.toLowerCase()).toContain("no groups yet");
    expect(html.toLowerCase()).toContain("groups you create or join show here");
  });

  it("is truthful about who checks roles (GC-2: every member checks a signed grant; the relay sees only ciphertext)", () => {
    expect(html.toLowerCase()).toContain("checked by every member");
    expect(html.toLowerCase()).not.toContain("enforced at the relay");
  });

  it("empty_state_has_composer_last_when_group_selected", () => {
    // 0.6.2 (was L4-WP02, composer first): with a group open and no messages, the honest empty
    // note (no fabricated message) sits in the thread and the composer comes after it.
    const GROUP = { id: "0x" + "cd".repeat(16), name: "Garden club", owner: "0x" + "11".repeat(20), kind: "channel" as const, members: [] };
    groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id, roster: [], messages: [], history: {} });
    try {
      const open = renderToStaticMarkup(<Groups store={stubStore} s={freshState("p1")} />);
      const composerAt = open.indexOf('class="grp-composer"');
      const threadAt = open.indexOf('data-testid="group-thread"');
      expect(composerAt).toBeGreaterThan(-1);
      expect(threadAt).toBeGreaterThan(-1);
      expect(composerAt).toBeGreaterThan(threadAt);
      expect(open.slice(threadAt, composerAt)).toContain("Nothing here yet.");
      expect(open).not.toContain('data-testid="group-message"');
    } finally {
      groupsSlice.set({ groups: [], selectedId: null, roster: [], messages: [], history: {} });
    }
  });

  it("promises no guaranteed privacy/unbreakability — states the concrete property (ciphertext-only relay)", () => {
    expect(html).not.toMatch(/unbreakable|guaranteed +(privacy|security)/i);
    expect(html.toLowerCase()).toContain("ciphertext");
  });
});
