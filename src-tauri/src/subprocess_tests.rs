use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::visit::Visit as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    SharedHelper,
    ExistingLocalProtection,
    PlatformOrTestOnly,
}

#[derive(Clone, Copy, Debug)]
struct ExpectedSite {
    file: &'static str,
    owner: &'static str,
    program: &'static str,
    ordinal: usize,
    policy: Policy,
}

const EXPECTED_SITES: &[ExpectedSite] = &[
    ExpectedSite {
        file: "agent_runtime_ipc.rs",
        owner: "probe_codex_sandbox",
        program: "bwrap",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "fleet_tailscale.rs",
        owner: "detect_tailscale_cli",
        program: "&cli",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "fork_dry_run.rs",
        owner: "run_fork",
        program: "bin",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "hello_mint_e2e_sidecar.rs",
        owner: "given_sidecar_session",
        program: "&bin",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "ipfs.rs",
        owner: "IpfsManager::ensure_init",
        program: "&self.bin",
        ordinal: 0,
        policy: Policy::ExistingLocalProtection,
    },
    ExpectedSite {
        file: "ipfs.rs",
        owner: "IpfsManager::ensure_init",
        program: "&self.bin",
        ordinal: 1,
        policy: Policy::ExistingLocalProtection,
    },
    ExpectedSite {
        file: "knowledge_import.rs",
        owner: "run_importer_child",
        program: "&plan.importer",
        ordinal: 0,
        policy: Policy::ExistingLocalProtection,
    },
    ExpectedSite {
        file: "lanes/l0/node_enroll.rs",
        owner: "run_pq_keygen",
        program: "bin",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "lanes/l0/svc_units.rs",
        owner: "SystemRunner::run",
        program: "program",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "lanes/l2/devnet_process.rs",
        owner: "Devnet::start",
        program: "bin",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "lanes/l5/voice_tts.rs",
        owner: "spawn",
        program: "&i.program",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "lanes/l5/voice_tts.rs",
        owner: "run_list",
        program: "&i.program",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "lanes/l8/fl_power.rs",
        owner: "run",
        program: "program",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "net/firewall.rs",
        owner: "run_capped",
        program: "program",
        ordinal: 0,
        policy: Policy::ExistingLocalProtection,
    },
    ExpectedSite {
        file: "net/warp_cli.rs",
        owner: "probe",
        program: "cli",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "node_holder.rs",
        owner: "port_holder_pid",
        program: "\"lsof\"",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "node_holder.rs",
        owner: "port_holder_pid",
        program: "\"netstat\"",
        ordinal: 1,
        policy: Policy::ExistingLocalProtection,
    },
    ExpectedSite {
        file: "owned_cleanup.rs",
        owner: "ps_args",
        program: "\"/bin/ps\"",
        ordinal: 0,
        policy: Policy::PlatformOrTestOnly,
    },
    ExpectedSite {
        file: "postdeploy.rs",
        owner: "forge_standard_json",
        program: "bin",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
    ExpectedSite {
        file: "tier.rs",
        owner: "run_stdout",
        program: "program",
        ordinal: 0,
        policy: Policy::SharedHelper,
    },
];

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SiteKey {
    file: String,
    owner: String,
    program: String,
    ordinal: usize,
}

#[derive(Debug)]
struct FoundSite {
    key: SiteKey,
    uses_shared_helper: bool,
}

fn cfg_test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && matches!(&attr.meta, syn::Meta::List(list) if list.tokens.to_string() == "test")
    })
}

