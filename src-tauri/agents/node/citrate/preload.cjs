"use strict";
// Citrate Core: drop the home's global module folders (see citrate-acp-host src/install.rs).
const Module = require("module");
const env = process.env;
const saved = { HOME: env.HOME, USERPROFILE: env.USERPROFILE, NODE_PATH: env.NODE_PATH };
delete env.HOME;
delete env.USERPROFILE;
delete env.NODE_PATH;
try {
  Module._initPaths();
} finally {
  for (const [k, v] of Object.entries(saved)) if (v !== undefined) env[k] = v;
}
