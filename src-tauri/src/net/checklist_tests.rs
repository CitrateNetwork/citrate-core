// L7-WP08 part f: the one next step to link a second machine. Written red-first (the module was
// absent, so these failed to compile).

use super::*;
use crate::fleet::net::link_security::LinkSecurity;

fn row(this: bool, linked: Standing) -> MachineView {
    MachineView {
        id: "a".repeat(32),
        label: "Linux box".into(),
        role: "worker".into(),
        tier: None,
        this_machine: this,
        device_address: None,
        linked,
        tailnet_host: None,
        tailnet_online: None,
        last_seen: None,
        link_security: LinkSecurity::None,
    }
}

fn only_me() -> Vec<MachineView> {
    vec![row(true, Standing::PairedNotLinked)]
}

#[test]
fn no_choice_yet_asks_for_one() {
    for chosen in [None, Some(LinkKind::None)] {
        let c = link_checklist(chosen, TsState::Running, true, &only_me());
        assert_eq!(c.step, ChecklistStep::ChooseLink);
        assert!(!c.done);
    }
}

#[test]
fn the_managed_network_is_never_a_way_forward() {
    let c = link_checklist(
        Some(LinkKind::TailnetManaged),
        TsState::Running,
        true,
        &[row(true, Standing::LinkedUnderYou), row(false, Standing::LinkedUnderYou)],
    );
    assert_eq!(c.step, ChecklistStep::ChooseLink);
    assert!(c.text.contains("not available"));
    assert!(!c.done);
}

#[test]
fn tailscale_comes_first_on_the_own_tailnet() {
    let cases = [
        (TsState::NotInstalled, ChecklistStep::InstallTailscale),
        (TsState::NotRunning, ChecklistStep::SignIn),
        (TsState::NeedsLogin, ChecklistStep::SignIn),
        (TsState::Stopped, ChecklistStep::SignIn),
        (TsState::Starting, ChecklistStep::SignIn),
        (TsState::Unknown, ChecklistStep::SignIn),
        (TsState::Running, ChecklistStep::Pair),
    ];
    for (ts, want) in cases {
        let c = link_checklist(Some(LinkKind::TailnetOwn), ts, false, &only_me());
        assert_eq!(c.step, want, "{ts:?}");
        assert!(!c.text.is_empty());
    }
    // Tailscale does not matter for WARP or the local network.
    for kind in [LinkKind::Warp, LinkKind::Lan] {
        let c = link_checklist(Some(kind), TsState::NotInstalled, true, &only_me());
        assert_eq!(c.step, ChecklistStep::Pair, "{kind:?}");
    }
}

#[test]
fn warp_must_be_on_when_it_is_the_choice() {
    let c = link_checklist(Some(LinkKind::Warp), TsState::Running, false, &only_me());
    assert_eq!(c.step, ChecklistStep::SignIn);
    assert!(c.text.contains("WARP"));
}

#[test]
fn pair_then_link_then_done() {
    let k = Some(LinkKind::Lan);
    let ts = TsState::NotInstalled;
    assert_eq!(
        link_checklist(k, ts, false, &only_me()).step,
        ChecklistStep::Pair
    );
    // A revoked machine does not count as one of yours.
    let revoked = [row(true, Standing::PairedNotLinked), row(false, Standing::Revoked)];
    assert_eq!(link_checklist(k, ts, false, &revoked).step, ChecklistStep::Pair);
    let paired = [row(true, Standing::PairedNotLinked), row(false, Standing::PairedNotLinked)];
    assert_eq!(link_checklist(k, ts, false, &paired).step, ChecklistStep::Link);
    // This machine being linked is not enough; another one must be.
    let only_this_linked = [row(true, Standing::LinkedUnderYou), row(false, Standing::PairedNotLinked)];
    assert_eq!(
        link_checklist(k, ts, false, &only_this_linked).step,
        ChecklistStep::Link
    );
    let linked = [row(true, Standing::PairedNotLinked), row(false, Standing::LinkedUnderYou)];
    let c = link_checklist(k, ts, false, &linked);
    assert_eq!(c.step, ChecklistStep::Done);
    assert!(c.done);
}

#[test]
fn the_checklist_wire_matches_the_ts_type() {
    // src/bridge/lanes/l7.ts: LinkChecklist { done, step, text } with the six kebab-case steps.
    let steps = [
        (ChecklistStep::ChooseLink, "choose-link"),
        (ChecklistStep::InstallTailscale, "install-tailscale"),
        (ChecklistStep::SignIn, "sign-in"),
        (ChecklistStep::Pair, "pair"),
        (ChecklistStep::Link, "link"),
        (ChecklistStep::Done, "done"),
    ];
    for (s, wire) in steps {
        assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(wire));
    }
    let c = at(ChecklistStep::Pair, "x");
    assert_eq!(
        serde_json::to_value(&c).unwrap(),
        serde_json::json!({ "done": false, "step": "pair", "text": "x" })
    );
}

#[test]
fn no_step_text_claims_post_quantum_or_safety() {
    let mut texts = Vec::new();
    for chosen in [None, Some(LinkKind::TailnetManaged), Some(LinkKind::TailnetOwn), Some(LinkKind::Warp), Some(LinkKind::Lan)] {
        for ts in [TsState::NotInstalled, TsState::NeedsLogin, TsState::Running] {
            for warp in [false, true] {
                for m in [only_me(), vec![row(true, Standing::PairedNotLinked), row(false, Standing::LinkedUnderYou)]] {
                    texts.push(link_checklist(chosen, ts, warp, &m).text);
                }
            }
        }
    }
    for t in texts {
        let l = t.to_lowercase();
        assert!(!l.contains("quantum") && !l.contains("secure") && !l.contains("safe"), "{t}");
    }
}

#[test]
fn net_link_checklist_is_registered_and_allowed_for_the_main_window_only() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let cmds = std::fs::read_to_string(root.join("src/commands/l7.rs")).unwrap();
    assert!(cmds.contains("fleet::net::checklist::net_link_checklist"));
    let perms = std::fs::read_to_string(root.join("permissions/l7-commands.toml")).unwrap();
    assert!(perms.contains("\"net_link_checklist\""));
    // The main window holds L7's command set; pop-out windows hold no app command (only events).
    let main = std::fs::read_to_string(root.join("capabilities/default.json")).unwrap();
    assert!(main.contains("\"l7-commands\""));
    let popout = std::fs::read_to_string(root.join("capabilities/popout.json")).unwrap();
    assert!(!popout.contains("l7-commands") && !popout.contains("net_link_checklist"));
}
