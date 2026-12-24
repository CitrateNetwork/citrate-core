import { createContext, useContext, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { OrchardRail } from "./OrchardRail";

// Move the existing controls, including invitations and search, into the shell.
// Keep one subscriber and one selected group. The host stays mounted on collapse.
const Dock = createContext<HTMLDivElement | null>(null);
const SetDock = createContext<((element: HTMLDivElement | null) => void) | null>(null);

export function OrchardGroupDock({ children }: { children: ReactNode }) {
  const [target, setTarget] = useState<HTMLDivElement | null>(null);
  return <SetDock.Provider value={setTarget}><Dock.Provider value={target}>{children}</Dock.Provider></SetDock.Provider>;
}

export function OrchardGroupSlot({ collapsed }: { collapsed: boolean }) {
  const setTarget = useContext(SetDock);
  return <div ref={setTarget} hidden={collapsed} className="orchard-group-slot" data-register="charter" />;
}

export function OrchardGroupMenu({ children }: { children: ReactNode }) {
  const target = useContext(Dock);
  if (!target) return <OrchardRail as="aside" label="Your groups" edge="left" className="grp-col grp-list-col" aria-label="Your groups">
    {children}
  </OrchardRail>;
  return createPortal(<details className="orchard-group-menu" open>
    <summary>Your groups</summary>
    <div className="orchard-group-items">{children}</div>
  </details>, target);
}
