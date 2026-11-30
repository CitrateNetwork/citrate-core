// L7-WP04: firewall guidance and a read-only firewall probe. Written red-first: the parsers and the
// hint builder were seams with no behavior (every state unknown, no hint), so these failed.

use super::*;

use std::path::PathBuf;

const MAC_ON: &str = "Firewall is enabled. (State = 1)\n";
const MAC_OFF: &str = "Firewall is disabled. (State = 0)\n";
const MAC_BLOCKALL_OFF: &str = "Firewall has block all state set to disabled.\n";
const MAC_BLOCKALL_ON: &str = "Firewall has block all state set to enabled.\n";
// The real `--listapps` layout (macOS 15): a count line, then "<n> : <path> " and the state on the
// next line.
const MAC_APPS: &str = "Total number of apps = 3 \n\
1 : /Applications/Citrate Core.app \n\
             (Allow incoming connections)\n\
2 : /Applications/Citrate Core.app/Contents/MacOS/cluster-daemon \n\
             (Block incoming connections)\n\
3 : /usr/sbin/cupsd \n\
             (Allow incoming connections)\n";

fn mac_paths() -> ProgramPaths {
    let m = "/Applications/Citrate Core.app/Contents/MacOS";
    ProgramPaths {
        app: Some(PathBuf::from(format!("{m}/citrate-core"))),
        node: Some(PathBuf::from(format!("{m}/citrate"))),
        ipfs: Some(PathBuf::from(format!("{m}/ipfs"))),
        cluster: Some(PathBuf::from(format!("{m}/cluster-daemon"))),
    }
}

fn state_of(hints: &[FirewallHint], program: Program, proto: Proto) -> FwState {
    hints
        .iter()
        .find(|h| h.program_id == program && h.proto == proto)
        .map(|h| h.state)
        .expect("a hint for the program")
}

#[test]
fn firewall_probes_use_only_read_only_argv() {
    // macOS: only the get/list verbs of socketfilterfw.
    assert_eq!(MAC_FW, "/usr/libexec/ApplicationFirewall/socketfilterfw");
    assert_eq!(
        MAC_ARGS,
        [&["--getglobalstate"][..], &["--getblockall"][..], &["--listapps"][..]]
    );
    for args in MAC_ARGS {
        for a in args {
            assert!(a.starts_with("--get") || *a == "--listapps", "{a}");
        }
    }
    let all: Vec<&str> = MAC_ARGS.iter().flat_map(|a| a.iter().copied()).collect();
    for verb in [
        "add", "set", "delete", "allow", "deny", "enable", "disable", "--add", "--remove",
        "--blockapp", "--unblockapp", "--setglobalstate", "--setblockall",
    ] {
        assert!(!all.contains(&verb), "{verb}");
    }
}

#[test]
fn char_no_firewall_command_exists() {
    // Nothing in this module builds a command other than through `run_capped` with the pinned
    // argv lists above.
    let src = include_str!("firewall.rs");
    assert_eq!(src.matches(&["Command", "::new("].concat()).count(), 1);
    for bad in ["--setglobalstate", "--unblockapp", "--blockapp", "firewall add"] {
        let quoted = format!("\"{bad}");
        assert!(!src.contains(&quoted), "{bad}");
    }
}

#[test]
fn macos_states_parse() {
    assert_eq!(parse_mac_global(MAC_ON), Some(true));
    assert_eq!(parse_mac_global(MAC_OFF), Some(false));
    assert_eq!(parse_mac_global("garbage"), None);
    assert_eq!(parse_mac_blockall(MAC_BLOCKALL_OFF), Some(false));
    assert_eq!(parse_mac_blockall(MAC_BLOCKALL_ON), Some(true));
    let apps = parse_mac_listapps(MAC_APPS);
    assert_eq!(
        apps,
        vec![
            ("/Applications/Citrate Core.app".to_string(), true),
            (
                "/Applications/Citrate Core.app/Contents/MacOS/cluster-daemon".to_string(),
                false
            ),
            ("/usr/sbin/cupsd".to_string(), true),
        ]
    );
    let on = Reading::Macos(MacFw {
        enabled: Some(true),
        block_all: Some(false),
        apps,
    });
    let h = hints(Os::Macos, &on, &mac_paths());
    // The app is allowed through its bundle entry; the daemon is blocked by its own entry; the
    // node binary is not listed, so macOS will ask: unknown, never allowed.
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Allowed);
    assert_eq!(state_of(&h, Program::ClusterDaemon, Proto::Tcp), FwState::Blocked);
    assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Unknown);
    // The firewall off: nothing is blocked.
    let off = Reading::Macos(MacFw {
        enabled: Some(false),
        block_all: None,
        apps: Vec::new(),
    });
    assert!(hints(Os::Macos, &off, &mac_paths())
        .iter()
        .all(|h| h.state == FwState::Allowed));
    // Block all incoming: everything is blocked.
    let all = Reading::Macos(MacFw {
        enabled: Some(true),
        block_all: Some(true),
        apps: Vec::new(),
    });
    assert!(hints(Os::Macos, &all, &mac_paths())
        .iter()
        .all(|h| h.state == FwState::Blocked));
}

