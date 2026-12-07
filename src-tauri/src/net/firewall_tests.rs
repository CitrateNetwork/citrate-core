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

const WIN_RULES: &str = "\r\n\
Rule Name:                            Citrate Core\r\n\
----------------------------------------------------------------------\r\n\
Enabled:                              Yes\r\n\
Direction:                            In\r\n\
Profiles:                             Private\r\n\
Grouping:                             \r\n\
LocalIP:                              Any\r\n\
RemoteIP:                             Any\r\n\
Protocol:                             TCP\r\n\
LocalPort:                            Any\r\n\
RemotePort:                           Any\r\n\
Edge traversal:                       No\r\n\
Program:                              C:\\Program Files\\Citrate Core\\citrate.exe\r\n\
InterfaceTypes:                       Any\r\n\
Security:                             NotRequired\r\n\
Rule source:                          Local Setting\r\n\
Action:                               Allow\r\n\
\r\n\
Rule Name:                            ipfs\r\n\
----------------------------------------------------------------------\r\n\
Enabled:                              Yes\r\n\
Direction:                            In\r\n\
Profiles:                             Public\r\n\
Program:                              C:\\Program Files\\Citrate Core\\ipfs.exe\r\n\
Action:                               Block\r\n\
\r\n\
Rule Name:                            old cluster rule\r\n\
----------------------------------------------------------------------\r\n\
Enabled:                              No\r\n\
Direction:                            In\r\n\
Profiles:                             Private\r\n\
Program:                              C:\\Program Files\\Citrate Core\\cluster-daemon.exe\r\n\
Action:                               Allow\r\n\
Ok.\r\n";

const UFW_ACTIVE: &str = "Status: active\n\
Logging: on (low)\n\
Default: deny (incoming), allow (outgoing), disabled (routed)\n\
New profiles: skip\n\
\n\
To                         Action      From\n\
--                         ------      ----\n\
22/tcp                     ALLOW IN    Anywhere\n\
4210/tcp                   ALLOW IN    192.168.0.0/16\n\
4211:5234/tcp              ALLOW IN    Anywhere\n\
30303                      ALLOW IN    Anywhere\n\
4001/udp                   DENY IN     Anywhere\n\
22/tcp (v6)                ALLOW IN    Anywhere (v6)\n";

fn win_paths() -> ProgramPaths {
    ProgramPaths {
        app: Some(PathBuf::from("C:\\Program Files\\Citrate Core\\Citrate Core.exe")),
        node: Some(PathBuf::from("C:\\Program Files\\Citrate Core\\citrate.exe")),
        ipfs: Some(PathBuf::from("C:\\Program Files\\Citrate Core\\ipfs.exe")),
        cluster: Some(PathBuf::from(
            "C:\\Program Files\\Citrate Core\\cluster-daemon.exe",
        )),
    }
}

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
    // Windows: netsh show, never add/set/delete.
    assert_eq!(
        WIN_ARGS,
        ["advfirewall", "firewall", "show", "rule", "name=all", "dir=in", "verbose"]
    );
    // Linux: ufw status only.
    assert_eq!(UFW_ARGS, ["status", "verbose"]);
    let all: Vec<&str> = MAC_ARGS
        .iter()
        .flat_map(|a| a.iter().copied())
        .chain(WIN_ARGS.iter().copied())
        .chain(UFW_ARGS.iter().copied())
        .collect();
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
fn windows_rule_listing_parses_allowed_blocked_and_absent() {
    let rules = parse_windows_rules(WIN_RULES);
    assert_eq!(rules.len(), 3);
    assert!(rules[0].enabled && rules[0].inbound && rules[0].allow);
    assert_eq!(
        rules[0].program,
        "C:\\Program Files\\Citrate Core\\citrate.exe"
    );
    assert!(!rules[1].allow);
    assert!(!rules[2].enabled);
    let h = hints(Os::Windows, &Reading::Windows(rules), &win_paths());
    assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Allowed);
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Tcp), FwState::Blocked);
    // A disabled rule counts as no rule; no rule at all is unknown (Windows will ask).
    assert_eq!(state_of(&h, Program::ClusterDaemon, Proto::Tcp), FwState::Unknown);
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Unknown);
}

#[test]
fn windows_paths_match_without_case() {
    let rules = parse_windows_rules(&WIN_RULES.replace("citrate.exe", "CITRATE.EXE"));
    let h = hints(Os::Windows, &Reading::Windows(rules), &win_paths());
    assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Allowed);
}

