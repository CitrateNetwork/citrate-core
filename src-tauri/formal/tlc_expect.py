#!/usr/bin/env python3
"""Run every TLC config of a spec and check it against the config's own EXPECT line.

Each `<Spec>.cfg` and `<Spec>_*.cfg` starts with one of:

    \\* EXPECT: pass                 TLC must report no error
    \\* EXPECT: violated <Name>      TLC must report exactly that invariant, action property
                                    or temporal property violated

Green configs say `pass`; mutant configs name the invariant their mutant must break; reachability
witness configs (RT-17) name the witness invariant that must be violated on green constants.
A mutant that passes, or that fails on a different property, is a mismatch.

Directives a config may carry besides EXPECT (LQ-WP09; the specs whose mutants were text patches):

    \\* BASE: <Spec>[_<Name>]         take every line of that config of the same spec except its
                                    INVARIANT(S) and PROPERTY(IES) lines, then add this config's own
    \\* MUTATE <Module>: {"from": "<text>", "to": "<text>"}
                                    run on a copy of the modules where <text> (a JSON string, which
                                    must occur exactly once in <Module>.tla) is replaced; the spec in
                                    this directory is never modified
    \\* WORKERS: 1                     one TLC worker (the first violation found is deterministic)
    \\* TIER: nightly                  too slow for a pull request: runs only with --tier nightly
                                    (the scheduled job), and without -coverage, so the green
                                    configs of the default tier must take every action

Two tripwires run with it (review round 2 on core#345):
  - the frame lint (tla_frame_lint.py): no action assigns a variable a sibling conjunct keeps
    UNCHANGED, which would make the action fire on only part of the states it was written for;
  - action coverage: every action TLC reports for the spec is taken in at least one green config,
    unless the module names it on a `\\* COVERAGE-EXEMPT: <Action> ...` line (mutant-only actions).

Usage: python3 src-tauri/formal/tlc_expect.py <Spec> [<Spec> ...] [--markdown] [--tier nightly]
       python3 src-tauri/formal/tlc_expect.py --all [--markdown]   (every spec with EXPECT configs)
       python3 src-tauri/formal/tlc_expect.py --all-specs [--markdown]
            (every module in the directory: each one has EXPECT configs of its own or is EXTENDed
            by a module that has them, else the run fails before TLC; CI)
       python3 src-tauri/formal/tlc_expect.py --all-specs --plan-only   (the checks before TLC only)
       python3 src-tauri/formal/tlc_expect.py --select <file of changed paths>
            (JSON list of the specs those changes run, from the code-path map in README.md)
       python3 src-tauri/formal/tlc_expect.py --self-test
Env:   JAVA (default: Homebrew openjdk, then `java`), TLA_JAR (default ~/.tla/tla2tools.jar),
       TLA_JAR_SHA256 (optional: refuse to run unless the jar has this digest; CI pins it),
       TLC_ALLOW_LOCAL=1 (run on macOS outside CI anyway; refused otherwise, exit 2).
       Outside CI (CI != true) TLC gets at most 2 workers and -Xmx2g (shared machines).
Exit status is non-zero if any config does not match its expectation or a tripwire fires, and
before TLC runs if a named spec has no configs or one of its configs has no EXPECT line.
"""
import glob, hashlib, json, os, re, shutil, subprocess, sys, tempfile

FORMAL = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, FORMAL)
sys.dont_write_bytecode = True  # no __pycache__ next to the models (it was once committed)
import tla_frame_lint  # noqa: E402

JAVA = os.environ.get("JAVA") or next(
    (c for c in ("/opt/homebrew/opt/openjdk/bin/java", shutil.which("java")) if c and os.path.exists(c)),
    "java")
JAR = os.environ.get("TLA_JAR") or os.path.expanduser("~/.tla/tla2tools.jar")
WORKFLOW = os.path.join(os.path.dirname(os.path.dirname(FORMAL)), ".github", "workflows", "tla-models.yml")


def expectation(cfg_path):
    for line in open(cfg_path):
        m = re.match(r"\\\*\s*EXPECT:\s*(pass|violated\s+(\w+))\s*$", line.strip())
        if m:
            return ("pass", None) if m.group(1) == "pass" else ("violated", m.group(2))
    return (None, None)


def properties(cfg_text):
    return [l.split()[1] for l in cfg_text.splitlines() if l.startswith("PROPERTY")]


