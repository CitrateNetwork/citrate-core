// L2-WP14 follow-up on the Agent surface (L4): the Hermes conversation the member has open, for the
// forge panel's deploy gate (ContractForgePanel currentSessionId, #1280). It is the sidecar session
// the app keeps for reattach (src/agent/sidecarProvider.ts); the provider clears it when the
// session ends, so null means no conversation is open and the panel says to open one.
// Data source (Rule 7): the saved sidecar session (localStorage citrate.hermes.sidecarSession.v1).
import { localSessionStore, type SidecarSessionStore } from "../../../agent/sidecarProvider";

export function openHermesSession(store: SidecarSessionStore = localSessionStore()): string | null {
  try {
    return store.load()?.id ?? null;
  } catch {
    return null;
  }
}
