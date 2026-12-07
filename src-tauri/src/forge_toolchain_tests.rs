// HUP-S6.3 — the toolchain switch: default off changes nothing; on sets the sidecar flag, the
// search path (installed components first) and the pinned solc; the Hermes manager passes these
// keys and nothing else.
use super::*;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "citrate-ftc-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("mkdir");
        Tmp(p)
    }
    fn places(&self) -> ToolchainPlaces {
        ToolchainPlaces {
            components_root: self.0.join("components"),
            home: self.0.join("home"),
        }
    }
    fn program(&self, rel: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(&p, "#!/bin/sh\n").expect("write");
        #[cfg(unix)]
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn off_by_default_and_off_emits_nothing() {
    let t = Tmp::new();
    assert_eq!(load(&t.0).expect("load"), ToolchainSettings::default());
    assert!(!ToolchainSettings::default().enabled);
    assert!(sidecar_env(&ToolchainSettings::default(), &t.places()).is_empty());
}

#[test]
fn on_sets_the_flag_the_search_path_and_the_pinned_solc() {
    let t = Tmp::new();
    t.program(&format!(
        "home/Library/Application Support/svm/{PINNED_SOLC}/solc-{PINNED_SOLC}"
    ));
    let env = sidecar_env(&ToolchainSettings { enabled: true }, &t.places());
    let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    assert_eq!(get(TOOLCHAIN_ENV).as_deref(), Some("1"));
    let path = get(TOOLCHAIN_PATH_ENV).expect("path");
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    assert_eq!(
        dirs[0],
        t.0.join("home/.foundry/bin"),
        "no component installed: user dirs first"
    );
    assert!(dirs.contains(&t.0.join("home/.local/pipx/venvs/slither-analyzer/bin")));
    assert!(dirs.contains(&PathBuf::from("/usr/bin")));
    assert!(dirs.iter().all(|d| d.is_absolute()));
    assert!(get(SOLC_ENV)
        .expect("solc")
        .ends_with(&format!("solc-{PINNED_SOLC}")));
    // Every key it emits is one the Hermes manager lets through.
    assert!(env
        .iter()
        .all(|(k, _)| SIDECAR_ENV_KEYS.contains(&k.as_str())));
}

#[test]
fn no_solc_means_no_solc_variable_and_a_notice() {
    let t = Tmp::new();
    let env = sidecar_env(&ToolchainSettings { enabled: true }, &t.places());
    assert!(!env.iter().any(|(k, _)| k == SOLC_ENV));
    let st = status_for(ToolchainSettings { enabled: true }, &t.places(), None);
    assert!(st.notices.iter().any(|n| n.contains("solc")));
}

#[test]
fn status_reports_each_program_honestly() {
    let t = Tmp::new();
    t.program("home/.foundry/bin/forge");
    let st = status_for(ToolchainSettings::default(), &t.places(), None);
    let by = |p: &str| {
        st.programs
            .iter()
            .find(|x| x.program == p)
            .cloned()
            .expect("program")
    };
    assert!(by("forge")
        .path
        .expect("forge")
        .ends_with("home/.foundry/bin/forge"));
    assert_eq!(by("forge").tool, "forge_test");
    // medusa and aderyn are absent in this scratch home, so they read "not installed"
    // unless the machine has them in a system folder.
    let missing = ["slither", "aderyn", "medusa"]
        .iter()
        .filter(|p| by(p).path.is_none())
        .count();
    if missing > 0 {
        assert!(st.notices.iter().any(|n| n.contains("Not installed")));
    }
    assert!(st.applies_on_restart);
}

#[test]
fn installed_components_come_first_on_the_search_path() {
    use citrate_components::install::{InstalledComponent, InstalledVersion, StoreState};
    use citrate_components::platform::Platform;
    let Some(platform) = Platform::current() else {
        return;
    };
    let t = Tmp::new();
    let root = t.0.join("components");
    std::fs::create_dir_all(root.join("medusa/1.5.1")).expect("mkdir");
    let v = InstalledVersion {
        version: "1.5.1".into(),
        sha256: "00".repeat(32),
        dir: "1.5.1".into(),
        platform,
        installed_at: 1,
        manifest_sequence: 1,
    };
    let mut st = StoreState::default();
    st.components.insert(
        "medusa".into(),
        InstalledComponent {
            current: v,
            previous: None,
        },
    );
    std::fs::write(
        root.join("state.json"),
        serde_json::to_vec(&st).expect("json"),
    )
    .expect("write");
    let path = search_path(&t.places());
    // medusa's entry point is `medusa` at the top of its version folder.
    assert_eq!(path[0], root.join("medusa/1.5.1"));
    assert_eq!(path[1], t.0.join("home/.foundry/bin"));
}

#[test]
fn settings_round_trip_and_a_corrupt_file_stays_off() {
    let t = Tmp::new();
    save(&t.0, &ToolchainSettings { enabled: true }).expect("save");
    assert!(load(&t.0).expect("load").enabled);
    std::fs::write(t.0.join(SETTINGS_FILE), "{not json").expect("write");
    assert!(load(&t.0).is_err());
    let src = file_env_source(t.0.clone(), t.places());
    assert!(src().is_empty(), "a corrupt settings file means off");
}

#[test]
fn which_finds_the_first_match_only_for_files() {
    let t = Tmp::new();
    t.program("a/forge");
    t.program("b/forge");
    std::fs::create_dir_all(t.0.join("c/medusa")).expect("mkdir");
    let path = vec![t.0.join("a"), t.0.join("b"), t.0.join("c")];
    assert_eq!(which("forge", &path), Some(t.0.join("a/forge")));
    assert_eq!(which("medusa", &path), None, "a folder is not a program");
}

// 0.6.0 L2-WP11c part 1: Windows toolchain parity, search path and per-tool truth. The OS is a
// parameter, so these run on every host; `ToolOs::current()` picks it in production.

#[test]
fn windows_search_finds_exe_names() {
    let t = Tmp::new();
    t.program("home/.foundry/bin/forge.exe");
    t.program("home/.local/bin/slither.exe");
    t.program("home/go/bin/medusa.exe");
    // A Unix program name is not a Windows program.
    t.program("home/.cargo/bin/forge");
    let st = status_for_os(
        ToolchainSettings::default(),
        &t.places(),
        None,
        ToolOs::Windows,
    );
    let path = |p: &str| {
        st.programs
            .iter()
            .find(|s| s.program == p)
            .and_then(|s| s.path.clone())
    };
    assert_eq!(
        path("forge"),
        Some(
            t.0.join("home/.foundry/bin/forge.exe")
                .display()
                .to_string()
        )
    );
    assert_eq!(
        path("slither"),
        Some(
            t.0.join("home/.local/bin/slither.exe")
                .display()
                .to_string()
        )
    );
    assert_eq!(
        path("medusa"),
        Some(t.0.join("home/go/bin/medusa.exe").display().to_string())
    );
    assert_eq!(program_file("forge", ToolOs::Windows), "forge.exe");
    assert_eq!(program_file("forge", ToolOs::Unix), "forge");
}

#[test]
fn windows_search_path_has_the_windows_tool_folders_and_no_unix_system_dirs() {
    let t = Tmp::new();
    let home = t.0.join("home");
    let dirs = search_path_for(&t.places(), ToolOs::Windows);
    for want in [
        home.join(".foundry/bin"),
        home.join(".cargo/bin"),
        home.join("go/bin"),
        home.join(".local/bin"),
        home.join("pipx/venvs/slither-analyzer/Scripts"),
        home.join("AppData/Local/pipx/pipx/venvs/slither-analyzer/Scripts"),
    ] {
        assert!(dirs.contains(&want), "missing {}", want.display());
    }
    for unix in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        assert!(!dirs.contains(&PathBuf::from(unix)), "{unix} on Windows");
    }
    assert!(!dirs.contains(&home.join(".local/pipx/venvs/slither-analyzer/bin")));
}

