// @vitest-environment node
//
// LQ-WP08c: the Rule 6 operator scripts (bench-host.sh on the operator machine, bench-host-run.sh on
// the benchmark host, bench-host-lib.sh shared). The host is shared, so a run counts only when the
// node on the fixed RPC port is the one this run started (pid and executable), the --host value can
// only be a host name, the funding helper's Python packages install from hash-pinned wheels, and
// the throwaway signer keys are shredded on every exit path, an abort included. Nothing here runs
// cargo, a node or ssh: ss and /proc are stand-ins on PATH and LQ_PROC.
import { afterEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.join(here, "..", "..", "..");
const LIB = path.join(here, "bench-host-lib.sh");
const tmps = [];
afterEach(() => { while (tmps.length) fs.rmSync(tmps.pop(), { recursive: true, force: true }); });

// A scratch dir with a fake `ss` that prints `listing` and a fake /proc whose <pid>/exe links to exe.
function sandbox(listing, procs = {}) {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "lq-bench-host-"));
  tmps.push(d);
  fs.mkdirSync(path.join(d, "bin"));
  fs.writeFileSync(path.join(d, "ss.out"), listing);
  fs.writeFileSync(path.join(d, "bin", "ss"), `#!/bin/sh\ncat "${path.join(d, "ss.out")}"\n`, { mode: 0o755 });
  for (const [pid, exe] of Object.entries(procs)) {
    fs.mkdirSync(path.join(d, "proc", pid), { recursive: true });
    fs.symlinkSync(exe, path.join(d, "proc", pid, "exe"));
  }
  return d;
}

const lib = (d, script) => spawnSync("bash", ["-c", `set -u; source "${LIB}"; ${script}`], {
  encoding: "utf8",
  env: { PATH: `${path.join(d, "bin")}:${process.env.PATH}`, LQ_PROC: path.join(d, "proc"), HOME: d },
});

const line = (port, pid, name = "citrate") => `LISTEN 0 1024 127.0.0.1:${port} 0.0.0.0:* users:(("${name}",pid=${pid},fd=9))\n`;

