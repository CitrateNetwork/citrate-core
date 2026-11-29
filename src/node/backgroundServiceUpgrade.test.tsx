// V60 SVC-2, owner decision 2026-11-29: the service is turned on once at upgrade for a member who
// finished onboarding before 0.6.0 and never chose; the exact opt-out sentence is shown once.
import { afterEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { BackgroundServiceUpgradeNotice } from "./BackgroundServicePanel";
import type { SvcIo, SvcView } from "./svc";
import { SVC_OPT_OUT_COPY } from "../shell/svcCopy";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ON: SvcView = {
  supported: true,
  enabled: true,
  unitInstalled: true,
  attached: true,
  inProcessReason: null,
  service: null,
  runsLoggedOut: true,
  notes: [],
  optOutCopy: SVC_OPT_OUT_COPY,
  power: { trainOnBattery: false, pauseBelowPct: 30, nightly: null },
};

function scripted(upgrade: SvcView | null, mode: SvcIo["mode"] = "tauri") {
  const calls: [string, Record<string, unknown>][] = [];
  const io: SvcIo = {
    mode,
    invoke: async <T,>(cmd: string, args: Record<string, unknown>) => {
      calls.push([cmd, args]);
      if (cmd === "svc_upgrade_default") return upgrade as T;
      if (cmd === "svc_set_enabled") return { ...ON, enabled: args.enabled as boolean } as T;
      throw new Error(`unexpected ${cmd}`);
    },
  };
  return { io, calls };
}

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = null;
  root = null;
});

async function mount(io: SvcIo) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<BackgroundServiceUpgradeNotice io={io} />);
  });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("background service at upgrade", () => {
  it("turned on at upgrade: shows the exact opt-out sentence once and can turn it off", async () => {
    const { io, calls } = scripted(ON);
    await mount(io);
    expect(calls.map((c) => c[0])).toEqual(["svc_upgrade_default"]);
    expect(host?.querySelector('[data-testid="svc-upgrade-opt-out"]')?.textContent).toBe(SVC_OPT_OUT_COPY);
    const off = host?.querySelector<HTMLButtonElement>('[data-testid="svc-upgrade-turn-off"]');
    await act(async () => {
      off?.click();
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(calls[1]).toEqual(["svc_set_enabled", { enabled: false }]);
    expect(host?.querySelector('[data-testid="svc-upgrade-notice"]')).toBeNull();
  });

  it("not due (already chosen, or an explicit opt-out): nothing is shown", async () => {
    const { io, calls } = scripted(null);
    await mount(io);
    expect(calls.map((c) => c[0])).toEqual(["svc_upgrade_default"]);
    expect(host?.querySelector('[data-testid="svc-upgrade-notice"]')).toBeNull();
  });

  it("dismissed: the notice goes and nothing else is called", async () => {
    const { io, calls } = scripted(ON);
    await mount(io);
    const ok = host?.querySelector<HTMLButtonElement>('[data-testid="svc-upgrade-ok"]');
    await act(async () => {
      ok?.click();
    });
    expect(host?.querySelector('[data-testid="svc-upgrade-notice"]')).toBeNull();
    expect(calls.map((c) => c[0])).toEqual(["svc_upgrade_default"]);
  });

  it("web preview: no command and nothing shown", async () => {
    const { io, calls } = scripted(ON, "sim");
    await mount(io);
    expect(calls).toEqual([]);
    expect(host?.querySelector('[data-testid="svc-upgrade-notice"]')).toBeNull();
  });
});
