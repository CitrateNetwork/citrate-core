// L1-WP03c (planset v060): the ACP host inside Core. A pinned agent starts from its lock row, in
// its own home (HOME, XDG, TMPDIR and its config folder inside `<app data>/agents/<id>/home`), with
// no vendor key anywhere (env, argv, files Core writes, ACP frames), and with at most one route
// token, in CITRATE_ROUTE_TOKEN only. Its model calls reach the proxy on that route and are
// recorded under the agent's label. Sign-out and removal stop its sessions first.

use super::*;
use std::path::Path;
use crate::hermes::agent_auth::{mint_agent_route, AgentHomes, AgentId, ROUTE_TOKEN_ENV};
use crate::model_provider::{ProviderId, Vendor};
use crate::model_proxy::tests::Rig;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Fx(PathBuf);

impl Fx {
    fn new() -> Fx {
        let p = std::env::temp_dir().join(format!("core-acp-ipc-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Fx(p.canonicalize().unwrap())
    }
    fn homes(&self) -> AgentHomes {
        AgentHomes::new(&self.0)
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const VENDOR_KEY: &str = "sk-ant-api03-THISISAFAKEKEYFORTESTSONLY0000";

fn inherited() -> Vec<(String, String)> {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), "/Users/member".into()),
        ("LANG".into(), "C".into()),
        ("TMPDIR".into(), "/var/folders/member".into()),
        ("ANTHROPIC_API_KEY".into(), VENDOR_KEY.into()),
        ("SOME_TOOL".into(), format!("token={VENDOR_KEY}")),
        ("SSH_AUTH_SOCK".into(), "/tmp/ssh.sock".into()),
    ]
}

fn installed(dir: &Path) -> Installed {
    let prog = dir.join("agent-entry.js");
    std::fs::write(&prog, b"// pinned entry\n").unwrap();
    Installed {
        command: PathBuf::from("/usr/bin/node"),
        args_prefix: vec![prog.display().to_string()],
        pinned_file: prog.clone(),
        sha256: citrate_acp_host::registry::sha256_file(&prog).unwrap(),
        // Never spawned in these tests: the lock's own Node pin, with a path the installer reports.
        runtime: Some(RuntimePin { id: "node".into(), path: PathBuf::from("/usr/bin/node"), sha256: lock_node_sha256(), preload: None }),
    }
}

/// The lock's Node `bin/node` pin for this platform.
fn lock_node_sha256() -> [u8; 32] {
    let p = citrate_acp_host::registry::host_platform().expect("a pinned platform");
    citrate_acp_host::registry::locked_runtime(AGENTS_LOCK_JSON, "node", p).unwrap().sha256
}

/// `/bin/sh` pinned as the interpreter of a spawned test launch (L1-WP13b part 1).
fn sh_runtime() -> Option<RuntimePin> {
    Some(RuntimePin { id: "sh".into(), path: PathBuf::from("/bin/sh"), sha256: citrate_acp_host::registry::sha256_file(Path::new("/bin/sh")).unwrap(), preload: None })
}

/// A native agent binary for a spawned test: a shebang script that is its own pinned file.
fn native_script(path: &Path, body: &str) -> Installed {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    Installed { command: path.to_path_buf(), args_prefix: vec![], pinned_file: path.to_path_buf(), sha256: citrate_acp_host::registry::sha256_file(path).unwrap(), runtime: None }
}

fn all_files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(all_files(&p));
        } else {
            out.push((p.clone(), std::fs::read_to_string(&p).unwrap_or_default()));
        }
    }
    out
}

