// 0.6.2 L4-WP12b: a code block's Copy button never covers the code. It used to float over the
// block's top right corner (position: absolute) while a long first line scrolled underneath it, so
// the end of the visible line was hidden. The button now sits in a bar under the scrolling code,
// outside the scroll area, and the code scrolls horizontally on its own.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { CodeBlock } from "./CodeBlock";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const LONG = "const total = " + "fee + ".repeat(60) + "0;";

describe("L4-WP12b: the Copy button stays clear of the code", () => {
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
  const mount = (code: string) => {
    act(() => root.render(<CodeBlock lang="ts" code={code} />));
    const block = host.querySelector("[data-testid=code-block]") as HTMLElement;
    return { block, btn: block.querySelector("[data-testid=code-copy]") as HTMLElement, pre: block.querySelector("pre") as HTMLElement };
  };

  it("the_button_is_not_overlaid_on_the_code", () => {
    const { block, btn, pre } = mount(LONG + "\n" + LONG);
    // Neither the button nor anything holding it inside the block is floated (absolute, fixed or
    // sticky), and the button is not inside the scrolling code.
    for (let el: HTMLElement | null = btn; el && el !== block.parentElement; el = el.parentElement) {
      expect(["absolute", "fixed", "sticky"], el.tagName).not.toContain(el.style.position);
    }
    expect(pre.contains(btn)).toBe(false);
    // It sits in its own bar after the code (reading order unchanged), a sibling of the scrolling
    // code, so the two never share a line.
    expect(pre.compareDocumentPosition(btn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const bar = btn.parentElement as HTMLElement;
    expect(bar.contains(pre)).toBe(false);
    expect(bar.parentElement).toBe(pre.parentElement);
  });

  it("the_code_scrolls_horizontally_and_keeps_every_character", () => {
    const { pre } = mount(LONG);
    expect(pre.style.overflowX).toBe("auto");
    expect(pre.textContent).toBe(LONG);
    // No right padding reserved for a floating button (it only moved the problem to the line's end).
    expect(pre.style.paddingRight === "" || parseFloat(pre.style.paddingRight) <= 12).toBe(true);
  });

  it("the_block_still_reads_as_one_card", () => {
    const { block, pre } = mount("x");
    // One border and one fill around bar and code together; the code has no frame of its own.
    expect(block.style.border).toContain("var(--line-1)");
    expect(block.style.background).toBe("var(--srf-2)");
    expect(pre.style.border === "" || pre.style.border.startsWith("none")).toBe(true);
  });
});
