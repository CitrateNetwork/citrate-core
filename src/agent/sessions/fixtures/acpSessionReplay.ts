// Test fixture (0.6.2, A-04): an in-memory replay of core's ACP session commands that replays a
// real event sequence (the same event kinds and bodies core's agent_session_events returns). Used
// only by tests; nothing in the app imports it.
import type { AcpEvent, AcpOpened, AcpSessionApi } from "../../acpProvider";

interface Core {
  runtimeId: string;
  events: AcpEvent[];
  wake: (() => void)[];
  prompts: string[];
  answer: ((r: { stopReason: string }) => void) | null;
}

export class AcpReplay implements AcpSessionApi {
  cores = new Map<string, Core>();
  opened: string[] = [];
  cancelled: string[] = [];
  closed: string[] = [];
  decided: [string, boolean][] = [];
  cloudAsked: boolean[] = [];
  private seq = 0;

  async sessionNew(runtimeId: string, _prompt: string, cloud: boolean): Promise<AcpOpened> {
    const sessionId = `core-${this.opened.length + 1}`;
    this.opened.push(sessionId);
    this.cloudAsked.push(cloud);
    this.cores.set(sessionId, { runtimeId, events: [], wake: [], prompts: [], answer: null });
    return { sessionId, runtimeId, model: "stub-model", cloud, workPath: `/work/${sessionId}`, branch: `citrate/${sessionId}`, workReason: null };
  }
  sessionPrompt(sessionId: string, text: string): Promise<{ stopReason: string }> {
    const c = this.core(sessionId);
    c.prompts.push(text);
    return new Promise((res) => {
      c.answer = res;
    });
  }
  async sessionCancel(sessionId: string): Promise<void> {
    this.cancelled.push(sessionId);
    this.finish(sessionId, "cancelled");
  }
  async sessionEvents(sessionId: string, after: number, waitMs: number): Promise<{ events: AcpEvent[]; lastSeq: number }> {
    const c = this.core(sessionId);
    const page = () => {
      const events = c.events.filter((e) => e.seq > after);
      return { events, lastSeq: events.length ? events[events.length - 1].seq : after };
    };
    if (waitMs > 0 && page().events.length === 0) {
      await new Promise<void>((res) => {
        c.wake.push(res);
        setTimeout(res, 5);
      });
    }
    return page();
  }
  async sessionClose(sessionId: string): Promise<unknown> {
    this.closed.push(sessionId);
    return { closed: true };
  }
  async permissionDecide(cardId: string, allow: boolean): Promise<void> {
    this.decided.push([cardId, allow]);
  }
  async sessionToolResult(): Promise<void> {
    return undefined;
  }

  /** The core session of the `n`th session opened (1-based). */
  id(n: number): string {
    return this.opened[n - 1];
  }
  core(sessionId: string): Core {
    const c = this.cores.get(sessionId);
    if (!c) throw new Error(`no core session ${sessionId}`);
    return c;
  }
  emit(sessionId: string, kind: string, body: Record<string, unknown>): void {
    const c = this.core(sessionId);
    c.events.push({ seq: ++this.seq, kind, body });
    for (const w of c.wake.splice(0)) w();
  }
  say(sessionId: string, text: string): void {
    this.emit(sessionId, "message_chunk", { role: "agent", content: { type: "text", text } });
  }
  ask(sessionId: string, cardId: string, title = "write notes.md", toolKind = "edit"): void {
    this.emit(sessionId, "permission", { verdict: "pending", hicCardId: cardId, toolCallId: `call-${cardId}`, title, toolKind });
  }
  /** End the running turn: the stop record, then the prompt's answer. */
  finish(sessionId: string, stopReason = "end_turn"): void {
    const c = this.core(sessionId);
    this.emit(sessionId, "stopped", { stopReason });
    c.answer?.({ stopReason });
    c.answer = null;
  }
}