def classify(out, cfg_text):
    """TLC output -> ("pass", None) | ("violated", Name) | ("error", why)."""
    if "Model checking completed. No error has been found." in out:
        return ("pass", None)
    if m := re.search(r"Error: Invariant (\w+) is violated", out):
        return ("violated", m.group(1))
    if m := re.search(r"Error: Action property (\w+) is violated", out):
        return ("violated", m.group(1))
    if m := re.search(r"Temporal property (\w+) was violated", out):
        return ("violated", m.group(1))
    if re.search(r"Temporal properties were violated", out):
        props = properties(cfg_text)
        return ("violated", props[0] if len(props) == 1 else "<temporal: several PROPERTY lines>")
    tail = [l for l in out.splitlines() if l.startswith("Error")][:2]
    return ("error", "; ".join(tail) or "no TLC verdict")


def coverage(out):
    """Action name -> states generated, from TLC's -coverage report (named actions only)."""
    cov = {}
    for m in re.finditer(r"^<(\w+) line \d+, col \d+ to line \d+, col \d+ of module \w+>: "
                         r"(\d+):(\d+)", out, flags=re.M):
        cov[m.group(1)] = max(cov.get(m.group(1), 0), int(m.group(3)))
    return cov


def exempt(spec):
    text = open(os.path.join(FORMAL, f"{spec}.tla")).read()
    return set(re.findall(r"\\\*\s*COVERAGE-EXEMPT:\s*(\w+)", text))


def directives(cfg_path):
    """A config's BASE, MUTATE, WORKERS and TIER lines -> (dict of them, errors)."""
    d, errors = {"base": None, "mutate": [], "workers": "auto", "tier": "pr"}, []
    name = os.path.basename(cfg_path)[:-4]
    for line in open(cfg_path):
        line = line.strip()
        if m := re.match(r"\\\*\s*BASE:\s*(\S+)\s*$", line):
            d["base"] = m.group(1)
        elif m := re.match(r"\\\*\s*WORKERS:\s*(\S+)\s*$", line):
            d["workers"] = m.group(1)
            if not re.fullmatch(r"[1-9]\d*", d["workers"]):
                errors.append(f"{name}: WORKERS must be a positive integer, got {d['workers']!r}")
        elif m := re.match(r"\\\*\s*TIER:\s*(\S+)\s*$", line):
            d["tier"] = m.group(1)
            if d["tier"] != "nightly":
                errors.append(f"{name}: TIER must be nightly, got {d['tier']!r}")
        elif m := re.match(r"\\\*\s*MUTATE\b(.*)$", line):
            mm = re.match(r"\s+(\w+):\s*(\{.*\})\s*$", m.group(1))
            try:
                patch = json.loads(mm.group(2)) if mm else None
            except ValueError:
                patch = None
            if (not isinstance(patch, dict) or sorted(patch) != ["from", "to"]
                    or not all(isinstance(v, str) for v in patch.values()) or not patch["from"]):
                errors.append(f"{name}: MUTATE line is not <Module>: {{\"from\": ..., \"to\": ...}}")
            else:
                d["mutate"].append((mm.group(1), patch["from"], patch["to"]))
    return d, errors


def strip_properties(cfg_text):
    """A config without its INVARIANT(S) and PROPERTY(IES) lines (and an INVARIANTS block's list)."""
    keep, in_block = [], False
    for line in cfg_text.splitlines():
        if in_block and line[:1] in (" ", "\t") and line.strip():
            continue
        in_block = False
        word = line.split()[0] if line.split() else ""
        if word in ("INVARIANT", "INVARIANTS", "PROPERTY", "PROPERTIES"):
            in_block = len(line.split()) == 1
            continue
        keep.append(line)
    return "\n".join(keep) + "\n"


def prepare(spec, cfg_path, formal=FORMAL):
    """What TLC runs for a config: (module text by name or None, cfg text, workers, errors).

    No directive: the directory's own files (None, the config as written). With BASE or MUTATE:
    the effective config text and, for MUTATE, every module with its patches applied in order."""
    d, errors = directives(cfg_path)
    name = os.path.basename(cfg_path)[:-4]
    text = open(cfg_path).read()
    if d["base"] is not None:
        b = d["base"]
        bpath = os.path.join(formal, f"{b}.cfg")
        if not (b == spec or b.startswith(spec + "_")) or not os.path.exists(bpath):
            errors.append(f"{name}: BASE {b} is not a config of {spec}")
        elif directives(bpath)[0]["base"] is not None or directives(bpath)[0]["mutate"]:
            errors.append(f"{name}: BASE {b} has directives of its own (one level only)")
        else:
            text = strip_properties(open(bpath).read()) + text
    mods = None
    if d["mutate"]:
        mods = {os.path.basename(f)[:-4]: open(f).read()
                for f in glob.glob(os.path.join(formal, "*.tla"))}
        for mod, a, b in d["mutate"]:
            if mod not in mods:
                errors.append(f"{name}: MUTATE names {mod}, which is not a module here")
            elif (n := mods[mod].count(a)) != 1:
                errors.append(f"{name}: MUTATE anchor occurs {n} times in {mod}.tla "
                              f"(must be once): {a[:60]!r}")
            else:
                mods[mod] = mods[mod].replace(a, b)
    return mods, text, d["workers"], errors


