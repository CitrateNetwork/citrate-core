// L8-WP04b: compute share presets and the run check. Written red-first.

use super::*;
use crate::fl_work::{Hours, WorkerTerms};
use crate::lanes::l8::fl_power::{PowerSource, PowerStatus};

fn power(source: PowerSource, idle: Option<u64>) -> PowerStatus {
    PowerStatus {
        source,
        reason: "why".into(),
        idle_secs: idle,
    }
}

fn at(minute_of_day: u16, weekday: u8) -> LocalTime {
    LocalTime {
        minute_of_day,
        weekday,
    }
}

fn base() -> WorkerTerms {
    preset(ShareLevel::Light, Some("1.20"), vec!["conversations".into()])
}

#[test]
fn a_preset_keeps_the_floor_or_writes_none() {
    assert_eq!(
        preset(ShareLevel::Full, Some("1.20"), vec![]).floor_salt_per_unit.as_deref(),
        Some("1.20")
    );
    let none = preset(ShareLevel::Balanced, None, vec![]);
    assert_eq!(none.floor_salt_per_unit, None);
    assert_eq!(none.problem(), None);
}

#[test]
fn presets_map_exactly() {
    let light = preset(ShareLevel::Light, Some("1.20"), vec![]);
    assert_eq!(
        light.hours,
        Hours::Window {
            start: "23:00".into(),
            end: "07:00".into()
        }
    );
    assert!(light.mains_only && !light.weekdays_only && !light.idle_only);
    assert_eq!(light.max_hours_per_day, None);
    let balanced = preset(ShareLevel::Balanced, Some("1.20"), vec![]);
    assert_eq!(balanced.hours, Hours::Any("any".into()));
    assert!(balanced.mains_only && balanced.idle_only && !balanced.weekdays_only);
    assert_eq!(balanced.max_hours_per_day, Some(6));
    let full = preset(ShareLevel::Full, Some("1.20"), vec![]);
    assert_eq!(full.hours, Hours::Any("any".into()));
    assert!(full.mains_only && !full.idle_only && !full.weekdays_only);
    assert_eq!(full.max_hours_per_day, None);
    for (l, t) in [
        (ShareLevel::Light, &light),
        (ShareLevel::Balanced, &balanced),
        (ShareLevel::Full, &full),
    ] {
        assert_eq!(t.level, Some(l));
        assert_eq!(t.problem(), None, "{l:?} is valid terms");
    }
}

#[test]
fn terms_saved_before_shares_open_with_defaults() {
    let v1: WorkerTerms = serde_json::from_value(serde_json::json!({
        "floorSaltPerUnit": "1.20", "hours": "any", "weekdaysOnly": true, "mainsOnly": true,
        "dataClasses": []
    }))
    .expect("a 0.5.4 terms record still reads");
    assert_eq!(
        (v1.level, v1.idle_only, v1.max_hours_per_day),
        (None, false, None)
    );
    let back = serde_json::to_value(&v1).expect("json");
    assert_eq!(back["idleOnly"], false);
}

#[test]
fn light_trains_only_at_night_on_mains() {
    let t = base();
    let mains = power(PowerSource::Mains, Some(0));
    assert_eq!(may_run(&t, &mains, at(2 * 60, 3), 0), Ok(()));
    assert_eq!(
        may_run(&t, &mains, at(23 * 60, 3), 0),
        Ok(()),
        "the window opens at 23:00"
    );
    assert_eq!(
        may_run(&t, &mains, at(7 * 60, 3), 0),
        Err(Wait::OutsideHours),
        "and closes at 07:00"
    );
    assert_eq!(
        may_run(&t, &mains, at(12 * 60, 3), 0),
        Err(Wait::OutsideHours)
    );
    let battery = power(PowerSource::Battery, Some(0));
    assert_eq!(
        may_run(&t, &battery, at(2 * 60, 3), 0),
        Err(Wait::Power("why".into()))
    );
}

