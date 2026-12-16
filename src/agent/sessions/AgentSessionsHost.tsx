// =====================================================================
// citrate-core: the chat surface's session host (0.6.2; inventory row A-04).
//
// Wraps the main chat (AgentChat, the store's conversation) with the session switcher and the
// panes of the agent sessions open beside it. The main chat stays mounted while another session is
// shown (hidden, not unmounted), so its unsent text and its running turn are untouched; its reading
// position is recorded as the member scrolls and put back when it is shown again.
//
// The host wires the sessions runtime to the app once: core's ACP session commands (bridge.acp),
// the chat's system prompt, the member's model route, the approval card (the Signature Ceremony's
// chainless card, the same one the main chat uses) and the app's notice line. Signing out closes
// every agent session. While the host is mounted the chat surface is on screen; away from it a
// session's approval and reply are announced and counted even when its tab is the active one.
//
// Shown only where an ACP host exists: the ACP_CHAT flag is on and this is the desktop app.
//
// Data source (Rule 7): sessionsRuntime.ts (the open sessions); the store's chat status and
// approval queue for the main chat's status; core's agent_runtimes_list for the picker.
// =====================================================================
import { useCallback, useEffect, useLayoutEffect, useRef, type ReactNode } from "react";
import { bridge } from "../../bridge";
import { BRIDGE_MODE } from "../../bridge/mode";
import { flag } from "../../shell/flags";
import type { Store } from "../../shell/store";
import type { AppState } from "../../shell/state";
import { approveAgentPermission, sidecarSystemPrompt } from "../../shell/actions/l1/turn";
import { agentProfile, restoreAgentHarness, setAgentHarness } from "../agentProfile";
import { AgentSessionPane } from "./AgentSessionPane";
import { AgentSessionSwitcher, type SwitcherRuntimeRow } from "./AgentSessionSwitcher";
import { MAIN_SESSION_ID, approvalsWaiting, captureScroll, restoreScroll, type SessionStatus } from "./sessionsModel";
import { agentSessions, closeAgentSession, closeAllAgentSessions, configureAgentSessions, openAgentSession, scrollOf, setChatShown, setScroll, showSession } from "./sessionsRuntime";

export const MAIN_PANEL_ID = "agent-session-panel-main";

/** Whether this build and platform have agent sessions at all. */
export function agentSessionsAvailable(): boolean {
  return flag("ACP_CHAT") && BRIDGE_MODE === "tauri";
}

/** The main chat's status for the switcher. Its approval cards are the chat agent's cards in the
 *  queue that no side session is waiting on. */
export function mainStatusOf(s: Pick<AppState, "chatStatus" | "queue">, sideWaiting: number): SessionStatus {
  if (s.chatStatus === "ready") return "idle";
  const cards = s.queue.filter((q) => q.origin === "chat agent").length;
  return cards - sideWaiting > 0 ? "approval" : "working";
}

const wired = new WeakSet<Store>();

/** Wire the runtime to this store once (kept for the life of the app: sessions outlive the tab). */
export function wireAgentSessions(store: Store): void {
  if (wired.has(store)) return;
  wired.add(store);
  configureAgentSessions({
    api: bridge.acp,
    systemPrompt: () => sidecarSystemPrompt(store),
    cloud: () => store.chatCloudRoute,
    approve: (ask, signal) => approveAgentPermission(store, ask, signal),
    notify: (t) => store.toast(t),
  });
  // Signing out ends every agent session: its process, its model route and its worktree.
  // Only the change from signed in to signed out closes them (a preview that never signs in has
  // no session to protect and must not close one by accident).
  let was = store.state.signedIn;
  store.subscribe(() => {
    const now = store.state.signedIn;
    if (was && !now && agentSessions.get().sessions.length) closeAllAgentSessions();
    was = now;
  });
}

export interface AgentSessionsHostProps {
  store: Store;
  s: AppState;
  /** The main chat. */
  children: ReactNode;
  /** Tests: show the switcher without a desktop ACP host. */
  enabled?: boolean;
  /** Tests: the harness list (bridge.acp.runtimesList in the app). */
  list?: () => Promise<SwitcherRuntimeRow[]>;
}

export function AgentSessionsHost({ store, s, children, enabled = agentSessionsAvailable(), list }: AgentSessionsHostProps) {
  const state = agentSessions.use();
  const mainActive = state.activeId === MAIN_SESSION_ID;
  const mainShown = useRef(mainActive);
  const wasHidden = useRef(false);

  useEffect(() => {
    if (enabled) wireAgentSessions(store);
  }, [enabled, store]);

  // The chat surface is on screen while this host is mounted. Away from it (another place of the
  // app), a session's approval and reply are announced and counted even when its tab is active.
  useEffect(() => {
    if (!enabled) return;
    setChatShown(true);
    return () => setChatShown(false);
  }, [enabled]);

  // Record where the member is reading in the main chat while it is on screen.
  useEffect(() => {
    mainShown.current = mainActive;
    const el = store.chatScrollEl;
    if (!enabled || !el || !mainActive) return;
    const on = () => {
      if (mainShown.current) setScroll(MAIN_SESSION_ID, captureScroll(el));
    };
    el.addEventListener("scroll", on, { passive: true });
    return () => el.removeEventListener("scroll", on);
  }, [enabled, mainActive, store]);

  // Shown again after another session: back to where the member was (or the newest message).
  useLayoutEffect(() => {
    if (mainActive && wasHidden.current && store.chatScrollEl) restoreScroll(store.chatScrollEl, scrollOf(MAIN_SESSION_ID));
    wasHidden.current = !mainActive;
  }, [mainActive, store]);

  const defaultList = useCallback(() => bridge.acp.runtimesList(), []);

  const onOpen = useCallback((row: SwitcherRuntimeRow) => {
    const r = openAgentSession(row);
    return r.ok ? null : r.why;
  }, []);

  const onNewHermes = useCallback(
    (row: SwitcherRuntimeRow) => {
      // The main chat answers with the member's harness: a new Hermes chat makes that Hermes, and
      // the member is told, since later new chats in the main chat run on Hermes too.
      const before = agentProfile().harness;
      const changed = before !== row.id;
      if (changed) {
        const why = setAgentHarness(row.id, [row]);
        if (why) return why;
      }
      if (!store.newChat()) {
        // Refused: the member's agent is put back exactly as it was read.
        if (changed) restoreAgentHarness(before);
        return "Finish or stop the current reply in the main chat first.";
      }
      if (changed) store.toast(`New chats in the main chat now run on ${row.label}. You can change this under Agent, Agents.`);
      showSession(MAIN_SESSION_ID);
      return null;
    },
    [store],
  );

  if (!enabled) return <>{children}</>;

  return (
    <div data-testid="agent-sessions-host" style={{ display: "flex", flexDirection: "column", gap: 10, minWidth: 0 }}>
      <AgentSessionSwitcher
        state={state}
        main={{ title: "Main chat", status: mainStatusOf(s, approvalsWaiting(state)) }}
        mainPanelId={MAIN_PANEL_ID}
        list={list ?? defaultList}
        onShow={showSession}
        onClose={closeAgentSession}
        onOpen={onOpen}
        onNewHermes={onNewHermes}
      />
      <div id={MAIN_PANEL_ID} role="tabpanel" aria-labelledby={`agent-session-tab-${MAIN_SESSION_ID}`} hidden={!mainActive} style={{ display: mainActive ? "block" : "none", minWidth: 0 }}>
        {children}
      </div>
      {state.sessions.map((x) => (
        <AgentSessionPane key={x.id} session={x} active={state.activeId === x.id} />
      ))}
    </div>
  );
}
