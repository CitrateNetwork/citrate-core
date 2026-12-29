//! 0.6.4 (owner A1, 2026-12-18): Core reads a whole command before it may run outside Core's
//! sandbox under "Auto for safe actions" or "Allow for this session".
//!
//! The owner decided that, under those two, ordinary terminal commands run without Core's sandbox
//! inside the envelope's folders, and that these keep asking: pushing and pull requests, anything
//! that sends data out (an upload, a POST, `scp`, `rsync` to a remote, `nc`), package installs
//! (and `curl | sh`), `sudo`, deletes or writes outside the granted folders, and screen or app
//! control. Signing, money, keys, publishing, connector writes, grant and level changes always
//! ask, at every level, as before.
//!
//! [`read_text`] (a command line, as goose and Codex send it, or a shell's `-c` script) and
//! [`read_argv`] (a program and its arguments, as Hermes holds it) give a [`CommandReading`]:
//! - [`CommandReading::Asks`]: the command does something that always asks; the request builder
//!   judges it as that class first (`acp_permission::goose_command_escalation` and its
//!   `command_class`, the same words since 0.6.3 #1878, plus `sudo`, `open -a` and screen capture).
//! - [`CommandReading::Ordinary`]: nothing that always asks, with every path it names for writing
//!   or deleting ([`CommandReading::Ordinary::targets`]), whether some path could not be placed
//!   (a variable, `~`, `..`, a script Core does not read inline), and whether it reads from the
//!   network (which taints the session, [`super::taint`]).
//!
//! [`checked`] then asks the engine, purely, whether each target is inside the session's envelope.
//! Only when all hold does the builder set `ActionRequest::command_checked`, and only then may the
//! safe-commands rule run the command outside the sandbox (`envelope::TaintRule::runs_unsandboxed`).
//!
//! **Best effort, and said so.** This reads the words of a command. A script the command runs, an
//! interpreter's own code, a variable or an encoding can hide what it does; such a command then
//! runs as any other in the folder. Two things bound that: the command runs only while the session
//! has not read untrusted content (real taint tracking, owner C1), so the words come from the
//! member and the agent's own plan, not from a web page; and everything that always asks above
//! is judged on what Core can see. The OS sandbox, where Core has one, is still the boundary that
//! holds. The private threat analysis is in CitrateNetwork/citrate-security.

use std::path::{Component, Path, PathBuf};

use super::action::{ActionClass, ActionRequest};
use super::engine::{HicEngine, Verdict};
use crate::lanes::l1::acp_permission::{command_class, goose_command_escalation, needle_class};

/// Core's reading of one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandReading {
    /// The command does something that always asks: judge it as this class.
    Asks(ActionClass),
    /// Nothing in it always asks.
    Ordinary {
        /// Every path it names for writing or deleting (canonical where it exists), judged as a
        /// file write for where it lands.
        targets: Vec<PathBuf>,
        /// Some part of it could not be placed (a variable, `~`, `..`, inline interpreter code, a
        /// shell Core does not read): it is never `command_checked`.
        opaque: bool,
        /// It downloads or reads from the network: the session counts as tainted from now on.
        reads_network: bool,
        /// The files whose contents decide what it runs (a script, `package.json`, a Makefile,
        /// the build scripts under a folder). A command whose file changed since the session
        /// began is never `command_checked` ([`super::edits`]).
        runs: Vec<Runs>,
    },
}

/// A file, or files under a folder, whose contents decide what a command runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    /// This file.
    File(PathBuf),
    /// Any file with one of these names anywhere under this folder (`build.rs` for `cargo`).
    Tree(PathBuf, &'static [&'static str]),
}

/// What `cargo` runs besides the member's own source: build scripts and manifests in the tree.
const CARGO_TREE: &[&str] = &["build.rs", "Cargo.toml"];
/// What `pytest` runs besides the tests: `conftest.py` files in the tree.
const PYTEST_TREE: &[&str] = &["conftest.py"];
/// Interpreters that run a file named as their first word.
const INTERPRETERS: &[&str] = &[
    "python",
    "python3",
    "node",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "lua",
    "tsx",
    "ts-node",
    "rscript",
    "julia",
    "osascript",
    "pwsh",
    "powershell",
];

impl CommandReading {
    /// Whether the command reads from the network (only an ordinary one is said to; one that
    /// asks is judged as its class).
    pub fn reads_network(&self) -> bool {
        matches!(
            self,
            CommandReading::Ordinary {
                reads_network: true,
                ..
            }
        )
    }
}

