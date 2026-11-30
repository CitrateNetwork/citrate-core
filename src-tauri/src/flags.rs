//! L0-WP09 (planset v060, L0_INTEGRATION_SEAMS 3.7 and 5): the feature-flag table,
//! `release/flags.json`, in the 3.7 shape:
//! `{ "version": 1, "flags": [ { "id", "lane", "where", "default", "signoff": "required" | "none", "record"? } ] }`.
//!
//! - `id`: the flag's SCREAMING_CASE name.
//! - `lane`: its owning lane, `L0` to `L9` (L0 section 2.2: the lane edits its rows; L0 reviews the
//!   schema; the owner approves every change, CODEOWNERS).
//! - `where`: the repo-relative file that holds its value. A `.rs` file under `src-tauri/src/`
//!   declares it as a `bool` const with a `// @flag <ID>` line right above it, and the row's
//!   `default` is that const's value. `where` equal to `release/flags.json` itself is a table-only
//!   flag: no Rust const reads it; scripts read the JSON and the webview reads `flag(id)` from
//!   `src/shell/flags.ts`. (3.7 lists `PQC_CLAIMS_ALLOWED` with no `where`, and L0-WP12's
//!   `cx-copy-lint` reads it from this file.) The 3.7 examples' `:line` suffixes are left out:
//!   the marker finds the const, and line numbers drift.
//! - `signoff`: `required` means a `true` value needs a sign-off record that verifies
//!   ([`crate::signoff::gate`]); `none` means the flag's own tests gate it.
//! - `record`: the record a `required` flag needs, `release/signoffs/<id>.json`; when left out it is
//!   `release/signoffs/<ID>.json`. The record's file stem is the sign-off id.
//!
//! `flags_tests.rs` ties the table to the code both ways and runs the sign-off gate; the webview
//! reads the same table through the generated `src/shell/flags.gen.ts` (`scripts/gen-flags.mjs`).
//! It is a build gate: only tests read it. A flag never defaults on a feature whose data source
//! does not exist (Rule 1).

use serde::Deserialize;

/// The table, repo-relative. Also the `where` of a table-only flag.
pub(crate) const TABLE_PATH: &str = "release/flags.json";
/// The marker that sits right above a flag's `const`, followed by one space and the flag's id.
pub(crate) const MARKER: &str = "// @flag";
/// Where sign-off records live, repo-relative.
const RECORD_DIR: &str = "release/signoffs/";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Table {
    pub version: u32,
    pub flags: Vec<Row>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    pub id: String,
    pub lane: String,
    #[serde(rename = "where")]
    pub where_: String,
    /// The flag's value in this build.
    pub default: bool,
    pub signoff: Signoff,
    #[serde(default)]
    pub record: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum Signoff {
    #[serde(rename = "required")]
    Required,
    #[serde(rename = "none")]
    NotNeeded,
}

impl Row {
    /// The record a `true` value needs, repo-relative; `None` when the flag needs no sign-off.
    pub(crate) fn record_path(&self) -> Option<String> {
        (self.signoff == Signoff::Required).then(|| {
            self.record
                .clone()
                .unwrap_or_else(|| format!("{RECORD_DIR}{}.json", self.id))
        })
    }

    /// The sign-off id: the record's file stem (`CL-S4` for `release/signoffs/CL-S4.json`).
    pub(crate) fn signoff_id(&self) -> Option<String> {
        // A path of another shape keeps its full text, which `parse` then refuses.
        self.record_path().map(|p| {
            p.strip_prefix(RECORD_DIR)
                .and_then(|f| f.strip_suffix(".json"))
                .map_or_else(|| p.clone(), str::to_string)
        })
    }

    /// The flag lives only in the table (no Rust const).
    pub(crate) fn table_only(&self) -> bool {
        self.where_ == TABLE_PATH
    }
}

/// Why the parsed file `src` does not bind `name` exactly once, as the marked const of `value`,
/// or `None` when it does. The check reads the syntax tree (`syn`), so whitespace, comments and
/// raw identifiers (`r#NAME`) make no difference, and text inside comments or strings is not code.
///
/// It refuses, for the name `name`:
/// - a file-level `#![cfg]` or `#![cfg_attr]` (the whole module can drop out of a build);
/// - any attribute but a doc comment on the marked const (a `cfg` or `cfg_attr` there, also when
///   written above the marker line, decides whether the const exists in a build);
/// - a marked const that is not a top-level `const NAME: bool = <literal>;` of `value`;
/// - any other binding of the name anywhere in the file: const, static, fn, type, module, `use`
///   or `pub use` (plain or renamed), macro, associated const, generic const or pattern;
/// - a glob `use` anywhere in the file (in a module or a fn body, a glob can bring in an item of
///   the same name that shadows the const for the code below it), except `use super::*` (or
///   `super::super::*`, and so on) that stays inside the file: no more hops than inline modules;
/// - an item-level macro call that mentions the name;
/// - outside `#[cfg(test)]` modules and items, any macro call (item, statement or expression
///   position, and any call nested in another macro's tokens) other than a bare name on
///   [`SAFE_MACROS`]: a macro defined elsewhere can expand to a same-name item without spelling
///   the name here. This also refuses an `include` outside a `#[cfg(test)]` module;
/// - a `use` that binds a reserved name ([`reserved`]) (a listed macro, `test`, `cfg`, `cfg_attr`, or a
///   crate a `use` may import a listed macro from), except `use <crate>::<listed macro>` from
///   [`USE_CRATES`], and a module or `extern crate` named like one of those crates;
/// - syntax `syn` keeps only as raw tokens (`Item::Verbatim`, such as a `macro` 2.0 item).
///
/// [`marked_consts`] adds [`path_mount_problems`]: no `#[path]` in the file mounts a file the scan
/// does not read.
///
/// [`macro_shadows`] refuses, crate-wide, what could change a bare listed name or a
/// `USE_CRATES` path: a `macro_rules!` with a reserved name ([`reserved`]), any macro-use attribute,
/// `extern crate self`, and an `extern crate .. as` one of those crates.
///
/// With the marked const unconditional and the only binding, every build compiles the module's
/// `NAME` to that one const. `lanes::l0::flag_values` then checks the compiled value itself.
fn declaration_problem(src: &str, name: &str, value: bool) -> Option<String> {
    use syn::visit::Visit;
    let file = match syn::parse_file(src) {
        Ok(f) => f,
        Err(e) => return Some(format!("does not parse as Rust ({e})")),
    };
    if file.attrs.iter().any(is_cfg) {
        return Some("the file carries #![cfg] or #![cfg_attr]".into());
    }
    let mut seen = Bindings {
        name,
        found: Vec::new(),
        depth: 0,
        test: 0,
    };
    seen.visit_file(&file);
    if !seen.found.is_empty() {
        return Some(format!(
            "{name} has another declaration or mention: {}",
            seen.found.join(", ")
        ));
    }
    let marked: Vec<&syn::ItemConst> = file
        .items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Const(c) if unraw(&c.ident) == name => Some(c),
            _ => None,
        })
        .collect();
    let [c] = marked.as_slice() else {
        return Some(format!("{name} is not declared once as a top-level const"));
    };
    if c.attrs.iter().any(|a| !a.path().is_ident("doc")) {
        return Some(format!(
            "the const {name} carries an attribute other than a doc comment"
        ));
    }
    let is_bool =
        matches!(&*c.ty, syn::Type::Path(t) if t.qself.is_none() && t.path.is_ident("bool"));
    let lit = match &*c.expr {
        syn::Expr::Lit(l) if l.attrs.is_empty() => match &l.lit {
            syn::Lit::Bool(b) => Some(b.value),
            _ => None,
        },
        _ => None,
    };
    if !is_bool || lit != Some(value) || !c.generics.params.is_empty() {
        return Some(format!(
            "the const {name} the compiler sees is not `{name}: bool = {value}`"
        ));
    }
    None
}

