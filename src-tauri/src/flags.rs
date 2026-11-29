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
/// - outside `#[cfg(test)]` code, a macro call in item or statement position that is not on
///   [`SAFE_MACROS`] (a macro defined elsewhere can expand to a same-name item without spelling
///   the name here, and a statement macro's items are visible to the whole block), which also
///   refuses an `include` outside a `#[cfg(test)]` module, and a `use` that imports or renames
///   anything to one of those macro names.
///
/// [`macro_shadows`] refuses, crate-wide, a `macro_rules!` with one of those names and any
/// macro-use attribute, so a listed name always means the standard or listed crate's macro.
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

/// The macros a flag's file may call in item or statement position outside `#[cfg(test)]` code:
/// standard macros that expand to no item, plus logging and `serde_json::json`. Called bare or
/// as `<crate>::<name>` for a crate in [`SAFE_MACRO_CRATES`]. A lane that needs another one adds
/// it here (L0 review).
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
    "trace",
    "debug",
    "info",
    "warn",
    "error",
];

/// The crates a listed macro may be called through (`tracing::warn!`, `serde_json::json!`).
const SAFE_MACRO_CRATES: &[&str] = &["std", "core", "alloc", "serde_json", "tracing", "log"];

fn safe_macro(path: &syn::Path) -> bool {
    let segs: Vec<String> = path.segments.iter().map(|s| unraw(&s.ident)).collect();
    match segs.as_slice() {
        [m] => path.leading_colon.is_none() && SAFE_MACROS.contains(&m.as_str()),
        [c, m] => SAFE_MACRO_CRATES.contains(&c.as_str()) && SAFE_MACROS.contains(&m.as_str()),
        _ => false,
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

/// Crate-wide: a `macro_rules!` named like one of [`SAFE_MACROS`], or any macro-use attribute,
/// could change what a listed macro call in a flag's file expands to. Read as text over every
/// source (comments and strings included, failing closed; this file and its tests build the
/// two needles with `concat!` so they do not match themselves).
pub(crate) fn macro_shadows(sources: &[(String, String)]) -> Vec<String> {
    const MACRO_USE: &str = concat!("macro", "_use");
    const MACRO_RULES: &str = concat!("macro", "_rules!");
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (file, src) in sources {
        if src.contains(MACRO_USE) {
            out.push(format!(
                "{file}: a {MACRO_USE} attribute can shadow a macro a flag's file calls"
            ));
        }
        let mut rest = src.as_str();
        while let Some(at) = rest.find(MACRO_RULES) {
            rest = &rest[at + MACRO_RULES.len()..];
            let name: String = rest
                .trim_start()
                .trim_start_matches("r#")
                .chars()
                .take_while(|c| is_word(*c))
                .collect();
            if SAFE_MACROS.contains(&name.as_str()) {
                out.push(format!(
                    "{file}: macro_rules! {name} shadows a macro a flag's file may call"
                ));
            }
        }
    }
    out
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

    /// A `use` that binds a listed macro's name to anything but that macro of a listed crate
    /// (`use serde_json::json;` is fine, `use crate::x::shadow as eprintln;` is not).
    fn use_macro_names(&mut self, prefix: &mut Vec<String>, t: &syn::UseTree) {
        let check = |this: &mut Self, path: Vec<String>, bound: String| {
            if !SAFE_MACROS.contains(&bound.as_str()) {
                return;
            }
            let ok = matches!(path.as_slice(),
                [c, n] if SAFE_MACRO_CRATES.contains(&c.as_str()) && *n == bound);
            if !ok {
                this.found
                    .push(format!("a use that binds the macro name {bound}"));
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

    /// A macro call in statement or block-tail position: its items would be visible to the whole
    /// block. Outside test code only listed macros may be called there.
    fn block_macro(&mut self, mac: &syn::Macro) {
        if self.test == 0 && !safe_macro(&mac.path) {
            self.found.push(format!(
                "a statement macro {}! that is not in SAFE_MACROS",
                path_text(&mac.path)
            ));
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
        let test = is_cfg_test(&i.attrs) || i.attrs.iter().any(|a| a.path().is_ident("test"));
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
    fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
        match s {
            syn::Stmt::Macro(m) => self.block_macro(&m.mac),
            syn::Stmt::Expr(syn::Expr::Macro(m), _) => self.block_macro(&m.mac),
            _ => {}
        }
        syn::visit::visit_stmt(self, s);
    }
    fn visit_item_macro(&mut self, i: &'ast syn::ItemMacro) {
        if let Some(id) = &i.ident {
            self.note(id, "a macro_rules name");
        }
        if tokens_mention(&i.mac, self.name) {
            self.found
                .push("an item-level macro call that names it".into());
        }
        let definition = i.mac.path.is_ident("macro_rules");
        if !definition && self.test == 0 && !safe_macro(&i.mac.path) {
            // `include` lands here too: outside a `#[cfg(test)]` module it is refused.
            self.found.push(format!(
                "an item macro {}! that is not in SAFE_MACROS",
                path_text(&i.mac.path)
            ));
        }
        syn::visit::visit_item_macro(self, i);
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
/// there, with no `cfg` on it ([`declaration_problem`]). A malformed marker is refused, never
/// skipped.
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
    Ok(out)
}

/// Every disagreement between the table and the marked consts of `sources` (file, text): a
/// malformed marker, a marked const with no row, a Rust row with no marked const, a default
/// that is not the code's value, and a crate-wide [`macro_shadows`] finding.
pub(crate) fn mismatches(table: &Table, sources: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = macro_shadows(sources);
    let mut marked: Vec<Marked> = Vec::new();
    for (file, src) in sources {
        match marked_consts(file, src) {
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