fn command_aliases(file: &syn::File) -> BTreeSet<String> {
    fn collect(tree: &syn::UseTree, prefix: &mut Vec<String>, aliases: &mut BTreeSet<String>) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                collect(&path.tree, prefix, aliases);
                prefix.pop();
            }
            syn::UseTree::Name(name) => {
                if prefix == &["std", "process"] && name.ident == "Command" {
                    aliases.insert("Command".to_string());
                }
            }
            syn::UseTree::Rename(rename) => {
                if prefix == &["std", "process"] && rename.ident == "Command" {
                    aliases.insert(rename.rename.to_string());
                }
            }
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    collect(item, prefix, aliases);
                }
            }
            syn::UseTree::Glob(_) => {}
        }
    }

    #[derive(Default)]
    struct AliasVisitor {
        aliases: BTreeSet<String>,
    }

    impl<'ast> syn::visit::Visit<'ast> for AliasVisitor {
        fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
            collect(&item.tree, &mut Vec::new(), &mut self.aliases);
        }

        fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
            if !cfg_test_only(&item.attrs) {
                syn::visit::visit_item_mod(self, item);
            }
        }
    }

    let mut visitor = AliasVisitor::default();
    visitor.visit_file(file);
    visitor.aliases
}

fn command_program<'a>(expr: &'a syn::Expr, aliases: &BTreeSet<String>) -> Option<&'a syn::Expr> {
    let syn::Expr::Call(call) = expr else {
        return None;
    };
    command_program_call(call, aliases)
}

fn command_program_call<'a>(
    call: &'a syn::ExprCall,
    aliases: &BTreeSet<String>,
) -> Option<&'a syn::Expr> {
    let syn::Expr::Path(function) = &*call.func else {
        return None;
    };
    let segments: Vec<String> = function
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    let full = segments == ["std", "process", "Command", "new"];
    let imported = segments.len() == 2 && segments[1] == "new" && aliases.contains(&segments[0]);
    (full || imported).then(|| call.args.first()).flatten()
}

fn expression_name(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Field(field) => Some(format!(
            "{}.{}",
            expression_name(&field.base)?,
            match &field.member {
                syn::Member::Named(name) => name.to_string(),
                syn::Member::Unnamed(index) => index.index.to_string(),
            }
        )),
        syn::Expr::Lit(lit) => match &lit.lit {
            syn::Lit::Str(value) => Some(format!("{:?}", value.value())),
            _ => None,
        },
        syn::Expr::Paren(paren) => expression_name(&paren.expr),
        syn::Expr::Path(path) if path.qself.is_none() => Some(
            path.path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"),
        ),
        syn::Expr::Reference(reference) => Some(format!("&{}", expression_name(&reference.expr)?)),
        _ => None,
    }
}

fn simple_ident(expr: &syn::Expr) -> Option<String> {
    let syn::Expr::Path(path) = expr else {
        return None;
    };
    (path.qself.is_none() && path.path.segments.len() == 1)
        .then(|| path.path.segments[0].ident.to_string())
}

fn type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Group(group) => type_name(&group.elem),
        syn::Type::Paren(paren) => type_name(&paren.elem),
        syn::Type::Path(path) if path.qself.is_none() => Some(
            path.path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"),
        ),
        _ => None,
    }
}

#[derive(Default)]
struct StatementFacts {
    helpers: Vec<String>,
    launches: Vec<String>,
}

impl<'ast> syn::visit::Visit<'ast> for StatementFacts {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            let names: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            if names.ends_with(&["subprocess".into(), "no_console_window".into()]) {
                if let Some(syn::Expr::Reference(reference)) = call.args.first() {
                    if reference.mutability.is_some() {
                        if let Some(binding) = simple_ident(&reference.expr) {
                            self.helpers.push(binding);
                        }
                    }
                }
            }
        }
        syn::visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if matches!(
            call.method.to_string().as_str(),
            "spawn" | "output" | "status"
        ) {
            if let Some(binding) = simple_ident(&call.receiver) {
                self.launches.push(binding);
            }
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

struct CommandCalls<'a> {
    aliases: &'a BTreeSet<String>,
    programs: Vec<String>,
}

impl<'ast> syn::visit::Visit<'ast> for CommandCalls<'_> {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Some(program) = command_program_call(call, self.aliases) {
            self.programs.push(
                expression_name(program)
                    .unwrap_or_else(|| "<unsupported program expression>".to_string()),
            );
        }
        syn::visit::visit_expr_call(self, call);
    }
}

