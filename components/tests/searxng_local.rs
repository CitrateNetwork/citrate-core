//! 0.6.4 (SEARCH-064): the on-device SearXNG install. Every part is pinned by URL, size and
//! SHA-256 and checked before use; nothing is committed until the tree is complete and started.
//!
//! The live test at the end downloads the real upstream parts and starts SearXNG; it runs only
//! with `CITRATE_SEARXNG_LIVE=1 cargo test -p citrate-components --test searxng_local -- --ignored`
//! (the `searxng-on-device` workflow runs it on each release platform).
mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use citrate_components::bundle::Bundle;
use citrate_components::platform::Platform;
use citrate_components::searxng_local::*;
use common::{sha256_hex, tar_gz, DirFetcher, Entry, TempDir};

const BUNDLE: &str = include_str!("../toolchain-bundle.json");

const RELEASE_PLATFORMS: [Platform; 4] = [
    Platform::MacosArm64,
    Platform::LinuxX64,
    Platform::LinuxArm64,
    Platform::WindowsX64,
];

#[test]
fn every_release_platform_has_a_fully_pinned_plan() {
    for p in RELEASE_PLATFORMS {
        let plan = Plan::for_platform(BUNDLE, p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(plan.platform, p);
        assert!(plan.python.url.starts_with(
            "https://github.com/astral-sh/python-build-standalone/releases/download/20260929/"
        ));
        assert_eq!(plan.python.sha256.len(), 64);
        assert!(plan
            .source
            .url
            .contains("d48c4b555421e824342c51d68482dd0898e54d0f"));
        assert_eq!(
            plan.source.sha256,
            "681cb893d7f413a818e3e7f22976f243ae965198e20bac604d6ef97059fe975e"
        );
        assert!(plan.wheels.len() >= 33, "{p}: {} wheels", plan.wheels.len());
        for w in &plan.wheels {
            assert!(w.url.starts_with(PYPI_FILES_PREFIX), "{}", w.url);
            assert!(w.url.ends_with(&w.filename));
        }
        assert_eq!(plan.pin.len(), 16);
        assert!(plan.download_bytes() > 40_000_000 && plan.download_bytes() < 120_000_000);
    }
}

#[test]
fn the_macos_lock_is_the_set_proven_on_2026_10_04() {
    // The pins of the hash lock that ran searxng-run on macOS arm64 on 2026-10-04 (two of them,
    // native wheels): regenerating from PyPI gave the same bytes.
    let plan = Plan::for_platform(BUNDLE, Platform::MacosArm64).unwrap();
    let find = |n: &str| {
        plan.wheels
            .iter()
            .find(|w| w.name == n)
            .map(|w| w.sha256.clone())
    };
    assert_eq!(
        find("lxml").as_deref(),
        Some("0c0710ac085a157b593c38fbcacd950f15c4afa8e2057527185875ab302752bc")
    );
    assert_eq!(
        find("msgspec").as_deref(),
        Some("b60b43425a47eb9cfe987f6874e354ca7c760e58e295b4e2273ff03574df28a1")
    );
}

#[test]
fn windows_gets_its_own_dependency_and_wheels() {
    let plan = Plan::for_platform(BUNDLE, Platform::WindowsX64).unwrap();
    assert!(
        plan.wheels.iter().any(|w| w.name == "colorama"),
        "click needs colorama on Windows"
    );
    assert!(plan
        .wheels
        .iter()
        .any(|w| w.filename.ends_with("win_amd64.whl")));
    assert_eq!(plan.entrypoint_rel(), "bin/searxng-run.cmd");
    assert_eq!(python_rel(Platform::WindowsX64), "python/python.exe");
}

#[test]
fn a_platform_without_pinned_parts_is_refused_in_plain_words() {
    let e = Plan::for_platform(BUNDLE, Platform::MacosX64).unwrap_err();
    assert!(e.contains("cannot be set up on macos-x64"), "{e}");
}

#[test]
fn every_shipped_lock_is_named_by_the_bundle_and_built_in() {
    let b = Bundle::parse(BUNDLE).unwrap();
    let sx = b.tools.iter().find(|t| t.name == "searxng").unwrap();
    let named: Vec<&str> = sx
        .artifacts
        .values()
        .filter_map(|a| a.build_from.as_deref())
        .collect();
    let shipped: Vec<&str> = lock_paths().collect();
    assert_eq!(named.len(), 4);
    for n in &named {
        assert!(shipped.contains(n), "{n} is not compiled in");
        let on_disk =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(n))
                .unwrap();
        assert_eq!(lock_text(n), Some(on_disk.as_str()));
    }
}

