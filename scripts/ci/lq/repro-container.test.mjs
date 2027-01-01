// @vitest-environment node
//
// LQ-WP08j (lead decision 2026-11-30): release node artifacts build inside ONE pinned container
// (scripts/ci/lq/container/Containerfile), and the C/C++ outputs of the node build (blst, OpenSSL,
// zlib, RocksDB, ...) must be byte-identical across two build roots on one host AND across two
// hosts (two GitHub runner images with different system compilers). RED: the pins, and the judge.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as C from "./repro-container.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..", "..");
const recipe = () => fs.readFileSync(path.join(here, "container", "Containerfile"), "utf8");

describe("the two-root container recipe", () => {
  it("builds each root in a separate container at one canonical /build path", () => {
    const workflow = fs.readFileSync(path.join(repo, ".github/workflows/lq-repro-container.yml"), "utf8");
    expect(workflow).toMatch(/for r in a b; do/);
    expect(workflow).toMatch(/-v "\$work\/tmp\/repro-\$r:\/build"/);
    expect(workflow).toMatch(/CITRATE_COMPONENT_BUILD_ROOT=\/build\/cb/);
    expect(workflow).not.toContain("scripts/check-reproducible.sh citrate-node");
    expect(workflow).toContain("BUILD_RESULT: ${{ needs.build.result }}");
  });
});