struct FileCensus<'a> {
    file: &'a str,
    aliases: &'a BTreeSet<String>,
    impl_name: Option<String>,
    sites: Vec<FoundSite>,
}

impl FileCensus<'_> {
    fn scan_block(&mut self, owner: String, block: &syn::Block) {
        let mut programs = Vec::new();
        let mut constructions = BTreeMap::<usize, (String, usize)>::new();
        let mut helpers = BTreeMap::<String, usize>::new();
        let mut launches = BTreeMap::<String, usize>::new();

        for (statement_index, statement) in block.stmts.iter().enumerate() {
            let first_ordinal = programs.len();
            let mut calls = CommandCalls {
                aliases: self.aliases,
                programs: Vec::new(),
            };
            calls.visit_stmt(statement);
            programs.extend(calls.programs);

            if let syn::Stmt::Local(local) = statement {
                if let (syn::Pat::Ident(pattern), Some(init)) = (&local.pat, &local.init) {
                    if command_program(&init.expr, self.aliases).is_some() {
                        constructions
                            .insert(first_ordinal, (pattern.ident.to_string(), statement_index));
                    }
                }
            }

            let mut facts = StatementFacts::default();
            facts.visit_stmt(statement);
            for binding in facts.helpers {
                helpers.entry(binding).or_insert(statement_index);
            }
            for binding in facts.launches {
                launches.entry(binding).or_insert(statement_index);
            }
        }

        for (ordinal, program) in programs.into_iter().enumerate() {
            let uses_shared_helper =
                constructions
                    .get(&ordinal)
                    .is_some_and(|(binding, construction_index)| {
                        helpers.get(binding).is_some_and(|helper_index| {
                            launches.get(binding).is_some_and(|launch_index| {
                                construction_index < helper_index && helper_index < launch_index
                            })
                        })
                    });
            self.sites.push(FoundSite {
                key: SiteKey {
                    file: self.file.to_string(),
                    owner: owner.clone(),
                    program,
                    ordinal,
                },
                uses_shared_helper,
            });
        }
    }
}

impl<'ast> syn::visit::Visit<'ast> for FileCensus<'_> {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !cfg_test_only(&item.attrs) {
            self.scan_block(item.sig.ident.to_string(), &item.block);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if cfg_test_only(&item.attrs) {
            return;
        }
        let previous = self.impl_name.replace(
            type_name(&item.self_ty).unwrap_or_else(|| "<unsupported impl type>".to_string()),
        );
        syn::visit::visit_item_impl(self, item);
        self.impl_name = previous;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !cfg_test_only(&item.attrs) {
            let owner = format!(
                "{}::{}",
                self.impl_name.as_deref().unwrap_or("<unknown impl>"),
                item.sig.ident
            );
            self.scan_block(owner, &item.block);
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !cfg_test_only(&item.attrs) {
            syn::visit::visit_item_mod(self, item);
        }
    }
}

fn rust_sources(root: &Path) -> Vec<(String, PathBuf)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read src directory")
            .map(|entry| entry.expect("read src entry").path())
            .collect();
        entries.sort();
        for path in entries {
            let metadata = std::fs::symlink_metadata(&path).expect("read source metadata");
            assert!(
                !metadata.file_type().is_symlink(),
                "source symlink: {path:?}"
            );
            if metadata.is_dir() {
                walk(root, &path, out);
            } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs")
                && !path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with("_tests.rs"))
            {
                let relative = path
                    .strip_prefix(root)
                    .expect("source is under root")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((relative, path));
            }
        }
    }

    let mut sources = Vec::new();
    walk(root, root, &mut sources);
    sources
}

