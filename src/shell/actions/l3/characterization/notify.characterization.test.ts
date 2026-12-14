// 0.6.0 L3-WP00 characterization: Citrate Core has no OS notifications today (citrate-core
// a826e441; L0-WP10c took the plugin in without registering it), pinned before L3-WP13 (Tauri notification plugin and permission flow) and L3-WP12
// (delete Comms) change it. A failure here means notifications were added or the Comms copy
// changed: update the expectation only together with that reviewed change.
//
// The Comms surface said "New mentions fire an OS notification", which nothing in the app did. That
// false copy was pinned ON PURPOSE; L3-WP12 deleted the unmounted surface and flipped the pin. Its
// old route opens the Groups Alerts board, whose own copy about notifications is pinned too, since
// that is the copy a member actually sees.
import { describe, it, expect } from "vitest";
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, sep } from "node:path";
import { resolveRoute } from "../../../places";

const read = (p: string) => readFileSync(p, "utf8");

function sources(dir: string, ext: RegExp): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...sources(p, ext));
    else if (ext.test(name) && !/\.test\.(ts|tsx)$/.test(name) && !/_tests?\.rs$/.test(name)) out.push(p);
  }
  return out;
}

describe("L3-WP00 characterization: no OS notifications", () => {
  it("no_notification_plugin_in_cargo_or_capabilities", () => {
    // L0-WP10c (dependency intake for L3-WP13 and L3-WP16) changes this pin on purpose: the plugin
    // and the tray features are TAKEN IN, but nothing uses them yet. The name is kept so the suite's
    // registry and the ratchet still find it; what it pins now is "taken in, not registered":
    // - the Rust plugin at ~2.4.0 and its npm half at ~2.4.0 (tauri 2.11), in the lock;
    // - tauri gains exactly the tray-icon and image-png features;
    // - only the main window's capability names the plugin, and only its three permission calls
    //   (core posts notifications itself; the webview never gets notify, show or action types);
    // - no Rust code registers the plugin, and no webview code posts one;
    // - L3-WP16 (the tray) flipped the tray half: exactly one file builds a tray icon,
    //   src-tauri/src/lanes/l3/tray.rs, and it registers no notification plugin.
    // L3-WP13 part b flipped the plugin half: exactly one Rust file uses the plugin,
    // src-tauri/src/lanes/l3/notify.rs (registered from L3's hooks.rs), and it has no action API
    // (notify_tests.rs no_action_buttons_ever); the webview still posts none itself.
    const cargo = read("src-tauri/Cargo.toml");
    expect(cargo).toContain('tauri-plugin-notification = "~2.4.0"');
    expect(cargo).toContain('tauri = { version = "2", features = ["tray-icon", "image-png"] }');
    expect(read("Cargo.lock")).toMatch(/name = "tauri-plugin-notification"\nversion = "2\.4\.\d+"/);
    const pkg = JSON.parse(read("package.json")) as { dependencies?: Record<string, string>; devDependencies?: Record<string, string> };
    expect(pkg.dependencies?.["@tauri-apps/plugin-notification"]).toBe("~2.4.0");
    expect(Object.keys(pkg.devDependencies ?? {})).not.toContain("@tauri-apps/plugin-notification");
    for (const f of readdirSync("src-tauri/capabilities").filter((n) => n.endsWith(".json"))) {
      const cap = JSON.parse(read(join("src-tauri/capabilities", f))) as { windows?: string[]; permissions?: unknown[] };
      const named = JSON.stringify(cap.permissions ?? []).match(/"notification:[^"]*"/g) ?? [];
      if (f === "default.json") {
        expect(cap.windows).toEqual(["main"]);
        expect(named.sort()).toEqual([
          '"notification:allow-is-permission-granted"',
          '"notification:allow-permission-state"',
          '"notification:allow-request-permission"',
        ]);
      } else {
        expect(read(join("src-tauri/capabilities", f)), f).not.toMatch(/notification/i);
      }
    }
    const trayBuilders: string[] = [];
    const pluginUsers: string[] = [];
    for (const p of sources("src-tauri/src", /\.rs$/)) {
      const s = read(p);
      if (s.includes("tauri_plugin_notification")) pluginUsers.push(p.split(sep).join("/"));
      if (s.includes("TrayIconBuilder")) trayBuilders.push(p.split(sep).join("/"));
    }
    expect(trayBuilders).toEqual(["src-tauri/src/lanes/l3/tray.rs"]);
    expect(pluginUsers.filter((p) => !/_tests?\.rs$/.test(p))).toEqual(["src-tauri/src/lanes/l3/notify.rs"]);
    // The one tray grants and signs nothing, and its Quit is the existing quit path.
    const tray = read("src-tauri/src/lanes/l3/tray.rs");
    for (const word of ["approve", "ceremony", "sign_", "wallet", "custody", "prevent_exit"]) expect(tray, word).not.toContain(word);
    expect(tray).toMatch(/MenuAction::Quit => app\.exit\(0\)/);
    for (const p of sources("src", /\.(ts|tsx)$/)) {
      const s = read(p);
      expect(s, p).not.toContain("plugin-notification");
      expect(s, p).not.toMatch(/new Notification\(|Notification\.requestPermission/);
    }
  });

  it("comms_surface_and_its_os_notification_claim_are_gone", () => {
    // L3-WP12 flipped this on purpose: the unmounted Comms surface, whose copy said "New mentions
    // fire an OS notification", is deleted, and no source file carries that claim.
    expect(existsSync("src/surfaces/Comms.tsx")).toBe(false);
    for (const p of sources("src", /\.(ts|tsx)$/)) {
      const s = read(p).replace(/\s+/g, " ");
      expect(s, p).not.toContain("fire an OS notification");
      expect(s, p).not.toMatch(/<Comms[\s/>]/);
    }
    expect(read("src/surfaces/index.ts")).not.toMatch(/\bComms\b/);
  });

  it("comms_route_opens_alerts_whose_copy_names_notifications", () => {
    expect(resolveRoute("comms")).toEqual({ route: "groups/chat/alerts" });
    const view = read("src/shell/PlaceView.tsx").replace(/\s+/g, " ");
    expect(view).toMatch(/case "groups\/chat\/alerts": (\/\/[^\n]*? )?return <GroupChat store=\{store\} s=\{s\} view="alerts" \/>;/);
    const chat = read("src/surfaces/groups/GroupChat.tsx").replace(/\s+/g, " ");
    expect(chat).toContain("Notifications point here. They never carry an approve button.");
    expect(chat).toContain("Nothing needs you right now.");
  });
});