LOCAL_WORKERS_MAX = 2


def in_ci(env=None):
    return (os.environ if env is None else env).get("CI") == "true"


def local_refusal(platform=None, env=None):
    """None when TLC may run here; else why not. TLC never runs on the Mac outside CI (lead
    2026-11-30T11:07Z: a local -workers auto run, with swap, drove the swarm's PAUSE); use a build
    host or CI. TLC_ALLOW_LOCAL=1 (exactly) overrides, for a small model on an idle machine."""
    env = os.environ if env is None else env
    platform = sys.platform if platform is None else platform
    if platform != "darwin" or in_ci(env) or env.get("TLC_ALLOW_LOCAL") == "1":
        return None
    return ("refusing to run TLC on macOS outside CI (the Mac is shared; TLC runs on a build host or "
            "in CI). Set TLC_ALLOW_LOCAL=1 to run it here anyway, at most "
            f"{LOCAL_WORKERS_MAX} workers and a 2 GB heap.")


def tlc_cmd(spec, cfg_file, workers, meta, with_coverage, env=None):
    """The TLC command line. Outside CI: at most LOCAL_WORKERS_MAX workers and -Xmx2g, so a run on a
    shared machine (Mac or build host) cannot take every core and all memory."""
    jvm = [JAVA, "-XX:+UseParallelGC"]
    if not in_ci(env):
        jvm.append("-Xmx2g")
        if workers == "auto" or int(workers) > LOCAL_WORKERS_MAX:
            workers = str(LOCAL_WORKERS_MAX)
    cmd = jvm + ["-cp", JAR, "tlc2.TLC", "-workers", workers,
                 "-metadir", os.path.join(meta, "meta"), f"{spec}.tla", "-config", cfg_file]
    if with_coverage:
        cmd += ["-coverage", "60"]
    return cmd


def run(spec, cfg, meta, with_coverage):
    path = os.path.join(FORMAL, f"{cfg}.cfg")
    mods, cfg_text, workers, errors = prepare(spec, path)
    if errors:
        return ("error", "; ".join(errors)), "?", "-", {}
    cwd, cfg_file = FORMAL, f"{cfg}.cfg"
    if mods is not None or cfg_text != open(path).read():
        cwd = os.path.join(meta, "model")
        os.makedirs(cwd)
        for mod, text in (mods or {}).items():
            open(os.path.join(cwd, f"{mod}.tla"), "w").write(text)
        if mods is None:
            for f in glob.glob(os.path.join(FORMAL, "*.tla")):
                shutil.copy(f, cwd)
        cfg_file = "M.cfg"
        open(os.path.join(cwd, cfg_file), "w").write(cfg_text)
    cmd = tlc_cmd(spec, cfg_file, workers, meta, with_coverage)
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    out = r.stdout + r.stderr
    states = re.findall(r"([\d,]+) distinct states found", out)
    depth = re.search(r"depth of the complete state graph search is (\d+)", out)
    got = classify(out, cfg_text)
    return got, (states[-1] if states else "?"), (depth.group(1) if depth else "-"), coverage(out)


SELF_TESTS = [
    # (name, TLC output, cfg text, expected classification)
    ("no error", "Model checking completed. No error has been found.\n", "", ("pass", None)),
    ("invariant", "Error: Invariant INV_X is violated.\n", "", ("violated", "INV_X")),
    ("action property", "Error: Action property X9 is violated.\n", "", ("violated", "X9")),
    ("temporal, TLC 2.19 wording", "Error: Temporal properties were violated.\n",
     "PROPERTY X11_QuitAlwaysTerminates\n", ("violated", "X11_QuitAlwaysTerminates")),
    ("temporal, nightly wording names the property",
     "Error: Temporal property X11_QuitAlwaysTerminates was violated.\n",
     "PROPERTY X11_QuitAlwaysTerminates\nPROPERTY L1_CloseTerminates\n",
     ("violated", "X11_QuitAlwaysTerminates")),
    ("temporal, old wording with several properties is not attributable",
     "Error: Temporal properties were violated.\n", "PROPERTY A\nPROPERTY B\n",
     ("violated", "<temporal: several PROPERTY lines>")),
    ("deadlock is an error", "Error: Deadlock reached.\n", "", ("error", "Error: Deadlock reached.")),
]