fn tampered(f: impl Fn(&mut serde_json::Value)) -> Result<Plan, String> {
    let mut lock: serde_json::Value = serde_json::from_str(
        lock_text("components/locks/searxng-2026.10.4-linux-x64-cp312.json").unwrap(),
    )
    .unwrap();
    f(&mut lock);
    let text: &'static str = Box::leak(serde_json::to_string(&lock).unwrap().into_boxed_str());
    let b = Bundle::parse(BUNDLE).unwrap();
    Plan::from_bundle(&b, Platform::LinuxX64, move |_| Some(text))
}

type LockEdit = Box<dyn Fn(&mut serde_json::Value)>;

#[test]
fn a_lock_entry_that_is_not_fully_pinned_is_refused() {
    assert!(tampered(|_| {}).is_ok());
    let cases: Vec<LockEdit> = vec![
        Box::new(|l| {
            l["wheels"][0]["url"] = "http://files.pythonhosted.org/packages/x/certifi.whl".into()
        }),
        Box::new(|l| {
            l["wheels"][0]["url"] =
                "https://example.com/packages/annotated_doc-0.0.5-py3-none-any.whl".into()
        }),
        Box::new(|l| l["wheels"][0]["sha256"] = "ABC".into()),
        Box::new(|l| l["wheels"][0]["filename"] = "../evil.whl".into()),
        Box::new(|l| l["wheels"][0]["size"] = 0.into()),
        Box::new(|l| l["platform"] = "windows-x64".into()),
        Box::new(|l| l["searxng"] = "2099.1.1".into()),
        Box::new(|l| l["wheels"] = serde_json::json!([])),
    ];
    for (i, c) in cases.iter().enumerate() {
        assert!(tampered(c).is_err(), "case {i} was accepted");
    }
}

#[test]
fn the_pin_changes_when_any_part_changes() {
    let a = tampered(|_| {}).unwrap();
    let b = tampered(|l| {
        l["wheels"][3]["sha256"] = "0".repeat(64).into();
    })
    .unwrap();
    assert_ne!(a.pin, b.pin);
    assert_eq!(a.pin, tampered(|_| {}).unwrap().pin, "the pin is stable");
}

#[test]
fn the_requirements_name_every_wheel_by_version_and_hash() {
    let plan = Plan::for_platform(BUNDLE, Platform::LinuxX64).unwrap();
    let req = plan.requirements_txt();
    for w in &plan.wheels {
        assert!(req.contains(&format!(
            "{}=={} --hash=sha256:{}\n",
            w.name, w.version, w.sha256
        )));
    }
    let src = plan.source_txt();
    assert!(
        src.contains("AGPL-3.0-or-later")
            && src.contains(&plan.source.url)
            && src.contains(&plan.source.sha256)
    );
    assert!(src.contains("127.0.0.1") && src.contains("https://citrate.ai/source-offer"));
}

#[test]
fn the_launchers_run_the_bundled_python_in_isolated_mode() {
    let unix = launcher_text(Platform::LinuxX64, None);
    assert!(unix.starts_with("#!/bin/sh\n"));
    assert!(unix
        .contains("\"$here/python/bin/python3\" -I -B -c 'from searx.webapp import run; run()'"));
    let win = launcher_text(Platform::WindowsX64, Some("C:\\Windows"));
    assert!(win.contains("if not defined SystemRoot set \"SystemRoot=C:\\Windows\"\r\n"));
    assert!(win.contains("\"%~dp0..\\python\\python.exe\" -I -B -c"));
    // A value that could break out of the line is never written.
    assert!(!launcher_text(Platform::WindowsX64, Some("C:\\x\" & calc")).contains("calc"));
}

