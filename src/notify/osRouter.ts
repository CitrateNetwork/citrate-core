// RED stub (replaced in the next commit).
import type { InboxItem } from "./types";
export function createOsRouter(_notify: { post: (r: never) => Promise<unknown>; waiting: (ids: string[]) => Promise<unknown> }): (items: InboxItem[]) => void {
  return () => {};
}