/// Programs that change files at the paths they name.
const WRITERS: &[&str] = &[
    "rm", "rmdir", "unlink", "shred", "mv", "cp", "ln", "install", "mkdir", "touch", "chmod",
    "chown", "chgrp", "truncate", "tee", "dd", "rsync", "patch", "unzip", "ditto", "cpio", "trash",
    "srm", "wipe", "mkfifo", "mknod", "setfacl", "xattr",
];

/// Programs that run the rest of their words as another command.
const WRAPPERS: &[&str] = &[
    "env",
    "nohup",
    "nice",
    "time",
    "timeout",
    "xargs",
    "command",
    "exec",
    "stdbuf",
    "ionice",
    "chrt",
    "taskset",
    "caffeinate",
    "builtin",
    "then",
    "do",
    "else",
    "!",
    "if",
    "elif",
    "while",
    "until",
];

/// Shells whose `-c` script Core reads as a command line.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "ash"];

/// Shells and interpreters whose inline code Core does not read: such a command is opaque.
const OPAQUE_INLINE: &[&str] = &[
    "pwsh",
    "powershell",
    "cmd",
    "python",
    "python3",
    "node",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "lua",
    "osascript",
];

/// Programs that download or read from the network.
fn reads_net(prog: &str, args: &[String]) -> bool {
    let sub = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(|a| a.to_ascii_lowercase());
    match prog {
        "curl" | "wget" | "aria2c" | "http" | "https" | "xh" | "xhs" | "lynx" | "w3m" | "links"
        | "elinks" | "gh" => true,
        "git" => args.iter().any(|a| {
            matches!(
                a.as_str(),
                "clone" | "fetch" | "pull" | "ls-remote" | "submodule" | "remote"
            )
        }),
        "docker" | "podman" => matches!(sub.as_deref(), Some("pull" | "search")),
        "pip" | "pip3" => matches!(sub.as_deref(), Some("download" | "index" | "search")),
        "npm" | "pnpm" | "yarn" => matches!(sub.as_deref(), Some("view" | "info" | "search")),
        _ => false,
    }
}