describe("the container recipe pins everything that compiles", () => {
  it("the base image by digest, never by tag alone", () => {
    expect(recipe()).toMatch(/^FROM docker\.io\/library\/ubuntu:24\.04@sha256:[0-9a-f]{64}$/m);
    expect(recipe().match(/^FROM /gm)).toHaveLength(1);
  });
  it("packages from one dated archive snapshot", () => {
    expect(recipe()).toMatch(/^ARG SNAPSHOT=\d{8}T\d{6}Z$/m);
    expect(recipe()).toContain("snapshot.ubuntu.com/ubuntu/${SNAPSHOT}");
    expect(recipe()).toContain("snapshot.ubuntu.com/ubuntu-ports/${SNAPSHOT}");
    expect(recipe()).not.toMatch(/archive\.ubuntu\.com|ports\.ubuntu\.com/);
  });
  // 2026-12-10 (core #1669): nothing comes from the live archive, the CA bootstrap included (a live
  // ca-certificates install pulled libssl3t64 past the snapshot's; core #1667 lq-repro-container).
  it("reaches the snapshot over https once only the CA bundle is installed (the snapshot host redirects http to https; CI run on af35f2c8)", () => {
    const t = recipe();
    expect(t).toContain("https://snapshot.ubuntu.com/ubuntu/${SNAPSHOT}");
    expect(t).not.toMatch(/http:\/\/snapshot\.ubuntu\.com/);
    // The base image's own (live) sources go before any apt call: every install is from the snapshot.
    // The first RUN, with its line continuations joined (one shell command line, as docker runs it).
    const flat = t.replace(/\s*\\\n\s*/g, " ");
    const run = flat.slice(flat.indexOf("RUN set -eu;"), flat.indexOf("rm -rf /var/lib/apt/lists/*\n"));
    const live = run.indexOf("rm -f /etc/apt/sources.list.d/ubuntu.sources");
    const snap = run.indexOf("> /etc/apt/sources.list;");
    const firstApt = run.search(/apt-get /);
    expect(live).toBeGreaterThan(0);
    expect(snap).toBeGreaterThan(live);
    expect(firstApt).toBeGreaterThan(snap);
    // The bootstrap (update + ca-certificates) is the only place TLS peer checks are off, and only on
    // those two apt calls; apt's signature checks stay on everywhere.
    const insecure = run.match(/apt-get -o Acquire::https::Verify-Peer=false -o Acquire::https::Verify-Host=false (update|install -y --no-install-recommends "ca-certificates=[^;]*);/g) ?? [];
    expect(insecure).toHaveLength(2);
    expect(run.match(/Verify-Peer=false/g)).toHaveLength(2);
    expect(t).not.toMatch(/Verify-Peer "?false"? *;|apt\.conf\.d\/[^ ]*insecure/i);
    expect(t).not.toMatch(/trusted=yes|allow-unauthenticated|AllowInsecureRepositories|AllowUnauthenticated/i);
    // After the CA bundle, the lists are refetched with TLS verified, then the build inputs install.
    const ca = run.indexOf('install -y --no-install-recommends "ca-certificates=');
    // LQ-WP08m: the refetch runs inside snapshot_fetch (bounded retry), still after the CA bundle.
    const refetch = run.indexOf("rm -rf /var/lib/apt/lists/*; snapshot_fetch apt-get update;", ca);
    const build = run.indexOf("clang-18 lld-18 llvm-18");
    expect(refetch).toBeGreaterThan(ca);
    expect(build).toBeGreaterThan(refetch);
  });
  // core #1669 review (REVIEWER-C2 6283286762, lead decision): only the Ubuntu archive key may sign the
  // snapshot, and the TLS-off bootstrap cannot be fed another date's (older or newer) packages.
  it("the snapshot sources accept only the base image's Ubuntu archive key (signed-by)", () => {
    const t = recipe();
    const lines = t.match(/deb \[[^\]]*\] %s %s[^\\]*/g) ?? [];
    expect(t).toMatch(/printf 'deb \[check-valid-until=no signed-by=\/usr\/share\/keyrings\/ubuntu-archive-keyring\.gpg\] %s %s main universe/);
    expect(t.match(/signed-by=\/usr\/share\/keyrings\/ubuntu-archive-keyring\.gpg/g)?.length ?? 0).toBe(3);
    expect(lines.length).toBeGreaterThan(0);
  });
  it("the TLS-off bootstrap installs exact, pinned snapshot versions (no cross-date replay)", () => {
    const t = recipe();
    for (const a of ["CA_CERTIFICATES_VERSION", "OPENSSL_VERSION"]) expect(t).toMatch(new RegExp(`^ARG ${a}=\\S+$`, "m"));
    expect(t).toMatch(/install -y --no-install-recommends "ca-certificates=\$\{CA_CERTIFICATES_VERSION\}" "openssl=\$\{OPENSSL_VERSION\}" "libssl3t64=\$\{OPENSSL_VERSION\}";/);
  });
  it("fails the image unless every installed package is at the snapshot's version", () => {
    const flat = recipe().replace(/\s*\\\n\s*/g, " ");
    const run = flat.slice(flat.indexOf("RUN set -eu;"), flat.indexOf("rm -rf /var/lib/apt/lists/*\n"));
    const build = run.indexOf("clang-18 lld-18 llvm-18");
    const check = run.indexOf("not at the snapshot's version");
    expect(check).toBeGreaterThan(build);
    expect(run).toMatch(/dpkg-query -W -f '\$\{binary:Package\} \$\{Version\}\\n'/);
    expect(run).toMatch(/apt-cache policy/);
    // apt never offers a downgrade, so the policy candidate of a NEWER-than-snapshot package is the
    // installed version itself; only madison (sources only) catches that (host 2 negative test).
    expect(run).toMatch(/apt-cache madison "\$p"/);
    expect(run).toMatch(/exit 1/);
  });
  // REVIEWER-C2 nit on core #1670: a version check that saw no packages would pass vacuously.
  it("the snapshot-version check fails if dpkg-query lists nothing or too little", () => {
    const flat = recipe().replace(/\s*\\\n\s*/g, " ");
    const run = flat.slice(flat.indexOf("RUN set -eu;"), flat.indexOf("rm -rf /var/lib/apt/lists/*\n"));
    const list = run.indexOf('pkgs="$(dpkg-query -W');
    const floor = run.search(/\[ "\$n" -ge (\d+) \] \|\| \{[^}]*exit 1; \}/);
    const loop = run.indexOf('bad="$(printf');
    expect(list).toBeGreaterThan(0);
    expect(floor).toBeGreaterThan(list);
    expect(loop).toBeGreaterThan(floor);
    expect(Number(run.match(/\[ "\$n" -ge (\d+) \]/)[1])).toBeGreaterThanOrEqual(100);
    // The count cannot abort the step silently under set -e when it is 0.
    expect(run).toMatch(/grep -c \. \|\| true\)"/);
    for (const p of ["clang-18", "libssl-dev", "nodejs", "ca-certificates"]) expect(run).toContain(p);
    expect(run).toMatch(/for p in clang-18 libssl-dev nodejs ca-certificates; do/);
  });
  // core #1672 (3 runs): snapshot.ubuntu.com answered 503 past apt's own 8 retries and failed the
  // image. Every apt call that fetches from the snapshot runs in a bounded retry with backoff; the
  // install steps download first (retried; the cache keeps what already arrived), then install
  // from the cache. Still snapshot-only.
  it("every snapshot fetch runs in a bounded retry with backoff (download first, install from cache)", () => {
    const flat = recipe().replace(/\s*\\\n\s*/g, " ");
    const run = flat.slice(flat.indexOf("RUN set -eu;"), flat.indexOf("rm -rf /var/lib/apt/lists/*\n"));
    const def = run.match(/snapshot_fetch\(\) \{ [^}]*\}/);
    expect(def, "snapshot_fetch() is defined in the apt RUN").not.toBeNull();
    expect(run.indexOf("snapshot_fetch()")).toBeLessThan(run.search(/apt-get /));
    // Every network apt call (update, download-only) is wrapped; plain installs run from the cache.
    const calls = run.match(/(?:snapshot_fetch )?apt-get [^;]*;/g) ?? [];
    for (const c of calls) {
      if (/ update;$/.test(c) || /--download-only/.test(c)) expect(c, c).toMatch(/^snapshot_fetch apt-get /);
    }
    expect(calls.filter((c) => / update;$/.test(c))).toHaveLength(2);
    expect(calls.filter((c) => /--download-only/.test(c)).length).toBe(3);
    // Each install or upgrade: first a retried --download-only fetch, then the same step with
    // APT::Get::Download=false (from the cache only, so it cannot fetch outside the retry).
    for (const what of ['"ca-certificates=', "upgrade", "clang-18 lld-18 llvm-18"]) {
      const dl = calls.findIndex((c) => c.includes(what) && /--download-only/.test(c));
      const inst = calls.findIndex((c, i) => i > dl && c.includes(what) && /APT::Get::Download=false/.test(c));
      expect(dl, `${what}: retried download`).toBeGreaterThan(-1);
      expect(calls[dl], what).toMatch(/^snapshot_fetch /);
      expect(inst, `${what}: install from the cache after it`).toBeGreaterThan(dl);
    }
    // Every apt call that is not an update or a download installs from the cache only.
    for (const c of calls) if (!/ update;$/.test(c) && !/--download-only/.test(c)) expect(c, c).toMatch(/APT::Get::Download=false/);
    expect(run).not.toMatch(/archive\.ubuntu\.com|ports\.ubuntu\.com|http:\/\//);
  });
  it("snapshot_fetch retries a failing fetch a bounded number of times, then fails", () => {
    const flat = recipe().replace(/\s*\\\n\s*/g, " ");
    const def = flat.match(/snapshot_fetch\(\) \{ [^}]*\}/)[0];
    const sh = (script) => spawnSync("sh", ["-c", `set -eu; sleep() { echo "slept $1"; }; ${def}; ${script}`], { encoding: "utf8" });
    const flaky = sh('k=0; f() { k=$((k+1)); [ "$k" -ge 3 ]; }; snapshot_fetch f; echo "ok after $k"');
    expect(flaky.status).toBe(0);
    expect(flaky.stdout).toMatch(/slept 30\nslept 60\nok after 3/);
    const dead = sh("snapshot_fetch false; echo unreachable");
    expect(dead.status).not.toBe(0);
    expect(dead.stdout).not.toContain("unreachable");
    expect((dead.stdout.match(/slept/g) ?? []).length).toBe(4);
    expect(dead.stderr).toMatch(/snapshot fetch failed 5 times/);
  });
  it("retries the snapshot's transient 502/503s instead of failing the image (CI run 46409446469)", () => {
    const t = recipe();
    const conf = t.indexOf('Acquire::Retries "8";');
    const snap = t.indexOf("> /etc/apt/sources.list;");
    expect(conf).toBeGreaterThan(0);
    expect(conf).toBeLessThan(snap);
    expect(t).toMatch(/> \/etc\/apt\/apt\.conf\.d\/80-retries;/);
  });
  it("one pinned clang for all C and C++ (CC, CXX, AR, RANLIB)", () => {
    expect(recipe()).toMatch(/ENV CC=clang-18 CXX=clang\+\+-18 AR=llvm-ar-18 RANLIB=llvm-ranlib-18/);
    expect(recipe()).toContain("clang-18 lld-18 llvm-18 libclang-18-dev");
  });
  // CI run 46411268592: the image has no gcc (clang-18's Recommends are not installed), so rustc's
  // default linker `cc` was missing and every build script failed "linker `cc` not found". Rust
  // links with the same pinned clang, set per target triple, and the image proves it links.
  it("rust links with the pinned clang, not a host `cc` (CI run 46411268592)", () => {
    const t = recipe();
    expect(t).toMatch(/CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang-18/);
    expect(t).toMatch(/CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=clang-18/);
    expect(t).toMatch(/rustc -C linker=clang-18 [^;]*-o \/tmp\/link-smoke/);
  });
  it("rustup-init by version and sha256 per arch, and the release toolchain", () => {
    const t = recipe();
    expect(t).toMatch(/^ARG RUSTUP_SHA256_X86_64=[0-9a-f]{64}$/m);
    expect(t).toMatch(/^ARG RUSTUP_SHA256_AARCH64=[0-9a-f]{64}$/m);
    expect(t).toContain('sha256sum -c -');
    const pins = JSON.parse(fs.readFileSync(path.join(repo, "release", "components.json"), "utf8"));
    expect(/^ARG RUST_TOOLCHAIN=(.+)$/m.exec(t)[1]).toBe(pins.toolchain.rust);
  });
  it("installs the node's pinned compiler alongside the default in both reproduction jobs", () => {
    const pins = JSON.parse(fs.readFileSync(path.join(repo, "release", "components.json"), "utf8"));
    const tc = pins.components.find(c => c.id === "citrate-node").build.toolchain;
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/lq-repro.yml"), "utf8");
    expect(tc).toBe("1.101.0");
    expect(/^ARG RUST_NODE_TOOLCHAIN=(.+)$/m.exec(recipe())[1]).toBe("1.101.0");
    expect(recipe()).toContain('rustup toolchain install "${RUST_NODE_TOOLCHAIN}"');
    expect(wf).toContain("test -f scripts/ci/native-toolchains.mjs ||");
    expect(wf).toContain("test -x scripts/native-cc/citrate-cc ||");
    expect(wf).toContain('node scripts/ci/native-toolchains.mjs "$TARGET" "$COMPONENT"');
    expect(wf).not.toContain("STRICT_IN");
    expect(wf).toContain("node scripts/ci/lq/node-comparison.mjs all.txt");
    expect(wf).toContain("extra=(--strict)");
    expect(wf).toContain('extra+=(--base-expect base/repro-expect.json)');
    expect(wf).toContain('component: [citrate-node,');
    expect(wf).toContain('TARGET: x86_64-unknown-linux-gnu');
  });
});