#[test]
fn ufw_status_parses() {
    let u = parse_ufw(UFW_ACTIVE);
    assert_eq!(u.active, Some(true));
    assert_eq!(u.default_incoming_allowed, Some(false));
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Allowed);
    assert_eq!(state_of(&h, Program::ClusterDaemon, Proto::Tcp), FwState::Allowed);
    // A rule without a protocol covers both.
    assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Allowed);
    // An explicit deny, and a port with no rule under a deny default.
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Udp), FwState::Blocked);
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Tcp), FwState::Blocked);
    let inactive = parse_ufw("Status: inactive\n");
    assert_eq!(inactive.active, Some(false));
    assert!(
        hints(Os::Linux, &Reading::Linux(inactive), &ProgramPaths::default())
            .iter()
            .all(|h| h.state == FwState::Allowed)
    );
}

/// A `ufw status verbose` listing with `rules` under a given default incoming policy.
fn ufw_with(default: &str, rules: &str) -> Ufw {
    parse_ufw(&format!(
        "Status: active\nDefault: {default} (incoming), allow (outgoing), disabled (routed)\n\nTo  Action  From\n--  ------  ----\n{rules}"
    ))
}

fn mesh_state(u: Ufw) -> FwState {
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    state_of(&h, Program::ClusterDaemon, Proto::Tcp)
}

#[test]
fn a_rule_covering_part_of_a_range_never_makes_it_allowed() {
    // One port of the mesh range denied inside an allow for the whole range.
    let u = ufw_with(
        "deny",
        "4300/tcp                   DENY IN     Anywhere\n4211:5234/tcp              ALLOW IN    Anywhere\n",
    );
    assert_eq!(mesh_state(u), FwState::Blocked);
    // An allow for part of the range under a deny default: the rest is blocked.
    let u = ufw_with("deny", "4211:4500/tcp              ALLOW IN    Anywhere\n");
    assert_eq!(mesh_state(u), FwState::Blocked);
    // The same under an allow default: every port is allowed.
    let u = ufw_with("allow", "4211:4500/tcp              ALLOW IN    Anywhere\n");
    assert_eq!(mesh_state(u), FwState::Allowed);
    // A partial allow with an unreadable default: unknown, never allowed.
    let mut u = ufw_with("deny", "4211:4500/tcp              ALLOW IN    Anywhere\n");
    u.default_incoming_allowed = None;
    assert_eq!(mesh_state(u), FwState::Unknown);
    // A deny that does not touch the range changes nothing.
    let u = ufw_with(
        "deny",
        "6000/tcp                   DENY IN     Anywhere\n4211:5234/tcp              ALLOW IN    Anywhere\n",
    );
    assert_eq!(mesh_state(u), FwState::Allowed);
}

#[test]
fn ufw_rules_are_first_match_in_listed_order() {
    // An earlier allow for the whole range wins over a later deny inside it.
    let u = ufw_with(
        "deny",
        "4211:5234/tcp              ALLOW IN    Anywhere\n4300/tcp                   DENY IN     Anywhere\n",
    );
    assert_eq!(mesh_state(u), FwState::Allowed);
    // For one port: an earlier deny wins over a later allow.
    let u = ufw_with(
        "allow",
        "4210/tcp                   DENY IN     Anywhere\n4210/tcp                   ALLOW IN    Anywhere\n",
    );
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Blocked);
}

fn node_state(u: Ufw, proto: Proto) -> FwState {
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    state_of(&h, Program::Node, proto)
}

#[test]
fn outbound_ufw_rules_say_nothing_about_inbound() {
    // An outbound allow is not an inbound allow; an outbound deny is not an inbound deny.
    let u = ufw_with("deny", "30303/tcp                  ALLOW OUT   Anywhere\n");
    assert_eq!(node_state(u, Proto::Tcp), FwState::Blocked);
    let u = ufw_with("allow", "30303/tcp                  DENY OUT    Anywhere\n");
    assert_eq!(node_state(u, Proto::Tcp), FwState::Allowed);
}

#[test]
fn a_ufw_port_list_is_read_as_its_ports() {
    let u = ufw_with("allow", "30303,4001/tcp             DENY IN     Anywhere\n");
    assert_eq!(node_state(u.clone(), Proto::Tcp), FwState::Blocked);
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Tcp), FwState::Blocked);
    assert_eq!(state_of(&h, Program::App, Proto::Tcp), FwState::Allowed);
}

#[test]
fn limit_in_is_an_allow() {
    let u = ufw_with("deny", "30303/tcp                  LIMIT IN    Anywhere\n");
    assert_eq!(node_state(u, Proto::Tcp), FwState::Allowed);
}