fn base(word: &str) -> String {
    word.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn trim(w: &str) -> &str {
    w.trim_matches(|c| matches!(c, '\'' | '"' | '\\'))
}

/// Where `arg` lands when the command runs in `cwd`: `Ok(None)` for a word that is not a path
/// Core must place (a flag, `/dev/null`), `Err(())` for one it cannot place.
fn place(arg: &str, cwd: &Path) -> Result<Option<PathBuf>, ()> {
    let a = trim(arg);
    if a.is_empty() || a.starts_with('-') {
        return Ok(None);
    }
    if matches!(a, "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty") {
        return Ok(None);
    }
    if a.starts_with('~') || a.contains('$') || a.contains('`') || a.contains('\0') {
        return Err(());
    }
    let p = Path::new(a);
    if p.components().any(|c| c == Component::ParentDir) {
        return Err(());
    }
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    Ok(Some(crate::lanes::l1::acp_permission::canonical_location(
        &abs.to_string_lossy(),
    )))
}

/// The words of one simple command, after wrappers and `VAR=value` assignments: the program's
/// index, if any.
fn program_index(words: &[String]) -> Option<usize> {
    let mut i = 0;
    while i < words.len() {
        let w = trim(&words[i]);
        let b = base(w);
        let assignment = w.contains('=') && !w.starts_with('-') && !w.starts_with('=');
        let skip = WRAPPERS.contains(&b.as_str())
            || assignment
            || w.starts_with('-')
            || w.starts_with('{')
            || w.chars().next().is_some_and(|c| c.is_ascii_digit());
        if !skip && !w.is_empty() {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[derive(Default)]
struct Acc {
    targets: Vec<PathBuf>,
    opaque: bool,
    reads_network: bool,
    runs: Vec<Runs>,
}

impl Acc {
    /// `arg` is a file the command runs.
    fn run(&mut self, arg: &str, cwd: &Path) {
        match place(arg, cwd) {
            Ok(Some(p)) => self.runs.push(Runs::File(p)),
            Ok(None) => {}
            Err(()) => self.opaque = true,
        }
    }

    /// The files under `dir` named in `names` decide what runs.
    fn run_tree(&mut self, dir: PathBuf, names: &'static [&'static str]) {
        self.runs.push(Runs::Tree(dir, names));
    }

    fn add(&mut self, arg: &str, cwd: &Path) {
        match place(arg, cwd) {
            Ok(Some(p)) => self.targets.push(p),
            Ok(None) => {}
            Err(()) => self.opaque = true,
        }
    }
}

/// One simple command's words (no separators), read for targets, network reads and opacity.
/// `cwd` is the folder it runs in (a `cd` earlier in the line is a target itself).
fn read_simple(words: &[String], cwd: &Path, acc: &mut Acc, depth: u8) {
    // Redirections: the word after `>` (or `>>`) is written.
    let mut plain: Vec<String> = Vec::new();
    let mut after_gt = false;
    for w in words {
        if w == ">" {
            after_gt = true;
            continue;
        }
        if after_gt {
            after_gt = false;
            if !w.starts_with('&') {
                acc.add(w, cwd);
            }
            continue;
        }
        if w == "<" {
            continue;
        }
        plain.push(w.clone());
    }
    // Every position counts for a network read, as for the asks (`xargs curl`, `env wget`).
    for (i, w) in plain.iter().enumerate() {
        if reads_net(&base(trim(w)), &plain[i + 1..]) {
            acc.reads_network = true;
        }
    }
    let Some(pi) = program_index(&plain) else {
        return;
    };
    let prog = base(trim(&plain[pi]));
    let args: Vec<String> = plain[pi + 1..]
        .iter()
        .map(|a| trim(a).to_string())
        .collect();
    // A program named by its path (`./build.sh`, `scripts/gen`, `./gradlew`) runs that file.
    let named = trim(&plain[pi]);
    if named.contains('/') || named.contains('\\') {
        acc.run(named, cwd);
    }
    if SHELLS.contains(&prog.as_str()) {
        if let Some(ci) = args
            .iter()
            .position(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'))
        {
            match args.get(ci + 1) {
                Some(script) if depth < 4 => read_line(script, cwd, acc, depth + 1),
                _ => acc.opaque = true,
            }
        } else {
            // `bash build.sh` runs the file; a shell with no file reads its script from input,
            // which Core does not see.
            match args.iter().find(|a| !a.starts_with('-')) {
                Some(f) => acc.run(f, cwd),
                None => acc.opaque = true,
            }
        }
        return;
    }
    if OPAQUE_INLINE.contains(&prog.as_str())
        && args.iter().any(|a| {
            matches!(
                a.as_str(),
                "-c" | "-e"
                    | "-E"
                    | "--eval"
                    | "-p"
                    | "--print"
                    | "-command"
                    | "-Command"
                    | "/c"
                    | "/C"
                    | "-r"
            ) || a.starts_with("-EncodedCommand")
        })
    {
        acc.opaque = true;
        return;
    }
    read_runs(&prog, &args, cwd, acc, depth);
    match prog.as_str() {
        "cd" | "pushd" => {
            if let Some(d) = args.iter().find(|a| !a.starts_with('-')) {
                acc.add(d, cwd);
            } else {
                // `cd` alone goes to the home folder.
                acc.opaque = true;
            }
        }
        // Where a download is written.
        "curl" | "wget" => {
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if matches!(
                    a.as_str(),
                    "-o" | "--output"
                        | "-O"
                        | "--output-document"
                        | "-P"
                        | "--directory-prefix"
                        | "--output-dir"
                ) && !(prog == "curl" && a == "-O")
                {
                    if let Some(d) = it.next() {
                        acc.add(d, cwd);
                    }
                } else if let Some(d) = a
                    .strip_prefix("--output=")
                    .or_else(|| a.strip_prefix("--output-document="))
                    .or_else(|| a.strip_prefix("--directory-prefix="))
                    .or_else(|| a.strip_prefix("--output-dir="))
                {
                    acc.add(d, cwd);
                }
            }
        }
        "dd" => {
            for a in &args {
                if let Some(of) = a.strip_prefix("of=") {
                    acc.add(of, cwd);
                }
            }
        }
        "git" | "make" | "ninja" | "tar" | "cargo" | "npm" | "pnpm" | "yarn" => {
            // A flag that moves the work to another folder.
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if matches!(
                    a.as_str(),
                    "-C" | "--directory" | "--prefix" | "--manifest-path"
                ) {
                    if let Some(d) = it.next() {
                        acc.add(d, cwd);
                    }
                } else if let Some(d) = a
                    .strip_prefix("--directory=")
                    .or_else(|| a.strip_prefix("--prefix="))
                    .or_else(|| a.strip_prefix("--manifest-path="))
                {
                    acc.add(d, cwd);
                }
            }
            if prog == "git" && args.iter().any(|a| a == "clone") {
                for a in args.iter().filter(|a| !a.starts_with('-')) {
                    if a != "clone" && !a.contains("://") && !a.contains('@') && !a.contains(':') {
                        acc.add(a, cwd);
                    }
                }
            }
            if prog == "tar" || prog == "unzip" {
                for a in args.iter().filter(|a| !a.starts_with('-')) {
                    acc.add(a, cwd);
                }
            }
        }
        // `find` writes only with an action that deletes or runs a program; `sed` and `perl`
        // only in place.
        "find"
            if args.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint" | "-fls"
                )
            }) =>
        {
            for a in args.iter().filter(|a| !a.starts_with('-')) {
                acc.add(a, cwd);
            }
        }
        "sed" | "perl"
            if args
                .iter()
                .any(|a| a.starts_with("-i") || a == "--in-place") =>
        {
            for a in args.iter().skip(1) {
                acc.add(a, cwd);
            }
        }
        p if WRITERS.contains(&p) => {
            for a in &args {
                // `of=`-style and `--opt=value` words: the value is the path.
                let v = a.split_once('=').map_or(a.as_str(), |(_, v)| v);
                acc.add(v, cwd);
            }
        }
        _ => {}
    }
}

