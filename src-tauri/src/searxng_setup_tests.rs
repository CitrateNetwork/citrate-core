// 0.6.4 (SEARCH-064): the on-device SearXNG setup driver.
use super::*;

fn tmp(tag: &str) -> PathBuf {
    let n: u64 = rand::random();
    let p = std::env::temp_dir().join(format!("citrate-sx-setup-{tag}-{n:016x}"));
    std::fs::create_dir_all(&p).expect("tmp");
    p
}

#[test]
fn every_release_platform_has_pinned_parts() {
    for p in [
        Platform::MacosArm64,
        Platform::LinuxX64,
        Platform::LinuxArm64,
        Platform::WindowsX64,
    ] {
        // The pins stay for every release platform (Windows too, for when it is proven); the
        // app only uses the ones that passed the on-device workflow (on_device_available).
        let plan = Plan::for_platform(crate::components::BUNDLE_JSON, p)
            .unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(plan.platform, p);
    }
    assert!(plan_for(None).is_err());
}

// Lead decision 3 (2026-12-19): the searxng-on-device workflow failed on windows-latest (pip could
// not install the pinned packages), so web search is not set up on Windows until it passes there.
#[test]
fn windows_is_not_set_up_until_the_on_device_workflow_passes_there() {
    for p in [
        Platform::MacosArm64,
        Platform::LinuxX64,
        Platform::LinuxArm64,
    ] {
        assert!(on_device_available(Some(p)), "{p}");
        assert!(plan_for(Some(p)).is_ok(), "{p}");
    }
    assert!(!on_device_available(Some(Platform::WindowsX64)));
    assert!(!on_device_available(Some(Platform::MacosX64)));
    assert!(!on_device_available(None));
    let e = plan_for(Some(Platform::WindowsX64)).expect_err("windows refused");
    assert_eq!(e, NOT_ON_THIS_COMPUTER);
    assert!(e.contains("Windows"), "{e}");
    let root = tmp("windows");
    assert!(matches!(
        program(&root, Some(Platform::WindowsX64)),
        Program::Unavailable(_)
    ));
}

#[test]
fn before_install_hermes_is_given_the_path_it_will_have_and_the_status_file() {
    let root = tmp("pending");
    match program(&root, Some(Platform::LinuxX64)) {
        Program::Pending { expected, status } => {
            let plan = plan_for(Some(Platform::LinuxX64)).expect("plan");
            assert_eq!(
                expected,
                root.join("searxng-local")
                    .join(plan.dir_name())
                    .join("bin/searxng-run")
            );
            assert_eq!(status, root.join("searxng-local").join("status.json"));
        }
        other => panic!("expected pending, got {other:?}"),
    }
    match program(&root, Some(Platform::MacosX64)) {
        Program::Unavailable(why) => assert!(why.contains("cannot be set up"), "{why}"),
        other => panic!("expected unavailable, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_committed_install_is_used_whatever_its_pin() {
    let root = tmp("ready");
    let dir = local_dir(&root);
    let tree = dir.join("oldpin000000");
    std::fs::create_dir_all(tree.join("bin")).expect("mkdir");
    std::fs::write(tree.join("bin/searxng-run"), "#!/bin/sh\n").expect("write");
    std::fs::write(
        dir.join("current.json"),
        r#"{"schema":1,"current":{"pin":"oldpin0000000000","dir":"oldpin000000","searxng":"2026.10.4+d48c4b555","installed_at":1},"previous":null}"#,
    )
    .expect("write");
    assert_eq!(
        program(&root, Some(Platform::LinuxX64)),
        Program::Ready(tree.join("bin/searxng-run"))
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn retries_back_off_to_hourly() {
    assert_eq!(retry_delay(1), Duration::from_secs(60));
    assert_eq!(retry_delay(2), Duration::from_secs(300));
    assert_eq!(retry_delay(3), Duration::from_secs(900));
    assert_eq!(retry_delay(4), Duration::from_secs(3600));
    assert_eq!(retry_delay(40), Duration::from_secs(3600));
}

#[test]
fn a_failure_is_one_plain_sentence_with_when_it_tries_again() {
    let d = failure_detail(
        "downloading the Python runtime failed: io: Connection refused",
        retry_delay(1),
    );
    assert_eq!(
        d,
        "Web search could not be set up yet: a download did not finish (no internet connection, or the server did not answer). Core tries again in a minute, or press Retry in Settings, Web search."
    );
    let d = failure_detail(
        "there is not enough free disk space (web search needs about 400 MB while it installs)",
        retry_delay(2),
    );
    assert!(
        d.contains("not enough free disk space") && d.contains("in 5 minutes"),
        "{d}"
    );
    assert!(!d.contains('\u{2014}'), "no em-dashes in copy");
}

#[test]
fn the_setting_up_message_is_the_owners_wording() {
    assert!(SETTING_UP.starts_with("Setting up web search"));
    assert!(SETTING_UP.contains("about a minute"));
}
