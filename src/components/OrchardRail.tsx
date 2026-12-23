import { useId, useState, type HTMLAttributes } from "react";
import { flag } from "../shell/flags";
import "./orchardRail.css";

type Props = HTMLAttributes<HTMLElement> & {
  as: "div" | "aside" | "nav";
  edge: "left" | "right";
  label: string;
  compactAt?: number;
};

// Pure layout preference. No account, group, chat or wallet data is persisted.
// A stable, mounted subtree preserves text selection, drafts and open inspectors.
export function OrchardRail({ as: Region, label, edge, compactAt, children, ...props }: Props) {
  const enabled = flag("ORCHARD_UI");
  const id = useId();
  const [folded, setFolded] = useState(() => enabled && !!compactAt &&
    typeof window !== "undefined" && !!window.matchMedia?.("(max-width: " + compactAt + "px)").matches);
  if (!enabled) return <Region {...props}>{children}</Region>;
  const action = (folded ? "Expand " : "Collapse ") + label;
  const right = (edge === "left") === folded;
  return (
    <Region {...props} data-orchard-rail={edge} data-folded={String(folded)}>
      <button className="orchard-fold" type="button" aria-label={action} aria-expanded={!folded}
        title={action} aria-controls={id} onClick={() => setFolded(!folded)}>
        <svg width="17" height="17" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.7" fill="none" aria-hidden="true">
          <rect x="3" y="4" width="18" height="16" rx="3" />
          <path d={edge === "left" ? "M9 4v16" : "M15 4v16"} />
          <path d={right ? "M0 -3l3 3-3 3" : "M3 -3L0 0l3 3"} transform={edge === "left" ? "translate(13 12)" : "translate(7 12)"} />
        </svg>
        <span>{label}</span>
      </button>
      <div className="orchard-fold-content" id={id} hidden={folded}>{children}</div>
    </Region>
  );
}