function tree(files) {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "lq-rc-"));
  for (const [rel, body] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(d, rel)), { recursive: true });
    fs.writeFileSync(path.join(d, rel), body);
  }
  return d;
}

describe("the workflow builds that recipe", () => {
  it("docker build names the Containerfile (docker looks for a Dockerfile by default; R1 @51597d2e)", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-repro-container.yml"), "utf8");
    expect(wf).toContain("docker build -t citrate-lq-build:pinned -f scripts/ci/lq/container/Containerfile scripts/ci/lq/container");
  });
  // CI run 46479828296 (@211985cd): since #1390 a reproducible build on the host's own triple runs
  // without --target (scripts/build-component.sh), so cargo writes target/release/citrate; the
  // record step read target/x86_64-unknown-linux-gnu/release/citrate and died on ENOENT, leaving
  // the judge no records.
  it("records the node binary where a host-triple reproducible build puts it (target/release; CI run 46479828296)", () => {
    const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "lq-repro-container.yml"), "utf8");
    const bc = fs.readFileSync(path.join(repo, "scripts", "build-component.sh"), "utf8");
    expect(bc).toContain('BUILT="$W/target${TDIR:+/$TDIR}/release/${CARGO_BIN}${EXT}"');
    expect(wf).toContain('n="$t/release/citrate"');
    expect(wf).toContain('--node "$n"');
    expect(wf).not.toContain('--node "$t/x86_64-unknown-linux-gnu/release/citrate"');
  });
});