def self_test():
    ok = True
    for name, out, cfg_text, want in SELF_TESTS:
        got = classify(out, cfg_text)
        good = got == want
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} classify: {name}: got {got}")
    cov = coverage("<A line 1, col 1 to line 2, col 2 of module M>: 0:0\n"
                   "<B line 3, col 1 to line 4, col 2 of module M>: 2:7\n"
                   "<Next (502 8 502 85)>: 1:1\n")
    good = cov == {"A": 0, "B": 7}
    ok = ok and good
    print(f"{'ok  ' if good else 'FAIL'} coverage parse: got {cov}")
    ok = guard_self_test() and ok
    return plan_self_test() and tla_frame_lint.self_test() and ok


def guard_self_test():
    """TLC never runs on the Mac outside CI (lead 2026-11-30T11:07Z: a -workers auto run drove the
    swarm's PAUSE), and outside CI it runs with at most 2 workers and a 2 GB heap."""
    ok = True
    def check(name, good, got):
        nonlocal ok
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} guard: {name}: got {got}")
    r = local_refusal("darwin", {})
    check("macOS outside CI is refused, naming the override", bool(r) and "TLC_ALLOW_LOCAL=1" in r, r)
    r = local_refusal("darwin", {"CI": "true"})
    check("macOS in CI runs", r is None, r)
    r = local_refusal("darwin", {"TLC_ALLOW_LOCAL": "1"})
    check("macOS with TLC_ALLOW_LOCAL=1 runs", r is None, r)
    r = local_refusal("darwin", {"TLC_ALLOW_LOCAL": "yes"})
    check("only TLC_ALLOW_LOCAL=1 overrides", bool(r), r)
    r = local_refusal("linux", {})
    check("a Linux build host runs", r is None, r)
    def opt(cmd, flag):
        return cmd[cmd.index(flag) + 1] if flag in cmd else None
    for workers, env, want in (("auto", {}, "2"), ("8", {}, "2"), ("1", {}, "1"), ("2", {}, "2"),
                               ("auto", {"CI": "true"}, "auto"), ("8", {"CI": "true"}, "8")):
        cmd = tlc_cmd("S", "S.cfg", workers, "/m", False, env)
        check(f"workers {workers} {'in CI' if env else 'outside CI'} -> {want}", opt(cmd, "-workers") == want, cmd)
    cmd = tlc_cmd("S", "S.cfg", "auto", "/m", False, {})
    check("outside CI the heap is capped at 2 GB", "-Xmx2g" in cmd, cmd)
    cmd = tlc_cmd("S", "S.cfg", "auto", "/m", True, {"CI": "true"})
    check("in CI the command is unchanged (no heap cap, coverage kept)",
          "-Xmx2g" not in cmd and opt(cmd, "-workers") == "auto" and opt(cmd, "-coverage") == "60"
          and opt(cmd, "-config") == "S.cfg", cmd)
    return ok


def cfg_spec(cfg_path, formal=FORMAL):
    """The module a config belongs to: <Spec>.cfg or <Spec>_<Name>.cfg next to <Spec>.tla."""
    name = os.path.basename(cfg_path)[:-4]
    return next((s for s in (name, name.split("_", 1)[0])
                 if os.path.exists(os.path.join(formal, f"{s}.tla"))), None)


def discover_specs(formal=FORMAL):
    """Every spec that has at least one config carrying an EXPECT line (`--all` checks these)."""
    specs = set()
    for path in glob.glob(os.path.join(formal, "*.cfg")):
        spec = cfg_spec(path, formal)
        if spec and expectation(path)[0] is not None:
            specs.add(spec)
    return sorted(specs)


def plan(specs, formal=FORMAL):
    """Spec -> its config paths (green first), plus the errors that stop the run."""
    plans, errors = {}, []
    for spec in specs:
        cfgs = [os.path.join(formal, f"{spec}.cfg")] + sorted(
            glob.glob(os.path.join(formal, f"{spec}_*.cfg")))
        plans[spec] = [c for c in cfgs if os.path.exists(c)]
        if not plans[spec]:
            errors.append(f"{spec}: no {spec}.cfg or {spec}_*.cfg configs to check")
        for c in plans[spec]:
            if expectation(c)[0] is None:
                errors.append(f"{os.path.basename(c)[:-4]}: no EXPECT line")
            errors += prepare(spec, c, formal)[3]
    return plans, errors


def extended(spec, formal=FORMAL):
    """The modules a module EXTENDS or INSTANCEs that are in this directory."""
    text = re.sub(r"\(\*.*?\*\)", "", open(os.path.join(formal, f"{spec}.tla")).read(), flags=re.S)
    text = re.sub(r"\\\*[^\n]*", "", text)
    names = set()
    for m in re.finditer(r"\bEXTENDS\s+(\w+(?:\s*,\s*\w+)*)", text):
        names |= set(re.findall(r"\w+", m.group(1)))
    names |= set(re.findall(r"\bINSTANCE\s+(\w+)", text))
    return {n for n in names if n != spec and os.path.exists(os.path.join(formal, f"{n}.tla"))}