#[test]
fn production_command_sites_are_headless_or_explicitly_excluded() {
    let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    for (relative, path) in rust_sources(&source_root) {
        let source = std::fs::read_to_string(&path).expect("read Rust source");
        let file = syn::parse_file(&source).unwrap_or_else(|error| panic!("{relative}: {error}"));
        let aliases = command_aliases(&file);
        let mut census = FileCensus {
            file: &relative,
            aliases: &aliases,
            impl_name: None,
            sites: Vec::new(),
        };
        census.visit_file(&file);
        found.extend(census.sites);
    }
    found.sort_by(|left, right| left.key.cmp(&right.key));

    let expected: BTreeMap<_, _> = EXPECTED_SITES
        .iter()
        .map(|site| {
            (
                SiteKey {
                    file: site.file.to_string(),
                    owner: site.owner.to_string(),
                    program: site.program.to_string(),
                    ordinal: site.ordinal,
                },
                site.policy,
            )
        })
        .collect();
    let actual: BTreeSet<_> = found.iter().map(|site| &site.key).collect();
    let classified: BTreeSet<_> = expected.keys().collect();
    assert_eq!(
        actual, classified,
        "direct production Command::new census changed"
    );

    for site in &found {
        if expected.get(&site.key) == Some(&Policy::SharedHelper) {
            assert!(
                site.uses_shared_helper,
                "{:?} must call no_console_window after construction and before launch",
                site.key
            );
        }
    }
    assert_eq!(
        expected
            .values()
            .filter(|policy| **policy == Policy::SharedHelper)
            .count(),
        9,
        "the shared Windows policy covers exactly the nine approved launch points"
    );
}

#[cfg(windows)]
#[test]
fn windows_no_console_child_probe() {
    if std::env::var_os("CITRATE_NO_CONSOLE_PROBE").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return;
    }
    // SAFETY: GetConsoleWindow has no arguments and only returns the caller's console HWND.
    let console = unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() };
    println!("console_window={}", (!console.is_null()) as u8);
    println!("stdout-preserved");
    eprintln!("stderr-preserved");
}

#[cfg(windows)]
#[test]
fn windows_no_console_preserves_piped_output() {
    use std::os::windows::process::CommandExt as _;

    let build_command = || {
        let mut command = std::process::Command::new(std::env::current_exe().expect("test binary"));
        command
            .args([
                "--exact",
                "subprocess_tests::windows_no_console_child_probe",
                "--nocapture",
            ])
            .env("CITRATE_NO_CONSOLE_PROBE", "1")
            .env_remove("CITRATE_NO_CONSOLE_HOST")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        command
    };

    if std::env::var_os("CITRATE_NO_CONSOLE_HOST").as_deref() != Some(std::ffi::OsStr::new("1")) {
        let mut host = std::process::Command::new(std::env::current_exe().expect("test binary"));
        host.args([
            "--exact",
            "subprocess_tests::windows_no_console_preserves_piped_output",
            "--nocapture",
        ])
        .env("CITRATE_NO_CONSOLE_HOST", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x00000010);
        let output = host.output().expect("run known-console host");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "host failed: {stderr}");
        assert!(
            stdout.contains("console-host-complete"),
            "host stdout: {stdout}"
        );
        return;
    }

    // SAFETY: GetConsoleWindow has no arguments and only returns the caller's console HWND.
    let console = unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() };
    assert!(!console.is_null(), "host does not own a console window");

    let baseline_output = build_command().output().expect("run baseline child");
    let baseline_stdout = String::from_utf8_lossy(&baseline_output.stdout);
    let baseline_stderr = String::from_utf8_lossy(&baseline_output.stderr);
    assert!(
        baseline_output.status.success(),
        "baseline failed: {baseline_stderr}"
    );
    assert!(
        baseline_stdout.contains("console_window=1"),
        "baseline stdout: {baseline_stdout}"
    );

    let mut command = build_command();
    crate::subprocess::no_console_window(&mut command);
    let output = command.output().expect("run real no-console child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "child failed: {stderr}");
    assert!(stdout.contains("console_window=0"), "stdout: {stdout}");
    assert!(stdout.contains("stdout-preserved"), "stdout: {stdout}");
    assert!(stderr.contains("stderr-preserved"), "stderr: {stderr}");
    println!("console-host-complete");
}