#[test]
fn an_unread_block_all_state_is_unknown_even_with_an_allow_entry() {
    let r = Reading::Macos(MacFw {
        enabled: Some(true),
        block_all: None,
        apps: vec![("/Applications/Citrate Core.app".to_string(), true)],
    });
    assert!(hints(Os::Macos, &r, &mac_paths())
        .iter()
        .all(|h| h.state == FwState::Unknown));
}

#[test]
fn a_sidecar_is_not_allowed_by_the_app_bundle_entry() {
    let apps = vec![("/Applications/Citrate Core.app".to_string(), true)];
    let r = Reading::Macos(MacFw {
        enabled: Some(true),
        block_all: Some(false),
        apps,
    });
    let h = hints(Os::Macos, &r, &mac_paths());
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Allowed);
    assert_eq!(state_of(&h, Program::ClusterDaemon, Proto::Tcp), FwState::Unknown);
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Tcp), FwState::Unknown);
}

#[test]
fn unknown_when_the_probe_fails_never_allowed() {
    for os in [Os::Macos, Os::Windows, Os::Linux] {
        let h = hints(os, &Reading::None, &ProgramPaths::default());
        assert!(!h.is_empty());
        assert!(h.iter().all(|x| x.state == FwState::Unknown), "{os:?}");
    }
    // A macOS reading with no global state is unknown even if an app is listed as allowed.
    let r = Reading::Macos(MacFw {
        enabled: None,
        block_all: None,
        apps: vec![("/Applications/Citrate Core.app".to_string(), true)],
    });
    assert!(hints(Os::Macos, &r, &mac_paths())
        .iter()
        .all(|x| x.state == FwState::Unknown));
    // A program whose path is not known cannot be matched to a listed app.
    let r = Reading::Macos(MacFw {
        enabled: Some(true),
        block_all: Some(false),
        apps: vec![("/Applications/Citrate Core.app".to_string(), true)],
    });
    assert!(hints(Os::Macos, &r, &ProgramPaths::default())
        .iter()
        .all(|x| x.state == FwState::Unknown));
}

#[test]
fn the_port_table_is_the_documented_one() {
    assert_eq!(PORTS.len(), 4);
    let find = |p: Program| PORTS.iter().find(|e| e.program == p).expect("entry");
    assert_eq!(find(Program::Node).port, PortSpec::One(30303));
    assert_eq!(find(Program::Node).protos, &[Proto::Tcp, Proto::Udp]);
    assert_eq!(find(Program::Ipfs).port, PortSpec::One(4001));
    assert_eq!(find(Program::Ipfs).protos, &[Proto::Tcp, Proto::Udp]);
    assert_eq!(
        find(Program::App).port,
        PortSpec::One(crate::fleet::PAIRING_PORT)
    );
    assert_eq!(find(Program::App).protos, &[Proto::Tcp]);
    // The mesh: the default listen port plus keccak(group) mod 1024 (citrate-cluster N17).
    assert!(crate::cluster_mesh::DEFAULT_LISTEN.ends_with("/tcp/4211"));
    assert_eq!(find(Program::ClusterDaemon).port, PortSpec::Range([4211, 4211 + 1023]));
    assert_eq!(find(Program::ClusterDaemon).protos, &[Proto::Tcp]);
}

#[test]
fn hints_cover_every_port_in_the_port_table() {
    for os in [Os::Macos, Os::Windows, Os::Linux] {
        let h = hints(os, &Reading::None, &ProgramPaths::default());
        let want: usize = PORTS.iter().map(|e| e.protos.len()).sum();
        assert_eq!(h.len(), want, "{os:?}");
        for e in PORTS.iter() {
            for p in e.protos {
                let x = h
                    .iter()
                    .find(|x| x.program_id == e.program && x.proto == *p)
                    .expect("hint");
                assert_eq!(x.port, e.port);
                assert_eq!(x.os, os);
                assert!(!x.why.is_empty() && !x.steps.is_empty());
            }
        }
    }
}

#[test]
fn the_windows_hint_says_private_networks_only() {
    let h = hints(Os::Windows, &Reading::None, &ProgramPaths::default());
    let names: Vec<&str> = h.iter().map(|x| x.program.as_str()).collect();
    for want in ["citrate.exe", "ipfs.exe", "Citrate Core", "cluster-daemon.exe"] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    for x in &h {
        assert!(
            x.steps.iter().any(|s| s.contains("Private networks")),
            "{}",
            x.program
        );
        assert!(x.steps.iter().all(|s| !s.contains("tick Public")));
    }
}