def all_specs(formal=FORMAL):
    """`--all-specs`: every module here is checked. -> (specs to run, errors).

    A module with configs runs them (plan() then requires an EXPECT line on each). A module with no
    config of its own is checked only through a module that EXTENDS or INSTANCEs it and has
    EXPECT configs (MCDeviceLinkShare for DeviceLinkShare); anything else is an error."""
    mods = modules(formal)
    owners = {cfg_spec(p, formal) for p in glob.glob(os.path.join(formal, "*.cfg"))} - {None}
    specs, errors = sorted(owners), []
    checked = set(discover_specs(formal))
    for m in mods:
        if m not in owners and not any(m in extended(w, formal) for w in checked):
            errors.append(f"{m}: no EXPECT config, and no checked module EXTENDS it "
                          "(--all-specs checks every module)")
    return specs, errors


def modules(formal=FORMAL):
    return sorted(os.path.basename(f)[:-4] for f in glob.glob(os.path.join(formal, "*.tla")))


def code_paths(formal=FORMAL):
    """The code-path map in README.md -> ({module: [repo paths]}, errors).

    One row per module; each names at least one file that exists, relative to the repo root."""
    repo = os.path.dirname(os.path.dirname(formal))
    text = open(os.path.join(formal, "README.md")).read()
    m = re.search(r"<!-- tla-code-paths:begin -->(.*?)<!-- tla-code-paths:end -->", text, re.S)
    if not m:
        return {}, ["code-path map: README.md has no tla-code-paths block"]
    rows, errors = {}, []
    for line in m.group(1).splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) < 2 or not (sm := re.fullmatch(r"`(\w+)`", cells[0])):
            continue
        spec, paths = sm.group(1), [p for p in re.findall(r"`([^`]+)`", cells[1]) if "/" in p]
        if spec in rows:
            errors.append(f"code-path map: two rows for {spec}")
        rows[spec] = paths
        if not paths:
            errors.append(f"code-path map: {spec} names no source file")
        for p in paths:
            if ".." in p.split("/") or not os.path.isfile(os.path.join(repo, p)):
                errors.append(f"code-path map: {spec}: {p} is not a file in the repo")
    mods = modules(formal)
    errors += [f"code-path map: no row for {m}" for m in mods if m not in rows]
    errors += [f"code-path map: {s} is not a module here" for s in rows if s not in mods]
    return rows, errors


def workflow_paths(path=WORKFLOW):
    """tla-models.yml's `paths:` lists -> {"pull_request": set, "push": set} (absent: empty)."""
    got, event, in_paths = {"pull_request": set(), "push": set()}, None, False
    for line in open(path):
        indent, item = len(line) - len(line.lstrip()), line.strip()
        if not item or item.startswith("#"):
            continue
        if indent == 2 and item.endswith(":"):
            event, in_paths = item[:-1], False
        elif indent <= 2:
            event, in_paths = None, False
        elif event in got and indent == 4:
            in_paths = item == "paths:"
        elif event in got and in_paths and (m := re.fullmatch(r"- [\"']?([^\"']+)[\"']?", item)):
            got[event].add(m.group(1))
    return got


def select(changed, formal=FORMAL):
    """The specs a change runs: its own files, its mapped sources, or every spec for tooling.

    Specs are the ones with EXPECT configs (`--all`); `--all-specs --plan-only` fails if any
    module is not among them or checked through one of them."""
    specs, mods = discover_specs(formal), modules(formal)
    rows = code_paths(formal)[0]
    runs = lambda m: {s for s in specs if s == m or m in extended(s, formal)}
    out = set()
    for p in changed:
        if p == ".github/workflows/tla-models.yml":
            return specs
        if p.startswith("src-tauri/formal/"):
            name = p[len("src-tauri/formal/"):]
            if name == "README.md":
                continue
            stem, ext = os.path.splitext(name)
            owner = stem if ext == ".tla" else cfg_spec(name, formal) if ext == ".cfg" else None
            if owner not in mods or not runs(owner):
                return specs  # tooling, or a module that is gone: run everything
            out |= runs(owner)
        for m, paths in rows.items():
            if p in paths:
                out |= runs(m)
    return sorted(out)


