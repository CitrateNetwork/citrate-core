// A callback belongs to the session and view that started it, even if the same
// group is reopened. A layout cleanup also invalidates it on an ordinary unmount.
import { useCallback, useLayoutEffect, useMemo } from "react";
import { groupActivitySessionEpoch } from "./groupActivity";

export function useGroupSession(scope?: string | null): () => boolean {
  const epoch = groupActivitySessionEpoch();
  const view = useMemo(() => ({ active: false }), [scope, epoch]);
  useLayoutEffect(() => {
    view.active = true;
    return () => { view.active = false; };
  }, [view]);
  return useCallback(() => view.active && epoch === groupActivitySessionEpoch(), [view, epoch]);
}
