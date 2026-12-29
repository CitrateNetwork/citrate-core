import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import { OrchardGroupDock, OrchardGroupMenu, OrchardGroupSlot } from "./OrchardGroupMenu";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("keeps a single group picker in Places while collapsing, without losing the search or the current group", () => {
  const host = document.createElement("div");
  const root = createRoot(host);
  function render(collapsed: boolean) {
    act(() => root.render(<OrchardGroupDock>
      <aside><OrchardGroupSlot collapsed={collapsed} /></aside>
      <main><OrchardGroupMenu>
        <input aria-label="Search groups" />
        <button aria-current="page">Writing club</button>
      </OrchardGroupMenu></main>
    </OrchardGroupDock>));
  }
  try {
    render(false);
    const search = host.querySelector("aside input") as HTMLInputElement;
    search.value = "Writing";
    expect(host.querySelector("main aside")).toBeNull();
    expect(host.querySelectorAll('[aria-current="page"]')).toHaveLength(1);
    render(true);
    expect(search.closest("[hidden]")).not.toBeNull();
    render(false);
    expect(host.querySelector("input")).toBe(search);
    expect(search.value).toBe("Writing");
    expect(host.querySelectorAll("details")).toHaveLength(1);
  } finally {
    act(() => root.unmount());
  }
});