def plan_self_test():
    ok = True
    # A subset, not equality: a lane that adds a spec with EXPECT configs (L2's
    # WebSigningBudgetB3, core#844) must not have to edit this L0 file. The tempdir case below
    # still checks that discovery returns exactly the specs with EXPECT configs.
    want = ["AppExitCoordinator", "SidecarSupervisor"]
    got = discover_specs()
    good = set(want) <= set(got) and got == sorted(got)
    ok = ok and good
    print(f"{'ok  ' if good else 'FAIL'} discover: specs with EXPECT configs: got {got}")
    plans, errors = plan(["NoSuchSpec"])
    good = bool(errors)
    ok = ok and good
    print(f"{'ok  ' if good else 'FAIL'} plan: a spec with no configs is an error: got {errors}")
    plans, errors = plan(["SidecarSupervisor"])
    good = (not errors and plans["SidecarSupervisor"][0].endswith("SidecarSupervisor.cfg")
            and len(plans["SidecarSupervisor"]) == len(glob.glob(
                os.path.join(FORMAL, "SidecarSupervisor*.cfg"))))
    ok = ok and good
    print(f"{'ok  ' if good else 'FAIL'} plan: every SidecarSupervisor config, green first")
    with tempfile.TemporaryDirectory() as d:
        open(os.path.join(d, "M.tla"), "w").write("---- MODULE M ----\n====\n")
        open(os.path.join(d, "M.cfg"), "w").write("\\* EXPECT: pass\n")
        open(os.path.join(d, "M_Mut.cfg"), "w").write("INIT Init\n")
        open(os.path.join(d, "Other.cfg"), "w").write("INIT Init\n")
        got = discover_specs(d)
        good = got == ["M"]
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} discover: configs without EXPECT lines are not specs: got {got}")
        _, errors = plan(["M"], d)
        good = any("M_Mut" in e for e in errors)
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} plan: a config of a checked spec with no EXPECT line: got {errors}")
    return directive_self_test() and all_specs_self_test() and code_path_self_test() and ok


def code_path_self_test():
    ok = True
    def check(name, good, got):
        nonlocal ok
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} code paths: {name}: got {got}")
    rows, errors = code_paths()
    check("the code-path map names an existing source file per spec",
          not errors and set(rows) == set(modules()) and all(rows.values()), errors or sorted(rows))
    wf = workflow_paths()
    missing = sorted({p for ps in rows.values() for p in ps} - (wf["pull_request"] & wf["push"]))
    check("tla-models.yml lists every mapped file in its pull_request and push paths",
          bool(rows) and not missing, missing)
    with tempfile.TemporaryDirectory() as root:
        d = os.path.join(root, "src-tauri", "formal")
        os.makedirs(os.path.join(root, "src"))
        os.makedirs(d)
        w = lambda f, t: open(os.path.join(root, f), "w").write(t)
        w("src/a.rs", "")
        w("src/b.rs", "")
        for m, body in (("A", ""), ("B", ""), ("Inner", ""), ("MCInner", "EXTENDS Inner\n")):
            w(f"src-tauri/formal/{m}.tla", f"---- MODULE {m} ----\n{body}====\n")
        for c in ("A", "A_MutM01", "B", "MCInner"):
            w(f"src-tauri/formal/{c}.cfg", "\\* EXPECT: pass\n")
        row = lambda m, p: f"| `{m}` | {p} | L0 |\n"
        table = ("<!-- tla-code-paths:begin -->\n| Spec | Mirrored source | Lane |\n|---|---|---|\n"
                 + row("A", "`src/a.rs` (see `citrate-x`)") + row("B", "`src/b.rs`")
                 + row("Inner", "`src/b.rs`") + row("MCInner", "`src/b.rs`") + "<!-- tla-code-paths:end -->\n")
        w("src-tauri/formal/README.md", table)
        check("a complete map in a temp tree has no errors", code_paths(d)[1] == [], code_paths(d)[1])
        cases = [
            ("a mapped source runs its spec", ["src/a.rs"], ["A"]),
            ("a source two rows name runs both, via the wrapper", ["src/b.rs"], ["B", "MCInner"]),
            ("a mutant config runs its spec", ["src-tauri/formal/A_MutM01.cfg"], ["A"]),
            ("an extended module runs its wrapper", ["src-tauri/formal/Inner.tla"], ["MCInner"]),
            ("the README alone runs nothing", ["src-tauri/formal/README.md"], []),
            ("an unmapped file runs nothing", ["src/c.rs", "docs/x.md"], []),
            ("the runner runs every spec", ["src-tauri/formal/tlc_expect.py"], ["A", "B", "MCInner"]),
            ("a deleted module runs every spec", ["src-tauri/formal/Gone.tla"], ["A", "B", "MCInner"]),
            ("the workflow runs every spec", [".github/workflows/tla-models.yml"], ["A", "B", "MCInner"]),
        ]
        for name, changed, want in cases:
            got = select(changed, d)
            check(f"select: {name}", got == want, got)
        w("src-tauri/formal/README.md", table.replace(row("B", "`src/b.rs`"), row("B", "`src/gone.rs`"))
          .replace(row("Inner", "`src/b.rs`"), ""))
        errors = code_paths(d)[1]
        check("a row naming a missing file, and a module with no row, are errors",
              any("src/gone.rs" in e for e in errors) and any("no row for Inner" in e for e in errors), errors)
    return ok