#[test]
fn windows_aderyn_is_not_available_never_a_pass() {
    let t = Tmp::new();
    // Even a file named aderyn.exe on the path is not a pass: Aderyn has no Windows build.
    t.program("home/.cargo/bin/aderyn.exe");
    t.program("home/.cargo/bin/aderyn");
    let st = status_for_os(
        ToolchainSettings { enabled: true },
        &t.places(),
        None,
        ToolOs::Windows,
    );
    let aderyn = st
        .programs
        .iter()
        .find(|p| p.program == "aderyn")
        .expect("aderyn row stays listed");
    assert_eq!(aderyn.path, None, "never a pass on Windows");
    assert!(st.notices.iter().any(|n| n == ADERYN_WINDOWS));
    // It is not offered as something to install either.
    let missing = st
        .notices
        .iter()
        .find(|n| n.starts_with("Not installed:"))
        .expect("forge, slither and medusa are missing");
    assert!(!missing.contains("aderyn"), "{missing}");
    assert!(ADERYN_WINDOWS.contains("NOT READY"));
    assert!(!ADERYN_WINDOWS.contains('\u{2014}'));
}

#[test]
fn windows_solc_from_the_svm_folder_with_its_exe_name() {
    let t = Tmp::new();
    t.program(&format!("home/.svm/{PINNED_SOLC}/solc-{PINNED_SOLC}.exe"));
    assert_eq!(
        find_solc_for(&t.places(), ToolOs::Windows),
        Some(t.0.join(format!("home/.svm/{PINNED_SOLC}/solc-{PINNED_SOLC}.exe")))
    );
    // The Unix name in a Unix-only folder does not count on Windows.
    let u = Tmp::new();
    u.program(&format!(
        "home/Library/Application Support/svm/{PINNED_SOLC}/solc-{PINNED_SOLC}"
    ));
    assert_eq!(find_solc_for(&u.places(), ToolOs::Windows), None);
}

#[test]
fn unix_answers_are_unchanged_by_the_windows_split() {
    // Characterization: on a Unix host the default entry points equal the Unix answers.
    let t = Tmp::new();
    t.program("home/.foundry/bin/forge");
    t.program("home/.cargo/bin/aderyn");
    let s = ToolchainSettings { enabled: true };
    assert_eq!(
        search_path(&t.places()),
        search_path_for(&t.places(), ToolOs::current())
    );
    if ToolOs::current() == ToolOs::Unix {
        let st = status_for(s.clone(), &t.places(), None);
        assert_eq!(st, status_for_os(s, &t.places(), None, ToolOs::Unix));
        assert!(st
            .programs
            .iter()
            .any(|p| p.program == "aderyn" && p.path.is_some()));
        assert!(!st.notices.iter().any(|n| n == ADERYN_WINDOWS));
    }
}