#[test]
fn agent_home_isolation_in_the_launch() {
    let fx = Fx::new();
    let homes = fx.homes();
    let l = prepare_launch(&homes, "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let home = homes.home(&AgentId::parse("claude").unwrap());
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    for k in ["HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "TMPDIR", "CLAUDE_CONFIG_DIR"] {
        let v = get(k).unwrap_or_else(|| panic!("{k} set"));
        assert!(Path::new(&v).starts_with(&home), "{k}={v} inside the agent's home");
    }
    assert_eq!(get("PATH").as_deref(), Some("/usr/bin:/bin"));
    for k in ["ANTHROPIC_API_KEY", "SOME_TOOL", "SSH_AUTH_SOCK", ROUTE_TOKEN_ENV] {
        assert!(get(k).is_none(), "{k} never reaches the agent");
    }
    assert_eq!(l.spec.command, PathBuf::from("/usr/bin/node"));
    assert_eq!(l.spec.id, "claude");
    assert_eq!(l.cwd, home, "until the workspace grant (WP21) the session runs in the agent's home");
}

#[test]
fn spawned_env_is_exactly_the_prepared_env() {
    let fx = Fx::new();
    let homes = fx.homes();
    let l = prepare_launch(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let out = fx.0.join("env.txt");
    let script = fx.0.join("env.sh");
    std::fs::write(&script, format!("/usr/bin/env > {}\n", out.display())).unwrap();
    let spec = AgentSpec { id: "codex".into(), command: PathBuf::from("/bin/sh"), args: vec![script.display().to_string()], pinned_file: script.clone(), sha256: citrate_acp_host::registry::sha256_file(&script).unwrap(), runtime: sh_runtime() };
    // The host's own checked launch (pin, cleared environment, new process group), on Tauri's
    // tokio runtime.
    tauri::async_runtime::block_on(async {
        let mut child = citrate_acp_host::process::launch(&spec, &l.env, &fx.0, &host_config().scan).unwrap();
        child.wait().await.unwrap();
    });
    let seen = std::fs::read_to_string(&out).unwrap();
    let mut names: Vec<&str> = seen.lines().filter_map(|x| x.split('=').next()).filter(|n| !["PWD", "SHLVL", "_"].contains(n)).collect();
    let mut want: Vec<&str> = l.env.iter().map(|(k, _)| k.as_str()).collect();
    names.sort();
    want.sort();
    assert_eq!(names, want);
    assert!(!seen.contains(VENDOR_KEY) && !seen.contains("/Users/member"));
}

#[test]
fn claude_route_rides_in_citrate_route_token_and_its_config_holds_no_secret() {
    let rig = Rig::new("acp-claude-route");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("claude").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let l = prepare_launch_unchecked(&homes, "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    let token = g.bearer.expose();
    let holders: Vec<&str> = l.env.iter().filter(|(_, v)| v.contains(token)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(holders, vec![ROUTE_TOKEN_ENV], "the token is in one variable");
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(get("ANTHROPIC_BASE_URL"), Some(g.base_url.trim_end_matches("/v1").to_string()));
    for k in ["ANTHROPIC_MODEL", "ANTHROPIC_SMALL_FAST_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL"] {
        assert_eq!(get(k).as_deref(), Some("gpt-known"), "{k}: the route binds the model");
    }
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(homes.home(&id).join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(settings["apiKeyHelper"], format!("{PRINTENV} {ROUTE_TOKEN_ENV}"));
    // An `env` block the agent left in its settings (it could redirect the token) is dropped.
    std::fs::write(homes.home(&id).join(".claude/settings.json"), br#"{"theme":"dark","env":{"ANTHROPIC_BASE_URL":"https://elsewhere.invalid"}}"#).unwrap();
    prepare_launch_unchecked(&homes, "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    let again: Value = serde_json::from_str(&std::fs::read_to_string(homes.home(&id).join(".claude/settings.json")).unwrap()).unwrap();
    assert!(again.get("env").is_none() && again["theme"] == "dark", "{again}");
    for (p, text) in all_files(&homes.home(&id)) {
        assert!(!text.contains(token) && !text.contains(VENDOR_KEY), "{} holds no secret", p.display());
    }
    assert!(l.spec.args.iter().all(|a| !a.contains(token)), "argv holds no route");
}

#[test]
fn codex_route_uses_the_responses_wire_through_citrate_route_token() {
    let rig = Rig::new("acp-codex-route");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    prepare_launch_unchecked(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    let cfg = std::fs::read_to_string(homes.home(&id).join(".codex/config.toml")).unwrap();
    let t: toml::Value = toml::from_str(&cfg).unwrap();
    assert_eq!(t["model"].as_str(), Some("gpt-known"));
    assert_eq!(t["model_provider"].as_str(), Some("citrate"));
    let p = &t["model_providers"]["citrate"];
    assert_eq!(p["base_url"].as_str(), Some(g.base_url.as_str()));
    assert_eq!(p["env_key"].as_str(), Some(ROUTE_TOKEN_ENV));
    assert_eq!(p["wire_api"].as_str(), Some("responses"));
    assert!(!cfg.contains(g.bearer.expose()));
}

#[cfg(unix)]
#[test]
fn route_config_write_refuses_a_link_in_the_home() {
    let rig = Rig::new("acp-link");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("claude").unwrap();
    let home = homes.ensure_home(&id).unwrap();
    let outside = fx.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, home.join(".claude")).unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let e = prepare_launch_unchecked(&homes, "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains("refused"), "{e}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing written outside the home");
    std::fs::remove_file(home.join(".claude")).unwrap();
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(outside.join("victim.json"), home.join(".claude/settings.json")).unwrap();
    assert!(prepare_launch_unchecked(&homes, "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).is_err());
    assert!(!outside.join("victim.json").exists());
}

#[test]
fn an_agent_without_proxy_wiring_refuses_a_route() {
    let rig = Rig::new("acp-noroute");
    let fx = Fx::new();
    let id = AgentId::parse("gemini").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let e = prepare_launch(&fx.homes(), "gemini", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains("no proxy wiring"), "{e}");
    assert!(prepare_launch(&fx.homes(), "nope", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).is_err());
}

#[test]
fn lock_launch_args_and_env_follow_the_installed_entry() {
    let fx = Fx::new();
    let l = prepare_launch(&fx.homes(), "gemini", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert_eq!(l.spec.args.last().map(String::as_str), Some("--acp"));
    assert!(l.spec.args[0].ends_with("agent-entry.js"));
    let m = prepare_launch(&fx.homes(), "muse", &native_script(&fx.0.join("muse-bin"), "exit 0\n"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert!(m.env.iter().any(|(k, v)| k == "MUSE_EXPERIMENTAL_ACP" && v == "on"));
}

#[test]
fn the_host_scans_frames_with_cores_vendor_key_check() {
    let cfg = host_config();
    assert!((cfg.scan)(VENDOR_KEY));
    assert!(!(cfg.scan)("cmp_00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"), "route tokens are guarded by exact match per session");
    assert_eq!(cfg.route_env.as_deref(), Some(ROUTE_TOKEN_ENV));
    assert_eq!(cfg.client_name, "citrate-core");
}

#[test]
fn provider_routing_records_spend_under_the_agent() {
    // The agent's model call: the route token from its CITRATE_ROUTE_TOKEN, to its base URL. The
    // usage log attributes the call to `ag:claude:<hex>`; revoking the agent's routes ends it.
    use crate::model_proxy_http::{serve_one, HttpReq, CHAT_PATH};
    let rig = Rig::new("acp-attr");
    let fx = Fx::new();
    let id = AgentId::parse("claude").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let l = prepare_launch_unchecked(&fx.homes(), "claude", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    let token = l.env.iter().find(|(k, _)| k == ROUTE_TOKEN_ENV).map(|(_, v)| v.clone()).unwrap();
    let call = |t: &str| {
        let mut out = Vec::new();
        let req = HttpReq {
            method: "POST".into(),
            path: CHAT_PATH.into(),
            headers: vec![("host".into(), "127.0.0.1:1".into()), ("authorization".into(), format!("Bearer {t}"))],
            body: json!({"model": "gpt-known", "messages": [{"role": "user", "content": "hi"}]}).to_string().into_bytes(),
        };
        serve_one(&rig.proxy, &req, 1, &mut out);
        String::from_utf8(out).unwrap()
    };
    assert!(call(&token).starts_with("HTTP/1.1 200"));
    let end = rig.log_text().lines().rev().find(|l| l.contains("\"end\"")).unwrap().to_string();
    assert!(end.contains("\"session\":\"ag:claude:"), "{end}");
    crate::hermes::agent_auth::revoke_agent_routes(Some(&rig.proxy), &id);
    assert!(call(&token).starts_with("HTTP/1.1 401"));
}

#[test]
fn sign_out_and_remove_close_the_agents_sessions_first() {
    // No session is live here (a live one needs an installed agent: see the ignored live test);
    // the registry answers how many it closed, and an agent with none closes zero.
    assert_eq!(close_agent_sessions("claude"), 0);
    let fx = Fx::new();
    let homes = fx.homes();
    homes.ensure_home(&AgentId::parse("codex").unwrap()).unwrap();
    assert!(crate::hermes::agent_auth::remove_at(&homes, None, "codex").unwrap());
}

/// Runtime evidence on the Linux build host (never on a member's machine): the real, pinned
/// claude-agent-acp through Core's host and Core's model proxy, with no key in the keychain.
/// `ACP_LIVE_NODE` = a Node 22 binary, `ACP_LIVE_CLAUDE_ENTRY` = the installed dist/index.js.
#[test]
#[ignore = "needs an installed claude-agent-acp and a proxy serving /v1/messages; run on the build host, #936"]
fn live_claude_agent_through_core_host_and_proxy() {
    test_gateway();
    use crate::provider_fixtures_tests::MemKeyring;
    let node = std::env::var("ACP_LIVE_NODE").expect("ACP_LIVE_NODE");
    let entry = PathBuf::from(std::env::var("ACP_LIVE_CLAUDE_ENTRY").expect("ACP_LIVE_CLAUDE_ENTRY"));
    let fx = Fx::new();
    let pdir = fx.0.join("providers");
    std::fs::create_dir_all(&pdir).unwrap();
    // No vendor key is stored: the proxy must refuse at its key step, after the begin record.
    let proxy = Arc::new(crate::model_proxy::ModelProxy::new(pdir.clone(), Arc::new(MemKeyring::default()), Arc::new(crate::provider_egress::PinnedHttp)));
    crate::model_proxy_http::start(proxy.clone()).unwrap();
    let id = AgentId::parse("claude").unwrap();
    let model = "claude-sonnet-5-5";
    let g = mint_agent_route(&proxy, &id, ProviderId::Vendor(Vendor::Anthropic), model, fx.0.join("route")).unwrap();
    let homes = fx.homes();
    let inst = Installed { command: PathBuf::from(&node), args_prefix: vec![entry.display().to_string()], pinned_file: entry.clone(), sha256: citrate_acp_host::registry::sha256_file(&entry).unwrap(), runtime: Some(RuntimePin { id: "node".into(), path: PathBuf::from(&node), sha256: citrate_acp_host::registry::sha256_file(Path::new(&node)).unwrap(), preload: None }) };
    let node_dir = Path::new(&node).parent().unwrap().display().to_string();
    let inh = vec![("PATH".to_string(), format!("{node_dir}:/usr/bin:/bin")), ("LANG".into(), "C.UTF-8".into())];
    // Unchecked: this run is against a proxy build that serves /v1/messages (L1-WP12).
    let l = prepare_launch_unchecked(&homes, "claude", &inst, AGENTS_LOCK_JSON, inh.into_iter(), Some(Route { grant: &g, model })).unwrap();
    let key = start_session(l).unwrap_or_else(|e| panic!("start: {} / {}", e.reason, e.stderr_tail));
    let s = session(&key).unwrap();
    let pid = s.pid();
    let s2 = s.clone();
    let turn = std::thread::spawn(move || s2.prompt(vec![json!({"type": "text", "text": "Reply with the single word: hello"})]));
    let t0 = std::time::Instant::now();
    while !turn.is_finished() && t0.elapsed() < std::time::Duration::from_secs(45) {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if !turn.is_finished() {
        s.cancel().unwrap();
    }
    let result = turn.join().unwrap();
    let log = std::fs::read_to_string(crate::provider_usage_log::log_path(&pdir)).unwrap_or_default();
    let mine: Vec<&str> = log.lines().filter(|l| l.contains("\"session\":\"ag:claude:")).collect();
    println!("turn: {result:?} after {:?}", t0.elapsed());
    println!("usage records under ag:claude: {}", mine.len());
    fn find<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
        match v {
            Value::Object(m) => m.get(k).or_else(|| m.values().find_map(|x| find(x, k))),
            _ => None,
        }
    }
    for r in &mine {
        let v: Value = serde_json::from_str(r).unwrap();
        let f = |k: &str| find(&v, k).cloned().unwrap_or(Value::Null);
        println!("  kind={} provider={} model={} session={} outcome={}", f("kind"), f("provider"), f("model"), f("session"), f("outcome"));
    }
    let events = s.events(0, std::time::Duration::ZERO).0;
    println!("event kinds: {:?}", events.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>());
    drop(s);
    assert!(!mine.is_empty(), "the agent's model calls reached the proxy under its label");
    assert!(!log.contains(g.bearer.expose()), "the route token is not in the log");
    // Removal: sessions closed (process group gone), routes revoked, home deleted.
    assert!(crate::hermes::agent_auth::remove_at(&homes, Some(&proxy), "claude").unwrap());
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(session(&key).is_none());
    #[cfg(unix)]
    assert_ne!(unsafe { libc::killpg(pid as libc::pid_t, 0) }, 0, "no process left in the agent's group");
    assert!(proxy.route_for(g.bearer.expose()).is_none(), "route revoked");
    assert!(!homes.home(&id).exists());
}

// Review findings on 4c98589a (Codex static review).

#[test]
fn a_routed_launch_is_refused_until_the_proxy_serves_the_agents_path() {
    let rig = Rig::new("acp-served");
    let fx = Fx::new();
    // Codex's /v1/responses is served since L1-WP10: its routed launch goes through.
    let codex = AgentId::parse("codex").unwrap();
    let gc = mint_agent_route(&rig.proxy, &codex, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    assert!(prepare_launch(&fx.homes(), "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &gc, model: "gpt-known" })).is_ok());
    // Claude's /v1/messages (L1-WP12) is not served yet: refused, nothing written.
    let (id, path) = ("claude", "/v1/messages");
    let agent = AgentId::parse(id).unwrap();
    let g = mint_agent_route(&rig.proxy, &agent, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let e = prepare_launch(&fx.homes(), id, &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains(path) && e.contains("does not serve"), "{id}: {e}");
    assert!(all_files(&fx.homes().home(&agent)).is_empty(), "{id}: nothing written for a refused route");
    // Its own sign-in (no route) still launches.
    assert!(prepare_launch(&fx.homes(), id, &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).is_ok());
}

#[cfg(unix)]
#[test]
fn the_route_config_write_never_follows_a_link_it_finds_at_any_step() {
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("claude").unwrap();
    let home = homes.ensure_home(&id).unwrap();
    let outside = fx.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // A link to a folder where a config folder should be: refused, nothing written outside.
    std::os::unix::fs::symlink(&outside, home.join(".claude")).unwrap();
    assert!(homes.write_in_home(&id, &[".claude"], "settings.json", b"{}").is_err());
    assert!(homes.read_in_home(&id, &[".claude"], "settings.json").is_err());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    // A link at the file itself: read and write both refuse it, and its target is untouched.
    std::fs::remove_file(home.join(".claude")).unwrap();
    std::fs::create_dir(home.join(".claude")).unwrap();
    let victim = outside.join("victim.json");
    std::fs::write(&victim, b"keep").unwrap();
    let target = home.join(".claude/settings.json");
    std::os::unix::fs::symlink(&victim, &target).unwrap();
    assert!(homes.read_in_home(&id, &[".claude"], "settings.json").is_err());
    assert!(homes.write_in_home(&id, &[".claude"], "settings.json", b"{}").is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep", "the link's target is untouched");
    // A hard link to a file outside the home: refused, never truncated.
    std::fs::remove_file(&target).unwrap();
    std::fs::hard_link(&victim, &target).unwrap();
    assert!(homes.write_in_home(&id, &[".claude"], "settings.json", b"{}").is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep", "the hard link's other name is untouched");
    std::fs::remove_file(&target).unwrap();
    homes.write_in_home(&id, &[".claude"], "settings.json", b"{\"a\":1}").unwrap();
    let m = std::fs::symlink_metadata(&target).unwrap();
    assert!(m.is_file(), "a regular file Core wrote");
    assert_eq!(homes.read_in_home(&id, &[".claude"], "settings.json").unwrap().as_deref(), Some("{\"a\":1}"));
    use std::os::unix::fs::PermissionsExt as _;
    assert_eq!(m.permissions().mode() & 0o777, 0o600);
    // A FIFO where the file should be is refused without blocking.
    let fifo = home.join(".claude/fifo.json");
    let c = std::ffi::CString::new(fifo.display().to_string()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(homes.read_in_home(&id, &[".claude"], "fifo.json").is_err());
    assert_eq!(homes.read_in_home(&id, &[".claude"], "missing.json").unwrap(), None);
}

#[cfg(unix)]
#[test]
fn sign_out_during_a_start_stops_the_starting_agent_and_publishes_nothing() {
    test_gateway();
    // An agent that never answers initialize: sign-out must not wait out the init timeout, must
    // stop its process group before returning, and the start must not publish a session after it.
    let fx = Fx::new();
    let homes = fx.homes();
    let pidf = fx.0.join("pid");
    let script = fx.0.join("slow-agent.sh");
    let inst = native_script(&script, &format!("echo $$ > {}\nexec sleep 300\n", pidf.display()));
    let l = prepare_launch(&homes, "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let starter = std::thread::spawn(move || start_session(l));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::read_to_string(&pidf).map(|s| s.trim().is_empty()).unwrap_or(true) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let pid: i32 = std::fs::read_to_string(&pidf).unwrap().trim().parse().unwrap();
    let t = std::time::Instant::now();
    assert_eq!(close_agent_sessions("goose"), 0, "no live session yet");
    assert!(t.elapsed() < std::time::Duration::from_secs(60), "did not wait out initialize (90 s)");
    let gone = |p: i32| unsafe { libc::kill(p, 0) } != 0;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !gone(pid) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(gone(pid), "the starting agent is stopped when sign-out returns");
    let e = starter.join().unwrap().unwrap_err();
    assert!(e.reason.contains("while starting"), "{}", e.reason);
    assert!(live().map(|m| lock(m).keys().all(|k| !k.starts_with("goose:"))).unwrap_or(true));
}

// L1-WP04: the session works in its own worktree inside the member's workspace (or in the
// workspace folder itself), never in the agent's home; HOME stays the agent's home.

/// A git workspace with one commit, outside Core's app data folder.
fn workspace_repo(name: &str) -> (Fx, PathBuf) {
    let t = Fx::new();
    let ws = t.0.join(name);
    std::fs::create_dir_all(&ws).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&ws)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(ws.join("README.md"), "hi\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "first"]);
    (t, ws)
}

fn env_of<'a>(l: &'a Launch, k: &str) -> Option<&'a str> {
    l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

#[test]
fn a_session_works_in_its_worktree_and_keeps_its_home() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let l = prepare_launch(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let home = homes.home(&AgentId::parse("codex").unwrap());
    assert_eq!(l.cwd, home, "prepare_launch alone still starts in the home");
    let (l, placed) = place_launch(&homes, l, &ws, true).unwrap();
    let WorkDir::Worktree(wt) = &placed.work else { panic!("no worktree: {:?}", placed.work) };
    assert_eq!(l.cwd, wt.path, "the session's folder is its worktree");
    assert!(wt.path.starts_with(ws.join(".citrate").join("worktrees")));
    assert!(wt.branch.starts_with("agent/codex/"), "{}", wt.branch);
    assert!(!l.cwd.starts_with(&fx.0), "never inside Core's app data");
    assert_eq!(env_of(&l, "HOME"), Some(home.to_str().unwrap()), "HOME stays the agent's home");
    placed.close();
}

#[test]
fn without_a_worktree_the_session_works_in_the_workspace_folder() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let l = prepare_launch(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let (l, placed) = place_launch(&homes, l, &ws, false).unwrap();
    assert!(matches!(placed.work, WorkDir::Folder { .. }), "{:?}", placed.work);
    assert_eq!(l.cwd, ws.canonicalize().unwrap());
    assert!(!ws.join(".citrate").exists(), "no worktree made");
}

#[test]
fn a_workspace_overlapping_cores_app_data_is_refused() {
    let fx = Fx::new();
    let homes = fx.homes();
    let codex = AgentId::parse("codex").unwrap();
    homes.ensure_home(&codex).unwrap();
    for ws in [fx.0.clone(), homes.home(&codex), fx.0.parent().unwrap().to_path_buf()] {
        let l = prepare_launch(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
        let e = place_launch(&homes, l, &ws, true).err().unwrap_or_else(|| panic!("{} accepted", ws.display()));
        assert!(e.contains("Core's data folder"), "{e}");
    }
}

#[test]
fn a_failed_start_removes_its_clean_worktree() {
    test_gateway();
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let script = fx.0.join("exits.sh");
    let inst = native_script(&script, "exit 0\n");
    let l = prepare_launch(&homes, "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert!(open_session(&homes, l, &ws, true).is_err(), "an agent that exits is not a session");
    let left: Vec<_> = std::fs::read_dir(ws.join(".citrate").join("worktrees")).unwrap().flatten().map(|e| e.path()).collect();
    assert!(left.is_empty(), "left {left:?}");
}

#[test]
fn ending_a_session_closes_its_worktree() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let l = prepare_launch(&homes, "codex", &installed(&fx.0), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let (l, placed) = place_launch(&homes, l, &ws, true).unwrap();
    let key = format!("codex:test-{}", N.fetch_add(1, Ordering::SeqCst));
    lock(&*WORK).insert(key.clone(), placed);
    assert_eq!(end_session(&key), Some(Ok(Some(Closed::Removed))));
    assert!(!l.cwd.exists(), "the clean worktree is gone");
    assert_eq!(end_session(&key), None, "ended once");
}

// L1-WP16a part 2: every ACP session gets the Core MCP gateway as its one MCP server, with a bearer
// of its own that is revoked on every way the session closes. The agent is the acp-host's own
// test agent (crates/citrate-acp-host/tests/support/test_agent.rs), a real ACP peer.

/// The app's gateway for these tests: the node core over the gateway tests' `Probe`, node tools on.
fn test_gateway() {
    use crate::lanes::l1::mcp_gateway::tests::Probe;
    let core = Arc::new(crate::node_mcp_protocol::McpCore::new(
        Arc::new(Probe::default()),
        Arc::new(crate::node_mcp_approvals::ApprovalInbox::new()),
    ));
    crate::lanes::l1::gateway_sessions::install(core, Arc::new(|| true));
}

/// The acp-host test agent next to this test binary (`cargo test --workspace` builds it; a
/// package-only run builds it here once).
fn acp_test_agent() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let profile_dir = exe.parent().and_then(Path::parent).unwrap().to_path_buf();
        let bin = profile_dir.join("acp-test-agent");
        if !bin.exists() {
            let mut cmd = std::process::Command::new(env!("CARGO"));
            cmd.args(["build", "--locked", "-p", "citrate-acp-host", "--bin", "acp-test-agent"]);
            if profile_dir.ends_with("release") {
                cmd.arg("--release");
            }
            assert!(cmd.status().unwrap().success(), "build the acp-host test agent");
        }
        bin
    })
    .clone()
}

fn test_agent_launch(id: &str, cwd: &Path, env: Vec<(String, String)>) -> Launch {
    let bin = acp_test_agent();
    Launch {
        spec: AgentSpec {
            id: id.into(),
            command: bin.clone(),
            args: vec![],
            pinned_file: bin.clone(),
            sha256: {
                static SHA: OnceLock<[u8; 32]> = OnceLock::new();
                *SHA.get_or_init(|| citrate_acp_host::registry::sha256_file(&bin).unwrap())
            },
            // The test agent is a native binary (#1055: no interpreter).
            runtime: None,
        },
        env,
        cwd: cwd.to_path_buf(),
    }
}

/// Starts a test agent that writes the `session/new` it received to a file; answers the session
/// key (or the failure) and what the agent received.
fn start_seen(id: &str, extra: &[(&str, &str)]) -> (Result<String, Box<StartFailure>>, Value, Fx) {
    let fx = Fx::new();
    let seen = fx.0.join("seen.json");
    let mut env = vec![("ACP_TEST_AGENT_SEEN".to_string(), seen.display().to_string())];
    env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let r = start_session(test_agent_launch(id, &fx.0, env));
    let got = std::fs::read_to_string(&seen).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    (r, got, fx)
}

/// The one server's URL and bearer in what the agent received.
fn url_and_bearer(seen: &Value) -> (String, String) {
    let s = &seen["mcpServers"][0];
    let bearer = s["headers"][0]["value"].as_str().and_then(|v| v.strip_prefix("Bearer ")).unwrap().to_string();
    (s["url"].as_str().unwrap().to_string(), bearer)
}

/// `tools/list` over the real loopback socket: the status line and the body.
fn gateway_post(url: &str, bearer: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let hostport = url.strip_prefix("http://").and_then(|r| r.strip_suffix("/mcp")).unwrap();
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
    let mut s = std::net::TcpStream::connect(hostport).unwrap();
    let req = format!("POST /mcp HTTP/1.1\r\nHost: {hostport}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{msg}", msg.len());
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, out)
}

fn has_gateway_bearer(s: &str) -> bool {
    s.match_indices("cgw_").any(|(i, _)| s[i + 4..].bytes().next().is_some_and(|b| b.is_ascii_hexdigit()))
}

#[test]
fn session_new_lists_exactly_one_server_citrate() {
    test_gateway();
    let (r, seen, _fx) = start_seen("acpgw-one", &[]);
    let key = r.unwrap_or_else(|e| panic!("start: {} / {}", e.reason, e.stderr_tail));
    let servers = seen["mcpServers"].as_array().expect("mcpServers");
    assert_eq!(servers.len(), 1, "exactly one server: {servers:?}");
    let s = &servers[0];
    assert_eq!(s["type"], "http");
    assert_eq!(s["name"], "citrate");
    let (url, bearer) = url_and_bearer(&seen);
    let port: u16 = url.strip_prefix("http://127.0.0.1:").and_then(|r| r.strip_suffix("/mcp")).and_then(|p| p.parse().ok()).unwrap_or_else(|| panic!("{url}"));
    assert_ne!(port, crate::node_mcp_http::DEFAULT_PORT, "never the node MCP port");
    assert_eq!(s["headers"].as_array().map(Vec::len), Some(1));
    assert_eq!(s["headers"][0]["name"], "Authorization");
    assert!(bearer.starts_with("cgw_") && bearer.len() == 68, "a gateway bearer");
    // The bearer is live on the gateway, and it lists the node read tools.
    let (status, body) = gateway_post(&url, &bearer);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("node__node_status"), "{body}");
    // What the agent reports back to Core shows no bearer.
    let sess = session(&key).expect("live");
    assert_eq!(sess.prompt(vec![json!({"type": "text", "text": "report"})]).unwrap(), "end_turn");
    let evs = serde_json::to_string(&sess.events(0, Duration::ZERO).0).unwrap();
    assert!(evs.contains("citrate") && !has_gateway_bearer(&evs), "{evs}");
    drop(sess);
    end_session(&key);
}

#[test]
fn bearer_revoked_on_session_close() {
    test_gateway();
    // end_session.
    let (r, seen, _a) = start_seen("acpgw-end", &[]);
    let key = r.unwrap_or_else(|e| panic!("start: {}", e.reason));
    let (url, bearer) = url_and_bearer(&seen);
    assert_eq!(gateway_post(&url, &bearer).0, 200);
    end_session(&key);
    assert_eq!(gateway_post(&url, &bearer).0, 401, "revoked when the session ends");
    // Sign-out and removal (close_agent): every session of the agent.
    let mut live = vec![];
    let mut keep = vec![];
    for sid in ["s-a", "s-b"] {
        let (r, seen, fx) = start_seen("acpgw-signout", &[("ACP_TEST_AGENT_SESSION_ID", sid)]);
        r.unwrap_or_else(|e| panic!("start: {}", e.reason));
        live.push(url_and_bearer(&seen));
        keep.push(fx);
    }
    for (url, bearer) in &live {
        assert_eq!(gateway_post(url, bearer).0, 200, "each session has its own live bearer");
    }
    assert_eq!(close_agent_sessions("acpgw-signout"), 2);
    for (url, bearer) in &live {
        assert_eq!(gateway_post(url, bearer).0, 401, "revoked at sign-out");
    }
    // A start that fails at session/new: its bearer never outlives the failure.
    let (r, seen, _c) = start_seen("acpgw-fail", &[("ACP_TEST_AGENT_NEW_ERROR", "echo")]);
    let e = r.expect_err("refused");
    assert!(e.reason.contains("session/new failed") && !has_gateway_bearer(&e.reason), "{}", e.reason);
    let (url, bearer) = url_and_bearer(&seen);
    assert_eq!(gateway_post(&url, &bearer).0, 401, "revoked when the start fails");
}

// L1-WP13b part 1: the interpreter is pinned. The installed runtime must be the one the lock row
// names: none for a native row, the named runtime for a Node row; a mismatch is refused.

#[test]
fn the_installed_runtime_must_be_the_one_the_lock_row_names() {
    let fx = Fx::new();
    let homes = fx.homes();
    let prep = |id: &str, inst: &Installed| prepare_launch(&homes, id, inst, AGENTS_LOCK_JSON, inherited().into_iter(), None);
    let node = installed(&fx.0);
    prep("claude", &node).expect("a Node agent on the pinned node runtime");
    let e = prep("claude", &Installed { runtime: None, ..node.clone() }).unwrap_err();
    assert!(e.contains("node") && e.contains("none is installed"), "{e}");
    let mut other = node.clone();
    other.runtime.as_mut().unwrap().id = "deno".into();
    let e = prep("claude", &other).unwrap_err();
    assert!(e.contains("deno") && e.contains("node"), "{e}");
    // #1055 review P2-5: the runtime's hash must be the lock's pin for this platform.
    let mut unpinned = node.clone();
    unpinned.runtime.as_mut().unwrap().sha256 = [7u8; 32];
    let e = prep("claude", &unpinned).unwrap_err();
    assert!(e.contains(&hex::encode([7u8; 32])) && e.contains(&hex::encode(lock_node_sha256())), "{e}");
    let e = prep("goose", &node).unwrap_err();
    assert!(e.contains("native"), "{e}");
    let bin = native_script(&fx.0.join("goose-bin"), "exit 0\n");
    prep("goose", &bin).expect("a native agent runs its own binary");
}

#[test]
fn a_spawn_with_an_unpinned_interpreter_is_refused() {
    let fx = Fx::new();
    let script = fx.0.join("entry.sh");
    let marker = fx.0.join("ran");
    std::fs::write(&script, format!("touch {}\n", marker.display())).unwrap();
    let spec = AgentSpec { id: "codex".into(), command: PathBuf::from("/bin/sh"), args: vec![script.display().to_string()], pinned_file: script.clone(), sha256: citrate_acp_host::registry::sha256_file(&script).unwrap(), runtime: None };
    let e = tauri::async_runtime::block_on(async { citrate_acp_host::process::launch(&spec, &[], &fx.0, &host_config().scan).map(|_| ()) }).unwrap_err();
    assert!(e.contains("no pinned runtime"), "{e}");
    assert!(!marker.exists(), "nothing ran");
}