def all_specs_self_test():
    ok = True
    with tempfile.TemporaryDirectory() as d:
        w = lambda f, t: open(os.path.join(d, f), "w").write(t)
        w("M.tla", "---- MODULE M ----\n====\n")
        w("M.cfg", "\\* EXPECT: pass\n")
        w("N.tla", "---- MODULE N ----\n(* EXTENDS M, in a comment *)\n====\n")
        specs, errors = all_specs(d)
        good = specs == ["M"] and len(errors) == 1 and errors[0].startswith("N: no EXPECT config")
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} all-specs: a spec with no EXPECT config is an error under "
              f"--all-specs: got {specs} {errors}")
        w("N_X.cfg", "INIT Init\n")
        specs, errors = all_specs(d)
        _, perrors = plan(specs, d)
        good = specs == ["M", "N"] and not errors and perrors == ["N_X: no EXPECT line"]
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} all-specs: its configs without an EXPECT line are plan "
              f"errors: got {specs} {errors + perrors}")
        os.remove(os.path.join(d, "N_X.cfg"))
        w("W.tla", "---- MODULE W ----\nEXTENDS Naturals,\n    N\nCONSTANT C\n====\n")
        w("W.cfg", "INIT Init\n")
        specs, errors = all_specs(d)
        good = any(e.startswith("N: ") for e in errors)
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} all-specs: a wrapper without EXPECT configs checks "
              f"nothing: got {errors}")
        w("W.cfg", "\\* EXPECT: pass\n")
        specs, errors = all_specs(d)
        good = specs == ["M", "W"] and not errors
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} all-specs: a module EXTENDed by a checked wrapper is "
              f"checked: got {specs} {errors}")
    got = all_specs()[0]
    good = set(discover_specs()) <= set(got)
    ok = ok and good
    print(f"{'ok  ' if good else 'FAIL'} all-specs: this directory, every --all spec included: got {got}")
    return ok


def directive_self_test():
    ok = True
    def check(name, good, got):
        nonlocal ok
        ok = ok and good
        print(f"{'ok  ' if good else 'FAIL'} directives: {name}: got {got!r}")
    got = strip_properties("CONSTANTS\n    N = 2\nINVARIANT A\nINVARIANTS\n    B\n    C\n"
                           "PROPERTY P\nSPECIFICATION Spec\n")
    check("strip INVARIANT, PROPERTY and an INVARIANTS list", got ==
          "CONSTANTS\n    N = 2\nSPECIFICATION Spec\n", got)
    with tempfile.TemporaryDirectory() as d:
        w = lambda f, t: open(os.path.join(d, f), "w").write(t)
        w("S.tla", "---- MODULE S ----\nA == x' = 1\nB == y' = 1\n====\n")
        w("S.cfg", "\\* EXPECT: pass\nCONSTANT N = 2\nINVARIANT Inv\n")
        w("T.tla", "---- MODULE T ----\n====\n")
        w("T.cfg", "\\* EXPECT: pass\n")
        mut = lambda a, b: "\\* MUTATE S: " + json.dumps({"from": a, "to": b}) + "\n"
        w("S_Mut.cfg", "\\* EXPECT: violated Inv\n\\* BASE: S\n\\* WORKERS: 1\n"
          + mut("x' = 1", "x' = 2") + mut("x' = 2", "x' = 3") + "INVARIANT Inv\n")
        mods, text, workers, errors = prepare("S", os.path.join(d, "S_Mut.cfg"), d)
        check("BASE and MUTATE, patches in order", not errors and workers == "1"
              and "A == x' = 3" in mods["S"] and "B == y' = 1" in mods["S"] and mods["T"]
              and text.count("INVARIANT Inv") == 1 and "CONSTANT N = 2" in text,
              (errors, workers, text))
        check("the spec in the directory is not modified",
              "x' = 1" in open(os.path.join(d, "S.tla")).read(), "unchanged")
        cases = [
            ("an anchor that is not in the module", mut("z' = 1", ""), "occurs 0 times"),
            ("an anchor that occurs twice", mut("' = 1", ""), "occurs 2 times"),
            ("a module that is not here", "\\* MUTATE Q: " + json.dumps({"from": "a", "to": ""}) + "\n",
             "Q, which is not a module here"),
            ("a MUTATE line that is not JSON", "\\* MUTATE S: {from: x}\n", "MUTATE line is not"),
            ("an empty anchor", mut("", "x"), "MUTATE line is not"),
            ("a BASE of another spec", "\\* BASE: T\n", "BASE T is not a config of S"),
            ("a BASE that has a BASE", "\\* BASE: S_Mut\n", "one level only"),
            ("WORKERS that is not a count", "\\* WORKERS: all\n", "WORKERS must be"),
            ("a TIER that is not nightly", "\\* TIER: weekly\n", "TIER must be nightly"),
        ]
        for name, line, want in cases:
            w("S_Bad.cfg", "\\* EXPECT: violated Inv\n" + line)
            errors = prepare("S", os.path.join(d, "S_Bad.cfg"), d)[3]
            check(name, any(want in e for e in errors), errors)
        _, errors = plan(["S"], d)
        check("plan reports a broken directive before TLC runs", any("S_Bad" in e for e in errors), errors)
    return ok