describe("the node on the fixed port is this run's node", () => {
  it("a free port passes assert_port_free; a listener on it fails, naming the pid", () => {
    expect(lib(sandbox(""), "assert_port_free 18745").status).toBe(0);
    const r = lib(sandbox(line(18745, 4242, "other")), "assert_port_free 18745");
    expect(r.status).toBe(1);
    expect(r.stderr).toMatch(/18745 is already in use \(pid 4242\)/);
  });

  it("a listener on another port does not count as the port being busy", () => {
    expect(lib(sandbox(line(18746, 4242)), "assert_port_free 18745").status).toBe(0);
    expect(lib(sandbox(line(187450, 4242)), "assert_port_free 18745").status).toBe(0);
  });

  it("assert_port_ours passes only when our pid is the one listener, running our binary", () => {
    const d = sandbox(line(18745, 100), { 100: "/w/citrate-base" });
    expect(lib(d, "assert_port_ours 18745 100 /w/citrate-base").status).toBe(0);
    expect(lib(d, "assert_port_ours 18745 101 /w/citrate-base").stderr).toMatch(/not this run's node/);
    expect(lib(d, "assert_port_ours 18745 100 /w/citrate-head").stderr).toMatch(/runs \/w\/citrate-base, not \/w\/citrate-head/);
  });

  it("no listener, or a second process on the same port, fails", () => {
    expect(lib(sandbox("", { 100: "/w/citrate-base" }), "assert_port_ours 18745 100 /w/citrate-base").status).toBe(1);
    const two = sandbox(line(18745, 100) + line(18745, 200), { 100: "/w/citrate-base" });
    expect(lib(two, "assert_port_ours 18745 100 /w/citrate-base").stderr).toMatch(/not this run's node/);
  });

  it("bench-host-run.sh checks the ports before the node starts and the owner after it is up and after the bench", () => {
    const run = fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
    expect(run).toMatch(/source "\$\(dirname "\$0"\)\/bench-host-lib\.sh"/);
    const body = run.slice(run.indexOf("one_run() {"));
    const free = body.indexOf("assert_port_free $PORT"), start = body.indexOf('"$W/citrate-$arm" --data-dir');
    expect(free).toBeGreaterThan(0);
    expect(body.indexOf("assert_port_free $((PORT + 12000))")).toBeGreaterThan(0);
    expect(free).toBeLessThan(start);
    const owns = [...body.matchAll(/assert_port_ours \$PORT \$NODE_PID "\$W\/citrate-\$arm"/g)].map((m) => m.index);
    expect(owns.length).toBe(2);
    expect(owns[0]).toBeGreaterThan(start);
    expect(owns[0]).toBeLessThan(body.indexOf("bench-fund.py"));
    expect(owns[1]).toBeGreaterThan(body.indexOf('"$W/citrate-bench" bench'));
    expect(body).toMatch(/node did not answer on 127\.0\.0\.1:\$PORT/);
  });
});

describe("signer keys are shredded on every exit path", () => {
  it("shred_keys removes every keys-* file in the workdir and nothing else", () => {
    const d = sandbox("");
    const names = [...["base-64-r0", "head-256-r1"].map((t) => `keys-${t}.txt`), "runs.txt"];
    for (const f of names) fs.writeFileSync(path.join(d, f), "0xab\n");
    expect(lib(d, `shred_keys "${d}"`).status).toBe(0);
    expect(fs.readdirSync(d).filter((f) => f.startsWith("keys-"))).toEqual([]);
    expect(fs.existsSync(path.join(d, "runs.txt"))).toBe(true);
  });

  it("bench-host-run.sh traps EXIT, INT and TERM: the node is stopped and the keys are shredded", () => {
    const run = fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
    expect(run).toMatch(/^trap on_exit EXIT$/m);
    expect(run).toMatch(/^trap 'exit 130' INT$/m);
    expect(run).toMatch(/^trap 'exit 143' TERM$/m);
    const fn = run.slice(run.indexOf("on_exit() {"), run.indexOf("\n}\n", run.indexOf("on_exit() {")));
    expect(fn).toMatch(/shred_keys "\$W"/);
    expect(fn).toMatch(/stop_node/);
  });

  it("a killed run leaves no key file behind (the trap runs)", () => {
    const d = sandbox("");
    const s = `W="${d}"; on_exit() { shred_keys "$W"; }; trap on_exit EXIT; trap 'exit 143' TERM; echo 0xab > "$W/keys-x.txt"; kill -TERM $$; sleep 5`;
    const r = lib(d, s);
    expect(r.status).toBe(143);
    expect(fs.existsSync(path.join(d, "keys-x.txt"))).toBe(false);
  });

  it("bench-host.sh shreds the host's key files on a failed run and on an operator abort", () => {
    const op = fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
    expect(op).toMatch(/trap abort INT TERM/);
    const abort = op.slice(op.indexOf("abort() {"), op.indexOf("\n}\n", op.indexOf("abort() {")));
    expect(abort).toMatch(/kill -TERM/);
    expect(abort).toMatch(/keys-\*/);
    const failed = op.slice(op.indexOf('if ssh_ "test -e $W/FAILED || test ! -e $W/DONE"'));
    expect(failed.slice(0, failed.indexOf("exit 1"))).toMatch(/shred -u/);
  });
});

describe("--host can only be a host name", () => {
  it.each(["-oProxyCommand=id", "a b", "x;id", "host:22", "$(id)", "", "user@host"])("--host %j is a usage error before any ssh", (h) => {
    const r = spawnSync("bash", [path.join(here, "bench-host.sh"), "--chain", REPO, "--base", "HEAD", "--host", h], { encoding: "utf8", env: { PATH: "/usr/bin:/bin", HOME: os.tmpdir() } });
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/--host must be a host name/);
  });

  it("signer counts must be positive integers", () => {
    for (const s of ["0", "64 0", "-1", "64,256"]) {
      const r = spawnSync("bash", [path.join(here, "bench-host.sh"), "--chain", REPO, "--base", "HEAD", "--signers", s], { encoding: "utf8" });
      expect(r.status, s).toBe(2);
    }
  });
});

describe("the funding helper's packages are hash-pinned", () => {
  const req = fs.readFileSync(path.join(here, "bench-requirements.txt"), "utf8");
  const entries = req.replace(/\\\n/g, " ").split("\n").map((l) => l.replace(/#.*/, "").replace(/\s+/g, " ").trim()).filter(Boolean);

  it("every requirement is name==version with at least one sha256 hash, eth-account included", () => {
    expect(entries.length).toBeGreaterThan(10);
    for (const e of entries) expect(e, e).toMatch(/^[A-Za-z0-9._-]+==[0-9][\w.]*( --hash=sha256:[0-9a-f]{64})+$/);
    expect(entries.some((e) => e.startsWith("eth-account==0.14.0 "))).toBe(true);
  });

  it("bench-host.sh installs only from that file, with --require-hashes, wheels only, no resolver extras", () => {
    const op = fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
    expect(op).toMatch(/pip install -q --require-hashes --only-binary=:all: --no-deps -r \$W\/bench-requirements\.txt/);
    expect(op).not.toMatch(/pip install[^\n]*==/);
    expect(op).toMatch(/scp -q [^\n]*"\$here\/bench-requirements\.txt"/);
    // The venv is fresh per run (in $W), so nothing an earlier install left is reused.
    expect(op).toMatch(/VENV=\$W\/venv/);
  });

  it("bench-host.sh copies the shared library next to the run script", () => {
    const op = fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
    expect(op).toMatch(/scp -q [^\n]*"\$here\/bench-host-lib\.sh"/);
    expect(spawnSync("bash", ["-n", LIB]).status).toBe(0);
  });
});

// Independent review (P2, P3): one benchmark at a time on the host (a host-wide lock, and the idle
// check sees another run's nodes), the operator never waits forever on a run that died without a
// verdict, each node binary is re-hashed before it starts, the venv is fresh per run, and a refused
// open-file limit fails the run instead of being recorded as 65536.
describe("one run at a time, and no silent hangs or substitutions", () => {
  const run = () => fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
  const op = () => fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");

  it("bench-host-run.sh holds a host-wide lock for the whole run", () => {
    expect(run()).toMatch(/^exec 9> ?\/root\/swarm\/lq-bench\.lock$/m);
    expect(run()).toMatch(/^flock -n 9 \|\| fail "another Rule 6 run holds \/root\/swarm\/lq-bench\.lock"$/m);
    expect(run().indexOf("flock -n 9")).toBeLessThan(run().indexOf("cargo build"));
  });

  it("the idle check counts another run's nodes and harness", () => {
    expect(op()).toMatch(/pgrep -c -x 'cargo\|rustc\|citrate\|citrate-bench\|citrate-base\|citrate-head'/);
    expect(op()).toMatch(/pgrep -c -f '\[b\]ench-host-run\.sh'/);
  });

  it("a run that exits without DONE writes FAILED, and the operator stops polling a dead run", () => {
    const fn = run().slice(run().indexOf("on_exit() {"), run().indexOf("\n}\n", run().indexOf("on_exit() {")));
    expect(fn).toMatch(/\[ -e "\$W\/DONE" \] \|\| \[ -e "\$W\/FAILED" \] \|\| echo "FAILED: the run exited/);
    expect(op()).toMatch(/kill -0 \\\$\(cat \$W\/run\.pid\)/);
  });

  it("each node binary is re-hashed against sha256.txt before it starts", () => {
    const body = run().slice(run().indexOf("one_run() {"));
    const verify = body.indexOf('verify_binary "$W/citrate-$arm"');
    expect(verify).toBeGreaterThan(0);
    expect(verify).toBeLessThan(body.indexOf('"$W/citrate-$arm" --data-dir'));
    expect(body.indexOf('verify_binary "$W/citrate-bench"')).toBeLessThan(body.indexOf('"$W/citrate-bench" bench'));
  });

  it("verify_binary passes on the recorded hash and fails on any other", () => {
    const d = sandbox("");
    fs.writeFileSync(path.join(d, "citrate-base"), "bytes\n");
    const sum = spawnSync("bash", ["-c", `cd "${d}" && (sha256sum citrate-base 2>/dev/null || shasum -a 256 citrate-base)`], { encoding: "utf8" }).stdout;
    fs.writeFileSync(path.join(d, "sha256.txt"), sum);
    expect(lib(d, `W="${d}"; verify_binary "${d}/citrate-base"`).status).toBe(0);
    fs.writeFileSync(path.join(d, "citrate-base"), "other\n");
    const r = lib(d, `W="${d}"; verify_binary "${d}/citrate-base"`);
    expect(r.status).toBe(1);
    expect(r.stderr).toMatch(/citrate-base changed since it was built/);
  });

  it("the venv is created fresh in the run's workdir", () => {
    expect(op()).toMatch(/^VENV=\$W\/venv$/m);
    expect(op()).toMatch(/ssh_ "python3 -m venv \$VENV && /);
    expect(op()).not.toMatch(/lq-bench-venv/);
  });

  it("a refused open-file limit fails the run", () => {
    expect(run()).toMatch(/ulimit -n \$NOFILE \|\| \{ echo "bench: cannot raise the open-file limit to \$NOFILE/);
  });
});

// Review round 2 (P3): children never inherit the lock fd (an orphan would hold the lock and the port
// after a SIGKILL); the harness is re-hashed right before it starts and the RUNNING node's bytes
// (/proc/<pid>/exe) are hashed; a failed run removes its venv.
describe("review round 2", () => {
  const run = () => fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
  it("every child the run starts closes fd 9", () => {
    const r = run();
    for (const re of [/cargo build --release --locked -p citrate-node --bin citrate\) 9>&- >/, /\(cd "\$B\/src\/tools\/citrate-bench" && cargo build --release --locked\) 9>&- >/,
      /devnet 9>&- > "\$W\/node-\$tag\.log" 2>&1 &/, /"\$PY" "\$W\/bench-fund\.py" [^\n]* 9>&- >/, /"\$W\/citrate-bench" bench [^\n]*\\\n[^\n]*\\\n\s+9>&- >/]) expect(r, String(re)).toMatch(re);
  });
  it("the harness is re-hashed right before it starts, and the running node's bytes are hashed", () => {
    const body = run().slice(run().indexOf("one_run() {"));
    const bench = body.indexOf('"$W/citrate-bench" bench');
    const last = body.lastIndexOf('verify_binary "$W/citrate-bench"', bench);
    expect(last).toBeGreaterThan(body.indexOf("bench-fund.py"));
    expect(body).toMatch(/verify_running \$NODE_PID citrate-\$arm/);
  });
  it("verify_running hashes /proc/<pid>/exe against sha256.txt", () => {
    const d = sandbox("");
    fs.writeFileSync(path.join(d, "citrate-base"), "bytes\n");
    fs.writeFileSync(path.join(d, "swapped"), "other\n");
    const sum = spawnSync("bash", ["-c", `cd "${d}" && (sha256sum citrate-base 2>/dev/null || shasum -a 256 citrate-base)`], { encoding: "utf8" }).stdout;
    fs.writeFileSync(path.join(d, "sha256.txt"), sum);
    fs.mkdirSync(path.join(d, "proc", "100"), { recursive: true });
    fs.symlinkSync(path.join(d, "citrate-base"), path.join(d, "proc", "100", "exe"));
    fs.mkdirSync(path.join(d, "proc", "101"), { recursive: true });
    fs.symlinkSync(path.join(d, "swapped"), path.join(d, "proc", "101", "exe"));
    expect(lib(d, `W="${d}"; verify_running 100 citrate-base`).status).toBe(0);
    expect(lib(d, `W="${d}"; verify_running 101 citrate-base`).stderr).toMatch(/pid 101 runs bytes that are not citrate-base/);
  });
  it("a failed run removes its venv", () => {
    const op = fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
    const failed = op.slice(op.indexOf('if ssh_ "test -e $W/FAILED || test ! -e $W/DONE"'));
    expect(failed.slice(0, failed.indexOf("exit 1"))).toMatch(/rm -rf [^\n]*\$W\/venv/);
  });
});

// Follow-up to #1019: bench-ratchet.py check accepts only the benchmark host and signers 64 then 256,
// so any other --host or --signers would spend an hour on the host for a record that is refused.
// bench-host.sh asks bench-ratchet.py (the one source of the method) before any ssh, scp or git.
describe("bench-host.sh refuses a host or method the ratchet would refuse, at start", () => {
  // A stand-in ssh/scp/git on PATH that leaves a marker, so "before any ssh" is measured.
  const trap = () => {
    const d = fs.mkdtempSync(path.join(os.tmpdir(), "lq-bench-pre-"));
    tmps.push(d);
    fs.mkdirSync(path.join(d, "bin"));
    for (const t of ["ssh", "scp", "git"]) fs.writeFileSync(path.join(d, "bin", t), `#!/bin/sh\necho ${t} >> "${path.join(d, "called")}"\nexit 0\n`, { mode: 0o755 });
    return d;
  };
  const op = (d, args) => spawnSync("bash", [path.join(here, "bench-host.sh"), "--chain", REPO, "--base", "HEAD", ...args], {
    encoding: "utf8", env: { PATH: `${path.join(d, "bin")}:/usr/bin:/bin`, HOME: d },
  });
  const called = (d) => (fs.existsSync(path.join(d, "called")) ? fs.readFileSync(path.join(d, "called"), "utf8") : "");

  it.each(["citrate-core-linux-build-2", "localhost", "citrate-core-linux-build.example"])("--host %s (a valid name, not the benchmark host) exits 2 before any ssh", (h) => {
    const d = trap();
    const r = op(d, ["--host", h]);
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/not a benchmark host/);
    expect(called(d)).toBe("");
  });

  it.each(["03", "08"])("--rounds %s (a leading zero) exits 2 before any ssh", (n) => {
    const d = trap();
    const r = op(d, ["--rounds", n]);
    expect(r.status).toBe(2);
    expect(called(d)).toBe("");
  });

  it.each(["64", "256", "256 64", "64 128", "64 256 512", "64 64 256"])("--signers %j exits 2 before any ssh", (s) => {
    const d = trap();
    const r = op(d, ["--signers", s]);
    expect(r.status).toBe(2);
    expect(r.stderr).toMatch(/signers must be "64 256"/);
    expect(called(d)).toBe("");
  });

  it("the defaults pass the preflight (the run then stops at PAUSE, before any ssh)", () => {
    const d = trap();
    fs.mkdirSync(path.join(d, "citrate-swarm"));
    fs.writeFileSync(path.join(d, "citrate-swarm", "PAUSE"), "");
    const r = op(d, []);
    expect(r.stderr).toMatch(/PAUSE is set/);
    expect(r.status).toBe(2);
    expect(called(d)).not.toMatch(/ssh|scp/);
  });

  it("bench-ratchet.py preflight is the one source: the host set and signers come from SPEC_METHOD and HOSTS", () => {
    const py = (args) => spawnSync("python3", ["-I", path.join(here, "bench-ratchet.py"), "preflight", ...args], { encoding: "utf8" });
    // Owner decision 2026-11-30 06:45Z: new runs go to build host 1; host 2's records still check.
    expect(py(["--host", "citrate-core-linux-build", "--signers", "64 256", "--rounds", "3"]).status).toBe(0);
    expect(py(["--host", "citrate-core-linux-build-2", "--signers", "64 256", "--rounds", "3"]).status).toBe(2);
    expect(py(["--host", "citrate-core-linux-build", "--signers", "64", "--rounds", "3"]).status).toBe(2);
    expect(py(["--host", "citrate-core-linux-build", "--signers", "64 256", "--rounds", "2"]).status).toBe(2);
    // Review of #1030: a leading zero passed, then "03 rounds" never matched check's order text, and
    // "08" is an invalid octal number in the host script's arithmetic.
    for (const r of ["03", "08", "0003", "0"]) expect(py(["--host", "citrate-core-linux-build", "--signers", "64 256", "--rounds", r]).status, r).toBe(2);
    const src = fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
    const pre = src.indexOf("bench-ratchet.py\" preflight");
    expect(pre).toBeGreaterThan(0);
    expect(pre).toBeLessThan(src.indexOf("ssh_()"));
    expect(pre).toBeLessThan(src.indexOf("res() {"));
  });
});

// Owner decision 2026-11-30 06:45Z: Rule 6 runs on build host 1, the devnet node inside its own network
// namespace (unshare --net, loopback only), started for the run and stopped right after it.
describe("bench-host-run.sh: the runs happen in an isolated network namespace", () => {
  const run = () => fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
  it("builds in stage 1 (host network), then re-execs itself under unshare --net for the runs", () => {
    const t = run();
    const build = t.indexOf("cargo build --release --locked -p citrate-node");
    const exec = t.indexOf("exec env LQ_BENCH_NETNS=1 unshare --net ");
    const firstNode = t.indexOf('"$W/citrate-$arm" --data-dir');
    expect(build).toBeGreaterThan(0);
    expect(exec).toBeGreaterThan(build);
    expect(firstNode).toBeGreaterThan(exec);
    // the build only ever runs outside the namespace
    expect(t.slice(t.indexOf('if [ -z "${LQ_BENCH_NETNS:-}" ]; then\nfor arm'), exec)).toContain("cargo build");
  });
  it("stage 2 is PID 1 of its own pid namespace, so a SIGKILL of the stage process takes the node with it (TOK-CONS2 / R1 nb on #1389)", () => {
    const t = run();
    // --kill-child (SIGKILL, the one signal a namespace's PID 1 cannot ignore) ends stage 2 when unshare
    // dies, and the kernel then kills every process in the namespace, the devnet node included.
    // Smoke on host 1 2026-11-30: with `unshare --net` the stand-in node survived a SIGKILL of the
    // stage pid; with --pid --fork --kill-child unshare, stage 2 and the node were all gone.
    expect(t).toContain("exec env LQ_BENCH_NETNS=1 unshare --net --pid --fork --kill-child --mount -- env --default-signal=INT,QUIT,TERM bash \"$0\" \"$@\" 9>&-");
    expect(t).not.toMatch(/--kill-child=/);
  });
  it("stage 2 starts with INT, QUIT and TERM at their defaults, so its traps and the operator's abort work (R1 B1 @33cb35bc)", () => {
    // util-linux's unshare --fork ignores INT/QUIT/TERM before forking and the child keeps SIG_IGN;
    // bash cannot trap a signal ignored at start. env --default-signal resets them for stage 2.
    const t = run();
    const line = t.split("\n").find((l) => l.includes("exec env LQ_BENCH_NETNS=1"));
    expect(line).toMatch(/-- env --default-signal=INT,QUIT,TERM bash /);
    expect(t).toMatch(/^trap 'exit 143' TERM$/m);
  });
  it("unshare never holds the host lock: fd 9 is closed on the exec, so stage 2 can retake it", () => {
    const t = run();
    const line = t.split("\n").find((l) => l.includes("exec env LQ_BENCH_NETNS=1"));
    expect(line).toMatch(/ 9>&-$/);
  });
  it("the per-run 'others' count reads the HOST's processes, never the run's pid namespace (R1 B2 @33cb35bc)", () => {
    const t = run();
    const s2 = t.slice(t.indexOf("# Stage 2: inside the namespace."));
    // In stage 2's own mount namespace: the host /proc is bound to $W/hostproc BEFORE the namespace's
    // own proc is mounted on /proc (both mounts end with the namespace).
    const bind = s2.indexOf('mount --bind /proc "$HOSTPROC"');
    const own = s2.indexOf("mount -t proc proc /proc");
    expect(bind).toBeGreaterThan(0);
    expect(own).toBeGreaterThan(bind);
    expect(s2).not.toMatch(/pgrep -c -x 'cargo\|rustc'/);
    expect(s2).toContain("others $(host_others)");
    expect(t).toMatch(/host_others\(\) \{[^}]*"\$HOSTPROC"\/\[0-9\]\*\/comm/);
  });
  it("brings up loopback only and refuses any other interface that is up", () => {
    const t = run();
    expect(t).toContain("ip link set lo up");
    expect(t).toMatch(/ip -o link show up \| awk -F': ' '\$2 != "lo"/);
    expect(t).toContain("the run's network namespace has interfaces other than loopback up");
  });
  it("stage 2 retakes the host lock before any run (fails closed if another run took it)", () => {
    const t = run();
    // The lock lines run on every start of the script, so also in stage 2, before the first node.
    expect(t.indexOf("exec 9>/root/swarm/lq-bench.lock")).toBeLessThan(t.indexOf('exec env LQ_BENCH_NETNS=1'));
    expect(t.indexOf('flock -n 9 || fail')).toBeLessThan(t.indexOf('"$W/citrate-$arm" --data-dir'));
    expect(t).not.toMatch(/LQ_BENCH_NETNS[^\n]*exec 9>/);
  });
  it("the node is the run's own citrate build in devnet mode, never the app", () => {
    const t = run();
    expect(t).not.toMatch(/Citrate Core|citrate-core\b(?!-)|\.AppImage|\.app\b/);
    expect(t).toContain("devnet 9>&-");
  });
});

describe("bench-host.sh: build host 1 and its room", () => {
  const op = () => fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
  it("defaults to citrate-core-linux-build and checks 25 GB free and 3 GB available before copying anything", () => {
    const t = op();
    expect(t).toMatch(/^HOST=citrate-core-linux-build WAIT=0/m);
    const room = t.indexOf("df -BG --output=avail /root");
    expect(room).toBeGreaterThan(0);
    expect(room).toBeLessThan(t.indexOf('ssh_ "mkdir -p $W"'));
    expect(t).toContain('[ "${disk_g:-0}" -ge 25 ] && [ "${mem_g:-0}" -ge 3 ]');
  });
});

// LQ follow-up (#1019 review): node builds on the bench host did not reproduce, because each run built
// under its own session dir. Every arm and the harness now build at one fixed path, so one rev gives
// one hash, and bench-ratchet.py check can require that across records that say so (build_path).
describe("one fixed build path, so one rev gives one binary hash", () => {
  const run = () => fs.readFileSync(path.join(here, "bench-host-run.sh"), "utf8");
  const op = () => fs.readFileSync(path.join(here, "bench-host.sh"), "utf8");
  const py = (code) => spawnSync("python3", ["-I", "-c", `import sys, json; sys.path.insert(0, ${JSON.stringify(here)}); import importlib.util as u; s = u.spec_from_file_location("br", ${JSON.stringify(path.join(here, "bench-ratchet.py"))}); m = u.module_from_spec(s); s.loader.exec_module(m); ${code}`], { encoding: "utf8" });

  it("bench-host-run.sh builds each arm and the harness under /root/swarm/lq-bench-build, fresh each time", () => {
    const r = run();
    expect(r).toMatch(/^B=\/root\/swarm\/lq-bench-build$/m);
    expect(r).toMatch(/CARGO_TARGET_DIR=\$B\/target/);
    expect(r).not.toMatch(/CARGO_TARGET_DIR=\$W/);
    // git in a build script never finds a repository above the build dir (the stamp is the same on every run).
    expect(r).toMatch(/GIT_CEILING_DIRECTORIES=\$B\b/);
    expect(r).toMatch(/fresh\(\) \{ rm -rf "\$B"; mkdir -p "\$B"; cp -a "\$W\/src-\$1" "\$B\/src"; \}/);
    expect(r).toMatch(/fresh "\$arm"\n\s+\(cd "\$B\/src" && cargo build --release --locked -p citrate-node --bin citrate\)/);
    expect(r).toMatch(/fresh base\n\(cd "\$B\/src\/tools\/citrate-bench" && cargo build --release --locked\)/);
    // The fixed dir is removed after the builds and on every exit.
    expect(r.slice(r.indexOf("on_exit() {"), r.indexOf("trap on_exit EXIT"))).toMatch(/\[ -z "\$HAVE_LOCK" \] \|\| rm -rf "\$B"/);
    // Only after this run took the lock: a run refused by the lock never removes another run's build.
    expect(r.indexOf("HAVE_LOCK=1")).toBeGreaterThan(r.indexOf("flock -n 9"));
  });

  it("bench-host.sh records the build path in the method, the one bench-ratchet.py knows", () => {
    expect(op()).toMatch(/"build_path": "\/root\/swarm\/lq-bench-build"/);
    expect(py("print(m.BUILD_PATH)").stdout.trim()).toBe("/root/swarm/lq-bench-build");
  });

  it("check refuses two hashes for one rev across fixed-path records, and ignores records without the path", () => {
    const rec = (base, bsha, head, hsha, fixed = true) => ({ base: { rev: base, sha256: bsha }, head: head ? { rev: head, sha256: hsha } : null, method: { bench_rev: base, bench_sha256: "c".repeat(64), ...(fixed ? { build_path: "/root/swarm/lq-bench-build" } : {}) } });
    const A = "a".repeat(40), B = "b".repeat(40), C = "e".repeat(40);
    const errs = (recs) => JSON.parse(py(`print(json.dumps(m.fixed_build_errors(json.loads(sys.argv[1]))))`.replace("sys.argv[1]", JSON.stringify(JSON.stringify(recs)))).stdout);
    expect(errs([["d1", rec(A, "1".repeat(64), B, "2".repeat(64))], ["d2", rec(B, "2".repeat(64), C, "3".repeat(64))]])).toEqual([]);
    expect(errs([["d1", rec(A, "1".repeat(64), B, "2".repeat(64))], ["d2", rec(B, "9".repeat(64), C, "3".repeat(64))]]).join("\n")).toMatch(/bbbbbbbbbbbb has two node hashes across fixed-path records/);
    expect(errs([["d1", rec(A, "1".repeat(64), B, "2".repeat(64))], ["d2", rec(B, "9".repeat(64), C, "3".repeat(64), false)]])).toEqual([]);
    const harness = [["d1", rec(A, "1".repeat(64), B, "2".repeat(64))], ["d2", { ...rec(A, "1".repeat(64), C, "3".repeat(64)), method: { bench_rev: A, bench_sha256: "d".repeat(64), build_path: "/root/swarm/lq-bench-build" } }]];
    expect(errs(harness).join("\n")).toMatch(/harness .* has two hashes/);
  });

  it("a build_path other than the fixed one is a method deviation", () => {
    expect(py(`print(m.BUILD_PATH != "/tmp/x")`).stdout.trim()).toBe("True");
    expect(fs.readFileSync(path.join(here, "bench-ratchet.py"), "utf8")).toMatch(/build_path.*is not .*BUILD_PATH|BUILD_PATH.*build_path/);
  });
});
