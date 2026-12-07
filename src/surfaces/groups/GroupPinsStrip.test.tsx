// L4-WP10 (AR-E5.5): the pinned strip says where each pin's details come from. A pin whose message
// this device does not have names the snapshot that quoted it; a pinner named only in someone
// else's snapshot says who listed it.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { GroupPinsStrip } from "./GroupPinsStrip";
import type { PinRecord } from "./groupPins";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

const NAMES: Record<string, string> = { "0xa": "Maya (admin)", "0xb": "Ravi", "0xc": "Ana (owner)" };
const render = (pins: PinRecord[]) =>
  act(() =>
    root.render(
      <GroupPinsStrip pins={pins} pinnerOf={(a) => NAMES[a] ?? a} nameOf={(a) => NAMES[a] ?? a} canEdit={false} replacing={null} onUnpin={() => {}} onReplace={() => {}} onCancelReplace={() => {}} />,
    ),
  );

describe("L4-WP10 pinned strip provenance", () => {
  it("a checked pin names its author and pinner only", () => {
    render([{ ref: "r1", text: "hello", author: "0xb", pinnedBy: "0xa", at: 1 }]);
    const line = host.querySelector(".grp-pin .grp-faint")!.textContent;
    expect(line).toBe("by Ravi · pinned by Maya (admin)");
  });

  it("a pinner credited by another's snapshot says who listed it", () => {
    render([{ ref: "r1", text: "hello", author: "0xb", pinnedBy: "0xa", at: 1, pinnerListedBy: "0xc" }]);
    expect(host.querySelector(".grp-pin .grp-faint")!.textContent).toBe("by Ravi · pinned by Maya (admin), as listed by Ana (owner)");
  });

  it("a quoted pin says it was not checked on this device", () => {
    render([{ ref: "r1", text: "hello", author: "0xb", pinnedBy: "0xc", at: 1, quotedBy: "0xc" }]);
    expect(host.querySelector(".grp-pin .grp-faint")!.textContent).toBe("by Ravi · pinned by Ana (owner) · as quoted by Ana (owner), not checked on this device");
  });
});