describe("clibs: the C/C++ outputs of a cargo target dir", () => {
  it("collects old and split Cargo build outputs together without counting metadata", () => {
    const crypto = "release/build/openssl-sys/95750bbf66ddeefe/out/openssl-build/install/lib/libcrypto.a";
    const object = "x86_64-unknown-linux-gnu/release/build/librocksdb-sys/ee78d1871a245de2/out/db.o";
    const legacy = "release/build/blst-1a2b/out/libblst.a";
    const d = tree({
      [crypto]: "crypto", [object]: "db", [legacy]: "blst",
      "release/build/librocksdb-sys/ee78d1871a245de2/run/out/skip.o": "metadata",
      "release/build/librocksdb-sys/ee78d1871a245de2/fingerprint/skip.o": "metadata",
      "release/build/librocksdb-sys/ee78d1871a245de2/out/libfoo.rlib": "rust",
      "release/build/librocksdb-sys/not-a-unit/out/skip.a": "metadata",
      "release/build/librocksdb-sys/ee78d1871a245de2/output/skip.a": "log",
      "release/deps/build/shadow/ee78d1871a245de2/out/skip.a": "nested metadata",
      "release/build/librocksdb-sys/ee78d1871a245de2/run/build/shadow/95750bbf66ddeefe/out/skip.o": "nested run",
      "release/deps/skip.o": "rust",
    });
    try {
      expect(C.clibs(d).map(x => x.path)).toEqual([legacy, crypto, object]);
    } finally {
      fs.rmSync(d, { recursive: true });
    }
  });

  it("detects changed and missing split-layout objects even when the final node matches", () => {
    const p = "release/build/librocksdb-sys/ee78d1871a245de2/out/librocksdb.a";
    const d = tree({ [p]: "a" });
    try {
      const collect = who => ({ who, node: "1".repeat(64), clibs: C.clibs(d) });
      const others = ["h1/a", "h1/b", "h2/a"].map(collect);
      const check = () => C.judge([...others, collect("h2/b")], { strict: true });
      expect(check().ok).toBe(true);
      fs.writeFileSync(path.join(d, p), "b");
      expect(check()).toMatchObject({ ok: false, node: "same", differs: [{ path: p }] });
      fs.unlinkSync(path.join(d, p));
      expect(check()).toMatchObject({ ok: false, differs: [{ path: p }] });
    } finally {
      fs.rmSync(d, { recursive: true });
    }
  });

  it("lists every .a and .o a build script wrote (build/<crate>/out/**), with its sha256, sorted", () => {
    const d = tree({
      "x86_64-unknown-linux-gnu/release/build/blst-1a2b/out/libblst.a": "blst",
      "x86_64-unknown-linux-gnu/release/build/openssl-sys-9f/out/openssl-build/install/lib/libcrypto.a": "crypto",
      "x86_64-unknown-linux-gnu/release/build/libz-sys-77/out/lib/zutil.o": "z",
      "x86_64-unknown-linux-gnu/release/build/blst-1a2b/output": "log, not an artifact",
      "x86_64-unknown-linux-gnu/release/deps/libfoo.rlib": "rust, not C",
    });
    const l = C.clibs(d);
    expect(l.map((x) => x.path)).toEqual([
      "x86_64-unknown-linux-gnu/release/build/blst-1a2b/out/libblst.a",
      "x86_64-unknown-linux-gnu/release/build/libz-sys-77/out/lib/zutil.o",
      "x86_64-unknown-linux-gnu/release/build/openssl-sys-9f/out/openssl-build/install/lib/libcrypto.a",
    ]);
    expect(l[0].sha256).toMatch(/^[0-9a-f]{64}$/);
  });
});

