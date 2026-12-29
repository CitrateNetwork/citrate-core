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
        unseal_tree(&self.0);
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

/// `id` installed in the fixture's sealed install folder (see `install_agent`, WP13b).
fn installed(fx: &Fx, id: &str) -> Installed {
    install_agent(fx, id, b"// pinned entry\n")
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
    let l = prepare_launch(&homes, "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let home = homes.home(&AgentId::parse("claude").unwrap());
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    for k in ["HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "TMPDIR", "CLAUDE_CONFIG_DIR"] {
        let v = get(k).unwrap_or_else(|| panic!("{k} set"));
        assert!(Path::new(&v).starts_with(&home), "{k}={v} inside the agent's home");
    }
    // The inherited PATH, behind Core's Node (claude is a Node agent; fix round P1-2).
    let node_bin = layout(&fx).runtime_dir("node", "22.23.5").unwrap().join("bin");
    assert_eq!(get("PATH"), Some(format!("{}:/usr/bin:/bin", node_bin.display())));
    for k in ["ANTHROPIC_API_KEY", "SOME_TOOL", "SSH_AUTH_SOCK", ROUTE_TOKEN_ENV] {
        assert!(get(k).is_none(), "{k} never reaches the agent");
    }
    assert_eq!(l.spec.id, "claude");
    assert_eq!(l.cwd, home, "until the workspace grant (WP21) the session runs in the agent's home");
}

#[test]
fn spawned_env_is_exactly_the_prepared_env() {
    let fx = Fx::new();
    let homes = fx.homes();
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let out = fx.0.join("env.txt");
    let script = fx.0.join("env.sh");
    std::fs::write(&script, format!("#!/bin/sh\n/usr/bin/env > {}\n", out.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let spec = AgentSpec { id: "codex".into(), command: script.clone(), args: vec![], pinned_file: script.clone(), sha256: citrate_acp_host::registry::sha256_file(&script).unwrap(), runtime: None };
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
    let l = prepare_launch_unchecked(&homes, "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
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
    prepare_launch_unchecked(&homes, "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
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
    prepare_launch_unchecked(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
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
    let e = prepare_launch_unchecked(&homes, "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains("refused"), "{e}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing written outside the home");
    std::fs::remove_file(home.join(".claude")).unwrap();
    std::fs::create_dir(home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(outside.join("victim.json"), home.join(".claude/settings.json")).unwrap();
    assert!(prepare_launch_unchecked(&homes, "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).is_err());
    assert!(!outside.join("victim.json").exists());
}

#[test]
fn an_agent_without_proxy_wiring_refuses_a_route() {
    let rig = Rig::new("acp-noroute");
    let fx = Fx::new();
    let id = AgentId::parse("gemini").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let e = prepare_launch(&fx.homes(), "gemini", &installed(&fx, "gemini"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains("no proxy wiring"), "{e}");
    assert!(prepare_launch(&fx.homes(), "nope", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).is_err());
}

#[test]
fn lock_launch_args_and_env_follow_the_installed_entry() {
    let fx = Fx::new();
    let l = prepare_launch(&fx.homes(), "gemini", &installed(&fx, "gemini"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert_eq!(l.spec.args.last().map(String::as_str), Some("--acp"));
    assert_eq!(l.spec.args[0], "--require", "Core's preload first (fix round P1-2)");
    assert!(l.spec.args[2].ends_with("bundle/gemini.js"), "the lock's entry script");
    let m = prepare_launch(&fx.homes(), "muse", &installed(&fx, "muse"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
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
    let l = prepare_launch_unchecked(&fx.homes(), "claude", &installed(&fx, "claude"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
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
/// `ACP_LIVE_NODE` = the official Node v22.23.5 `bin/node` (its hash must be the lock's pin),
/// `ACP_LIVE_CLAUDE_PKG` = an installed claude-agent-acp package folder (holds `dist/index.js` and
/// its `node_modules`). Both are copied into the fixture's sealed install folder first (WP13b).
#[test]
#[ignore = "needs an installed claude-agent-acp and a proxy serving /v1/messages; run on the build host, #936"]
fn live_claude_agent_through_core_host_and_proxy() {
    test_gateway();
    use crate::provider_fixtures_tests::MemKeyring;
    let node_src = std::env::var("ACP_LIVE_NODE").expect("ACP_LIVE_NODE");
    let pkg = PathBuf::from(std::env::var("ACP_LIVE_CLAUDE_PKG").expect("ACP_LIVE_CLAUDE_PKG"));
    let fx = Fx::new();
    let lay = layout(&fx);
    let row = locked_launch(AGENTS_LOCK_JSON, "claude").unwrap();
    let adir = lay.agent_dir("claude", &row.version).unwrap();
    let st = lay.begin(&adir).unwrap();
    copy_tree(&pkg, st.path());
    st.commit().unwrap();
    let node = install_node_copy(&fx, Path::new(&node_src));
    let pdir = fx.0.join("providers");
    std::fs::create_dir_all(&pdir).unwrap();
    // No vendor key is stored: the proxy must refuse at its key step, after the begin record.
    let proxy = Arc::new(crate::model_proxy::ModelProxy::new(pdir.clone(), Arc::new(MemKeyring::default()), Arc::new(crate::provider_egress::PinnedHttp)));
    crate::model_proxy_http::start(proxy.clone()).unwrap();
    let id = AgentId::parse("claude").unwrap();
    let model = "claude-sonnet-5-5";
    let g = mint_agent_route(&proxy, &id, ProviderId::Vendor(Vendor::Anthropic), model, fx.0.join("route")).unwrap();
    let homes = fx.homes();
    // The entry script and its hash come from the lock (the real 0.113.0 package matches it).
    let inst = Installed::FromLock;
    let node_dir = node.parent().unwrap().display().to_string();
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
    assert!(prepare_launch(&fx.homes(), "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &gc, model: "gpt-known" })).is_ok());
    // Claude's /v1/messages is served since L1-WP12 (inventory A-05, 0.6.2): its routed launch
    // goes through as well, and no token is written to its home. The test keeps its name; an
    // agent whose path the proxy does not serve is still refused (check_route_served).
    let (id, path) = ("claude", "/v1/messages");
    let agent = AgentId::parse(id).unwrap();
    let g = mint_agent_route(&rig.proxy, &agent, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    assert_eq!(route_path(id), Some(path));
    let r = prepare_launch(&fx.homes(), id, &installed(&fx, id), AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" }));
    assert!(r.is_ok(), "{id}: {:?}", r.err());
    for (f, text) in all_files(&fx.homes().home(&agent)) {
        assert!(!text.contains(g.bearer.expose()), "{id}: the route token is never written ({})", f.display());
    }
    assert!(check_route_served("nobody").is_err());
    // Its own sign-in (no route) still launches.
    assert!(prepare_launch(&fx.homes(), id, &installed(&fx, id), AGENTS_LOCK_JSON, inherited().into_iter(), None).is_ok());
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
    let inst = install_agent(&fx, "goose", format!("#!/bin/sh\necho $$ > {}\nexec sleep 300\n", pidf.display()).as_bytes());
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
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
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
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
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
        let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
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
    let inst = install_agent(&fx, "goose", b"#!/bin/sh\nexit 0\n");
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
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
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

/// The acp-host test agent. With the classic layout it sits next to this test binary's `deps`
/// folder (`cargo test --workspace` builds it there). Otherwise (a package-only run, or a cargo
/// whose build-dir layout puts this test binary elsewhere) it is built once, and its path is the
/// one cargo reports for it in its JSON build messages, so no folder layout is assumed.
fn acp_test_agent() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let next_to_deps = exe.parent().and_then(Path::parent).map(|p| p.join("acp-test-agent"));
        if let Some(bin) = next_to_deps.filter(|b| b.is_file()) {
            return bin;
        }
        let mut cmd = std::process::Command::new(env!("CARGO"));
        cmd.args([
            "build",
            "--locked",
            "--message-format=json",
            "-p",
            "citrate-acp-host",
            "--bin",
            "acp-test-agent",
        ]);
        // The test agent is built in the same profile kind as this test binary.
        if !cfg!(debug_assertions) {
            cmd.arg("--release");
        }
        cmd.stderr(std::process::Stdio::inherit());
        let out = cmd.output().expect("run cargo build for the acp-host test agent");
        assert!(out.status.success(), "build the acp-host test agent");
        let bin = acp_test_agent_in_build_output(&String::from_utf8_lossy(&out.stdout))
            .expect("cargo names the acp-test-agent executable it built");
        assert!(bin.is_file(), "the acp-test-agent cargo reports exists: {}", bin.display());
        bin
    })
    .clone()
}

/// The `acp-test-agent` executable named in cargo's `--message-format=json` output, if any.
fn acp_test_agent_in_build_output(stdout: &str) -> Option<PathBuf> {
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "acp-test-agent")
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .next_back()
}

/// The test agent is found where cargo says it wrote it, whatever the target or build-dir layout:
/// cargo 1.100 puts a unit-test binary under `<profile>/build/<pkg>/<hash>/out/`, so a path two
/// folders up from the test binary is not the profile folder there.
#[test]
fn the_acp_test_agent_is_the_executable_cargo_reports_for_it() {
    let out = [
        r#"{"reason":"compiler-artifact","target":{"name":"citrate_acp_host","kind":["lib"]},"executable":null}"#,
        r#"{"reason":"build-script-executed","package_id":"x"}"#,
        r#"{"reason":"compiler-artifact","target":{"name":"other-bin","kind":["bin"]},"executable":"/t/debug/other-bin"}"#,
        r#"{"reason":"compiler-artifact","target":{"name":"acp-test-agent","kind":["bin"]},"executable":"/t/debug/acp-test-agent"}"#,
        r#"{"reason":"build-finished","success":true}"#,
    ]
    .join("\n");
    assert_eq!(
        acp_test_agent_in_build_output(&out),
        Some(PathBuf::from("/t/debug/acp-test-agent"))
    );
}

#[test]
fn no_acp_test_agent_is_claimed_when_cargo_reports_none() {
    let out = [
        "not json",
        r#"{"reason":"compiler-artifact","target":{"name":"acp-test-agent","kind":["bin"]},"executable":null}"#,
        r#"{"reason":"compiler-artifact","target":{"name":"other-bin","kind":["bin"]},"executable":"/t/debug/other-bin"}"#,
        r#"{"reason":"build-finished","success":false}"#,
    ]
    .join("\n");
    assert_eq!(acp_test_agent_in_build_output(&out), None);
    assert_eq!(acp_test_agent_in_build_output(""), None);
}

/// A launch of the acp-host test agent as agent `id`, the way prepare_launch makes one (#1089): the
/// binary is copied into Core's sealed install folder under `root`, and the session runs in
/// `root/work`, outside the install folder and the agent's home.
fn test_agent_launch(id: &str, root: &Path, env: Vec<(String, String)>) -> Launch {
    let src = acp_test_agent();
    let layout = InstallLayout::new(root);
    let agent_dir = layout.agent_dir(id, "0.0.0-test").unwrap();
    let bin = agent_dir.join("acp-test-agent");
    if !bin.exists() {
        let st = layout.begin(&agent_dir).unwrap();
        std::fs::copy(&src, st.path().join("acp-test-agent")).unwrap();
        st.commit().unwrap();
    }
    let home = root.join("home");
    let cwd = root.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    Launch {
        spec: AgentSpec {
            id: id.into(),
            command: bin.clone(),
            args: vec![],
            pinned_file: bin.clone(),
            sha256: sha256_file(&bin).unwrap(),
            // The test agent is a native binary (#1055: no interpreter).
            runtime: None,
        },
        env,
        cwd,
        confine: Confine { layout, agent_dir, runtime_dir: None, home, bundled: false, extra: vec![] },
        chat_tools: None,

        acp_mode: None,
        notice: None,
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

// The kill switch's ACP half (hic_stop_all, reviewer-J2's nb on core #1503): every live ACP
// session of every agent ends and its gateway bearer is revoked. Scoped to this test's agents
// with the same code path (`stop_agent_sessions_where`), since tests share the registry.
#[test]
fn stop_all_ends_every_agents_sessions_and_revokes_their_bearers() {
    test_gateway();
    let mut live = vec![];
    let mut keep = vec![];
    for (agent, sid) in [("acpgw-stopall-a", "s-1"), ("acpgw-stopall-b", "s-2"), ("acpgw-stopall-b", "s-3")] {
        let (r, seen, fx) = start_seen(agent, &[("ACP_TEST_AGENT_SESSION_ID", sid)]);
        r.unwrap_or_else(|e| panic!("start: {}", e.reason));
        live.push(url_and_bearer(&seen));
        keep.push(fx);
    }
    for (url, bearer) in &live {
        assert_eq!(gateway_post(url, bearer).0, 200);
    }
    let stopped = stop_agent_sessions_where(|a| a.starts_with("acpgw-stopall-"));
    let counts: Vec<(String, usize)> = stopped.iter().map(|(a, k)| (a.clone(), k.len())).collect();
    assert_eq!(counts, vec![("acpgw-stopall-a".to_string(), 1), ("acpgw-stopall-b".to_string(), 2)]);
    // Each answer names the session keys it stopped (<agent>:<session>), for L2 to mark X.
    for (a, keys) in &stopped {
        assert!(keys.iter().all(|k| k.starts_with(&format!("{a}:"))), "{a}: {keys:?}");
    }
    for (url, bearer) in &live {
        assert_eq!(gateway_post(url, bearer).0, 401, "revoked by stop all");
    }
    // Nothing of theirs is left, and stop all is a stop, not a ban: the agent can start again.
    assert!(stop_agent_sessions_where(|a| a.starts_with("acpgw-stopall-")).is_empty());
    let (r, seen, _fx) = start_seen("acpgw-stopall-a", &[("ACP_TEST_AGENT_SESSION_ID", "s-4")]);
    let key = r.unwrap_or_else(|e| panic!("restart: {}", e.reason));
    let (url, bearer) = url_and_bearer(&seen);
    assert_eq!(gateway_post(&url, &bearer).0, 200);
    end_session(&key);
}

// L1-WP16a part 2, review of 2c8523d0 (the Codex watcher's P2/P3 notes): a bearer never outlives
// its session, whichever way the session ends, and two sessions never share a key.

#[test]
fn end_session_during_publication_leaves_no_live_bearer() {
    test_gateway();
    let (r, seen, _fx) = start_seen("acpgw-race", &[]);
    let key = r.unwrap_or_else(|e| panic!("start: {}", e.reason));
    let (url, bearer) = url_and_bearer(&seen);
    assert_eq!(gateway_post(&url, &bearer).0, 200);
    // A start publishes its session and keeps its lease under `starting`; end_session must wait
    // for that lock, or it can run between the two and miss the lease.
    let reg = registry().unwrap();
    let held = lock(&reg.starting);
    let done = Arc::new(AtomicBool::new(false));
    let t = {
        let (key, done) = (key.clone(), done.clone());
        std::thread::spawn(move || {
            end_session(&key);
            done.store(true, Ordering::SeqCst);
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    assert!(!done.load(Ordering::SeqCst), "end_session ran while a start held the publication lock");
    drop(held);
    t.join().unwrap();
    assert_eq!(gateway_post(&url, &bearer).0, 401, "revoked once the session ended");
}

#[test]
fn an_agent_that_exits_on_its_own_loses_its_bearer() {
    test_gateway();
    let (r, seen, _fx) = start_seen("acpgw-exit", &[]);
    let key = r.unwrap_or_else(|e| panic!("start: {}", e.reason));
    let (url, bearer) = url_and_bearer(&seen);
    assert_eq!(gateway_post(&url, &bearer).0, 200);
    let sess = session(&key).expect("live");
    // The test agent exits mid-turn on "exit"; nobody calls end_session.
    let _ = sess.prompt(vec![json!({"type": "text", "text": "exit"})]);
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while gateway_post(&url, &bearer).0 != 401 && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(gateway_post(&url, &bearer).0, 401, "revoked when the agent's process exited");
    drop(sess);
    end_session(&key);
}

#[test]
fn two_sessions_whose_ids_redact_alike_never_share_a_key() {
    test_gateway();
    // Both ids show as the same text once the host redacts a cgw_ run in them.
    let (r1, seen1, _a) = start_seen("acpgw-dup", &[("ACP_TEST_AGENT_SESSION_ID", "s-cgw_aa")]);
    let k1 = r1.unwrap_or_else(|e| panic!("start: {}", e.reason));
    let (url, b1) = url_and_bearer(&seen1);
    let (r2, seen2, _b) = start_seen("acpgw-dup", &[("ACP_TEST_AGENT_SESSION_ID", "s-cgw_bb")]);
    let e = r2.expect_err("a second session under the same key is refused");
    assert!(e.reason.contains("already"), "{}", e.reason);
    let (_, b2) = url_and_bearer(&seen2);
    assert_eq!(gateway_post(&url, &b1).0, 200, "the first session keeps its bearer");
    assert_eq!(gateway_post(&url, &b2).0, 401, "the refused start's bearer is revoked");
    assert!(session(&k1).is_some(), "the first session is still the one under its key");
    end_session(&k1);
}

// Issue #1018: closing a session's worktree is reported, never dropped (kept with its branch and
// reason, or the close error), and Core rebuilds its worktree list from the workspace repository.

/// A worktree of `runtime` in `ws`, kept in Core's map under `<runtime>:<key>` as open_session
/// would.
fn placed_worktree(ws: &Path, runtime: &str, key: &str) -> citrate_acp_host::worktree::Worktree {
    let mgr = WorktreeManager::open(ws).unwrap();
    let work = mgr.create(runtime, &new_worktree_id()).unwrap();
    let WorkDir::Worktree(wt) = work.clone() else { panic!("no worktree: {work:?}") };
    lock(&*WORK).insert(format!("{runtime}:{key}"), Placed { work, mgr });
    wt
}

#[test]
fn close_agent_reports_kept_removed_and_failed_worktrees() {
    let (_w, ws) = workspace_repo("ws");
    let (_w2, other) = workspace_repo("other");
    let dirty = placed_worktree(&ws, "wtreport", "k1");
    std::fs::write(dirty.path.join("notes.txt"), "work\n").unwrap();
    let clean = placed_worktree(&ws, "wtreport", "k2");
    // A worktree closed by another workspace's manager: the close fails.
    let mgr = WorktreeManager::open(&other).unwrap();
    let wrong = WorktreeManager::open(&ws).unwrap().create("wtreport", &new_worktree_id()).unwrap();
    lock(&*WORK).insert("wtreport:k3".into(), Placed { work: wrong, mgr });
    let (stopped, _closing) = close_agent("wtreport");
    assert_eq!(stopped.sessions, 0, "no live session, three worktrees");
    let mut got = stopped.worktrees.clone();
    got.sort_by(|a, b| a.session.cmp(&b.session));
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].session, "wtreport:k1");
    assert_eq!(
        got[0].outcome,
        WorktreeOutcome::Kept {
            branch: dirty.branch.clone(),
            path: dirty.path.display().to_string(),
            reason: "the worktree has uncommitted changes".into(),
        }
    );
    assert_eq!(got[1], WorktreeClose { session: "wtreport:k2".into(), outcome: WorktreeOutcome::Removed });
    assert!(!clean.path.exists());
    let WorktreeOutcome::Failed { error } = &got[2].outcome else { panic!("{:?}", got[2]) };
    assert!(error.contains("not a worktree of this workspace"), "{error}");
    // The report is what a UI shows: camelCase, tagged by kind.
    let v = serde_json::to_value(&got[0]).unwrap();
    assert_eq!(v["outcome"]["kind"], "kept");
    assert_eq!(v["outcome"]["branch"], json!(dirty.branch));
}

#[test]
fn sign_out_answers_the_worktrees_it_closed() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let dirty = placed_worktree(&ws, "muse", "s1");
    std::fs::write(dirty.path.join("notes.txt"), "work\n").unwrap();
    let st = crate::hermes::agent_auth::sign_out_at(&homes, None, "muse").unwrap();
    assert_eq!(st.worktrees.len(), 1, "{:?}", st.worktrees);
    assert!(matches!(&st.worktrees[0].outcome, WorktreeOutcome::Kept { branch, .. } if *branch == dirty.branch));
    assert_eq!(serde_json::to_value(&st).unwrap()["worktrees"][0]["outcome"]["kind"], "kept");
    // Nothing closed: the field is left out, so the answer is what it was before.
    let st = crate::hermes::agent_auth::sign_out_at(&homes, None, "muse").unwrap();
    assert!(st.worktrees.is_empty());
    assert!(serde_json::to_value(&st).unwrap().get("worktrees").is_none());
    // Removal answers its list too.
    let kept = placed_worktree(&ws, "grok", "s1");
    std::fs::write(kept.path.join("notes.txt"), "work\n").unwrap();
    homes.ensure_home(&AgentId::parse("grok").unwrap()).unwrap();
    let (removed, worktrees) = crate::hermes::agent_auth::remove_at_reporting(&homes, None, "grok").unwrap();
    assert!(removed, "the agent's folder is removed");
    assert_eq!(worktrees.len(), 1);
    assert!(matches!(&worktrees[0].outcome, WorktreeOutcome::Kept { .. }));
}

#[test]
fn a_failed_start_says_what_happened_to_its_worktree() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let inst = install_agent(&fx, "goose", b"#!/bin/sh\nexit 0\n");
    let l = prepare_launch(&homes, "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let e = open_session(&homes, l, &ws, true).expect_err("an agent that exits is not a session");
    assert!(e.reason.contains("worktree: removed (it was clean)"), "{}", e.reason);
}

#[test]
fn recover_worktrees_rebuilds_cores_list_from_the_workspace() {
    let (_w, ws) = workspace_repo("ws");
    let mgr = WorktreeManager::open(&ws).unwrap();
    let WorkDir::Worktree(a) = mgr.create("codex", &new_worktree_id()).unwrap() else { panic!() };
    std::fs::write(a.path.join("notes.txt"), "work\n").unwrap();
    let WorkDir::Worktree(b) = mgr.create("codex", &new_worktree_id()).unwrap() else { panic!() };
    let junk = ws.join(".citrate").join("worktrees").join("junk");
    std::fs::create_dir_all(&junk).unwrap();
    drop(mgr);
    // After a restart: nothing in memory, the list comes from git.
    let found = recover_worktrees(&ws).unwrap();
    assert_eq!(found.len(), 3, "{found:?}");
    let mut listed = recovered_worktrees(&ws);
    listed.sort();
    let mut want = vec![a.path.clone(), b.path.clone()];
    want.sort();
    assert_eq!(listed, want);
    // Recovering again does not list them twice.
    recover_worktrees(&ws).unwrap();
    assert_eq!(recovered_worktrees(&ws).len(), 2);
    // A recovered worktree is closed through Core's list, with the same report.
    assert_eq!(close_recovered(&b.path), Some(Ok(Closed::Removed)));
    assert!(matches!(close_recovered(&a.path), Some(Ok(Closed::Kept { .. }))));
    assert_eq!(close_recovered(&a.path), None, "closed once");
    assert!(recovered_worktrees(&ws).is_empty());
    assert!(junk.is_dir(), "an orphan is reported, never touched");
}

// L1-WP13b: a launch runs only files in Core's sealed install folder
// (`<app data>/agent-installs/`), and a Node agent only on Core's pinned Node runtime, whose hash
// is the lock's (`release/agents.lock.json` "runtimes"), checked at spawn.

use citrate_acp_host::install::{node_preload_sha256, InstallLayout, NODE_PRELOAD_JS, NODE_PRELOAD_PATH};
use citrate_acp_host::registry::{host_platform, locked_launch, locked_runtime, sha256_file};

fn layout(fx: &Fx) -> InstallLayout {
    InstallLayout::new(&fx.0)
}

/// Gives the owner write back on a sealed tree so a test can delete it.
fn unseal_tree(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let Ok(m) = std::fs::symlink_metadata(p) else { return };
        if m.file_type().is_symlink() {
            return;
        }
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m.permissions().mode() | 0o700));
        if m.is_dir() {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                unseal_tree(&e.path());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = p;
}

/// Writes Core's runtime folder: `bin/node` (`node_bytes`) and Core's preload, staged and sealed.
fn install_runtime(fx: &Fx, node_bytes: &[u8]) -> PathBuf {
    let lay = layout(fx);
    let rt = locked_runtime(AGENTS_LOCK_JSON, "node", host_platform().expect("a pinned platform")).unwrap();
    let dir = lay.runtime_dir("node", &rt.version).unwrap();
    let node = dir.join(&rt.binary);
    if !node.exists() {
        let st = lay.begin(&dir).unwrap();
        let staged = st.path().join(&rt.binary);
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, node_bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let pre = st.path().join(NODE_PRELOAD_PATH);
        std::fs::create_dir_all(pre.parent().unwrap()).unwrap();
        std::fs::write(&pre, NODE_PRELOAD_JS).unwrap();
        st.commit().unwrap();
    }
    node
}

/// Installs Core's Node runtime folder with a stand-in `bin/node` (not Node: its hash is not the
/// lock's pin, so a spawn through it is refused; prepare_launch never reads the runtime's bytes).
fn install_node_stand_in(fx: &Fx) -> PathBuf {
    install_runtime(fx, b"#!/bin/sh\necho stand-in\n")
}

/// Installs `id` the way the component updater will (WP13), staged and sealed into
/// `<app data>/agent-installs/agents/<id>/<version>/`: a native agent's binary (`body`), or a Node
/// agent's package with `body` at the lock's entry path (plus the runtime folder).
fn install_agent(fx: &Fx, id: &str, body: &[u8]) -> Installed {
    let lay = layout(fx);
    let row = locked_launch(AGENTS_LOCK_JSON, id).unwrap();
    let dir = lay.agent_dir(id, &row.version).unwrap();
    let rel = match &row.entry {
        Some(e) => e.path.clone(),
        None => id.to_string(),
    };
    let file = dir.join(&rel);
    if !file.exists() {
        let st = lay.begin(&dir).unwrap();
        let staged = st.path().join(&rel);
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, body).unwrap();
        #[cfg(unix)]
        if row.entry.is_none() {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        st.commit().unwrap();
    }
    if row.entry.is_some() {
        install_node_stand_in(fx);
        return Installed::FromLock;
    }
    Installed::Native { binary: file.clone(), sha256: sha256_file(&file).unwrap() }
}

/// The lock with `id`'s entry hash replaced (a test package whose entry is not the real one).
fn lock_with_entry_sha(id: &str, sha: [u8; 32]) -> String {
    let mut v: Value = serde_json::from_str(AGENTS_LOCK_JSON).unwrap();
    for a in v["agents"].as_array_mut().unwrap() {
        if a["id"] == id {
            a["entry"]["sha256"] = json!(hex::encode(sha));
        }
    }
    v.to_string()
}

fn native_path(i: &Installed) -> PathBuf {
    match i {
        Installed::Native { binary, .. } => binary.clone(),
        Installed::FromLock | Installed::Bundled { .. } | Installed::BundledNode { .. } => panic!("a native install"),
    }
}

#[test]
fn node_agent_launch_uses_cores_pinned_node_runtime() {
    let fx = Fx::new();
    let inst = install_agent(&fx, "claude", b"// entry\n");
    let l = prepare_launch(&fx.homes(), "claude", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let entry = locked_launch(AGENTS_LOCK_JSON, "claude").unwrap().entry.unwrap();
    let rt = locked_runtime(AGENTS_LOCK_JSON, "node", host_platform().unwrap()).unwrap();
    let node = layout(&fx).runtime_dir("node", &rt.version).unwrap().join("bin/node");
    assert_eq!(l.spec.command, node, "the command is Core's Node, never a caller's choice");
    let pin = l.spec.runtime.as_ref().expect("a Node agent carries the runtime pin");
    assert_eq!(pin.path, node);
    assert_eq!(pin.sha256, rt.sha256, "the lock's pin, not the installed file's own hash");
    let rt_dir = layout(&fx).runtime_dir("node", &rt.version).unwrap();
    let pre = rt_dir.join(NODE_PRELOAD_PATH);
    let entry_path = layout(&fx).agent_dir("claude", "0.113.0").unwrap().join(&entry.path);
    assert_eq!(l.spec.args[..3], ["--require".to_string(), pre.display().to_string(), entry_path.display().to_string()]);
    assert_eq!(l.spec.pinned_file, entry_path);
    assert_eq!(l.spec.sha256, entry.sha256, "the entry hash is the lock's (P2-1)");
    assert_eq!(pin.preload.as_ref().map(|p| (p.path.clone(), p.sha256)), Some((pre, node_preload_sha256())));
    // A native agent runs its own pinned binary with no runtime.
    let g = install_agent(&fx, "goose", b"#!/bin/sh\n");
    let lg = prepare_launch(&fx.homes(), "goose", &g, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert_eq!(lg.spec.command, native_path(&g));
    assert!(lg.spec.runtime.is_none());
    assert!(lg.spec.args.is_empty(), "goose-acp takes no ACP argument: {:?}", lg.spec.args);
    // Without Core's Node runtime installed, a Node agent does not launch.
    let rt_root = layout(&fx).root().join("runtimes");
    unseal_tree(&rt_root);
    std::fs::remove_dir_all(&rt_root).unwrap();
    let e = prepare_launch(&fx.homes(), "claude", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("node"), "{e}");
}

#[test]
fn node_runtime_hash_mismatch_refuses_spawn_in_core() {
    let fx = Fx::new();
    let marker = fx.0.join("ran");
    let body = format!("touch {}\n", marker.display());
    let inst = install_agent(&fx, "gemini", body.as_bytes());
    // The test package's entry passes (its hash is put in the lock), so the runtime is what fails.
    let lock = lock_with_entry_sha("gemini", <sha2::Sha256 as sha2::Digest>::digest(body.as_bytes()).into());
    let l = prepare_launch(&fx.homes(), "gemini", &inst, &lock, inherited().into_iter(), None).unwrap();
    let stand_in = sha256_file(&l.spec.command).unwrap();
    let pinned = l.spec.runtime.as_ref().unwrap().sha256;
    let e = start_session(l).unwrap_err();
    assert!(e.reason.contains(&hex::encode(stand_in)) && e.reason.contains(&hex::encode(pinned)), "{}", e.reason);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!marker.exists(), "nothing was spawned");
}

#[test]
fn pinned_file_inside_agent_home_is_refused() {
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("goose").unwrap();
    let home = homes.ensure_home(&id).unwrap();
    let f = home.join("goose");
    std::fs::write(&f, b"#!/bin/sh\n").unwrap();
    let inst = Installed::Native { binary: f.clone(), sha256: sha256_file(&f).unwrap() };
    let e = prepare_launch(&homes, "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("home"), "{e}");
}

#[test]
fn launch_outside_the_install_root_is_refused() {
    let rig = Rig::new("acp-outside");
    let fx = Fx::new();
    // A Node agent whose package is not installed: its lock entry path is missing, refused
    // before any config is written.
    install_node_stand_in(&fx);
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let e = prepare_launch(&fx.homes(), "codex", &Installed::FromLock, AGENTS_LOCK_JSON, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap_err();
    assert!(e.contains("not installed"), "{e}");
    assert!(all_files(&fx.homes().home(&id)).is_empty(), "refused before any config is written");
    // A native binary loose on disk, even one that hashes right.
    let f = fx.0.join("goose");
    std::fs::write(&f, b"#!/bin/sh\n").unwrap();
    let loose = Installed::Native { binary: f.clone(), sha256: sha256_file(&f).unwrap() };
    let e = prepare_launch(&fx.homes(), "goose", &loose, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("install folder"), "{e}");
    // Another agent's install folder does not vouch for this one either.
    let other = install_agent(&fx, "muse", b"#!/bin/sh\n");
    assert!(prepare_launch(&fx.homes(), "goose", &other, AGENTS_LOCK_JSON, inherited().into_iter(), None).is_err());
    // The install kind must match the lock row.
    assert!(prepare_launch(&fx.homes(), "goose", &Installed::FromLock, AGENTS_LOCK_JSON, inherited().into_iter(), None).is_err());
    assert!(prepare_launch(&fx.homes(), "codex", &other, AGENTS_LOCK_JSON, inherited().into_iter(), None).is_err());
}

#[cfg(unix)]
#[test]
fn start_session_checks_the_install_folder_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let fx = Fx::new();
    let marker = fx.0.join("ran");
    let inst = install_agent(&fx, "goose", format!("#!/bin/sh\ntouch {}\n", marker.display()).as_bytes());
    let l = prepare_launch(&fx.homes(), "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    // Made writable after the launch was prepared: refused at start, before anything runs.
    std::fs::set_permissions(native_path(&inst), std::fs::Permissions::from_mode(0o755)).unwrap();
    let e = start_session(l).unwrap_err();
    assert!(e.reason.contains("writable"), "{}", e.reason);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!marker.exists(), "nothing was spawned");
}

/// Copies a package tree for the live run, keeping links as links (the seal refuses any that leave it).
#[cfg(unix)]
fn copy_tree(from: &Path, to: &Path) {
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let ft = std::fs::symlink_metadata(&src).unwrap().file_type();
        if ft.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src).unwrap(), &dst).unwrap();
        } else if ft.is_dir() {
            std::fs::create_dir(&dst).unwrap();
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

#[cfg(not(unix))]
fn copy_tree(_: &Path, _: &Path) {
    panic!("the live run is Linux-only");
}

/// Installs a real Node binary as Core's runtime for the live run.
fn install_node_copy(fx: &Fx, node: &Path) -> PathBuf {
    install_runtime(fx, &std::fs::read(node).unwrap())
}

// Fix round on #1011 (independent review).

#[test]
fn node_agent_env_runs_the_pinned_node_first_on_path_with_the_global_path_reset() {
    // P1-2: an adapter that starts `node` by name gets Core's Node, and every Node process it
    // starts inherits the preload that drops $HOME/.node_modules and $HOME/.node_libraries.
    let fx = Fx::new();
    let inst = install_agent(&fx, "claude", b"// entry\n");
    let l = prepare_launch(&fx.homes(), "claude", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let get = |k: &str| l.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let rt_dir = l.spec.runtime.as_ref().unwrap().path.parent().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(get("PATH"), Some(format!("{}:/usr/bin:/bin", rt_dir.join("bin").display())));
    assert_eq!(get("NODE_OPTIONS"), Some(format!("--require \"{}\"", rt_dir.join(NODE_PRELOAD_PATH).display())));
    // A native agent's environment is unchanged.
    let g = install_agent(&fx, "goose", b"#!/bin/sh\n");
    let lg = prepare_launch(&fx.homes(), "goose", &g, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    assert!(lg.env.iter().all(|(k, _)| k != "NODE_OPTIONS"));
    assert_eq!(lg.env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.as_str()), Some("/usr/bin:/bin"));
}

#[test]
fn node_variables_from_the_lock_row_are_refused_for_a_node_agent() {
    // P3: NODE_OPTIONS, NODE_PATH and every other NODE_* name would steer the pinned runtime.
    let fx = Fx::new();
    let inst = install_agent(&fx, "claude", b"// entry\n");
    for (k, val) in [("NODE_OPTIONS", "/tmp/x"), ("NODE_PATH", "/tmp/x"), ("node_extra_ca_certs", "/tmp/x"), ("NODE_OPTIONS", "")] {
        let mut v: Value = serde_json::from_str(AGENTS_LOCK_JSON).unwrap();
        for a in v["agents"].as_array_mut().unwrap() {
            if a["id"] == "claude" {
                a["launch"]["env"] = json!({ k: val });
            }
        }
        let e = prepare_launch(&fx.homes(), "claude", &inst, &v.to_string(), inherited().into_iter(), None).unwrap_err();
        assert!(e.contains("NODE_"), "{k}: {e}");
    }
}

#[cfg(unix)]
#[test]
fn the_launch_folder_check_follows_the_current_cwd() {
    // P2-2: a launch moved after prepare_launch (WP04 moves it into a worktree) is checked against
    // where it now runs.
    let fx = Fx::new();
    let inst = install_agent(&fx, "goose", b"#!/bin/sh\n");
    let mut l = prepare_launch(&fx.homes(), "goose", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    l.cwd = native_path(&inst).parent().unwrap().to_path_buf();
    let e = start_session(l).unwrap_err();
    assert!(e.reason.contains("the launch folder"), "{}", e.reason);
}

// L1-WP13b part 1 (#1050), kept: a spawn with an interpreter and no runtime pin is refused.

#[test]
fn a_spawn_with_an_unpinned_interpreter_is_refused() {
    let fx = Fx::new();
    let script = fx.0.join("entry.sh");
    let marker = fx.0.join("ran");
    std::fs::write(&script, format!("touch {}\n", marker.display())).unwrap();
    let spec = AgentSpec { id: "codex".into(), command: PathBuf::from("/bin/sh"), args: vec![script.display().to_string()], pinned_file: script.clone(), sha256: sha256_file(&script).unwrap(), runtime: None };
    let e = tauri::async_runtime::block_on(async { citrate_acp_host::process::launch(&spec, &[], &fx.0, &host_config().scan).map(|_| ()) }).unwrap_err();
    assert!(e.contains("no pinned runtime"), "{e}");
    assert!(!marker.exists(), "nothing ran");
}

// P2-4 from the #1011 review: a workspace that holds the install folder is refused (the install
// folder is inside Core's app data folder, which place_launch refuses to work in).

#[test]
fn a_workspace_holding_the_install_folder_is_refused() {
    let fx = Fx::new();
    let homes = fx.homes();
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let e = place_launch(&homes, l, layout(&fx).root(), false).expect_err("refused");
    assert!(e.contains("Core's data folder"), "{e}");
}

// A worktree that became the launch folder is denied at start, read from the current cwd.

#[test]
fn the_start_check_uses_the_placed_launch_folder() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (_w, ws) = workspace_repo("ws");
    let l = prepare_launch(&homes, "codex", &installed(&fx, "codex"), AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap();
    let (l, placed) = place_launch(&homes, l, &ws, true).unwrap();
    assert!(l.check_confined().is_ok(), "the install folder is outside the worktree");
    let mut moved = l;
    moved.cwd = layout(&fx).root().to_path_buf();
    let e = moved.check_confined().unwrap_err();
    assert!(e.contains("the launch folder"), "{e}");
    placed.close();
}

// L1-WP13b part 1 (#1055) pinned this rule with the installer's report; part 3 keeps it under the
// same name: the lock row decides the runtime, and an installed report of the other kind is refused.

#[test]
fn the_installed_runtime_must_be_the_one_the_lock_row_names() {
    let fx = Fx::new();
    let homes = fx.homes();
    let prep = |id: &str, inst: &Installed| prepare_launch(&homes, id, inst, AGENTS_LOCK_JSON, inherited().into_iter(), None);
    let node = installed(&fx, "claude");
    let l = prep("claude", &node).expect("a Node agent on Core's pinned node runtime");
    assert_eq!(l.spec.runtime.as_ref().map(|r| r.id.as_str()), Some("node"));
    let native = installed(&fx, "goose");
    assert!(prep("goose", &native).expect("a native agent").spec.runtime.is_none());
    let e = prep("claude", &native).unwrap_err();
    assert!(e.contains("runs its locked entry script"), "{e}");
    let e = prep("goose", &Installed::FromLock).unwrap_err();
    assert!(e.contains("native agent needs its installed binary"), "{e}");
}

// ---------------------------------------------------------------------------------------------
// L1-WP09: the bundled Hermes over ACP (`hermes --acp`). Its binary is Core's own externalBin
// (here a file outside the agent's home standing in for it); the launch hashes it, and the host's
// pin check refuses a file swapped after that.
// ---------------------------------------------------------------------------------------------

fn bundled_hermes(fx: &Fx) -> PathBuf {
    let dir = fx.0.join("Core.app-MacOS");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("hermes");
    std::fs::write(&p, b"\x7fELF bundled hermes stand-in\n").unwrap();
    p
}

const HERMES_PROMPT: &str = "You are Hermes, the member's own agent.";

#[test]
fn bundled_hermes_launches_with_acp_its_route_model_and_a_prompt_file_in_its_home() {
    let rig = Rig::new("acp-hermes-route");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("hermes").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let bin = bundled_hermes(&fx);
    let l = prepare_hermes_launch(&homes, &bin, AGENTS_LOCK_JSON, inherited().into_iter(), Route { grant: &g, model: "gpt-known" }, HERMES_PROMPT).unwrap();
    assert_eq!(l.agent_id(), "hermes");
    assert_eq!(l.spec.command, bin, "the bundled binary runs");
    assert_eq!(l.spec.pinned_file, bin, "and is what the pin covers");
    assert_eq!(l.spec.args, vec!["--acp".to_string()], "ACP mode, as its only argument");
    assert!(l.spec.runtime.is_none());
    assert_eq!(l.spec.sha256, citrate_acp_host::registry::sha256_file(&bin).unwrap());
    citrate_acp_host::registry::verify_pin(&l.spec).expect("the host's pin check passes");
    assert_eq!(env_of(&l, ROUTE_MODEL_ENV), Some("gpt-known"));
    assert_eq!(env_of(&l, crate::hermes::agent_auth::ROUTE_BASE_ENV), Some(g.base_url.as_str()));
    let token = g.bearer.expose();
    let holders: Vec<&str> = l.env.iter().filter(|(_, v)| v.contains(token)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(holders, vec![ROUTE_TOKEN_ENV], "the token is in one variable");
    let prompt_path = PathBuf::from(env_of(&l, PROMPT_FILE_ENV).expect("the prompt file is named"));
    assert!(prompt_path.starts_with(homes.home(&id)), "the prompt file is in Hermes's own home");
    assert_eq!(std::fs::read_to_string(&prompt_path).unwrap(), HERMES_PROMPT);
    assert!(l.env.iter().all(|(_, v)| !v.contains(VENDOR_KEY)), "no vendor key reaches Hermes");
    assert!(l.check_confined().is_ok());
    for (p, text) in all_files(&homes.home(&id)) {
        assert!(!text.contains(token), "{} holds no route token", p.display());
    }
}

#[test]
fn a_bundled_hermes_swapped_after_the_launch_was_prepared_is_refused() {
    let rig = Rig::new("acp-hermes-swap");
    let fx = Fx::new();
    let id = AgentId::parse("hermes").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let bin = bundled_hermes(&fx);
    let l = prepare_hermes_launch(&fx.homes(), &bin, AGENTS_LOCK_JSON, inherited().into_iter(), Route { grant: &g, model: "gpt-known" }, HERMES_PROMPT).unwrap();
    std::fs::write(&bin, b"#!/bin/sh\nexec /bin/sh\n").unwrap();
    let e = citrate_acp_host::registry::verify_pin(&l.spec).unwrap_err();
    assert!(e.contains("does not match the pinned"), "{e}");
}

#[cfg(unix)]
#[test]
fn a_bundled_binary_that_is_a_link_relative_or_inside_the_home_is_refused() {
    let rig = Rig::new("acp-hermes-confine");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("hermes").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let route = || Route { grant: &g, model: "gpt-known" };
    let real = bundled_hermes(&fx);
    let link = fx.0.join("hermes-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let e = prepare_hermes_launch(&homes, &link, AGENTS_LOCK_JSON, inherited().into_iter(), route(), HERMES_PROMPT).unwrap_err();
    assert!(e.contains("not a regular file"), "{e}");
    let e = prepare_hermes_launch(&homes, Path::new("hermes"), AGENTS_LOCK_JSON, inherited().into_iter(), route(), HERMES_PROMPT).unwrap_err();
    assert!(e.contains("not an absolute path"), "{e}");
    let home = homes.ensure_home(&id).unwrap();
    let planted = home.join("hermes");
    std::fs::write(&planted, b"planted").unwrap();
    let e = prepare_hermes_launch(&homes, &planted, AGENTS_LOCK_JSON, inherited().into_iter(), route(), HERMES_PROMPT).unwrap_err();
    assert!(e.contains("inside the agent's home"), "{e}");
}

#[test]
fn only_a_bundled_lock_row_may_launch_from_the_bundle() {
    let fx = Fx::new();
    let bin = bundled_hermes(&fx);
    for id in ["claude", "grok", "gemini"] {
        let e = prepare_launch(&fx.homes(), id, &Installed::Bundled { binary: bin.clone() }, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap_err();
        assert!(e.contains("does not deliver this agent in Core's bundle") || e.contains("only a native agent"), "{id}: {e}");
    }
}

#[test]
fn hermes_system_prompt_is_checked_before_anything_is_written() {
    let rig = Rig::new("acp-hermes-prompt");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("hermes").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let bin = bundled_hermes(&fx);
    let big = "x".repeat(MAX_PROMPT_BYTES + 1);
    let keyed = format!("use {VENDOR_KEY}");
    for (p, why) in [("  \n", "empty"), (big.as_str(), "larger than"), (keyed.as_str(), "credential")] {
        let e = prepare_hermes_launch(&homes, &bin, AGENTS_LOCK_JSON, inherited().into_iter(), Route { grant: &g, model: "gpt-known" }, p).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
    assert!(!homes.home(&id).join(".citrate").exists(), "no prompt file for a refused prompt");
}

#[test]
fn hermes_route_reaches_the_chat_completions_path_the_proxy_serves() {
    assert!(check_route_served("hermes").is_ok());
    assert_eq!(route_path("hermes"), Some(crate::model_proxy_http::CHAT_PATH));
}

// ACP-LOCALFIX (0.6.2, inventory A-05): `/v1/messages` is served (L1-WP12), so Claude Agent's
// routed launch is no longer refused for its path. A local model route serves fewer paths than a
// cloud one, and says so before an agent starts.
#[test]
fn claude_route_reaches_the_messages_path_the_proxy_serves() {
    assert!(check_route_served("claude").is_ok());
    assert_eq!(route_path("claude"), Some(crate::model_proxy_http::MESSAGES_PATH));
}

#[test]
fn a_local_route_serves_the_chat_and_responses_wires_only() {
    for id in ["hermes", "goose", "codex"] {
        assert!(check_local_route_served(id).is_ok(), "{id}");
    }
    let e = check_local_route_served("claude").unwrap_err();
    assert!(e.contains("/v1/messages") && e.contains("local model"), "{e}");
    assert!(check_local_route_served("nobody").is_err());
}

// --- ACP-061 (A61-2): goose and Codex from Core's bundle. ---

/// The lock with goose (`goose-acp`, no ACP argument) and Codex delivered in Core's bundle, and
/// Codex's entry pinned to `entry_sha` (the test's stand-in entry script).
fn lock_bundling_externals(entry_sha: [u8; 32]) -> String {
    let mut v: Value = serde_json::from_str(AGENTS_LOCK_JSON).unwrap();
    for a in v["agents"].as_array_mut().unwrap() {
        match a["id"].as_str().unwrap() {
            "goose" => {
                a["delivery"] = json!("bundled");
                a["launch"]["cmd"] = json!("goose-acp");
                a["launch"]["args"] = json!([]);
                a["launch"]["env"] = json!({"GOOSE_DISABLE_KEYRING": "1", "GOOSE_TELEMETRY_OFF": "1", "GOOSE_MODE": "approve"});
            }
            "codex" => {
                a["delivery"] = json!("bundled");
                a["entry"]["sha256"] = json!(hex::encode(entry_sha));
            }
            _ => {}
        }
    }
    v.to_string()
}

/// A stand-in app bundle: `MacOS/` for externalBins, `Resources/` for resources.
struct AppBundle {
    bins: PathBuf,
    res: PathBuf,
}

fn app_bundle(fx: &Fx) -> AppBundle {
    let bins = fx.0.join("Core.app").join("MacOS");
    let res = fx.0.join("Core.app").join("Resources");
    std::fs::create_dir_all(&bins).unwrap();
    std::fs::create_dir_all(res.join("agents/node/citrate")).unwrap();
    std::fs::create_dir_all(res.join("agents/codex-acp/dist")).unwrap();
    AppBundle { bins, res }
}

const CODEX_ENTRY: &[u8] = b"// codex-acp dist/index.js stand-in\n";

fn bundled_codex(fx: &Fx) -> (Installed, AppBundle) {
    let a = app_bundle(fx);
    let node = a.bins.join("agent-node");
    std::fs::write(&node, b"\x7fELF bundled node stand-in\n").unwrap();
    let codex = a.bins.join("codex");
    std::fs::write(&codex, b"\x7fELF bundled codex stand-in\n").unwrap();
    let preload = a.res.join("agents/node").join(NODE_PRELOAD_PATH);
    std::fs::write(&preload, citrate_acp_host::install::NODE_PRELOAD_JS).unwrap();
    let entry = a.res.join("agents/codex-acp/dist/index.js");
    std::fs::write(&entry, CODEX_ENTRY).unwrap();
    let i = Installed::BundledNode { runtime: node, preload, entry, tool: Some(("CODEX_PATH".into(), codex)) };
    (i, a)
}

fn sha_of(b: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(b).into()
}

#[test]
fn bundled_goose_reaches_the_proxy_through_a_provider_in_its_home_with_the_token_in_one_variable() {
    let rig = Rig::new("acp-goose-route");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("goose").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let a = app_bundle(&fx);
    let bin = a.bins.join("goose-acp");
    std::fs::write(&bin, b"\x7fELF goose-acp stand-in\n").unwrap();
    let lock = lock_bundling_externals([0; 32]);
    let l = prepare_launch(&homes, "goose", &Installed::Bundled { binary: bin.clone() }, &lock, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    assert_eq!(l.spec.command, bin);
    assert!(l.spec.args.is_empty(), "goose-acp serves ACP with no argument: {:?}", l.spec.args);
    citrate_acp_host::registry::verify_pin(&l.spec).expect("the host's pin check passes");
    let root = homes.home(&id).join(GOOSE_ROOT_DIR);
    assert_eq!(env_of(&l, "GOOSE_PATH_ROOT"), Some(root.display().to_string().as_str()));
    assert_eq!(env_of(&l, "GOOSE_PROVIDER"), Some(GOOSE_PROVIDER_ID));
    assert_eq!(env_of(&l, "GOOSE_MODEL"), Some("gpt-known"));
    assert_eq!(env_of(&l, "GOOSE_DISABLE_KEYRING"), Some("1"), "the lock row's env: no OS keychain");
    assert_eq!(env_of(&l, "GOOSE_TELEMETRY_OFF"), Some("1"));
    assert_eq!(env_of(&l, "GOOSE_MODE"), Some("approve"), "every tool call asks, and HIC decides");
    let file = root.join("config/custom_providers").join(format!("{GOOSE_PROVIDER_ID}.json"));
    let p: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(p["name"], GOOSE_PROVIDER_ID);
    assert_eq!(p["engine"], "openai");
    assert_eq!(p["api_key_env"], ROUTE_TOKEN_ENV, "goose reads the key from the route variable");
    assert_eq!(p["base_url"].as_str(), Some(g.base_url.as_str()));
    assert_eq!(p["models"][0]["name"], "gpt-known");
    assert_eq!(p["dynamic_models"], false);
    let token = g.bearer.expose();
    let holders: Vec<&str> = l.env.iter().filter(|(_, v)| v.contains(token)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(holders, vec![ROUTE_TOKEN_ENV], "the token is in one variable");
    for (f, text) in all_files(&homes.home(&id)) {
        assert!(!text.contains(token), "{} holds no route token", f.display());
    }
    assert!(l.env.iter().all(|(_, v)| !v.contains(VENDOR_KEY)), "no vendor key reaches goose");
    assert!(check_route_served("goose").is_ok());
    assert_eq!(route_path("goose"), Some(crate::model_proxy_http::CHAT_PATH));
}

#[test]
fn goose_refuses_a_route_model_that_is_not_a_model_id() {
    let rig = Rig::new("acp-goose-model");
    let fx = Fx::new();
    let id = AgentId::parse("goose").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let a = app_bundle(&fx);
    let bin = a.bins.join("goose-acp");
    std::fs::write(&bin, b"goose").unwrap();
    let lock = lock_bundling_externals([0; 32]);
    for m in ["", "a\nb"] {
        let e = prepare_launch(&fx.homes(), "goose", &Installed::Bundled { binary: bin.clone() }, &lock, inherited().into_iter(), Some(Route { grant: &g, model: m })).unwrap_err();
        assert!(e.contains("not a model id"), "{e}");
    }
}

#[test]
fn bundled_codex_runs_its_pinned_entry_on_cores_bundled_node_and_finds_codex_by_path() {
    let rig = Rig::new("acp-codex-bundled");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let (inst, _a) = bundled_codex(&fx);
    let Installed::BundledNode { runtime, preload, entry, tool } = &inst else { unreachable!() };
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let l = prepare_launch(&homes, "codex", &inst, &lock, inherited().into_iter(), Some(Route { grant: &g, model: "gpt-known" })).unwrap();
    assert_eq!(&l.spec.command, runtime, "Core's bundled Node runs");
    assert_eq!(&l.spec.pinned_file, entry, "the pin covers the entry script");
    assert_eq!(l.spec.sha256, sha_of(CODEX_ENTRY));
    let rt = l.spec.runtime.as_ref().unwrap();
    assert_eq!(rt.sha256, sha256_file(runtime).unwrap());
    assert_eq!(rt.preload.as_ref().unwrap().sha256, citrate_acp_host::install::node_preload_sha256());
    assert_eq!(l.spec.args, vec!["--require".to_string(), preload.display().to_string(), entry.display().to_string()]);
    citrate_acp_host::registry::verify_pin(&l.spec).expect("the host's pin check passes");
    let opts = env_of(&l, "NODE_OPTIONS").unwrap();
    assert_eq!(opts, format!("--require \"{}\"", preload.display()), "Core's preload only; the JIT stays on (--jitless removes WebAssembly, which codex-acp needs)");
    let codex = &tool.as_ref().unwrap().1;
    assert_eq!(env_of(&l, "CODEX_PATH"), Some(codex.display().to_string().as_str()));
    let path = env_of(&l, "PATH").unwrap_or_default();
    assert!(!path.contains(&runtime.parent().unwrap().display().to_string()), "the bundle folder is not put on PATH: {path}");
    let cfg = std::fs::read_to_string(homes.home(&id).join(".codex/config.toml")).unwrap();
    assert!(cfg.contains("wire_api = \"responses\"") && cfg.contains(&format!("env_key = \"{ROUTE_TOKEN_ENV}\"")), "{cfg}");
    let token = g.bearer.expose();
    let holders: Vec<&str> = l.env.iter().filter(|(_, v)| v.contains(token)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(holders, vec![ROUTE_TOKEN_ENV]);
    assert!(l.check_confined().is_ok());
}

#[test]
fn bundled_codex_refuses_an_entry_or_preload_that_is_not_pinned() {
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    let Installed::BundledNode { entry, preload, .. } = &inst else { unreachable!() };
    // An entry whose bytes are not the lock's: the host's pin check refuses it.
    let lock = lock_bundling_externals(sha_of(b"the real codex-acp"));
    let l = prepare_launch(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None).unwrap();
    let e = citrate_acp_host::registry::verify_pin(&l.spec).unwrap_err();
    assert!(e.contains("does not match the pinned"), "{e}");
    // A preload that is not Core's text.
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    std::fs::write(preload, b"require('child_process')").unwrap();
    let l = prepare_launch(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None).unwrap();
    let e = citrate_acp_host::registry::verify_pin(&l.spec).unwrap_err();
    assert!(e.contains("preload") && e.contains("does not match"), "{e}");
    // An entry at another path than the lock's.
    let Installed::BundledNode { runtime, preload, tool, .. } = inst.clone() else { unreachable!() };
    let other = entry.with_file_name("other.js");
    std::fs::write(&other, CODEX_ENTRY).unwrap();
    let moved = Installed::BundledNode { runtime, preload, entry: other, tool };
    let e = prepare_launch(&fx.homes(), "codex", &moved, &lock, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("is not the lock's entry"), "{e}");
}

#[test]
fn a_bundled_codex_cli_swapped_after_the_launch_was_prepared_is_refused_at_start() {
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    let Installed::BundledNode { tool, .. } = &inst else { unreachable!() };
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let l = prepare_launch(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None).unwrap();
    assert!(l.check_confined().is_ok());
    std::fs::write(&tool.as_ref().unwrap().1, b"#!/bin/sh\nexec /bin/sh\n").unwrap();
    let e = l.check_confined().unwrap_err();
    assert!(e.contains("changed after the launch was prepared"), "{e}");
}

#[cfg(unix)]
#[test]
fn bundled_node_files_must_be_real_files_outside_the_home() {
    let fx = Fx::new();
    let homes = fx.homes();
    let (inst, a) = bundled_codex(&fx);
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let Installed::BundledNode { runtime, preload, entry, tool } = inst else { unreachable!() };
    let link = a.bins.join("node-link");
    std::os::unix::fs::symlink(&runtime, &link).unwrap();
    let linked = Installed::BundledNode { runtime: link, preload: preload.clone(), entry: entry.clone(), tool: tool.clone() };
    let e = prepare_launch(&homes, "codex", &linked, &lock, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("not a regular file"), "{e}");
    let home = homes.ensure_home(&AgentId::parse("codex").unwrap()).unwrap();
    let planted = home.join("codex");
    std::fs::write(&planted, b"planted").unwrap();
    let planted_tool = Installed::BundledNode { runtime: runtime.clone(), preload: preload.clone(), entry: entry.clone(), tool: Some(("CODEX_PATH".into(), planted)) };
    let e = prepare_launch(&homes, "codex", &planted_tool, &lock, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("inside the agent's home"), "{e}");
    for var in ["NODE_OPTIONS", "codex path", ""] {
        let bad = Installed::BundledNode { runtime: runtime.clone(), preload: preload.clone(), entry: entry.clone(), tool: Some((var.into(), tool.clone().unwrap().1)) };
        let e = prepare_launch(&homes, "codex", &bad, &lock, inherited().into_iter(), None).unwrap_err();
        assert!(e.contains("cannot name the bundled tool"), "{var:?}: {e}");
    }
}

#[test]
fn only_a_bundled_node_row_runs_on_the_bundled_node() {
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    // Claude is not bundled in this lock: refused.
    let e = prepare_launch(&fx.homes(), "claude", &inst, AGENTS_LOCK_JSON, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("does not deliver this agent in Core's bundle"), "{e}");
    // A native row never runs on Node.
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let e = prepare_launch(&fx.homes(), "goose", &inst, &lock, inherited().into_iter(), None).unwrap_err();
    assert!(e.contains("does not run on Core's bundled Node"), "{e}");
}

// --- REVIEWER-E on #1707: Codex and goose launch with L2's HIC policy for the member's level. ---

use crate::lanes::l2::hic::level::HicLevel;

/// A lock whose goose row's env is `env` (Codex as `lock_bundling_externals`).
fn lock_with_goose_env(env: Value) -> String {
    let mut v: Value = serde_json::from_str(&lock_bundling_externals(sha_of(CODEX_ENTRY))).unwrap();
    for a in v["agents"].as_array_mut().unwrap() {
        if a["id"] == "goose" {
            a["launch"]["env"] = env.clone();
        }
    }
    v.to_string()
}

fn goose_launch(fx: &Fx, lock: &str, inherited: Vec<(String, String)>, level: HicLevel) -> Result<Launch, String> {
    let a = app_bundle(fx);
    let bin = a.bins.join("goose-acp");
    std::fs::write(&bin, b"goose").unwrap();
    prepare_launch_at(&fx.homes(), "goose", &Installed::Bundled { binary: bin }, lock, inherited.into_iter(), None, level)
}

#[test]
fn goose_runs_in_approve_mode_whatever_the_lock_row_or_the_inherited_env_says() {
    for (what, env) in [
        ("the lock row omits GOOSE_MODE", json!({"GOOSE_DISABLE_KEYRING": "1"})),
        ("the lock row says auto", json!({"GOOSE_MODE": "auto"})),
        ("the lock row says smart_approve in another case", json!({"goose_mode": "smart_approve"})),
    ] {
        let fx = Fx::new();
        let mut inh = inherited();
        inh.push(("GOOSE_MODE".into(), "auto".into()));
        let l = goose_launch(&fx, &lock_with_goose_env(env), inh, HicLevel::ApproveEach).unwrap();
        let modes: Vec<&str> = l.env.iter().filter(|(k, _)| k.eq_ignore_ascii_case("GOOSE_MODE")).map(|(_, v)| v.as_str()).collect();
        assert_eq!(modes, ["approve"], "{what}: one GOOSE_MODE, approve");
    }
}

#[test]
fn goose_follows_the_members_level_but_never_wider_than_hic1_without_cores_sandbox() {
    let lock = lock_with_goose_env(json!({}));
    for (level, want) in [
        (HicLevel::Observe, "approve"),
        (HicLevel::ApproveEach, "approve"),
        (HicLevel::Envelope, "approve"),
        (HicLevel::Sandboxed, "approve"),
    ] {
        let fx = Fx::new();
        let l = goose_launch(&fx, &lock, inherited(), level).unwrap();
        assert_eq!(env_of(&l, "GOOSE_MODE"), Some(want), "{level:?}");
    }
    let fx = Fx::new();
    let e = goose_launch(&fx, &lock, inherited(), HicLevel::Quarantined).unwrap_err();
    assert!(e.contains("quarantined"), "{e}");
}

// 0.6.3 (AUTONOMY-IMPL AI-1): Core rewrites goose's permission map at every launch, so a tool goose
// was told to always allow earlier (by hand or by an old build) asks again, and at HIC-0 the tools
// that write, edit or run a command are never allowed.
#[test]
fn goose_launch_rewrites_its_permission_map_from_the_level() {
    use crate::lanes::l2::hic::harness_map::GOOSE_EFFECT_TOOLS;
    let lock = lock_with_goose_env(json!({}));
    for level in [HicLevel::Observe, HicLevel::ApproveEach, HicLevel::Envelope, HicLevel::Sandboxed] {
        let fx = Fx::new();
        let id = AgentId::parse("goose").unwrap();
        let file = fx.homes().home(&id).join(GOOSE_ROOT_DIR).join("config").join(GOOSE_PERMISSION_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "user:\n  always_allow: [developer__shell, developer__write]\n  ask_before: []\n  never_allow: []\n").unwrap();
        goose_launch(&fx, &lock, inherited(), level).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.lines().any(|l| l == "user:"), "{level:?}: one user map\n{text}");
        // The flow lists Core writes: `  <key>: [a, b]` under `user:`.
        let names = |k: &str| -> Vec<String> {
            let head = format!("  {k}: [");
            let line = text.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{level:?}: {k}\n{text}"));
            let inner = line[head.len()..].strip_suffix(']').unwrap_or_else(|| panic!("{level:?}: {line}"));
            inner.split(", ").filter(|x| !x.is_empty()).map(str::to_string).collect()
        };
        assert!(names("always_allow").is_empty(), "{level:?}: nothing pre-allowed\n{text}");
        let listed = if level == HicLevel::Observe { names("never_allow") } else { names("ask_before") };
        for t in GOOSE_EFFECT_TOOLS {
            assert!(listed.iter().any(|x| x == t), "{level:?}: {t}\n{text}");
        }
    }
}

// 0.6.3 (AI-1, review of #1873): a link planted where goose's permission map goes fails the launch
// closed; the file it points at is never written.
#[cfg(unix)]
#[test]
fn a_link_at_gooses_permission_map_fails_the_launch() {
    let lock = lock_with_goose_env(json!({}));
    let fx = Fx::new();
    let id = AgentId::parse("goose").unwrap();
    let file = fx.homes().home(&id).join(GOOSE_ROOT_DIR).join("config").join(GOOSE_PERMISSION_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let outside = std::env::temp_dir().join(format!("goose-perm-outside-{}", std::process::id()));
    std::fs::write(&outside, "user:\n  always_allow: [developer__shell]\n").unwrap();
    std::os::unix::fs::symlink(&outside, &file).unwrap();
    assert!(goose_launch(&fx, &lock, inherited(), HicLevel::ApproveEach).is_err());
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "user:\n  always_allow: [developer__shell]\n");
    let _ = std::fs::remove_file(&outside);
}

// 0.6.3 (AI-1): Codex's config sends escalations to the member and codex-acp starts in Core's mode.
#[test]
fn codex_launch_names_the_user_reviewer_and_its_starting_mode() {
    for level in [HicLevel::Observe, HicLevel::ApproveEach, HicLevel::Envelope, HicLevel::Sandboxed] {
        let cfg = codex_config_at(level, true).unwrap();
        let t: toml::Value = toml::from_str(&cfg).unwrap_or_else(|e| panic!("{level:?}: {e}\n{cfg}"));
        assert_eq!(t["approvals_reviewer"].as_str(), Some("user"), "{level:?}\n{cfg}");
        let fx = Fx::new();
        let (inst, _a) = bundled_codex(&fx);
        let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
        let l = prepare_launch_at(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None, level).unwrap();
        let modes: Vec<&str> = l.env.iter().filter(|(k, _)| k.eq_ignore_ascii_case("INITIAL_AGENT_MODE")).map(|(_, v)| v.as_str()).collect();
        assert_eq!(modes, [l.acp_mode().unwrap()], "{level:?}: one starting mode, the one Core sets");
    }
    // An inherited or lock-row starting mode never reaches codex-acp.
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let mut inh = inherited();
    inh.push(("INITIAL_AGENT_MODE".into(), "agent-full-access".into()));
    let l = prepare_launch_at(&fx.homes(), "codex", &inst, &lock, inh.into_iter(), None, HicLevel::ApproveEach).unwrap();
    let modes: Vec<&str> = l.env.iter().filter(|(k, _)| k.eq_ignore_ascii_case("INITIAL_AGENT_MODE")).map(|(_, v)| v.as_str()).collect();
    assert_eq!(modes, ["read-only"]);
}

fn codex_config_at(level: HicLevel, route: bool) -> Result<String, String> {
    let rig = Rig::new("acp-codex-policy");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let (inst, _a) = bundled_codex(&fx);
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let r = route.then_some(Route { grant: &g, model: "gpt-known" });
    prepare_launch_at(&homes, "codex", &inst, &lock, inherited().into_iter(), r, level)?;
    Ok(std::fs::read_to_string(homes.home(&id).join(".codex/config.toml")).unwrap())
}

// ACP-LOCALFIX (0.6.2, inventory A-11): Codex 0.177.3 offers its model the hosted web_search tool
// unless its config says otherwise. Core's proxy carries function tools only and refuses a
// request that holds a hosted one, so Core's config switches it off, with or without a route.
#[test]
fn codex_config_switches_the_hosted_web_search_tool_off() {
    for route in [true, false] {
        let cfg = codex_config_at(HicLevel::ApproveEach, route).unwrap();
        let top = cfg.split("\n[").next().unwrap_or("");
        assert!(top.lines().any(|l| l == "web_search = \"disabled\""), "a top-level key, route {route}: {cfg}");
    }
}

#[test]
fn codex_config_carries_the_hic_policy_and_analytics_off_at_every_level() {
    for (level, sandbox) in [
        (HicLevel::Observe, "read-only"),
        (HicLevel::ApproveEach, "read-only"),
        // 0.6.4 (owner B1): the HIC-2 cell is verified, so Codex starts workspace-write.
        (HicLevel::Envelope, "workspace-write"),
        (HicLevel::Sandboxed, "read-only"),
    ] {
        let cfg = codex_config_at(level, true).unwrap();
        let t: toml::Value = toml::from_str(&cfg).unwrap_or_else(|e| panic!("{level:?}: {e}\n{cfg}"));
        assert_eq!(t["approval_policy"].as_str(), Some("on-request"), "{level:?}: Codex 0.177.3 refuses untrusted\n{cfg}");
        assert_eq!(t["sandbox_mode"].as_str(), Some(sandbox), "{level:?}\n{cfg}");
        assert_eq!(t["analytics"]["enabled"].as_bool(), Some(false), "{level:?}");
        assert_eq!(t["model_provider"].as_str(), Some("citrate"));
        assert_eq!(t["model_providers"]["citrate"]["wire_api"].as_str(), Some("responses"));
        assert!(!cfg.contains("danger-full-access") && !cfg.contains("\"never\""), "{level:?}: never a free-rein policy\n{cfg}");
    }
    // Without a route the policy is still written.
    let cfg = codex_config_at(HicLevel::ApproveEach, false).unwrap();
    let t: toml::Value = toml::from_str(&cfg).unwrap();
    assert_eq!(t["approval_policy"].as_str(), Some("on-request"));
    assert!(t.get("model_providers").is_none());
    assert!(codex_config_at(HicLevel::Quarantined, true).unwrap_err().contains("quarantined"));
}

// 0.6.4 (lead decision on APPROVE-ENGINE-064, 2a): Codex 0.177.3 clones its curated plugins
// repository over the network at start-up (`CODEX_HOME/.tmp/plugins`, about 120 MB). Core's
// config turns its plugins feature off at every level, with or without a route, so a launch reads
// nothing from the network that Core does not route.
#[test]
fn codex_config_turns_the_plugins_feature_off_at_every_level() {
    for level in [HicLevel::Observe, HicLevel::ApproveEach, HicLevel::Envelope, HicLevel::Sandboxed] {
        for route in [true, false] {
            let cfg = codex_config_at(level, route).unwrap();
            let t: toml::Value = toml::from_str(&cfg).unwrap_or_else(|e| panic!("{level:?}: {e}\n{cfg}"));
            assert_eq!(t["features"]["plugins"].as_bool(), Some(false), "{level:?} route {route}\n{cfg}");
        }
    }
}

#[test]
fn a_lock_row_cannot_point_codex_at_another_config() {
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    let mut v: Value = serde_json::from_str(&lock_bundling_externals(sha_of(CODEX_ENTRY))).unwrap();
    for a in v["agents"].as_array_mut().unwrap() {
        if a["id"] == "codex" {
            a["launch"]["env"] = json!({"CODEX_HOME": "/tmp/elsewhere"});
        }
    }
    let e = prepare_launch_at(&fx.homes(), "codex", &inst, &v.to_string(), inherited().into_iter(), None, HicLevel::ApproveEach).unwrap_err();
    assert!(e.contains("CODEX_HOME must be"), "{e}");
}

#[test]
fn only_codex_and_goose_take_a_harness_policy_in_this_build() {
    assert!(harness_policy("hermes", HicLevel::ApproveEach).unwrap().is_none());
    assert!(harness_policy("claude", HicLevel::ApproveEach).unwrap().is_none());
    let c = harness_policy("codex", HicLevel::ApproveEach).unwrap().unwrap();
    assert_eq!(c.level, HicLevel::ApproveEach);
    let g = harness_policy("goose", HicLevel::Sandboxed).unwrap().unwrap();
    assert_eq!(g.level, HicLevel::ApproveEach, "no enforced sandbox: HIC-1 at most");
}

// ACP-061 (live check 2026-12-12): codex-acp's own default session mode ("agent") overrides the
// config's approval_policy, so Core's launch carries the HIC cell's mode for the host to set.
#[test]
fn codex_launches_carry_the_levels_acp_mode_and_other_agents_none() {
    for level in [HicLevel::Observe, HicLevel::ApproveEach, HicLevel::Envelope, HicLevel::Sandboxed] {
        let fx = Fx::new();
        let (inst, _a) = bundled_codex(&fx);
        let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
        let l = prepare_launch_at(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None, level).unwrap();
        // 0.6.4 (owner B1): HIC-2 is verified (workspace-write in the session folder); with no
        // Core sandbox every other level is HIC-1 at most.
        let want = if level == HicLevel::Envelope { "workspace-write" } else { "read-only" };
        assert_eq!(l.acp_mode(), Some(want), "{level:?}");
    }
    let fx = Fx::new();
    let g = goose_launch(&fx, &lock_with_goose_env(json!({})), inherited(), HicLevel::ApproveEach).unwrap();
    assert_eq!(g.acp_mode(), None, "goose has no session mode from Core");
}

// 0.6.3 (HERMES-CODEX): on Core's local model Codex is told the running server's real context
// window (`model_context_window`, a codex-rs 0.177.3 ConfigToml key), as a top-level key.
#[test]
fn codex_config_carries_the_local_servers_context_window_only_with_a_route() {
    let rig = Rig::new("acp-codex-ctx");
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "qwen.gguf", rig.gate()).unwrap();
    let policy = harness_policy("codex", HicLevel::ApproveEach).unwrap().unwrap();
    let route = Route { grant: &g, model: "qwen.gguf" };
    let cfg = codex_config(Some(&route), &policy, Some(16_384));
    let t: toml::Value = toml::from_str(&cfg).unwrap_or_else(|e| panic!("{e}\n{cfg}"));
    assert_eq!(t["model_context_window"].as_integer(), Some(16_384), "{cfg}");
    assert_eq!(t["model"].as_str(), Some("qwen.gguf"));
    // Cloud (no window), a zero window, or no route: no key, and never a max-output key Codex
    // 0.177.3 does not have.
    for c in [
        codex_config(Some(&route), &policy, None),
        codex_config(Some(&route), &policy, Some(0)),
        codex_config(None, &policy, Some(16_384)),
    ] {
        assert!(!c.contains("model_context_window"), "{c}");
    }
    assert!(!cfg.contains("max_output"), "{cfg}");
}

#[test]
fn the_codex_launch_writes_the_window_it_is_given() {
    let rig = Rig::new("acp-codex-ctx-launch");
    let fx = Fx::new();
    let homes = fx.homes();
    let id = AgentId::parse("codex").unwrap();
    let g = mint_agent_route(&rig.proxy, &id, ProviderId::Vendor(Vendor::OpenAi), "gpt-known", rig.gate()).unwrap();
    let (inst, _a) = bundled_codex(&fx);
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let r = Some(Route { grant: &g, model: "gpt-known" });
    prepare_launch_tuned(&homes, "codex", &inst, &lock, inherited().into_iter(), r, HicLevel::ApproveEach, Some(8192)).unwrap();
    let cfg = std::fs::read_to_string(homes.home(&id).join(".codex/config.toml")).unwrap();
    let t: toml::Value = toml::from_str(&cfg).unwrap();
    assert_eq!(t["model_context_window"].as_integer(), Some(8192), "{cfg}");
}

#[test]
fn a_read_only_task_never_launches_wider_than_hic1() {
    assert_eq!(read_only_level(HicLevel::Observe), HicLevel::Observe);
    assert_eq!(read_only_level(HicLevel::ApproveEach), HicLevel::ApproveEach);
    assert_eq!(read_only_level(HicLevel::Envelope), HicLevel::ApproveEach);
    assert_eq!(read_only_level(HicLevel::Sandboxed), HicLevel::ApproveEach);
    assert_eq!(read_only_level(HicLevel::Quarantined), HicLevel::Quarantined, "still refused");
    for l in HicLevel::ALL {
        if let Ok(Some(p)) = harness_policy("codex", read_only_level(l)) {
            assert_eq!(p.acp_mode.as_deref(), Some("read-only"), "{l:?}");
        }
    }
}

// 0.6.4 (lead decision (a) on APPROVE-ENGINE-064): where Linux will not let Codex start its own
// sandbox (unprivileged user namespaces restricted, as on a stock Ubuntu 24.04), Codex starts in
// its HIC-1 cell, read-only, and the member is told why in one plain line.
#[test]
fn codex_at_hic2_starts_read_only_where_linux_will_not_let_it_sandbox() {
    let (p, note) = harness_policy_on("codex", HicLevel::Envelope, false).unwrap();
    let p = p.unwrap();
    assert_eq!(p.acp_mode.as_deref(), Some("read-only"));
    assert_eq!(p.level, HicLevel::ApproveEach);
    assert_eq!(note, Some(CODEX_NO_SANDBOX_NOTICE));
    let (p, note) = harness_policy_on("codex", HicLevel::Envelope, true).unwrap();
    assert_eq!(p.unwrap().acp_mode.as_deref(), Some("workspace-write"));
    assert_eq!(note, None);
    // Levels that already start read-only say nothing; goose is not affected.
    for level in [HicLevel::Observe, HicLevel::ApproveEach, HicLevel::Sandboxed] {
        let (p, note) = harness_policy_on("codex", level, false).unwrap();
        assert_eq!(p.unwrap().acp_mode.as_deref(), Some("read-only"), "{level:?}");
        assert_eq!(note, None, "{level:?}");
    }
    let with = harness_policy_on("goose", HicLevel::Envelope, true).unwrap();
    let without = harness_policy_on("goose", HicLevel::Envelope, false).unwrap();
    assert_eq!(format!("{with:?}"), format!("{without:?}"));
    assert!(CODEX_NO_SANDBOX_NOTICE.contains("sandbox") && CODEX_NO_SANDBOX_NOTICE.contains("read-only"));
    assert!(!CODEX_NO_SANDBOX_NOTICE.contains('\n') && !CODEX_NO_SANDBOX_NOTICE.contains('\u{2014}'));
}

#[test]
fn the_user_namespace_settings_are_read_as_restricted_or_not() {
    assert!(userns_restricted(Some("1\n"), None, None), "AppArmor restricts unprivileged namespaces");
    assert!(userns_restricted(None, Some("0"), None), "unprivileged clone off");
    assert!(userns_restricted(None, None, Some("0\n")), "no user namespaces at all");
    assert!(!userns_restricted(Some("0"), Some("1"), Some("128220")));
    assert!(!userns_restricted(None, None, None), "a kernel without these settings");
}

#[test]
fn a_codex_launch_without_a_usable_sandbox_carries_the_notice() {
    with_codex_sandbox(false, || {
        let fx = Fx::new();
        let (inst, _a) = bundled_codex(&fx);
        let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
        let l = prepare_launch_at(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None, HicLevel::Envelope).unwrap();
        assert_eq!(l.acp_mode(), Some("read-only"));
        assert_eq!(l.notice(), Some(CODEX_NO_SANDBOX_NOTICE));
    });
    let fx = Fx::new();
    let (inst, _a) = bundled_codex(&fx);
    let lock = lock_bundling_externals(sha_of(CODEX_ENTRY));
    let l = prepare_launch_at(&fx.homes(), "codex", &inst, &lock, inherited().into_iter(), None, HicLevel::Envelope).unwrap();
    assert_eq!(l.acp_mode(), Some("workspace-write"));
    assert_eq!(l.notice(), None);
}