// ---- downloads

fn part(f: &DirFetcher, name: &str, bytes: &[u8]) -> Part {
    Part {
        label: name.to_string(),
        url: f.put(name, bytes),
        sha256: sha256_hex(bytes),
        size: bytes.len() as u64,
    }
}

#[test]
fn a_download_is_kept_only_when_size_and_hash_match() {
    let t = TempDir::new("sx-fetch");
    let f = DirFetcher::new(&t.path().join("srv"));
    let cache = t.path().join("cache");
    let good = part(&f, "a.bin", b"hello world");
    let mut seen = 0u64;
    let p = fetch_part(&cache, &good, &f, &mut |n| seen += n).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"hello world");
    assert_eq!(seen, 11);

    let mut bad = part(&f, "b.bin", b"other bytes");
    bad.sha256 = sha256_hex(b"something else");
    let e = fetch_part(&cache, &bad, &f, &mut |_| {}).unwrap_err();
    assert!(e.contains("did not match its pinned SHA-256"), "{e}");
    assert!(!cache.join(&bad.sha256).exists());
    assert_eq!(
        std::fs::read_dir(&cache).unwrap().count(),
        1,
        "nothing but the good file is left"
    );

    let mut short = part(&f, "c.bin", b"12345");
    short.size = 9;
    let e = fetch_part(&cache, &short, &f, &mut |_| {}).unwrap_err();
    assert!(e.contains("was 5 bytes"), "{e}");

    let mut long = part(&f, "d.bin", b"123456789");
    long.size = 4;
    assert!(fetch_part(&cache, &long, &f, &mut |_| {}).is_err());
}

#[test]
fn a_verified_download_is_reused_on_the_next_try_without_the_network() {
    let t = TempDir::new("sx-reuse");
    let f = DirFetcher::new(&t.path().join("srv"));
    let cache = t.path().join("cache");
    let good = part(&f, "a.bin", b"cached bytes");
    fetch_part(&cache, &good, &f, &mut |_| {}).unwrap();
    assert_eq!(f.served.borrow().len(), 1);
    let mut seen = 0;
    fetch_part(&cache, &good, &f, &mut |n| seen += n).unwrap();
    assert_eq!(f.served.borrow().len(), 1, "no second download");
    assert_eq!(seen, good.size);
}

// ---- the whole install, with a stand-in for the two program steps

struct RecordingSteps {
    pip_calls: RefCell<Vec<Vec<String>>>,
    smoke_ok: bool,
}

impl LocalSteps for RecordingSteps {
    fn pip(&self, python: &Path, args: &[String], _work: &Path, _log: &Path) -> Result<(), String> {
        assert!(python.is_file(), "pip runs the unpacked interpreter");
        self.pip_calls.borrow_mut().push(args.to_vec());
        Ok(())
    }
    fn smoke(&self, launcher: &Path, _work: &Path) -> Result<(), String> {
        assert!(launcher.is_file());
        if self.smoke_ok {
            Ok(())
        } else {
            Err("the search program was installed but did not start (test)".into())
        }
    }
}

fn agpl_source() -> Vec<u8> {
    tar_gz(&[
        Entry::File(
            "searxng-searxng-d48c4b5/LICENSE",
            b"                    GNU AFFERO GENERAL PUBLIC LICENSE\n",
            0o644,
        ),
        Entry::File("searxng-searxng-d48c4b5/searx/__init__.py", b"", 0o644),
    ])
}

fn fixture_plan(f: &DirFetcher, platform: Platform) -> Plan {
    let py_exe = python_rel(platform);
    let python = tar_gz(&[Entry::File(py_exe, b"#!/bin/sh\n", 0o755)]);
    let wheel = b"PK fake wheel".to_vec();
    Plan {
        platform,
        searxng_version: "2026.10.4+d48c4b555".into(),
        python_version: "3.12.14+20260929".into(),
        python: part(f, "python.tar.gz", &python),
        source: part(f, "searxng.tar.gz", &agpl_source()),
        wheels: vec![LockedWheel {
            name: "six".into(),
            version: "1.17.0".into(),
            filename: "six-1.17.0-py2.py3-none-any.whl".into(),
            url: f.put("six-1.17.0-py2.py3-none-any.whl", &wheel),
            sha256: sha256_hex(&wheel),
            size: wheel.len() as u64,
            build_only: false,
        }],
        pin: "0123456789abcdef".into(),
    }
}

