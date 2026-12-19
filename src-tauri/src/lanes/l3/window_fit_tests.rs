//! WP-064 window fit: the clamp math for the main window on smaller screens.

use super::window_fit::{fit, logical_work_area, Fit, FRACTION, MIN, WANT};

#[test]
fn the_wish_and_minimum_match_tauri_conf() {
    assert_eq!(WANT, (1440.0, 960.0));
    assert_eq!(MIN, (1024.0, 700.0));
    assert!((FRACTION - 0.9).abs() < f64::EPSILON);
}

#[test]
fn a_large_screen_keeps_the_configured_size() {
    assert_eq!(fit(WANT, MIN, (2560.0, 1415.0)), None);
    // Exactly enough room (90% of the work area equals the wish) also keeps it.
    assert_eq!(fit(WANT, MIN, (1600.0, 1066.7)), None);
}

#[test]
fn a_laptop_screen_shrinks_to_ninety_percent_and_keeps_the_minimum() {
    // A 1440x900 screen less its menu bar (1440x875 logical): 90% is 1296x787, above the minimum.
    assert_eq!(
        fit(WANT, MIN, (1440.0, 875.0)),
        Some(Fit {
            width: 1296.0,
            height: 787.0,
            min_width: 1024.0,
            min_height: 700.0
        })
    );
}

#[test]
fn only_the_side_that_does_not_fit_shrinks() {
    // 1920 wide has room for 1440; 1000 tall caps the height at 900.
    assert_eq!(
        fit(WANT, MIN, (1920.0, 1000.0)),
        Some(Fit {
            width: 1440.0,
            height: 900.0,
            min_width: 1024.0,
            min_height: 700.0
        })
    );
}

#[test]
fn a_screen_below_the_minimum_lowers_the_minimum_so_the_window_fits() {
    // 1280x720: 90% height is 648, under the 700 minimum, so the minimum follows it down.
    assert_eq!(
        fit(WANT, MIN, (1280.0, 720.0)),
        Some(Fit {
            width: 1152.0,
            height: 648.0,
            min_width: 1024.0,
            min_height: 648.0
        })
    );
    // 1024x600: both sides drop below the minimum.
    assert_eq!(
        fit(WANT, MIN, (1024.0, 600.0)),
        Some(Fit {
            width: 921.0,
            height: 540.0,
            min_width: 921.0,
            min_height: 540.0
        })
    );
}

#[test]
fn a_fitted_size_never_exceeds_the_wish_or_ninety_percent() {
    for &(w, h) in &[
        (800.0, 600.0),
        (1366.0, 728.0),
        (1536.0, 824.0),
        (1680.0, 1025.0),
        (3840.0, 2135.0),
    ] {
        if let Some(f) = fit(WANT, MIN, (w, h)) {
            assert!(f.width <= WANT.0 && f.height <= WANT.1, "{w}x{h}: {f:?}");
            assert!(
                f.width <= w * FRACTION && f.height <= h * FRACTION,
                "{w}x{h}: {f:?}"
            );
            assert!(
                f.min_width <= f.width && f.min_height <= f.height,
                "{w}x{h}: {f:?}"
            );
        }
    }
}

#[test]
fn an_unusable_work_area_changes_nothing() {
    assert_eq!(fit(WANT, MIN, (0.0, 0.0)), None);
    assert_eq!(fit(WANT, MIN, (-1280.0, 720.0)), None);
    assert_eq!(fit(WANT, MIN, (f64::NAN, 720.0)), None);
    assert_eq!(fit(WANT, MIN, (1280.0, f64::INFINITY)), None);
}

#[test]
fn the_work_area_converts_from_physical_pixels_by_the_scale_factor() {
    assert_eq!(logical_work_area(2880, 1750, 2.0), Some((1440.0, 875.0)));
    assert_eq!(logical_work_area(1920, 1040, 1.0), Some((1920.0, 1040.0)));
    assert_eq!(
        logical_work_area(1920, 1040, 1.5),
        Some((1280.0, 1040.0 / 1.5))
    );
    assert_eq!(logical_work_area(1920, 1040, 0.0), None);
    assert_eq!(logical_work_area(1920, 1040, -1.0), None);
    assert_eq!(logical_work_area(1920, 1040, f64::NAN), None);
}
