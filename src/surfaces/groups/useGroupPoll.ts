import { useEffect } from "react";
import { pollSelectedGroup } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import { useGroupSession } from "./useGroupSession";

/** Mail and role grants share one inbox. Never stack reads on a slow daemon. */
export function useGroupPoll(store: Store, groupId?: string) {
  const live = useGroupSession(groupId);
  useEffect(() => {
    if (!groupId) return;
    let reading = false;
    const timer = setInterval(async () => {
      if (!live() || reading) return;
      reading = true;
      try {
        if (await pollSelectedGroup(groupId) && live()) void store.refreshPeople();
      } finally {
        reading = false;
      }
    }, 4000);
    return () => clearInterval(timer);
  }, [groupId, live, store]);
}
