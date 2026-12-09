//! The app commands lane L9 registers (crypto and PQC).
//! L0-WP03, planset v060 L0_INTEGRATION_SEAMS section 3.1.
//!
//! Only L9 edits this file. A command added here is also allowed in
//! `permissions/l9-commands.toml`; `seams_tests` fails when the two differ. Write each path as
//! `module::command,` on its own line (no `crate::`): see `commands/mod.rs` for why.

#[macro_export]
#[doc(hidden)]
macro_rules! v60_commands_l9 {
    ($($rest:ident)* [$($acc:tt)*]) => {
        $crate::v60_commands_next!($($rest)* [$($acc)*
            // L9-WP18 part 2b: the updater downloads and installs through the PQ gate.
            lanes::l9::update_commands::update_download_verified,
            lanes::l9::update_commands::update_install_staged,
        ])
    };
}