/// The macros a flag's file may call outside `#[cfg(test)]` code, by bare name only: standard
/// macros that expand to no item, plus `serde_json::json` (imported by `use`). No logging
/// macros: citrate-core depends on neither `log` nor `tracing`, so a bare `info!` could only be
/// a crate-local macro. A lane that needs another one adds it here (L0 review).
pub(crate) const SAFE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "print",
    "println",
    "format",
    "panic",
    "unreachable",
    "write",
    "writeln",
    "vec",
    "matches",
    "json",
];

/// The crates a flag's file may `use` a listed macro from (`use serde_json::json;`).
const USE_CRATES: &[&str] = &["std", "core", "alloc", "serde_json"];

/// Names whose meaning a flag's file relies on: no `use` in it rebinds them, and no
/// `macro_rules!` anywhere in the crate takes them.
fn reserved(n: &str) -> bool {
    SAFE_MACROS.contains(&n) || USE_CRATES.contains(&n) || ["test", "cfg", "cfg_attr"].contains(&n)
}

fn safe_macro(path: &syn::Path) -> bool {
    path.leading_colon.is_none()
        && path.segments.len() == 1
        && path
            .segments
            .first()
            .is_some_and(|s| SAFE_MACROS.contains(&unraw(&s.ident).as_str()))
}

/// Every macro call nested in `tokens` (`a::b ! (..)`), as its path text. `!=` is not a call.
fn nested_calls(tokens: proc_macro2::TokenStream, out: &mut Vec<String>) {
    use proc_macro2::{Spacing, TokenTree};
    let tts: Vec<TokenTree> = tokens.into_iter().collect();
    for (k, tt) in tts.iter().enumerate() {
        match tt {
            TokenTree::Group(g) => nested_calls(g.stream(), out),
            TokenTree::Punct(p) if p.as_char() == '!' && p.spacing() == Spacing::Alone => {
                let called = matches!(tts.get(k + 1), Some(TokenTree::Group(_)));
                let before = k.checked_sub(1).and_then(|j| tts.get(j));
                // `if !(..)`, `return !(..)`: a keyword before `!` makes it a unary not.
                const UNARY_AFTER: &[&str] = &[
                    "if", "while", "return", "match", "in", "break", "else", "yield",
                ];
                if let (true, Some(TokenTree::Ident(last))) = (called, before) {
                    if UNARY_AFTER.contains(&last.to_string().as_str()) {
                        continue;
                    }
                    // Walk back over `ident :: ident :: ...`.
                    let mut segs = vec![unraw_text(&last.to_string())];
                    let mut j = k - 1;
                    while j >= 3 {
                        let colons = matches!((&tts[j - 1], &tts[j - 2]),
                            (TokenTree::Punct(a), TokenTree::Punct(b)) if a.as_char() == ':' && b.as_char() == ':');
                        match (&tts[j - 3], colons) {
                            (TokenTree::Ident(i), true) => {
                                segs.insert(0, unraw_text(&i.to_string()));
                                j -= 3;
                            }
                            _ => break,
                        }
                    }
                    out.push(segs.join("::"));
                }
            }
            _ => {}
        }
    }
}

fn path_text(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|s| unraw(&s.ident))
        .collect::<Vec<_>>()
        .join("::")
}

/// `super::*`, `super::super::*`, ...: how many `super` hops, or `None` for any other glob.
fn super_hops(t: &syn::UseTree) -> Option<usize> {
    match t {
        syn::UseTree::Glob(_) => Some(0),
        syn::UseTree::Path(p) if p.ident == "super" => super_hops(&p.tree).map(|n| n + 1),
        _ => None,
    }
}

