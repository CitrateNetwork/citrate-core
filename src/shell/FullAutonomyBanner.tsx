// =====================================================================
// citrate-core: the Full autonomy banner in the shell header (0.6.3 AI-7; AUTONOMY-REVIEW 3.5
// "persistent indicator" and "Stop"). On every place while Full autonomy is on: what is on, the
// time left in the warning colour, and Stop. When it ends (time, Stop, a revoked profile) it says
// so once. It reads core's status every 30 s (core also ends it there when its time ran out or a
// profile changed). A status core cannot give fails visible: "status unknown" with Stop, never a
// silent banner; only a build with no Full autonomy at all (the browser sim) shows nothing.
// Data source (Rule 7): full_autonomy_status / full_autonomy_stop through ../agent/modes/fullAutonomy.
// =====================================================================
import { useCallback, useEffect, useRef, useState } from "react";
import { isUnavailable } from "../bridge/types";
import { ENDED_NOTICE, STATUS_UNKNOWN, bannerText, type FullAutonomyIo, type FullAutonomyView } from "../agent/modes/fullAutonomy";

/** How often the banner reads core's status (ms). */
export const BANNER_POLL_MS = 30_000;

export function FullAutonomyBanner({ io }: { io: Pick<FullAutonomyIo, "status" | "stop" | "now"> }) {
  const [view, setView] = useState<FullAutonomyView | null>(null);
  const [ended, setEnded] = useState(false);
  const [unknown, setUnknown] = useState(false);
  const wasOn = useRef(false);
  const read = useCallback(async () => {
    try {
      const v = await io.status();
      if (wasOn.current && !v.on) setEnded(true);
      if (v.on) setEnded(false);
      wasOn.current = v.on;
      setView(v);
      setUnknown(false);
    } catch (e) {
      setView(null);
      setUnknown(!isUnavailable(e));
    }
  }, [io]);
  useEffect(() => {
    void read();
    const t = setInterval(() => void read(), BANNER_POLL_MS);
    return () => clearInterval(t);
  }, [read]);
  const stop = async () => {
    try {
      await io.stop();
    } finally {
      await read();
    }
  };
  if (unknown) {
    return (
      <div role="status" data-testid="full-autonomy-banner" style={{ display: "flex", alignItems: "center", gap: 8, padding: "2px 10px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", fontSize: 12 }}>
        <span>{STATUS_UNKNOWN}</span>
        <button type="button" className="btn btn-ghost btn-sm" data-testid="full-autonomy-banner-stop" onClick={() => void stop()}>
          Stop
        </button>
      </div>
    );
  }
  if (view?.on) {
    return (
      <div role="status" data-testid="full-autonomy-banner" style={{ display: "flex", alignItems: "center", gap: 8, padding: "2px 10px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", fontSize: 12 }}>
        <span>{bannerText(view, io.now())}</span>
        <button type="button" className="btn btn-ghost btn-sm" data-testid="full-autonomy-banner-stop" onClick={() => void stop()}>
          Stop
        </button>
      </div>
    );
  }
  if (ended) {
    return (
      <div role="status" data-testid="full-autonomy-ended" style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12 }}>
        <span>{ENDED_NOTICE}</span>
        <button type="button" className="btn btn-ghost btn-sm" aria-label="Dismiss" onClick={() => setEnded(false)}>
          OK
        </button>
      </div>
    );
  }
  return null;
}
