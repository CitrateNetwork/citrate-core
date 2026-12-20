//! The app commands lane L4 registers (conversations).
//! L0-WP03, planset v060 L0_INTEGRATION_SEAMS section 3.1.
//!
//! Only L4 edits this file. A command added here is also allowed in
//! `permissions/l4-commands.toml`; `seams_tests` fails when the two differ. Write each path as
//! `module::command,` on its own line (no `crate::`): see `commands/mod.rs` for why.

#[macro_export]
#[doc(hidden)]
macro_rules! v60_commands_l4 {
    ($($rest:ident)* [$($acc:tt)*]) => {
        $crate::v60_commands_next!($($rest)* [$($acc)*
            comms::groups_create,
            comms::comms_relay_status,
            comms::groups_list,
            comms::groups_self_address,
            comms::groups_join,
            comms::groups_add_member,
            comms::groups_roster,
            comms::groups_assign_role,
            comms::groups_offboard,
            comms::groups_send,
            comms::groups_messages,
            // L4-WP07b: durable names (citrate-comms L4-WP05).
            comms::groups_set_name,
            comms::groups_set_nick,
            // L4-WP03: sealed group history (D16).
            lanes::l4::groups_history::groups_history_load,
            lanes::l4::groups_history::groups_history_append,
            lanes::l4::groups_history::groups_history_erase,
            lanes::l4::groups_history::groups_history_import_legacy,
            // L4-WP08g: a removal that is owed, and whose history it is.
            lanes::l4::groups_history::groups_history_removal_begin,
            lanes::l4::groups_history::groups_history_removal_cancel,
            lanes::l4::groups_history::groups_history_removal_settle,
            lanes::l4::groups_history::groups_history_claim,
            // L4-WP18a: sealed media intake (AR-E7.1).
            lanes::l4::media_intake::media_intake_put,
            lanes::l4::media_intake::media_intake_get,
            lanes::l4::media_intake::media_intake_delete,
            // L4-WP18i: the 5 GB cap, pins and Delete all media.
            lanes::l4::media_intake::media_intake_usage,
            lanes::l4::media_intake::media_intake_pinned,
            lanes::l4::media_intake::media_intake_pin,
            lanes::l4::media_intake::media_intake_erase_all,
            // L4-WP18d: the OS file picker, from Rust.
            lanes::l4::media_paths::media_pick,
            // L4-WP08a: the group identity link (AR-E5.3).
            lanes::l4::comms_link::comms_link_request,
            lanes::l4::comms_link::comms_link_approve,
            lanes::l4::comms_link::comms_link_export,
            lanes::l4::comms_link::comms_link_ingest,
            lanes::l4::comms_link::comms_link_forget,
            // L4-WP08c: the full statement for the link UI, and erase on sign-out.
            lanes::l4::comms_link::comms_link_statement,
            lanes::l4::comms_link::comms_link_erase,
            // L4-WP08d: the signed unlink.
            lanes::l4::comms_link::comms_unlink_request,
            lanes::l4::comms_link::comms_unlink_approve,
            lanes::l4::comms_link::comms_unlink_export,
            lanes::l4::comms_link::comms_unlink_ingest,
            // L4-WP08e: the notice that a sign-out erase failed.
            lanes::l4::comms_link::comms_link_erase_notice,
            // L4-WP09a: a peer link's AnchorRegistry state (flag default off).
            lanes::l4::comms_link_anchor::comms_link_anchor_status,
            // L4-WP09b: open the member's anchor transaction as a pending ceremony (flag default off).
            lanes::l4::comms_link_anchor::comms_link_anchor_request,
        ])
    };
}
