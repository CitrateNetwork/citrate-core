// The service sends plain strings (svc.rs::round_trip), including platform-specific
// io::ErrorKind text. A lost reply, like a webview deadline, does not cancel the work.
export function nodeReplyLost(error: unknown): boolean {
  const reason = error instanceof Error ? error.message : String(error);
  return /timed\s*out|timeout|^(read|write|bad response):|service closed the connection/i.test(reason);
}
