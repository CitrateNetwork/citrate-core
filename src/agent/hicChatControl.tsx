// RED stub for L4-WP15's HIC slot (replaced in the next commit).
import type { HicLevelView } from "./hic";

export const HIC_CHAT_CONTROL_ROUTE = "";

export function HicChatControl(_props: { read: () => Promise<HicLevelView>; go: (route: string) => void }) {
  return null;
}