#[test]
fn the_linux_hint_names_the_ufw_port_form_from_own_networks_only() {
    let h = hints(Os::Linux, &Reading::None, &ProgramPaths::default());
    let mesh = h
        .iter()
        .find(|x| x.program_id == Program::ClusterDaemon)
        .expect("mesh");
    assert!(
        mesh.steps.iter().any(|s| s.contains("port 4211:5234 proto tcp")),
        "{:?}",
        mesh.steps
    );
    let pair = h.iter().find(|x| x.program_id == Program::App).expect("app");
    assert!(pair.steps.iter().any(|s| s.contains("port 4210 proto tcp")));
    // Every ufw command is scoped to a source network; none opens a port to every source.
    for x in &h {
        for s in x.steps.iter().filter(|s| s.contains("sudo ufw")) {
            assert!(s.contains("allow from 192.168.0.0/16") || s.contains("allow from 100.64.0.0/10"), "{s}");
        }
    }
}

#[test]
fn the_pairing_hint_says_to_use_a_fallback_port() {
    for os in [Os::Macos, Os::Windows, Os::Linux] {
        let h = hints(os, &Reading::None, &ProgramPaths::default());
        let pair = h.iter().find(|x| x.program_id == Program::App).expect("app");
        assert!(pair.steps.iter().any(|s| s.contains("another port")), "{os:?}");
        let mesh = h
            .iter()
            .find(|x| x.program_id == Program::ClusterDaemon)
            .expect("mesh");
        assert!(!mesh.steps.iter().any(|s| s.contains("another port")));
    }
}

#[cfg(unix)]
#[test]
fn a_probe_that_succeeds_gives_its_output_and_a_failing_one_nothing() {
    let sh = Path::new("/bin/sh");
    assert_eq!(run_capped(sh, &["-c", "echo hello"]).as_deref(), Some("hello\n"));
    assert_eq!(run_capped(sh, &["-c", "echo partial; exit 3"]), None);
    assert_eq!(run_capped(Path::new("/nonexistent/tool"), &[]), None);
}

#[cfg(unix)]
#[test]
fn a_probe_that_outlives_the_deadline_gives_nothing_in_time() {
    let t = std::time::Instant::now();
    assert_eq!(run_capped(Path::new("/bin/sh"), &["-c", "sleep 30"]), None);
    assert!(t.elapsed() < PROBE_TIMEOUT + std::time::Duration::from_secs(3), "{:?}", t.elapsed());
}

#[cfg(unix)]
#[test]
fn a_grandchild_holding_stdout_does_not_hang_the_probe() {
    // The shell exits at once, but the background sleep keeps the pipe open.
    let t = std::time::Instant::now();
    assert_eq!(
        run_capped(Path::new("/bin/sh"), &["-c", "echo ok; sleep 30 &"]),
        None
    );
    assert!(t.elapsed() < PROBE_TIMEOUT + std::time::Duration::from_secs(3), "{:?}", t.elapsed());
}

#[cfg(unix)]
#[test]
fn a_probe_whose_output_passes_the_cap_gives_nothing() {
    let over = format!("head -c {} /dev/zero", MAX_PROBE_BYTES + 10);
    assert_eq!(run_capped(Path::new("/bin/sh"), &["-c", &over]), None);
    let at = format!("head -c {} /dev/zero", MAX_PROBE_BYTES);
    assert_eq!(
        run_capped(Path::new("/bin/sh"), &["-c", &at]).map(|s| s.len()),
        Some(MAX_PROBE_BYTES)
    );
}

#[test]
fn hints_serialize_in_the_lane_shape() {
    let h = hints(Os::Windows, &Reading::None, &ProgramPaths::default());
    let v = serde_json::to_value(&h[0]).expect("serializes");
    let mut keys: Vec<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(keys, ["os", "port", "program", "proto", "state", "steps", "why"]);
    let mesh = h
        .iter()
        .find(|x| x.program_id == Program::ClusterDaemon)
        .expect("mesh");
    let m = serde_json::to_value(mesh).expect("serializes");
    assert_eq!(m["port"], serde_json::json!([4211, 5234]));
    assert_eq!(m["os"], "windows");
    assert_eq!(m["proto"], "tcp");
    assert_eq!(m["state"], "unknown");
    let one = serde_json::to_value(&h[0]).expect("serializes");
    assert!(one["port"].is_u64());
}

#[test]
fn oversized_or_slow_probe_output_is_capped() {
    assert_eq!(PROBE_TIMEOUT, std::time::Duration::from_secs(4));
    assert_eq!(MAX_PROBE_BYTES, 4 * 1024 * 1024);
}
