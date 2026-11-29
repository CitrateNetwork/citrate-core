// =====================================================================
// citrate-core — one message's error boundary (0.6.0 L4-WP11, F-16).
//
// A message whose rendering throws shows a fixed sentence and a Copy text button for its raw
// text; every other message keeps rendering. Nothing of the content is logged here. The boundary
// tries again when the raw text changes (an edit, a later fix).
//
// Data source (Rule 7): the message's own raw text, passed in by the surface.
// =====================================================================
import { Component, type ReactNode } from "react";

/** What a message that could not be rendered says instead. */
export const MESSAGE_FAILED = "This message could not be shown. Its text is kept.";

interface Props {
  raw: string;
  children: ReactNode;
}
interface State {
  failed: boolean;
  raw: string;
}

export class MessageBoundary extends Component<Props, State> {
  state: State = { failed: false, raw: this.props.raw };

  static getDerivedStateFromError(): Partial<State> {
    return { failed: true };
  }

  static getDerivedStateFromProps(props: Props, state: State): Partial<State> | null {
    return props.raw !== state.raw ? { failed: false, raw: props.raw } : null;
  }

  componentDidCatch(): void {
    /* Contained. The content is never logged. */
  }

  render(): ReactNode {
    if (!this.state.failed) return this.props.children;
    const copy = () => {
      const c = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
      void c?.writeText(this.props.raw).catch(() => {});
    };
    return (
      <div role="note" data-testid="message-boundary" className="grp-note" style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <span>{MESSAGE_FAILED}</span>
        <button type="button" className="btn btn-ghost btn-sm" onClick={copy}>Copy text</button>
      </div>
    );
  }
}