/// One command line, split at `;`, `&`, `|`, newlines, parentheses, braces and backticks into
/// simple commands, each read by [`read_simple`]. A `cd` moves nothing Core places: relative
/// paths after it are placed from `cwd`, and the `cd` target itself must be inside the envelope.
fn read_line(line: &str, cwd: &Path, acc: &mut Acc, depth: u8) {
    // `>|` writes like `>` (it only overrides noclobber).
    let spaced = line
        .replace(">|", ">")
        .replace('>', " > ")
        .replace('<', " < ");
    for segment in spaced.split(|c: char| {
        matches!(
            c,
            '\n' | '\r' | ';' | '&' | '|' | '(' | ')' | '`' | '{' | '}'
        )
    }) {
        let words: Vec<String> = segment
            .split_whitespace()
            .map(str::to_string)
            .filter(|w| !trim(w).is_empty() || w == ">" || w == "<")
            .collect();
        if words.is_empty() {
            continue;
        }
        // Anything after a network read in the same line may run what was just fetched, before
        // the read marks the session: the whole line is never checked.
        if acc.reads_network {
            acc.opaque = true;
        }
        read_simple(&words, cwd, acc, depth);
    }
}

/// The files whose contents decide what `prog args` runs (lead decision 1a): a script given to
/// an interpreter, `package.json` and the scripts it names for a package manager, a Makefile,
/// the build scripts under the folder for `cargo`.
fn read_runs(prog: &str, args: &[String], cwd: &Path, acc: &mut Acc, depth: u8) {
    // `-C dir` / `--prefix dir` / `--manifest-path f`: where the tool works.
    let mut dir = cwd.to_path_buf();
    let mut file_flag: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let value = match a.as_str() {
            "-C" | "--directory" | "--prefix" | "--manifest-path" | "-f" | "--file"
            | "--makefile" => it.next().cloned(),
            _ => None,
        };
        let value = value.or_else(|| {
            a.strip_prefix("--directory=")
                .or_else(|| a.strip_prefix("--prefix="))
                .or_else(|| a.strip_prefix("--manifest-path="))
                .or_else(|| a.strip_prefix("--file="))
                .or_else(|| a.strip_prefix("--makefile="))
                .map(str::to_string)
        });
        let Some(v) = value else { continue };
        match place(&v, cwd) {
            Ok(Some(p))
                if matches!(a.as_str(), "-f" | "--file" | "--makefile")
                    || a.starts_with("--file=")
                    || a.starts_with("--makefile=") =>
            {
                file_flag = Some(p.to_string_lossy().into_owned())
            }
            Ok(Some(p)) if a == "--manifest-path" || a.starts_with("--manifest-path=") => {
                dir = p.parent().map_or(p.clone(), Path::to_path_buf)
            }
            Ok(Some(p)) => dir = p,
            Ok(None) => {}
            Err(()) => acc.opaque = true,
        }
    }
    let first = args.iter().find(|a| !a.starts_with('-'));
    match prog {
        "npm" | "pnpm" | "yarn" | "npx" | "bun" | "pnpx" => {
            let pkg = dir.join("package.json");
            acc.runs.push(Runs::File(pkg.clone()));
            // The script a run names, read as a command line from the member's package.json.
            let sub = first.map(String::as_str);
            let name = match sub {
                Some("run" | "run-script" | "exec") => args
                    .iter()
                    .filter(|a| !a.starts_with('-'))
                    .nth(1)
                    .map(String::as_str),
                Some("test" | "t" | "start" | "stop" | "restart") => sub,
                Some(other) if prog == "yarn" || prog == "pnpm" || prog == "bun" => Some(other),
                _ => None,
            };
            if let Some(name) = name {
                let scripts = std::fs::read_to_string(&pkg)
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .and_then(|v| v.get("scripts").cloned());
                if let Some(scripts) = scripts {
                    let name = if name == "t" { "test" } else { name };
                    for n in [
                        format!("pre{name}"),
                        name.to_string(),
                        format!("post{name}"),
                    ] {
                        if let Some(line) = scripts.get(&n).and_then(|v| v.as_str()) {
                            if depth < 4 {
                                read_line(line, &dir, acc, depth + 1);
                            } else {
                                acc.opaque = true;
                            }
                        }
                    }
                }
            }
            if prog == "bun" {
                if let Some(f) = first.filter(|f| f.contains('.')) {
                    acc.run(f, cwd);
                }
            }
        }
        "make" | "gmake" | "bmake" => match file_flag {
            Some(f) => acc.runs.push(Runs::File(PathBuf::from(f))),
            None => {
                for n in ["GNUmakefile", "makefile", "Makefile"] {
                    acc.runs.push(Runs::File(dir.join(n)));
                }
            }
        },
        "cargo" => {
            acc.run_tree(dir.clone(), CARGO_TREE);
            acc.runs.push(Runs::File(dir.join(".cargo/config.toml")));
            acc.runs.push(Runs::File(dir.join(".cargo/config")));
        }
        "just" => {
            for n in ["justfile", "Justfile", ".justfile"] {
                acc.runs.push(Runs::File(dir.join(n)));
            }
        }
        "rake" => acc.runs.push(Runs::File(dir.join("Rakefile"))),
        "gradle" | "gradlew" => {
            for n in [
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
            ] {
                acc.runs.push(Runs::File(dir.join(n)));
            }
        }
        "cmake" => acc.runs.push(Runs::File(dir.join("CMakeLists.txt"))),
        "tox" => acc.runs.push(Runs::File(dir.join("tox.ini"))),
        "nox" => acc.runs.push(Runs::File(dir.join("noxfile.py"))),
        "pytest" | "py.test" => acc.run_tree(dir.clone(), PYTEST_TREE),
        "source" | "." => match first {
            Some(f) => acc.run(f, cwd),
            None => acc.opaque = true,
        },
        p if INTERPRETERS.contains(&p) => {
            // `python -m mod` runs a module that may be in the folder; `deno run f`, `deno test`.
            let mut i = 0;
            while i < args.len() {
                let a = args[i].as_str();
                if a == "-m" {
                    if let Some(m) = args.get(i + 1) {
                        if m == "pytest" {
                            acc.run_tree(dir.clone(), PYTEST_TREE);
                        }
                        let rel = m.replace('.', "/");
                        acc.run(&format!("{rel}.py"), cwd);
                        acc.run(&format!("{rel}/__main__.py"), cwd);
                    }
                    break;
                }
                if a.starts_with('-') {
                    i += 1;
                    continue;
                }
                if matches!(a, "run" | "test" | "x") && matches!(p, "deno" | "bun") {
                    i += 1;
                    continue;
                }
                acc.run(a, cwd);
                break;
            }
        }
        _ => {}
    }
}