#[test]
fn a_ufw_rule_not_understood_never_lets_a_port_read_allowed() {
    // An interface deny under an allowing default.
    let u = ufw_with("allow", "30303/tcp on eth0           DENY IN     Anywhere\n");
    assert_eq!(node_state(u, Proto::Tcp), FwState::Unknown);
    // An app profile before an explicit allow: the profile may have decided the port first.
    let u = ufw_with(
        "deny",
        "OpenSSH                    ALLOW IN    Anywhere\n30303/tcp                  ALLOW IN    Anywhere\n",
    );
    assert_eq!(node_state(u, Proto::Tcp), FwState::Unknown);
    // An explicit allow listed before it still decides.
    let u = ufw_with(
        "deny",
        "30303/tcp                  ALLOW IN    Anywhere\nOpenSSH                    ALLOW IN    Anywhere\n",
    );
    assert_eq!(node_state(u, Proto::Tcp), FwState::Allowed);
    // An unknown action; a parsed deny stays blocked.
    let u = ufw_with(
        "allow",
        "30303/tcp                  WHATEVER IN Anywhere\n4001/tcp                   DENY IN     Anywhere\n",
    );
    assert_eq!(node_state(u.clone(), Proto::Tcp), FwState::Unknown);
    let h = hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default());
    assert_eq!(state_of(&h, Program::Ipfs, Proto::Tcp), FwState::Blocked);
}

#[test]
fn a_windows_allow_only_for_public_or_domain_is_not_allowed_on_a_private_network() {
    let text = WIN_RULES.replacen(
        "Profiles:                             Private",
        "Profiles:                             Public",
        1,
    );
    let h = hints(
        Os::Windows,
        &Reading::Windows(parse_windows_rules(&text)),
        &win_paths(),
    );
    assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Unknown);
    for p in ["Domain,Private,Public", "Any"] {
        let text = WIN_RULES.replacen(
            "Profiles:                             Private",
            &format!("Profiles:                             {p}"),
            1,
        );
        let h = hints(
            Os::Windows,
            &Reading::Windows(parse_windows_rules(&text)),
            &win_paths(),
        );
        assert_eq!(state_of(&h, Program::Node, Proto::Tcp), FwState::Allowed, "{p}");
    }
}

#[test]
fn unknown_when_the_probe_fails_never_allowed() {
    for os in [Os::Macos, Os::Windows, Os::Linux] {
        let h = hints(os, &Reading::None, &ProgramPaths::default());
        assert!(!h.is_empty());
        assert!(h.iter().all(|x| x.state == FwState::Unknown), "{os:?}");
    }
    // Non-root ufw, unreadable output, an unknown layout.
    let u = parse_ufw("ERROR: You need to be root to run this script\n");
    assert_eq!(u.active, None);
    assert!(hints(Os::Linux, &Reading::Linux(u), &ProgramPaths::default())
        .iter()
        .all(|x| x.state == FwState::Unknown));
    // A macOS reading with no global state is unknown even if an app is listed as allowed.
    let r = Reading::Macos(MacFw {
        enabled: None,
        block_all: None,
        apps: vec![("/Applications/Citrate Core.app".to_string(), true)],
    });
    assert!(hints(Os::Macos, &r, &mac_paths())
        .iter()
        .all(|x| x.state == FwState::Unknown));
    // A program whose path is not known cannot be matched to a rule.
    let rules = parse_windows_rules(WIN_RULES);
    let h = hints(Os::Windows, &Reading::Windows(rules), &ProgramPaths::default());
    assert!(h.iter().all(|x| x.state == FwState::Unknown));
}

#[test]
fn the_port_table_is_the_documented_one() {
    assert_eq!(PORTS.len(), 4);
    let find = |p: Program| PORTS.iter().find(|e| e.program == p).expect("entry");
    assert_eq!(find(Program::Node).port, PortSpec::One(30303));
    // L7-WP04c (Codex review of #1074): the node listens on TCP 30303 only (its UDP use is an
    // outbound STUN probe from an ephemeral port), so no inbound UDP 30303 is ever suggested.
    assert_eq!(find(Program::Node).protos, &[Proto::Tcp]);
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
    // L7-WP04c (Codex review of #1074): every ufw command is scoped to one interface. The local
    // network one also names the member's own subnet; the tailnet one is the Tailscale interface.
    // None admits a whole private range on every interface.
    let mut lan = 0;
    let mut tailnet = 0;
    for x in &h {
        for s in x.steps.iter().filter(|s| s.contains("sudo ufw")) {
            assert!(s.contains("sudo ufw allow in on "), "{s}");
            assert!(!s.contains("192.168.0.0/16") && !s.contains("100.64.0.0/10"), "{s}");
            if s.contains("in on tailscale0 ") {
                tailnet += 1;
            } else {
                assert!(s.contains("from <your local network, e.g. 192.168.1.0/24>"), "{s}");
                lan += 1;
            }
        }
    }
    assert!(lan > 0 && tailnet > 0);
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
