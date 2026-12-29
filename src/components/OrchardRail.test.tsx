import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import * as flags from "../shell/flags";
import { OrchardRail } from "./OrchardRail";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root;
let host: HTMLDivElement;
const original = flags.flag;
let enabled = true;

beforeEach(() => {
  enabled = true;
  vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? enabled : original(id));
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
const rails = <div>
  <OrchardRail as="nav" edge="left" aria-label="Groups" label="Groups"><input aria-label="Filter" /></OrchardRail>
  <OrchardRail as="aside" edge="right" label="Details" compactAt={1240}><textarea aria-label="Draft" /></OrchardRail>
</div>;

it("leaves the original landmarks and direct children in place in a standard build", () => {
  enabled = false;
  act(() => root.render(rails));
  expect(host.querySelector("nav[aria-label='Groups'] > input")).toBeTruthy();
  expect(host.querySelector("aside > textarea")).toBeTruthy();
  expect(host.querySelector("button")).toBeNull();
});

it("keeps the same draft and focused toggle while the opposite panel stays available", () => {
  act(() => root.render(rails));
  const [left, right] = host.querySelectorAll("button");
  const draft = host.querySelector("textarea")!;
  draft.value = "My unsent reply";
  right.focus();
  act(() => right.click());
  expect(document.activeElement).toBe(right);
  expect(left.getAttribute("aria-expanded")).toBe("true");
  expect(right.getAttribute("aria-label")).toBe("Expand Details");
  const panel = document.getElementById(right.getAttribute("aria-controls")!)!;
  expect(panel.hidden).toBe(true);
  expect(panel.contains(draft)).toBe(true);
  act(() => right.click());
  expect(panel.hidden).toBe(false);
  expect(right.getAttribute("aria-expanded")).toBe("true");
  expect(host.querySelector("textarea")).toBe(draft);
  expect(draft.value).toBe("My unsent reply");
});

it("starts only the detail column folded at a compact width and allows reopening", () => {
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(max-width: 1240px)" }));
  act(() => root.render(rails));
  const [left, right] = host.querySelectorAll("button");
  expect(left.getAttribute("aria-expanded")).toBe("true");
  expect(right.getAttribute("aria-expanded")).toBe("false");
  act(() => right.click());
  expect(right.getAttribute("aria-expanded")).toBe("true");
});
