//! L0-WP09b (planset v060, L0_INTEGRATION_SEAMS 3.7 and 5): every build checks that each Rust
//! feature flag compiles to its `default` in `release/flags.json`.
//!
//! `flags_tests` ties the table to the source text under `cargo test`, which compiles with
//! `cfg(test)` and debug assertions on. A release build compiles without either, so a value that
//! depends on them (or on a feature, a target or a swapped module path) is not something a test
//! build can see. This module is not `cfg(test)`: the `const` assertions below are evaluated in
//! every build of the crate, the release profile included (`cargo check --release` in ci.yml, and
//! the release workflow's own build). A build whose compiled flag value differs from the table, or
//! whose table has no single well-formed row for a listed flag, does not compile (E0080).
//!
//! The table is read at compile time with [`table_default`], a `const fn` that reads only the
//! shape `flags::parse` accepts. `flags_tests::the_release_check_covers_every_rust_row` proves it
//! agrees with the serde parse on every row and that [`CHECKED`] lists every Rust row.
//!
//! A new Rust flag gets a line in [`release_values!`] below in the same PR as its row (L0 reviews).

/// The committed table, compiled into every build.
pub(crate) const TABLE: &[u8] = include_bytes!("../../../../release/flags.json");

/// What `release/flags.json` says about one flag's `default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TableDefault {
    /// Exactly one row has this id, and its `default` is this literal.
    Value(bool),
    /// No row has this id.
    NoRow,
    /// More than one row has this id.
    TwoRows,
    /// The text is not the table's shape (an unclosed string or bracket, a row with no
    /// `default`, a `default` that is not `true` or `false`, a key given twice).
    Malformed,
}

const fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

/// `t[start..end] == want`.
const fn span_is(t: &[u8], start: usize, end: usize, want: &[u8]) -> bool {
    if end - start != want.len() {
        return false;
    }
    let mut k = 0;
    while k < want.len() {
        if t[start + k] != want[k] {
            return false;
        }
        k += 1;
    }
    true
}

/// `t[at..]` starts with `want`.
const fn starts_with(t: &[u8], at: usize, want: &[u8]) -> bool {
    at + want.len() <= t.len() && span_is(t, at, at + want.len(), want)
}

/// The `default` of the one row of `table` whose `id` is `id`. The rows are the objects one level
/// inside the top-level object's array (`{ "flags": [ { .. } ] }`); a key is a string followed by
/// `:`. String values are compared byte for byte, so an escaped id never matches (ids are plain
/// SCREAMING_CASE, `flags::parse` refuses anything else).
pub(crate) const fn table_default(table: &[u8], id: &[u8]) -> TableDefault {
    // The key just read inside a row: 0 none, 1 `id`, 2 `default`, 3 another key.
    let mut key = 0u8;
    let mut depth = 0usize;
    // Inside the current row: was `id` given (and did it match), was `default` given (and to what).
    let mut row_id: u8 = 0; // 0 not given, 1 another id, 2 this id
    let mut row_default: u8 = 0; // 0 not given, 1 false, 2 true
    let mut found: u8 = 0; // 0 none, 1 false, 2 true
    let n = table.len();
    let mut i = 0;
    while i < n {
        let c = table[i];
        if c == b'"' {
            let start = i + 1;
            let mut j = start;
            while j < n && table[j] != b'"' {
                if table[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            if j >= n {
                return TableDefault::Malformed;
            }
            i = j + 1;
            let mut k = i;
            while k < n && is_ws(table[k]) {
                k += 1;
            }
            if k < n && table[k] == b':' {
                if depth == 3 {
                    key = if span_is(table, start, j, b"id") {
                        1
                    } else if span_is(table, start, j, b"default") {
                        2
                    } else {
                        3
                    };
                }
                i = k + 1;
                continue;
            }
            if depth == 3 && key == 1 {
                if row_id != 0 {
                    return TableDefault::Malformed;
                }
                row_id = if span_is(table, start, j, id) { 2 } else { 1 };
            }
            key = 0;
            continue;
        }
        if c == b'{' || c == b'[' {
            depth += 1;
            if depth == 3 {
                if c != b'{' {
                    return TableDefault::Malformed;
                }
                row_id = 0;
                row_default = 0;
            }
            key = 0;
        } else if c == b'}' || c == b']' {
            if depth == 0 {
                return TableDefault::Malformed;
            }
            if depth == 3 && row_id == 2 {
                if row_default == 0 {
                    return TableDefault::Malformed;
                }
                if found != 0 {
                    return TableDefault::TwoRows;
                }
                found = row_default;
            }
            depth -= 1;
            key = 0;
        } else if depth == 3 && key == 2 && (c == b't' || c == b'f') {
            let value: u8 = if starts_with(table, i, b"true") {
                2
            } else if starts_with(table, i, b"false") {
                1
            } else {
                return TableDefault::Malformed;
            };
            if row_default != 0 {
                return TableDefault::Malformed;
            }
            row_default = value;
            i += if value == 2 { 4 } else { 5 };
            key = 0;
            continue;
        } else if depth == 3 && key == 2 && !is_ws(c) {
            // `default` given a value that is not a bool literal.
            return TableDefault::Malformed;
        }
        i += 1;
    }
    if depth != 0 {
        return TableDefault::Malformed;
    }
    match found {
        0 => TableDefault::NoRow,
        1 => TableDefault::Value(false),
        _ => TableDefault::Value(true),
    }
}

/// One compile-time check per flag, and (tests only) the list of what is checked.
macro_rules! release_values {
    ($($id:ident = $value:path;)+) => {
        $(
            const _: () = match table_default(TABLE, stringify!($id).as_bytes()) {
                TableDefault::Value(v) => assert!(
                    v == $value,
                    concat!(
                        stringify!($id),
                        ": the value compiled into this build is not its default in release/flags.json"
                    )
                ),
                _ => panic!(concat!(
                    stringify!($id),
                    ": release/flags.json has no single well-formed row for this flag"
                )),
            };
        )+
        /// Every flag checked above, with the value compiled into this build.
        #[cfg(test)]
        pub(crate) const CHECKED: &[(&str, bool)] = &[$((stringify!($id), $value)),+];
    };
}

release_values! {
    HERMES_NODE_WRITE_TOOLS = crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS;
    TRANSPORT_SIGNED_OFF = crate::cluster_mesh::TRANSPORT_SIGNED_OFF;
    MULTI_GROUP_DAEMON = crate::cluster_mesh::MULTI_GROUP_DAEMON;
    CONNECTIONS_V2 = crate::connections::oauth_client::CONNECTIONS_V2;
    MCP_REMOTE_AUTH = crate::connections::mcp_auth::MCP_REMOTE_AUTH;
    SENSITIVE_GC = crate::lanes::l3::data_hygiene::SENSITIVE_GC;
    ACP_CHAT = crate::lanes::l1::acp_chat::ACP_CHAT;
    HERMES_ACP_PARITY = crate::lanes::l1::acp_chat::HERMES_ACP_PARITY;
    MARKETPLACE_INSTALL = crate::lanes::l6::mcp_catalog::install::MARKETPLACE_INSTALL;
    WEBHOOKS = crate::lanes::l6::webhooks::events::WEBHOOKS;
}