/// `#[cfg(test)]` exactly.
fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        matches!(&a.meta, syn::Meta::List(l) if l.path.is_ident("cfg") && l.tokens.to_string() == "test")
    })
}

/// Crate-wide, on every source's tokens (comments and spacing gone, `r#` read through, strings
/// are literals): what could change a bare listed macro or a [`USE_CRATES`] path in a flag's
/// file. A `macro_rules!` with a reserved name (textual scope reaches every module declared
/// after it) or with a name a macro fills in (`macro_rules! $n`), a macro called through a
/// metavariable (`$name!`, which can be `include` or `macro_rules`), any `macro_use`,
/// `extern crate self`, `extern crate .. as` a [`USE_CRATES`] name, an include of anything but
/// a literal `.rs` path under `src-tauri/src/` with no `..` and only `[A-Za-z0-9_./-]` (other
/// text is never scanned; an include in a macro body resolves against the call site's file, so
/// the scan takes no `..`), and `include` used other than as a call. A source that does not lex
/// is refused.
pub(crate) fn macro_shadows(sources: &[(String, String)]) -> Vec<String> {
    fn walk(file: &str, tokens: proc_macro2::TokenStream, out: &mut Vec<String>) {
        use proc_macro2::TokenTree;
        let tts: Vec<TokenTree> = tokens.into_iter().collect();
        let ident = |k: usize| match tts.get(k) {
            Some(TokenTree::Ident(i)) => Some(unraw_text(&i.to_string())),
            _ => None,
        };
        let punct =
            |k: usize, c: char| matches!(tts.get(k), Some(TokenTree::Punct(p)) if p.as_char() == c);
        for (k, tt) in tts.iter().enumerate() {
            if let TokenTree::Group(g) = tt {
                walk(file, g.stream(), out);
                continue;
            }
            // `$i!(..)`: a macro named by a metavariable can be `include` or `macro_rules` from the
            // caller, run on text this scan never checks (the K6 scan refuses it for the same
            // reason, commands/mod.rs).
            if punct(k, '$') && ident(k + 1).is_some() && punct(k + 2, '!') {
                out.push(format!(
                    "{file}: a macro called through a metavariable (`$name!`)"
                ));
            }
            match ident(k).as_deref() {
                Some("macro_use") => out.push(format!(
                    "{file}: a macro_use attribute can shadow a macro a flag's file calls"
                )),
                Some("macro_rules") if punct(k + 1, '!') => match ident(k + 2) {
                    Some(n) if reserved(&n) => {
                        out.push(format!("{file}: macro_rules! {n} takes a reserved name"));
                    }
                    Some(_) => {}
                    // `macro_rules! $n` in a macro-defining macro: the name is chosen by a caller.
                    None => out.push(format!(
                        "{file}: a macro_rules! whose name is not written out (a macro that defines macros)"
                    )),
                },
                // Included text is scanned only when it is one of the sources: a literal `.rs`
                // path that stays under src-tauri/src/. `include` not followed by `!` is a rename
                // (`use std::include as inc;`) that would hide later calls from this scan.
                Some("include") if !punct(k + 1, '!') => out.push(format!(
                    "{file}: `include` used other than as a call (a renamed include)"
                )),
                Some("include") => {
                    let target = match tts.get(k + 2) {
                        Some(TokenTree::Group(g)) => {
                            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                            match inner.as_slice() {
                                [TokenTree::Literal(l)] => Some(l.to_string()),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    let in_tree = target
                        .as_deref()
                        .and_then(|t| t.strip_prefix('"')?.strip_suffix('"'))
                        // rustc resolves an include! written in a macro body against the call
                        // site's file, which the scan cannot know, so no `..` is taken.
                        .filter(|t| !t.split('/').any(|seg| seg == ".."))
                        .and_then(|t| resolve_beside(file, t))
                        .is_some_and(|p| p.starts_with("src-tauri/src/") && p.ends_with(".rs"));
                    if !in_tree {
                        out.push(format!(
                            "{file}: an include of something other than a literal .rs path under src-tauri/src/"
                        ));
                    }
                }
                Some("extern") if ident(k + 1).as_deref() == Some("crate") => {
                    let krate = ident(k + 2);
                    let alias = (ident(k + 3).as_deref() == Some("as"))
                        .then(|| ident(k + 4))
                        .flatten();
                    let to_reserved = alias.as_deref().is_some_and(|a| USE_CRATES.contains(&a));
                    if krate.as_deref() == Some("self") || to_reserved {
                        out.push(format!(
                            "{file}: an extern crate that can stand in for a crate a flag's file uses"
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for (file, src) in sources {
        match src.parse::<proc_macro2::TokenStream>() {
            Ok(t) => walk(file, t, &mut out),
            Err(e) => out.push(format!("{file}: does not lex as Rust ({e})")),
        }
    }
    out
}

/// Why the `#[path]` attributes in `src` (repo-relative `file`) can mount something the scan does
/// not read, one entry each. Every `path = <value>` inside an attribute counts: `#[..]` and
/// `#![..]`, inside `cfg_attr` too, on any item and in macro bodies (a macro can emit the item it
/// sits on). A mounted file is never one of the scanned sources unless it is a `.rs` file under
/// src-tauri/src/, so each one must be. The compiler joins the value to the directory of the
/// module the item ends up in, which is not always the declaring file's: an inline module, an
/// `include!` from another directory or a macro expanded elsewhere each move it. Every such base
/// is under src-tauri/src/ (a scanned file's directory or one below it), so a relative path with
/// no `..` stays there whatever the base. Refused:
/// - a value that is not a plain string literal (`concat!(..)`, a suffix, a byte string);
/// - an absolute path, any `..` segment, or a character outside `[A-Za-z0-9_./-]` (a backslash,
///   a drive or stream `:`);
/// - inside a macro body or call (`name!(..)`, `macro_rules! name {..}`, `macro name(..) {..}`; not
///   `if !x {..}`): a `mod`, a `path =`, a `${..}` expression, and an `include` or `macro_rules`; anywhere: an attribute holding a
///   `$` (review of #1020, B1 and B2: text the scan cannot expand must not build a mount). The
///   `mod` rule alone closes the stable forms; the other two are kept as narrower guards;
/// - a target that is not a `.rs` file (a directory, `.inc`, `.txt`);
/// - an inner `#![path]`, and a `#[path]` on an inline module (it moves every mount inside it).
///
/// Symlinks are the caller's: the test walk refuses any symlink under src-tauri/src/, so a path
/// that stays in the tree by its text stays in it on disk.
fn path_mount_problems(file: &str, src: &str) -> Vec<String> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree};

    /// Whether the item after an attribute (`rest`: the tokens that follow it) is an inline
    /// module, `mod name { .. }`, past any further attributes and a visibility.
    fn on_inline_mod(rest: &[TokenTree]) -> bool {
        let mut k = 0;
        loop {
            match rest.get(k) {
                Some(TokenTree::Punct(p)) if p.as_char() == '#' => {
                    let bang =
                        matches!(rest.get(k + 1), Some(TokenTree::Punct(b)) if b.as_char() == '!');
                    k += 2 + usize::from(bang);
                }
                Some(TokenTree::Ident(i)) if i == "pub" => {
                    k += 1;
                    if matches!(rest.get(k), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis)
                    {
                        k += 1;
                    }
                }
                Some(TokenTree::Ident(i)) if i == "mod" => {
                    return matches!((rest.get(k + 1), rest.get(k + 2)),
                        (Some(TokenTree::Ident(_)), Some(TokenTree::Group(g))) if g.delimiter() == Delimiter::Brace);
                }
                _ => return false,
            }
        }
    }
    /// Every `path = <value>` in an attribute's tokens: `Some(text)` for a plain string literal.
    fn values(ts: TokenStream, out: &mut Vec<Option<String>>) {
        let tts: Vec<TokenTree> = ts.into_iter().collect();
        for (k, tt) in tts.iter().enumerate() {
            match tt {
                TokenTree::Group(g) => values(g.stream(), out),
                TokenTree::Ident(i) if unraw_text(&i.to_string()) == "path" => {
                    let eq =
                        matches!(tts.get(k + 1), Some(TokenTree::Punct(p)) if p.as_char() == '=');
                    if !eq {
                        continue;
                    }
                    let lit = match tts.get(k + 2) {
                        Some(TokenTree::Literal(l)) => {
                            syn::parse_str::<syn::LitStr>(&l.to_string())
                                .ok()
                                .filter(|s| s.suffix().is_empty())
                                .map(|s| s.value())
                        }
                        _ => None,
                    };
                    out.push(lit);
                }
                _ => {}
            }
        }
    }
    /// `rel` joined to `file`'s directory with `.` and empty segments dropped; `None` for an
    /// absolute path, a character outside [`plain_path_chars`], a `..` segment, or a `file`
    /// outside src-tauri/src/.
    fn resolve_in_tree(file: &str, rel: &str) -> Option<String> {
        if rel.starts_with('/') || !plain_path_chars(rel) {
            return None;
        }
        let mut parts: Vec<&str> = file.split('/').collect();
        parts.pop();
        if parts.get(..2) != Some(&["src-tauri", "src"][..]) {
            return None;
        }
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => return None,
                s => parts.push(s),
            }
        }
        Some(parts.join("/"))
    }
    fn problem(file: &str, value: Option<&str>, inner: bool, inline: bool) -> Option<String> {
        let Some(v) = value else {
            return Some("a #[path] whose value is not a plain string literal".into());
        };
        if inner {
            return Some(format!("an inner #![path = {v:?}]"));
        }
        if inline {
            return Some(format!(
                "a #[path = {v:?}] on an inline module (it moves every mount inside it)"
            ));
        }
        let in_tree = resolve_in_tree(file, v).is_some_and(|p| is_rust_source(&p));
        (!in_tree).then(|| {
            format!(
                "a #[path = {v:?}] that is not a relative .rs path under src-tauri/src/ with no `..`"
            )
        })
    }
    /// Whether `tts[k]` is a lone `=` (not `==` or `=>`).
    fn lone_eq(tts: &[TokenTree], k: usize) -> bool {
        let Some(TokenTree::Punct(p)) = tts.get(k) else {
            return false;
        };
        p.as_char() == '='
            && !(p.spacing() == proc_macro2::Spacing::Joint
                && matches!(tts.get(k + 1), Some(TokenTree::Punct(q)) if matches!(q.as_char(), '=' | '>')))
    }
    /// Whether a token stream holds a `$` at any depth.
    fn has_dollar(ts: TokenStream) -> bool {
        ts.into_iter().any(|tt| match tt {
            TokenTree::Punct(p) => p.as_char() == '$',
            TokenTree::Group(g) => has_dollar(g.stream()),
            _ => false,
        })
    }
    /// `in_macro`: `ts` is (inside) a macro body or a macro call's tokens, where text this scan
    /// cannot expand turns into items. Review of #1020: B1 (the attribute's `#` arrives as a token)
    /// and B2 (the `path` name arrives in a variable) both build a `#[path]` there, and only a `mod`
    /// item takes one, so no `mod`, no `path =` and no `${..}` is written inside a macro (a
    /// `name!(..)` call, a `macro_rules!` body, or a `macro name(..) {..}`).
    fn walk(file: &str, ts: TokenStream, in_macro: bool, out: &mut Vec<String>) {
        let tts: Vec<TokenTree> = ts.into_iter().collect();
        // The group after `name!` or `macro_rules! name`, and the groups of a `macro name(..) {..}`
        // (decl_macro), hold macro tokens. `if !x { .. }` and the like are not macro calls.
        const NOT_MACROS: &[&str] = &[
            "if", "while", "match", "return", "in", "else", "let", "break", "yield", "for", "as",
        ];
        let mut macro_groups: Vec<usize> = Vec::new();
        for (k, tt) in tts.iter().enumerate() {
            if in_macro
                && matches!(tt, TokenTree::Punct(p) if p.as_char() == '$')
                && matches!(tts.get(k + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
            {
                out.push(format!(
                    "{file}: a `${{..}}` macro expression (it can build any token, `mod` included)"
                ));
            }
            if let TokenTree::Ident(i) = tt {
                // Raw identifiers (`r#include`, `r#macro_rules`) name the same items (round 6).
                let name = unraw_text(&i.to_string());
                let name = name.as_str();
                if name == "macro" && matches!(tts.get(k + 1), Some(TokenTree::Ident(_))) {
                    for g in [k + 2, k + 3] {
                        if matches!(tts.get(g), Some(TokenTree::Group(_))) {
                            macro_groups.push(g);
                        }
                    }
                }
                let keyword = NOT_MACROS.iter().any(|w| i == w);
                if !keyword
                    && matches!(tts.get(k + 1), Some(TokenTree::Punct(b)) if b.as_char() == '!')
                {
                    let g = if matches!(tts.get(k + 2), Some(TokenTree::Ident(_))) {
                        k + 3
                    } else {
                        k + 2
                    };
                    if matches!(tts.get(g), Some(TokenTree::Group(_))) {
                        macro_groups.push(g);
                    }
                }
                // Round 5: a macro can take `include` or `macro_rules` from its caller as plain
                // tokens (with the `!` or the name as another token) and run it on its own text,
                // so neither is written inside a macro body or call. Every include in the tree is
                // a direct `include!` in a test module, and every macro_rules is top level.
                if in_macro && (name == "include" || name == "macro_rules") {
                    out.push(format!(
                        "{file}: `{name}` inside a macro body or call (the macro can run it on text the scan never reads)"
                    ));
                }
                if in_macro && name == "mod" {
                    out.push(format!(
                        "{file}: a `mod` inside a macro body or call (a macro can give it any #[path])"
                    ));
                }
                if in_macro && name == "path" && lone_eq(&tts, k + 1) {
                    out.push(format!(
                        "{file}: a `path =` inside a macro body or call (it can become a #[path])"
                    ));
                }
            }
            match tt {
                TokenTree::Group(g) => {
                    walk(file, g.stream(), in_macro || macro_groups.contains(&k), out)
                }
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    let bang =
                        matches!(tts.get(k + 1), Some(TokenTree::Punct(b)) if b.as_char() == '!');
                    let at = k + 1 + usize::from(bang);
                    let Some(TokenTree::Group(g)) = tts.get(at) else {
                        continue;
                    };
                    if g.delimiter() != Delimiter::Bracket {
                        continue;
                    }
                    // B2: `#[$m]`, `#[$k = ".."]`, `#[cfg_attr(x, $m)]`: a macro variable inside an
                    // attribute can be any attribute, a `#[path]` included.
                    if has_dollar(g.stream()) {
                        out.push(format!("{file}: an attribute built from a macro variable"));
                    }
                    let mut found = Vec::new();
                    values(g.stream(), &mut found);
                    let inline = on_inline_mod(tts.get(at + 1..).unwrap_or_default());
                    for v in found {
                        if let Some(why) = problem(file, v.as_deref(), bang, inline) {
                            out.push(format!("{file}: {why}"));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    match src.parse::<TokenStream>() {
        Ok(ts) => {
            let mut out = Vec::new();
            walk(file, ts, false, &mut out);
            out
        }
        Err(e) => vec![format!("{file}: does not lex as Rust ({e})")],
    }
}

/// Whether every character of a mount or include value is in `[A-Za-z0-9_./-]`. Anything else
/// can mean another file to some compiler host: a backslash or `C:` on Windows, `a.rs:b` (an NTFS
/// stream), a `~`, a space (review of #1020, B3).
fn plain_path_chars(rel: &str) -> bool {
    rel.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'))
}

/// `rel` resolved against the directory of the repo-relative `file`, with `.` and `..` applied;
/// `None` for an absolute path, a character outside [`plain_path_chars`], or a `..` above the
/// repo root.
fn resolve_beside(file: &str, rel: &str) -> Option<String> {
    if rel.starts_with('/') || !plain_path_chars(rel) {
        return None;
    }
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn unraw_text(s: &str) -> String {
    s.strip_prefix("r#").unwrap_or(s).to_string()
}

/// `cfg` or `cfg_attr`.
fn is_cfg(a: &syn::Attribute) -> bool {
    a.path().is_ident("cfg") || a.path().is_ident("cfg_attr")
}

fn unraw(i: &syn::Ident) -> String {
    use syn::ext::IdentExt;
    i.unraw().to_string()
}

fn has_glob(t: &syn::UseTree) -> bool {
    match t {
        syn::UseTree::Glob(_) => true,
        syn::UseTree::Path(p) => has_glob(&p.tree),
        syn::UseTree::Group(g) => g.items.iter().any(has_glob),
        syn::UseTree::Name(_) | syn::UseTree::Rename(_) => false,
    }
}

/// Whether a macro's tokens name `name` (as an identifier, raw or not, or inside a literal:
/// failing closed on a string that spells it is fine in a flag's file).
fn tokens_mention(mac: &syn::Macro, name: &str) -> bool {
    mac.tokens
        .to_string()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|w| w == name)
}

/// Why a macro call outside test code is refused: the call itself or one nested in its tokens is
/// not a bare listed macro.
fn unsafe_call(mac: &syn::Macro) -> Option<String> {
    if !safe_macro(&mac.path) {
        return Some(format!(
            "a macro {}! that is not in SAFE_MACROS",
            path_text(&mac.path)
        ));
    }
    let mut nested = Vec::new();
    nested_calls(mac.tokens.clone(), &mut nested);
    nested
        .into_iter()
        .find(|p| !(SAFE_MACROS.contains(&p.as_str())))
        .map(|p| {
            format!(
                "a macro {p}! nested in {}! that is not in SAFE_MACROS",
                path_text(&mac.path)
            )
        })
}

/// Every binding of `name` in a file, each but the first top-level const recorded in `found`.
struct Bindings<'a> {
    name: &'a str,
    found: Vec<String>,
    /// How many inline modules deep the visit is (0: the file's own module).
    depth: usize,
    /// How many `#[cfg(test)]` modules or fns (or `#[test]` fns) enclose the visit.
    test: usize,
}

impl Bindings<'_> {
    fn note(&mut self, i: &syn::Ident, what: &str) {
        if unraw(i) == self.name {
            self.found.push(what.to_string());
        }
    }

    /// A `use` that binds a reserved name to anything but a listed macro of a [`USE_CRATES`]
    /// crate (`use serde_json::json;` is fine, `use crate::x::shadow as eprintln;` and
    /// `use tauri::command as test;` are not).
    fn use_macro_names(&mut self, prefix: &mut Vec<String>, t: &syn::UseTree) {
        let check = |this: &mut Self, path: Vec<String>, bound: String| {
            if !reserved(&bound) {
                return;
            }
            let ok = matches!(path.as_slice(),
                [c, n] if USE_CRATES.contains(&c.as_str()) && *n == bound && SAFE_MACROS.contains(&n.as_str()));
            if !ok {
                this.found
                    .push(format!("a use that binds the reserved name {bound}"));
            }
        };
        match t {
            syn::UseTree::Path(p) => {
                prefix.push(unraw(&p.ident));
                self.use_macro_names(prefix, &p.tree);
                prefix.pop();
            }
            syn::UseTree::Group(g) => {
                for t in &g.items {
                    self.use_macro_names(prefix, t);
                }
            }
            syn::UseTree::Name(n) => {
                let bound = unraw(&n.ident);
                let mut path = prefix.clone();
                path.push(bound.clone());
                check(self, path, bound);
            }
            syn::UseTree::Rename(r) => {
                let mut path = prefix.clone();
                path.push(unraw(&r.ident));
                check(self, path, unraw(&r.rename));
            }
            syn::UseTree::Glob(_) => {}
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for Bindings<'_> {
    fn visit_file(&mut self, f: &'ast syn::File) {
        // The top-level const of this name is the candidate; `declaration_problem` checks it.
        // Every other item is visited in full, the candidate's type and value too.
        let mut candidate = false;
        for item in &f.items {
            match item {
                syn::Item::Const(c) if unraw(&c.ident) == self.name && !candidate => {
                    candidate = true;
                    for a in &c.attrs {
                        self.visit_attribute(a);
                    }
                    self.visit_generics(&c.generics);
                    self.visit_type(&c.ty);
                    self.visit_expr(&c.expr);
                }
                _ => self.visit_item(item),
            }
        }
    }
    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        self.note(&i.ident, "a second const");
        syn::visit::visit_item_const(self, i);
    }
    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        self.note(&i.ident, "a static");
        syn::visit::visit_item_static(self, i);
    }
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        self.note(&i.sig.ident, "a fn");
        // Only `#[cfg(test)]`: a `#[test]` attribute could be a `use .. as test` of another one.
        let test = is_cfg_test(&i.attrs);
        self.test += usize::from(test);
        syn::visit::visit_item_fn(self, i);
        self.test -= usize::from(test);
    }
    fn visit_item_struct(&mut self, i: &'ast syn::ItemStruct) {
        self.note(&i.ident, "a struct");
        syn::visit::visit_item_struct(self, i);
    }
    fn visit_item_enum(&mut self, i: &'ast syn::ItemEnum) {
        self.note(&i.ident, "an enum");
        syn::visit::visit_item_enum(self, i);
    }
    fn visit_item_union(&mut self, i: &'ast syn::ItemUnion) {
        self.note(&i.ident, "a union");
        syn::visit::visit_item_union(self, i);
    }
    fn visit_item_type(&mut self, i: &'ast syn::ItemType) {
        self.note(&i.ident, "a type alias");
        syn::visit::visit_item_type(self, i);
    }
    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        self.note(&i.ident, "a trait");
        syn::visit::visit_item_trait(self, i);
    }
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        self.note(&i.ident, "a module");
        if USE_CRATES.contains(&unraw(&i.ident).as_str()) {
            self.found
                .push(format!("a module named {}", unraw(&i.ident)));
        }
        let test = is_cfg_test(&i.attrs);
        self.depth += 1;
        self.test += usize::from(test);
        syn::visit::visit_item_mod(self, i);
        self.test -= usize::from(test);
        self.depth -= 1;
    }
    fn visit_item_extern_crate(&mut self, i: &'ast syn::ItemExternCrate) {
        self.note(&i.ident, "an extern crate");
        if let Some((_, r)) = &i.rename {
            self.note(r, "an extern crate rename");
        }
        let bound = i.rename.as_ref().map_or(&i.ident, |(_, r)| r);
        if i.ident == "self" || USE_CRATES.contains(&unraw(bound).as_str()) {
            self.found
                .push("an extern crate that can stand in for a used crate".into());
        }
        syn::visit::visit_item_extern_crate(self, i);
    }
    fn visit_item_use(&mut self, i: &'ast syn::ItemUse) {
        if has_glob(&i.tree) {
            let hops = super_hops(&i.tree);
            if !hops.is_some_and(|n| n >= 1 && n <= self.depth) {
                self.found
                    .push("a glob use (only `use super::*` inside the file is allowed)".into());
            }
        }
        self.use_macro_names(&mut Vec::new(), &i.tree);
        syn::visit::visit_item_use(self, i);
    }
    fn visit_use_name(&mut self, i: &'ast syn::UseName) {
        self.note(&i.ident, "a use");
    }
    fn visit_use_rename(&mut self, i: &'ast syn::UseRename) {
        self.note(&i.rename, "a use ... as");
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        // Every macro call outside test code, in any position, item calls included (see
        // `visit_item_macro`, which skips `macro_rules!` definitions).
        if self.test == 0 {
            if let Some(why) = unsafe_call(m) {
                self.found.push(why);
            }
        }
        syn::visit::visit_macro(self, m);
    }
    fn visit_item(&mut self, i: &'ast syn::Item) {
        if matches!(i, syn::Item::Verbatim(_)) {
            self.found
                .push("syntax syn cannot read (a macro 2.0 item or similar)".into());
        }
        syn::visit::visit_item(self, i);
    }
    fn visit_item_macro(&mut self, i: &'ast syn::ItemMacro) {
        if let Some(id) = &i.ident {
            self.note(id, "a macro_rules name");
        }
        if tokens_mention(&i.mac, self.name) {
            self.found
                .push("an item-level macro call that names it".into());
        }
        // A `macro_rules!` definition expands nothing here; its calls are checked where they
        // are made. Every other item macro (`include` too) goes through `visit_macro`.
        if !i.mac.path.is_ident("macro_rules") {
            syn::visit::visit_item_macro(self, i);
        }
    }
    fn visit_impl_item_const(&mut self, i: &'ast syn::ImplItemConst) {
        self.note(&i.ident, "an associated const");
        syn::visit::visit_impl_item_const(self, i);
    }
    fn visit_trait_item_const(&mut self, i: &'ast syn::TraitItemConst) {
        self.note(&i.ident, "a trait const");
        syn::visit::visit_trait_item_const(self, i);
    }
    fn visit_foreign_item_static(&mut self, i: &'ast syn::ForeignItemStatic) {
        self.note(&i.ident, "an extern static");
        syn::visit::visit_foreign_item_static(self, i);
    }
    fn visit_foreign_item_fn(&mut self, i: &'ast syn::ForeignItemFn) {
        self.note(&i.sig.ident, "an extern fn");
        syn::visit::visit_foreign_item_fn(self, i);
    }
    fn visit_const_param(&mut self, i: &'ast syn::ConstParam) {
        self.note(&i.ident, "a const generic");
        syn::visit::visit_const_param(self, i);
    }
    fn visit_pat_ident(&mut self, i: &'ast syn::PatIdent) {
        self.note(&i.ident, "a pattern binding");
        syn::visit::visit_pat_ident(self, i);
    }
}

fn is_ident(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A sign-off id names files under `release/signoffs/`, so it is one plain path segment.
fn is_signoff_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

/// A `.rs` path under `src-tauri/src/` with no empty, `.` or `..` segment.
fn is_rust_source(p: &str) -> bool {
    p.starts_with("src-tauri/src/")
        && p.ends_with(".rs")
        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// Parse and check the table: version 1, unique ids and sign-off ids, a known lane, a `where`
/// that is a Rust source or the table itself, and a `record` only on a `required` row, naming one
/// file directly in `release/signoffs/`.
pub(crate) fn parse(text: &str) -> Result<Table, String> {
    let t: Table = serde_json::from_str(text).map_err(|e| format!("{TABLE_PATH}: {e}"))?;
    if t.version != 1 {
        return Err(format!("{TABLE_PATH}: version must be 1"));
    }
    let mut ids: Vec<&str> = Vec::new();
    let mut signoffs: Vec<String> = Vec::new();
    for r in &t.flags {
        let at = format!("{TABLE_PATH} row {}", r.id);
        if !is_ident(&r.id) || ids.contains(&r.id.as_str()) {
            return Err(format!("{at}: id must be a unique SCREAMING_CASE name"));
        }
        ids.push(&r.id);
        let lane_ok = r.lane.len() == 2
            && r.lane.starts_with('L')
            && r.lane[1..].chars().all(|c| c.is_ascii_digit());
        if !lane_ok {
            return Err(format!("{at}: lane must be L0..L9"));
        }
        if !r.table_only() && !is_rust_source(&r.where_) {
            return Err(format!(
                "{at}: where must be a .rs path under src-tauri/src/ or {TABLE_PATH}"
            ));
        }
        if r.record.is_some() && r.signoff != Signoff::Required {
            return Err(format!(
                "{at}: only a signoff \"required\" row names a record"
            ));
        }
        if let (Some(path), Some(id)) = (r.record_path(), r.signoff_id()) {
            let shape_ok = path == format!("{RECORD_DIR}{id}.json") && is_signoff_id(&id);
            if !shape_ok || signoffs.contains(&id) {
                return Err(format!(
                    "{at}: record must be a unique release/signoffs/<id>.json, id one plain segment"
                ));
            }
            signoffs.push(id);
        }
    }
    Ok(t)
}

/// The committed table.
pub(crate) fn load() -> Result<Table, String> {
    parse(include_str!("../../release/flags.json"))
}

/// A const marked as a flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    pub file: String,
    pub id: String,
    pub value: bool,
}

/// `pub(crate) const NAME: bool = true;` (any visibility) as `(NAME, value)`.
fn bool_const(line: &str) -> Option<(&str, bool)> {
    let l = line.trim();
    let l = l
        .strip_prefix("pub(crate) ")
        .or_else(|| l.strip_prefix("pub "))
        .unwrap_or(l);
    let (name, rest) = l.strip_prefix("const ")?.split_once(": bool = ")?;
    let value = match rest {
        "true;" => true,
        "false;" => false,
        _ => return None,
    };
    is_ident(name).then_some((name, value))
}

/// A line that is meant as a flag marker: a `//` comment whose text starts with `@flag`, in any
/// spacing (`// @flag`, `//@flag`, `//  @flag X`). Doc comments (`///`, `//!`) are not markers.
fn looks_like_marker(line: &str) -> bool {
    let t = line.trim_start();
    t.strip_prefix("//").is_some_and(|rest| {
        !rest.starts_with('/') && !rest.starts_with('!') && rest.trim_start().starts_with("@flag")
    })
}

/// The flags marked in one file. A marker is exactly `// @flag <ID>`, sits right above
/// `const <ID>: bool = <literal>;` with the same id, and the file's syntax tree binds that id only
/// there, with no `cfg` on it ([`declaration_problem`]). A file with a marker carries no `#[path]`
/// that mounts something outside the scanned tree ([`path_mount_problems`]). A malformed marker is
/// refused, never skipped.
pub(crate) fn marked_consts(file: &str, src: &str) -> Result<Vec<Marked>, String> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out: Vec<Marked> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !looks_like_marker(line) {
            continue;
        }
        let at = format!("{file}:{}", i + 1);
        let id = line
            .trim()
            .strip_prefix(MARKER)
            .and_then(|r| r.strip_prefix(' '))
            .filter(|id| is_ident(id))
            .ok_or_else(|| format!("{at}: a marker is exactly `{MARKER} <ID>`"))?;
        let Some((name, value)) = lines.get(i + 1).and_then(|l| bool_const(l)) else {
            return Err(format!(
                "{at}: `{MARKER} {id}` must sit right above `const {id}: bool = true|false;`"
            ));
        };
        if name != id {
            return Err(format!("{at}: `{MARKER} {id}` marks const {name}"));
        }
        if out.iter().any(|m| m.id == name) {
            return Err(format!("{at}: {name} is marked twice"));
        }
        // The syntax tree, not the text, decides what the compiler sees: one unconditional
        // top-level const of this value, and no other binding of the name in the file.
        if let Some(why) = declaration_problem(src, name, value) {
            return Err(format!("{file}: {why}"));
        }
        out.push(Marked {
            file: file.to_string(),
            id: name.to_string(),
            value,
        });
    }
    // A flag file mounts nothing the scan does not read (L0-WP09c).
    if !out.is_empty() {
        if let Some(why) = path_mount_problems(file, src).into_iter().next() {
            return Err(why);
        }
    }
    Ok(out)
}

/// Every disagreement between the table and the marked consts of `sources` (file, text): a
/// malformed marker, a marked const with no row, a Rust row with no marked const, a default
/// that is not the code's value, a crate-wide [`macro_shadows`] finding, and, crate-wide, a
/// `#[path]` that mounts something outside the scanned tree ([`path_mount_problems`]: the mount
/// lines of the flag files, wherever they sit, included).
pub(crate) fn mismatches(table: &Table, sources: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = macro_shadows(sources);
    let mut marked: Vec<Marked> = Vec::new();
    for (file, src) in sources {
        match marked_consts(file, src) {
            // A flag file's own `#[path]` findings come back from `marked_consts`.
            Ok(m) if m.is_empty() => out.extend(path_mount_problems(file, src)),
            Ok(m) => marked.extend(m),
            Err(e) => out.push(e),
        }
    }
    for m in &marked {
        if !table
            .flags
            .iter()
            .any(|r| r.id == m.id && r.where_ == m.file)
        {
            out.push(format!(
                "{}: {} is marked {MARKER} but has no row in {TABLE_PATH}",
                m.file, m.id
            ));
        }
    }
    for r in table.flags.iter().filter(|r| !r.table_only()) {
        let Some(m) = marked.iter().find(|m| m.id == r.id && m.file == r.where_) else {
            out.push(format!(
                "{TABLE_PATH} row {} points at no `{MARKER} {}` const in {}",
                r.id, r.id, r.where_
            ));
            continue;
        };
        if m.value != r.default {
            out.push(format!(
                "{TABLE_PATH} row {} says {} but {} has {}",
                r.id, r.default, r.where_, m.value
            ));
        }
    }
    out
}

/// The value a `required` row's sign-off gate checks: on when the table's `default` is on or, for
/// a Rust row, when its marked const in `where` is on. Gating on the code as well as the table
/// means a const flipped without a table edit still needs its record. A Rust row whose marked
/// const is not in `sources` is refused, never read as off.
pub(crate) fn gated_value(row: &Row, sources: &[(String, String)]) -> Result<bool, String> {
    if row.table_only() {
        return Ok(row.default);
    }
    let missing = || {
        format!(
            "{TABLE_PATH} row {} points at no `{MARKER} {}` const in {}",
            row.id, row.id, row.where_
        )
    };
    let (file, src) = sources
        .iter()
        .find(|(f, _)| *f == row.where_)
        .ok_or_else(missing)?;
    let marked = marked_consts(file, src)?;
    let m = marked.iter().find(|m| m.id == row.id).ok_or_else(missing)?;
    Ok(row.default || m.value)
}
