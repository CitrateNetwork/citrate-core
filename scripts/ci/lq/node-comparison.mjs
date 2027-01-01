// Select the additional strict check before recording the component pin.
// A missing, unexpected or mixed release tuple must fail closed.
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { readResults } from "./repro.mjs";

const components = ["citrate-node", "node-agent", "mem-mcp", "comms-member-daemon", "cluster-daemon", "hermes-sidecar"];

export function comparison(manifest, cut, results) {
  if (results !== undefined) {
    const ids = Object.keys(readResults(results));
    if (ids.length !== components.length || !components.every(c => ids.includes(c))) {
      throw Error("expected all six component records");
    }
  }
  const nodes = manifest.components.filter(c => c.id === "citrate-node");
  if (nodes.length !== 1) throw Error("expected exactly one node");
  const { source, build } = nodes[0];
  if (source.repo !== "CitrateNetwork/citrate-chain" || source.target_revs ||
      cut.chainRev !== source.rev || build.kind !== "cargo" || build.reproducible !== true ||
      build.strip !== false || build.script !== "scripts/build-sidecar.sh" ||
      manifest.toolchain.rust !== "1.96.0") throw Error("inconsistent node build inputs");
  if (source.rev === "9a95422aded99bf86ad360a1f0a791e029313130" && build.toolchain === "1.101.0") return "strict";
  if (source.rev === "bcffc3854fae10b282088898933dc57961a3b53d" && !Object.hasOwn(build, "toolchain")) return "current";
  throw Error("unreviewed node and compiler combination");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const read = file => JSON.parse(fs.readFileSync(file, "utf8"));
  const expect = read("scripts/ci/lq/repro-expect.json");
  if (Object.keys(expect.exceptions ?? {}).length) throw Error("node comparison permits no exceptions");
  const results = process.argv[2] === undefined ? undefined : fs.readFileSync(process.argv[2], "utf8");
  console.log(comparison(read("release/components.json"), read("release/network-cut.json"), results));
}