def tlc_version():
    r = subprocess.run([JAVA, "-cp", JAR, "tlc2.TLC"], capture_output=True, text=True)
    m = re.search(r"TLC2 Version [^\n]*", r.stdout + r.stderr)
    return m.group(0) if m else "unknown TLC version"


def main(argv):
    if argv == ["--self-test"]:
        return 0 if self_test() else 1
    if argv[:1] == ["--select"] and len(argv) == 2:
        # One changed path per line (the workflow's git diff) -> the specs to run, as JSON.
        changed = [l.strip() for l in open(argv[1]) if l.strip()]
        print(json.dumps(select(changed)))
        return 0
    markdown = "--markdown" in argv
    nightly = "--tier" in argv
    if nightly:
        i = argv.index("--tier")
        if argv[i + 1:i + 2] != ["nightly"]:
            print("--tier takes one value: nightly")
            return 2
        argv = argv[:i] + argv[i + 2:]
    specs = [a for a in argv if not a.startswith("--")]
    errors = []
    if "--all-specs" in argv:
        every, errors = all_specs()
        specs = sorted(set(specs) | set(every))
    elif "--all" in argv:
        specs = sorted(set(specs) | set(discover_specs()))
    if not specs and not errors:
        print(__doc__)
        return 2
    plans, plan_errors = plan(specs)
    errors += plan_errors
    for e in errors:
        print(f"PLAN {e}")
    if errors:
        return 1
    if "--plan-only" in argv:
        print(f"plan: {len(specs)} specs, {sum(len(v) for v in plans.values())} configs, no errors")
        return 0
    refusal = local_refusal()
    if refusal:
        print(refusal)
        return 2
    pin = os.environ.get("TLA_JAR_SHA256")
    digest = hashlib.sha256(open(JAR, "rb").read()).hexdigest()
    if pin and digest != pin.lower():
        print(f"tla2tools.jar digest {digest} does not match TLA_JAR_SHA256 {pin}")
        return 2
    print(f"{tlc_version()}; jar sha256 {digest}")
    ok = True
    for spec in specs:
        lint = tla_frame_lint.lint_text(open(os.path.join(FORMAL, f"{spec}.tla")).read())
        for f in lint:
            print(f"FRAME LINT {spec}.tla: {f}")
        ok = ok and not lint
    work = tempfile.mkdtemp(prefix="tlc-expect.")
    show = lambda e: "no error" if e[0] == "pass" else f"{e[0]} {e[1]}"
    try:
        if markdown:
            print("| Config | Expected | TLC result | Distinct states | Depth | Match |")
            print("|---|---|---|---|---|---|")
        for spec in specs:
            taken = {}
            for path in plans[spec]:
                cfg = os.path.basename(path)[:-4]
                want = expectation(path)
                heavy = directives(path)[0]["tier"] == "nightly"
                if heavy and not nightly:
                    print(f"| `{cfg}` | {show(want)} | not run (TIER: nightly) | | | |" if markdown
                          else f"SKIP     {cfg}: TIER nightly (runs with --tier nightly)")
                    continue
                got, states, depth, cov = run(spec, cfg, os.path.join(work, cfg),
                                              with_coverage=want[0] == "pass" and not heavy)
                for a, n in cov.items():
                    taken[a] = max(taken.get(a, 0), n)
                match = got == want
                ok = ok and match
                if markdown:
                    print(f"| `{cfg}` | {show(want)} | {show(got)} | {states} | {depth} | "
                          f"{'yes' if match else '**NO**'} |")
                else:
                    print(f"{'OK      ' if match else 'MISMATCH'} {cfg}: expected {show(want)}, "
                          f"got {show(got)} ({states} distinct states)")
            never = sorted(a for a, n in taken.items() if n == 0 and a != "Init")
            never = [a for a in never if a not in exempt(spec)]
            for a in never:
                print(f"COVERAGE {spec}: action {a} is never taken in any green config")
            ok = ok and not never
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