/// `curl ... | sh`, `sh -c "$(curl ...)"`, `bash <(wget ...)`: something downloaded and run, an
/// install by another name. A fetcher and a shell or interpreter in one line joined by a pipe or
/// a substitution.
fn fetches_and_runs(line: &str) -> bool {
    let joined =
        line.contains('|') || line.contains("$(") || line.contains("<(") || line.contains('`');
    if !joined {
        return false;
    }
    let words: Vec<String> = line
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '|' | '(' | ')' | '`' | ';' | '&' | '$' | '<')
        })
        .map(|w| base(trim(w)))
        .filter(|w| !w.is_empty())
        .collect();
    let fetch = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "curl" | "wget" | "http" | "https" | "xh" | "aria2c"
        )
    });
    let run = words.iter().any(|w| {
        SHELLS.contains(&w.as_str())
            || OPAQUE_INLINE.contains(&w.as_str())
            || matches!(
                w.as_str(),
                "source" | "eval" | "sudo" | "iex" | "invoke-expression"
            )
    });
    fetch && run
}

fn ordinary(acc: Acc) -> CommandReading {
    CommandReading::Ordinary {
        targets: acc.targets,
        opaque: acc.opaque,
        reads_network: acc.reads_network,
        runs: acc.runs,
    }
}