#[test]
fn power_unknown_is_not_mains() {
    let t = base();
    let unknown = PowerStatus::unknown("the power source could not be read");
    assert_eq!(
        may_run(&t, &unknown, at(2 * 60, 3), 0),
        Err(Wait::Power("the power source could not be read".into()))
    );
    assert!(Wait::Power("x".into())
        .words()
        .starts_with("Waiting for power"));
}

#[test]
fn idle_unknown_blocks_idle_only() {
    let t = preset(ShareLevel::Balanced, Some("1.20"), vec![]);
    assert_eq!(
        may_run(&t, &power(PowerSource::Mains, None), at(600, 1), 0),
        Err(Wait::IdleUnknown)
    );
    assert_eq!(
        may_run(&t, &power(PowerSource::Mains, Some(60)), at(600, 1), 0),
        Err(Wait::NotIdle)
    );
    assert_eq!(
        may_run(
            &t,
            &power(PowerSource::Mains, Some(IDLE_SECS)),
            at(600, 1),
            0
        ),
        Ok(())
    );
}

#[test]
fn the_daily_cap_is_enforced() {
    let t = preset(ShareLevel::Balanced, Some("1.20"), vec![]);
    let idle = power(PowerSource::Mains, Some(IDLE_SECS));
    assert_eq!(may_run(&t, &idle, at(600, 1), 6 * 3600 - 1), Ok(()));
    assert_eq!(
        may_run(&t, &idle, at(600, 1), 6 * 3600),
        Err(Wait::DailyCap)
    );
}

#[test]
fn weekdays_only_waits_on_weekends() {
    let mut t = preset(ShareLevel::Full, Some("1.20"), vec![]);
    t.weekdays_only = true;
    let mains = power(PowerSource::Mains, Some(0));
    assert_eq!(may_run(&t, &mains, at(600, 5), 0), Ok(()), "Friday");
    assert_eq!(
        may_run(&t, &mains, at(600, 6), 0),
        Err(Wait::Weekend),
        "Saturday"
    );
    assert_eq!(
        may_run(&t, &mains, at(600, 0), 0),
        Err(Wait::Weekend),
        "Sunday"
    );
}

#[test]
fn window_crossing_midnight() {
    let w = Hours::Window {
        start: "22:30".into(),
        end: "01:15".into(),
    };
    assert!(in_hours(&w, 22 * 60 + 30));
    assert!(in_hours(&w, 0));
    assert!(in_hours(&w, 60 + 14));
    assert!(!in_hours(&w, 60 + 15));
    assert!(!in_hours(&w, 22 * 60 + 29));
    let day = Hours::Window {
        start: "09:00".into(),
        end: "17:00".into(),
    };
    assert!(in_hours(&day, 9 * 60) && !in_hours(&day, 17 * 60) && !in_hours(&day, 8 * 60));
    let same = Hours::Window {
        start: "09:00".into(),
        end: "09:00".into(),
    };
    assert!(!in_hours(&same, 9 * 60), "an empty window never runs");
}

#[test]
fn share_change_needs_card_raise_only() {
    let light = preset(ShareLevel::Light, Some("1.20"), vec!["a".into()]);
    let full = preset(ShareLevel::Full, Some("1.20"), vec!["a".into()]);
    let balanced = preset(ShareLevel::Balanced, Some("1.20"), vec!["a".into()]);
    assert!(needs_card(&light, &full), "more hours");
    assert!(!needs_card(&full, &light), "fewer hours apply at once");
    assert!(
        needs_card(&balanced, &full),
        "dropping idle-only and the daily cap"
    );
    assert!(!needs_card(&full, &balanced));
    let mut more_classes = light.clone();
    more_classes.data_classes.push("b".into());
    assert!(needs_card(&light, &more_classes), "a new data class");
    assert!(!needs_card(&more_classes, &light));
    let mut battery_ok = light.clone();
    battery_ok.mains_only = false;
    assert!(needs_card(&light, &battery_ok), "allowing battery");
    let mut cap_up = balanced.clone();
    cap_up.max_hours_per_day = Some(8);
    assert!(needs_card(&balanced, &cap_up));
    assert!(!needs_card(&cap_up, &balanced));
    assert!(!needs_card(&light, &light.clone()));
}