const rec = (who, libs, node) => ({
  who, node: (node === "n1" ? "1" : "2").repeat(64),
  clibs: Object.entries(libs).map(([p, s]) => ({ path: p, sha256: s.repeat(32) })),
});

describe("judge: two roots on each of two hosts", () => {
  const same = { "b/blst/out/libblst.a": "aa", "b/openssl/out/libcrypto.a": "bb" };
  it("refuses one host, a missing root, and duplicate records even when hashes match", () => {
    expect(C.judge([rec("h1/a", same, "n1"), rec("h1/b", same, "n1")]).ok).toBe(false);
    expect(C.judge([rec("h1/a", same, "n1"), rec("h1/b", same, "n1"), rec("h2/a", same, "n1")]).ok).toBe(false);
    expect(C.judge([rec("h1/a", same, "n1"), rec("h1/a", same, "n1"), rec("h2/a", same, "n1"), rec("h2/b", same, "n1")]).ok).toBe(false);
  });
  it("passes when every C output is identical in every root on every host", () => {
    const r = C.judge([rec("h1/a", same, "n1"), rec("h1/b", same, "n1"), rec("h2/a", same, "n1"), rec("h2/b", same, "n1")]);
    expect(r.ok).toBe(true);
    expect(r.node).toBe("same");
  });
  it("fails and names the library when two hosts' compilers give different bytes (TOK1B #549, libblst.a)", () => {
    const other = { ...same, "b/blst/out/libblst.a": "cc" };
    const r = C.judge([rec("h1/a", same, "n1"), rec("h1/b", same, "n1"), rec("h2/a", other, "n2"), rec("h2/b", other, "n2")]);
    expect(r.ok).toBe(false);
    expect(r.differs.map((x) => x.path)).toEqual(["b/blst/out/libblst.a"]);
    expect(C.render(r)).toMatch(/libblst\.a .*h1\/a=aa.*h2\/a=cc/);
  });
  it("fails when a C output exists in one root and not another", () => {
    const fewer = { "b/blst/out/libblst.a": "aa" };
    const r = C.judge([rec("h1/a", same, "n1"), rec("h1/b", fewer, "n1")]);
    expect(r.ok).toBe(false);
    expect(r.differs[0]).toMatchObject({ path: "b/openssl/out/libcrypto.a" });
  });
  // Preserve the historical regression name. The old exception is retired.
  it("reports the node binary separately: a differing binary is the dated exception unless --strict", () => {
    const records = [rec("h1/a", same, "n1"), rec("h1/b", same, "n1"), rec("h2/a", same, "n2"), rec("h2/b", same, "n2")];
    const r = C.judge(records);
    expect(r.ok).toBe(false);
    expect(r.node).toBe("differs");
    expect(C.render(r)).not.toContain("dated exception");
    expect(C.judge(records, { strict: false }).ok).toBe(false);
    expect(C.judge(records, { strict: true }).ok).toBe(false);
  });
  it("rejects different binaries when the workflow requires strict comparison", () => {
    const roots = ["h1/a", "h1/b", "h2/a", "h2/b"];
    expect(C.judge(roots.map(who => rec(who, same, "n1")), { strict: true }).ok).toBe(true);
    for (const changed of roots) {
      const records = roots.map(who => rec(who, same, who === changed ? "n2" : "n1"));
      const result = C.judge(records, { strict: true });
      expect(result).toMatchObject({ ok: false, node: "differs", differs: [], errors: [] });
      expect(C.render(result)).toContain("node binary: differs\nFAIL");
    }
  });
  it("rejects different binaries by default and with either legacy strict setting", () => {
    const roots = ["h1/a", "h1/b", "h2/a", "h2/b"];
    for (const changed of roots) {
      const records = roots.map(who => rec(who, same, who === changed ? "n2" : "n1"));
      for (const options of [undefined, { strict: false }, { strict: true }]) {
        expect(C.judge(records, options)).toMatchObject({ ok: false, node: "differs", differs: [], errors: [] });
      }
    }
  });
  it("refuses a differing node on the command line even without the strict flag", () => {
    const dir = tree({});
    try {
      const files = ["h1/a", "h1/b", "h2/a", "h2/b"].map((who, i) => {
        const file = path.join(dir, String(i) + ".json");
        fs.writeFileSync(file, JSON.stringify(rec(who, same, i === 2 ? "n2" : "n1")));
        return file;
      });
      for (const flags of [[], ["--strict"]]) {
        const args = [path.join(here, "repro-container.mjs"), "judge", ...flags, ...files];
        const result = spawnSync(process.execPath, args, { encoding: "utf8" });
        expect(result.status).toBe(1);
        expect(result.stdout).toContain("node binary: differs\nFAIL");
      }
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
  it("requires strict cross-host comparison for PR and manual runs", () => {
    const wf = fs.readFileSync(path.join(repo, ".github/workflows/lq-repro-container.yml"), "utf8");
    expect(wf).toContain("node scripts/ci/lq/node-comparison.mjs");
    expect(wf).toContain("repro-container.mjs judge --strict results/*/record-*.json");
    expect(wf).not.toContain("STRICT_IN");
  });
  it.each(["missing node", "invalid node", "duplicate", "missing digest", "missing C list"])("refuses four identical malformed records: %s", fault => {
    const records = ["h1/a", "h1/b", "h2/a", "h2/b"].map(who => rec(who, same, "n1"));
    for (const r of records) {
      if (fault === "missing node") delete r.node;
      if (fault === "invalid node") r.node = "not-a-sha256";
      if (fault === "duplicate") r.clibs.push(r.clibs[0]);
      if (fault === "missing digest") delete r.clibs[0].sha256;
      if (fault === "missing C list") delete r.clibs;
    }
    const r = C.judge(records);
    expect(r.ok).toBe(false);
    expect(r.node).toBe("unverified");
  });
  it("refuses fewer than two records, or no C outputs at all (nothing judged is not a pass)", () => {
    expect(C.judge([rec("h1/a", same, "n1")]).ok).toBe(false);
    expect(C.judge([rec("h1/a", {}, "n1"), rec("h1/b", {}, "n1")]).ok).toBe(false);
  });
  it("rejects four empty inventories even for identical node binaries (run 53139195839)", () => {
    const rows = ["h1/a", "h1/b", "h2/a", "h2/b"].map(who => rec(who, {}, "n1"));
    const result = C.judge(rows, { strict: true });
    expect(result.ok).toBe(false);
    expect(result.errors).toContain("no C outputs in any record: nothing was judged");
  });
});