#[test]
fn an_install_commits_only_a_complete_started_tree() {
    let t = TempDir::new("sx-install");
    let f = DirFetcher::new(&t.path().join("srv"));
    let local = t.path().join(LOCAL_DIR);
    let plan = fixture_plan(&f, Platform::LinuxX64);
    let steps = RecordingSteps {
        pip_calls: RefCell::new(Vec::new()),
        smoke_ok: true,
    };
    assert_eq!(installed_program(&local, plan.platform), None);
    let mut stages = Vec::new();
    let exe = install(&local, &plan, &f, &steps, None, 1_800_000_000, &mut |p| {
        stages.push(p.stage)
    })
    .unwrap();
    assert_eq!(exe, local.join("0123456789ab").join("bin/searxng-run"));
    assert!(exe.is_file());
    assert_eq!(installed_program(&local, plan.platform), Some(exe.clone()));
    assert!(is_current(&local, &plan));
    let calls = steps.pip_calls.borrow();
    assert_eq!(calls.len(), 2);
    assert!(
        calls[0].contains(&"--require-hashes".to_string())
            && calls[0].contains(&"--no-index".to_string())
    );
    let lic = local.join("0123456789ab/LICENSES");
    assert!(
        std::fs::read_to_string(lic.join("SearXNG-AGPL-3.0-or-later.txt"))
            .unwrap()
            .contains("AFFERO")
    );
    assert!(std::fs::read_to_string(lic.join("SOURCE.txt"))
        .unwrap()
        .contains(&plan.source.sha256));
    assert!(
        !local.join(".cache").exists() && !local.join(".staging").exists(),
        "cleaned after success"
    );
    assert_eq!(stages.first(), Some(&SetupStage::Downloading));
    assert_eq!(stages.last(), Some(&SetupStage::Checking));
}

#[test]
fn a_failed_start_commits_nothing_and_keeps_the_downloads_for_the_retry() {
    let t = TempDir::new("sx-fail");
    let f = DirFetcher::new(&t.path().join("srv"));
    let local = t.path().join(LOCAL_DIR);
    let plan = fixture_plan(&f, Platform::LinuxX64);
    let steps = RecordingSteps {
        pip_calls: RefCell::new(Vec::new()),
        smoke_ok: false,
    };
    let e = install(&local, &plan, &f, &steps, None, 1, &mut |_| {}).unwrap_err();
    assert!(e.contains("did not start"), "{e}");
    assert_eq!(installed_program(&local, plan.platform), None);
    assert!(!local.join("0123456789ab").exists());
    assert!(
        local.join(".cache").join(&plan.python.sha256).is_file(),
        "kept for the retry"
    );
    let served = f.served.borrow().len();
    let ok = RecordingSteps {
        pip_calls: RefCell::new(Vec::new()),
        smoke_ok: true,
    };
    install(&local, &plan, &f, &ok, None, 2, &mut |_| {}).unwrap();
    assert_eq!(
        f.served.borrow().len(),
        served,
        "the retry downloaded nothing again"
    );
}

