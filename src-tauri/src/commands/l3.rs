//! The app commands lane L3 registers (shell, onboarding, navigation and notifications).
//! L0-WP03, planset v060 L0_INTEGRATION_SEAMS section 3.1.
//!
//! Only L3 edits this file. A command added here is also allowed in
//! `permissions/l3-commands.toml`; `seams_tests` fails when the two differ. Write each path as
//! `module::command,` on its own line (no `crate::`): see `commands/mod.rs` for why.

#[macro_export]
#[doc(hidden)]
macro_rules! v60_commands_l3 {
    ($($rest:ident)* [$($acc:tt)*]) => {
        $crate::v60_commands_next!($($rest)* [$($acc)*
            // L3-WP13a: the member's notification choices (Settings, Notifications).
            lanes::l3::notify::notify_prefs_get,
            lanes::l3::notify::notify_prefs_set,
            lanes::l3::notify::notify_post,
            // L3-WP14c: the waiting set, coalesced into one OS notification per growth.
            lanes::l3::notify::notify_waiting,
            // L3-WP13 part b: the OS permission and the clicked item.
            lanes::l3::notify::notify_permission_get,
            lanes::l3::notify::notify_permission_request,
            lanes::l3::notify::notify_take_clicked,
            // L3-WP14b: the webview's UTC offset, for quiet hours in local time.
            lanes::l3::agent_tools::notify_set_utc_offset,
            // L3-WP16: "Keep running in the menu bar" and the tray's waiting count.
            lanes::l3::tray::tray_prefs_get,
            lanes::l3::tray::tray_prefs_set,
            lanes::l3::tray::tray_set_waiting,
        ])
    };
}
