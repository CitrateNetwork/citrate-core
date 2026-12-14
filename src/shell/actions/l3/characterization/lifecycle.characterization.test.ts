// 0.6.0 L3-WP00 characterization: what app quit does today (citrate-core a826e441), pinned before
// L3-WP16 (tray / menu-bar agent, close-to-tray) changes it. A failure here means the quit path
// changed: update the expectation only together with that reviewed change.
//
//   1. The app's run loop calls shutdown_all_sidecars on ExitRequested and on Exit, then the lane
//      quit hooks (crate::lanes::on_exit_all, empty until a lane adds a step), and does nothing
//      else; shutdown_all_sidecars stops each sidecar in today's order, every managed-state block
//      stopping its own supervisor.
//      Updated with L0-WP04 (planset v060 L0_INTEGRATION_SEAMS 3.2, the reviewed seam change that
//      added the per-lane quit hooks after the teardown, inside the same exit branch).
//   2. Nothing intercepts a quit or the main window's close: closing the window ends the app.
//
// The Tauri run loop cannot run in a unit test, so the pins read the real Rust sources. They live
// here, in an L3-owned path, rather than in src-tauri (whose test files and lib.rs are L0's).
// Each source check is also shown failing on the regressions it exists to catch.
import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, sep } from "node:path";

const LIB = readFileSync("src-tauri/src/lib.rs", "utf8");
const POPOUT = readFileSync("src-tauri/src/popout.rs", "utf8");

const RUN_OPEN = ".run(|app_handle, event| {";
const SHUTDOWN_OPEN = "pub(crate) fn shutdown_all_sidecars(app: &tauri::AppHandle) {";

/** Rust source with whole-line `//` comments dropped and whitespace collapsed. */
const flatRust = (src: string) => src.replace(/^[ \t]*\/\/.*$/gm, " ").replace(/\s+/g, " ").trim();

/** Today's run loop handler body, flattened. */
const RUN_TODAY =
  "if matches!( event, tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit ) { shutdown_all_sidecars(app_handle); crate::lanes::on_exit_all(app_handle); }";

/** Today's shutdown order: the importer, each managed supervisor (its own stop), the lazy daemons. */
const MANAGED = ["node::NodeState", "agent::AgentState", "memory::MemoryState", "serve::ServeState", "ipfs::IpfsState"];
const SHUTDOWN_TODAY = [
  "use tauri::Manager;",
  "knowledge_import::shutdown();",
  ...MANAGED.map((t) => `if let Some(s) = app.try_state::<${t}>() { s.0.stop(); }`),
  "comms::shutdown();",
  "cluster::shutdown();",
  "hermes::shutdown();",
].join(" ");

/** Problems with the quit path in a copy of lib.rs (empty when it matches today's). */
function quitPathProblems(lib: string): string[] {
  const problems: string[] = [];
  if (lib.split(RUN_OPEN).length !== 2) return ["lib.rs must have exactly one run loop handler"];
  const handler = flatRust(lib.split(RUN_OPEN)[1].split("\n        });\n")[0]);
  if (handler !== RUN_TODAY) problems.push("run handler: " + handler);
  if (lib.split(SHUTDOWN_OPEN).length !== 2) return [...problems, "lib.rs must define shutdown_all_sidecars once"];
  const body = flatRust(lib.split(SHUTDOWN_OPEN)[1].split("\n}\n")[0]);
  if (body !== SHUTDOWN_TODAY) problems.push("shutdown_all_sidecars: " + body);
  return problems;
}

describe("L3-WP00 characterization: app quit (src-tauri lib.rs)", () => {
  it("exit_requested_stops_all_sidecars", () => {
    expect(quitPathProblems(LIB)).toEqual([]);
  });

  it("quit_path_check_catches_a_lost_stop_or_a_moved_call", () => {
    const nodeBlock = "try_state::<node::NodeState>() {\n        s.0.stop();\n    }";
    const agentBlock = "try_state::<agent::AgentState>() {\n        s.0.stop();\n    }";
    const call = "                shutdown_all_sidecars(app_handle);\n";
    const lanesExit = "                crate::lanes::on_exit_all(app_handle);\n            }";
    const mutants = [
      // The node block loses its stop while another block stops twice (the total count is unchanged).
      LIB.replace(nodeBlock, "try_state::<node::NodeState>() {\n    }").replace(
        agentBlock,
        "try_state::<agent::AgentState>() {\n        s.0.stop();\n        s.0.stop();\n    }",
      ),
      // The shutdown call moves out of the exit branch.
      LIB.replace(call, "").replace(lanesExit, lanesExit + "\n            shutdown_all_sidecars(app_handle);"),
      // The lane quit hooks move out of the exit branch (they would run on every run event).
      LIB.replace(lanesExit, "            }\n            crate::lanes::on_exit_all(app_handle);"),
      // The lane quit hooks run before the sidecar teardown.
      LIB.replace(lanesExit, "            }").replace(call, "                crate::lanes::on_exit_all(app_handle);\n" + call),
      // Exit alone, ExitRequested no longer handled.
      LIB.replace("tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit", "tauri::RunEvent::Exit"),
      // Two sidecars swap their stop order.
      LIB.replace("    comms::shutdown();\n    cluster::shutdown();", "    cluster::shutdown();\n    comms::shutdown();"),
    ];
    for (const m of mutants) {
      expect(m).not.toBe(LIB);
      expect(quitPathProblems(m).length).toBeGreaterThan(0);
    }
  });

  it("no_window_close_or_exit_is_intercepted", () => {
    for (const [name, src] of [
      ["lib.rs", LIB],
      ["popout.rs", POPOUT],
    ] as const) {
      expect(src, `${name} intercepts a close`).not.toContain("prevent_close");
      expect(src, `${name} intercepts a quit`).not.toContain("prevent_exit");
    }
    // The only main-window hook closes the pop-outs when the main window is destroyed.
    expect(LIB.split("on_window_event").length - 1).toBe(0);
    expect(POPOUT).toContain("if matches!(event, WindowEvent::Destroyed) {");
  });

  // L3-WP16 (supersedes the "nothing intercepts a close" half): exactly one Rust file may hold a
  // close (the close-to-tray rule in lanes/l3/tray.rs, which hides the main window), and no Rust
  // file ever holds a quit, so Quit and ExitRequested always reach shutdown_all_sidecars.
  it("only_the_tray_holds_a_close_and_nothing_holds_a_quit", () => {
    const rs: string[] = [];
    const walk = (d: string) => {
      for (const n of readdirSync(d)) {
        const p = join(d, n);
        if (statSync(p).isDirectory()) walk(p);
        else if (n.endsWith(".rs") && !/_tests?\.rs$/.test(n)) rs.push(p);
      }
    };
    walk("src-tauri/src");
    const holdsClose = rs.filter((p) => readFileSync(p, "utf8").includes("prevent_close")).map((p) => p.split(sep).join("/"));
    expect(holdsClose).toEqual(["src-tauri/src/lanes/l3/tray.rs"]);
    for (const p of rs) expect(readFileSync(p, "utf8"), p).not.toContain("prevent_exit");
    const tray = readFileSync("src-tauri/src/lanes/l3/tray.rs", "utf8");
    // The hold is only on the Hide answer of the close rule.
    expect(tray).toMatch(/== CloseAction::Hide \{\s*api\.prevent_close\(\);\s*let _ = w\.hide\(\);/);
  });
});