/// A command line as text (goose's `command`, Codex's command joined, a shell's `-c` script),
/// run in `cwd` (canonical).
pub fn read_text(command: &str, cwd: &Path) -> CommandReading {
    if let Some(c) = goose_command_escalation(command) {
        return CommandReading::Asks(c);
    }
    if fetches_and_runs(command) {
        return CommandReading::Asks(ActionClass::PackageInstall);
    }
    let mut acc = Acc::default();
    read_line(command, cwd, &mut acc, 0);
    ordinary(acc)
}

/// A program and its arguments, run without a shell in `cwd` (canonical), as Hermes holds it.
/// A shell's `-c` script is read as text; otherwise the program is judged where it stands, so a
/// word inside an argument (a commit message) is not taken for a program.
pub fn read_argv(argv: &[String], cwd: &Path) -> CommandReading {
    let joined = argv.join(" ");
    if let Some(c) = needle_class(&joined) {
        return CommandReading::Asks(c);
    }
    let Some(pi) = program_index(argv) else {
        return ordinary(Acc {
            opaque: true,
            ..Acc::default()
        });
    };
    let prog = base(&argv[pi]);
    let args = &argv[pi + 1..];
    if SHELLS.contains(&prog.as_str()) {
        if let Some(ci) = args
            .iter()
            .position(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'))
        {
            return match args.get(ci + 1) {
                Some(script) => read_text(script, cwd),
                None => ordinary(Acc {
                    opaque: true,
                    ..Acc::default()
                }),
            };
        }
    }
    // A wrapper's command (`env X=1 git push`) and the program itself.
    for (i, w) in argv.iter().enumerate().take(pi + 1) {
        if let Some(c) = command_class(&base(w), &argv[i + 1..]) {
            return CommandReading::Asks(c);
        }
    }
    let mut acc = Acc::default();
    read_simple(argv, cwd, &mut acc, 0);
    ordinary(acc)
}

/// Whether `base` (a command request, `ShellExec`) may be marked `command_checked`: the reading is
/// ordinary, nothing in it is opaque, and the engine, asked purely ([`HicEngine::verdict`]), would
/// allow a file write at every target under the session's policy of now. Records nothing and uses
/// no envelope.
pub fn checked(
    engine: &HicEngine,
    base: &ActionRequest,
    reading: &CommandReading,
    now_ms: u64,
) -> bool {
    let CommandReading::Ordinary {
        targets,
        opaque,
        runs,
        ..
    } = reading
    else {
        return false;
    };
    if *opaque || base.class != ActionClass::ShellExec {
        return false;
    }
    if !runs_unchanged(&base.session_id, runs, targets) {
        return false;
    }
    targets.iter().all(|t| {
        let mut w = base.clone();
        w.class = ActionClass::FsWrite;
        w.scope.path = Some(t.clone());
        w.command_checked = false;
        matches!(engine.verdict(&w, now_ms), Verdict::Allow { .. })
    })
}

/// Whether every file in `runs` is as it was before session `session` began (lead decision 1a),
/// and none is written by the same command. With no known start, only a command that runs no
/// file passes.
fn runs_unchanged(session: &str, runs: &[Runs], targets: &[PathBuf]) -> bool {
    if runs.is_empty() {
        return true;
    }
    let written = |p: &Path| targets.iter().any(|t| t == p);
    let in_tree = |d: &Path, names: &[&str]| {
        targets.iter().any(|t| {
            t.starts_with(d)
                && t.file_name()
                    .is_some_and(|n| names.contains(&n.to_string_lossy().as_ref()))
        })
    };
    let Some(began) = super::edits::began(session) else {
        return false;
    };
    runs.iter().all(|r| match r {
        Runs::File(p) => !written(p) && !super::edits::changed_since(p, began),
        Runs::Tree(d, names) => {
            !in_tree(d, names) && !super::edits::tree_changed_since(d, names, began)
        }
    })
}

#[cfg(test)]
#[path = "command_check_tests.rs"]
mod tests;