#[test]
fn a_new_pin_installs_beside_the_old_one_which_stays_as_previous() {
    let t = TempDir::new("sx-upgrade");
    let f = DirFetcher::new(&t.path().join("srv"));
    let local = t.path().join(LOCAL_DIR);
    let ok = || RecordingSteps {
        pip_calls: RefCell::new(Vec::new()),
        smoke_ok: true,
    };
    let mut plans = Vec::new();
    for pin in ["aaaaaaaaaaaa0000", "bbbbbbbbbbbb0000", "cccccccccccc0000"] {
        let mut p = fixture_plan(&f, Platform::LinuxX64);
        p.pin = pin.into();
        plans.push(p);
    }
    install(&local, &plans[0], &f, &ok(), None, 1, &mut |_| {}).unwrap();
    assert!(!is_current(&local, &plans[1]));
    // The old install keeps serving until the new one is committed.
    assert_eq!(
        installed_program(&local, Platform::LinuxX64),
        Some(local.join("aaaaaaaaaaaa/bin/searxng-run"))
    );
    install(&local, &plans[1], &f, &ok(), None, 2, &mut |_| {}).unwrap();
    assert!(
        local.join("aaaaaaaaaaaa").exists(),
        "the previous install stays"
    );
    install(&local, &plans[2], &f, &ok(), None, 3, &mut |_| {}).unwrap();
    assert!(
        !local.join("aaaaaaaaaaaa").exists(),
        "older than previous is removed"
    );
    assert!(local.join("bbbbbbbbbbbb").exists() && local.join("cccccccccccc").exists());
}

#[test]
fn the_status_file_round_trips_and_hermes_can_read_state_and_detail() {
    let t = TempDir::new("sx-status");
    let local = t.path().join(LOCAL_DIR);
    assert_eq!(read_status(&local), None);
    let mut s = SetupStatus::new(
        SetupState::Installing,
        "Setting up web search, about a minute.",
        1,
        5,
    );
    s.stage = Some(SetupStage::Downloading);
    s.done_bytes = 10;
    s.total_bytes = 100;
    write_status(&local, &s).unwrap();
    assert_eq!(read_status(&local), Some(s));
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(local.join(STATUS_FILE)).unwrap()).unwrap();
    assert_eq!(raw["state"], "installing");
    assert_eq!(raw["detail"], "Setting up web search, about a minute.");
}

#[test]
fn the_licence_comes_from_the_source_archive_and_must_be_the_agpl() {
    let t = TempDir::new("sx-lic");
    let ok = t.path().join("ok.tar.gz");
    std::fs::write(&ok, agpl_source()).unwrap();
    assert!(licence_from_source(&ok).is_ok());
    let bad = t.path().join("bad.tar.gz");
    std::fs::write(
        &bad,
        tar_gz(&[Entry::File("x/LICENSE", b"MIT License", 0o644)]),
    )
    .unwrap();
    assert!(licence_from_source(&bad)
        .unwrap_err()
        .contains("not the AGPL"));
}

// ---- live: the real upstream parts on this machine (hosted runners, build hosts)

#[test]
#[ignore = "downloads about 90 MB from upstream and starts SearXNG; runs in the searxng-on-device workflow, #1941; set CITRATE_SEARXNG_LIVE=1"]
fn live_the_pinned_upstream_parts_install_and_answer_on_loopback() {
    if std::env::var("CITRATE_SEARXNG_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: CITRATE_SEARXNG_LIVE is not 1");
        return;
    }
    let platform = Platform::current().expect("a release platform");
    let plan = Plan::for_platform(BUNDLE, platform).expect("plan");
    let dir = std::env::var_os("CITRATE_SEARXNG_LIVE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("sx-live-{}", plan.pin)));
    let local = dir.join(LOCAL_DIR);
    let _ = std::fs::remove_dir_all(&local);
    let started = std::time::Instant::now();
    let fetcher = citrate_components::fetch::HttpsFetcher::default();
    let system_root = std::env::var("SystemRoot").ok();
    let mut last = 0u64;
    let exe = install(
        &local,
        &plan,
        &fetcher,
        &ProcessSteps::default(),
        system_root.as_deref(),
        1,
        &mut |p| {
            if p.done_bytes >= last + 10_000_000 || p.stage != SetupStage::Downloading {
                last = p.done_bytes;
                eprintln!("{:?} {}/{}", p.stage, p.done_bytes, p.total_bytes);
            }
        },
    )
    .unwrap_or_else(|e| panic!("install failed: {e}"));
    eprintln!(
        "LIVE OK platform={} pin={} launcher={} seconds={} downloaded={}",
        platform,
        plan.pin,
        exe.display(),
        started.elapsed().as_secs(),
        plan.download_bytes()
    );
    assert!(is_current(&local, &plan));
}
