#!/usr/bin/env node
"use strict";
const { spawnSync } = require("node:child_process");
const { install } = require("../install.js");

install()
  .then((bin) => {
    // Tells `marathon update` that npm put it here.
    const env = { ...process.env, MARATHON_VIA: "npm" };
    const r = spawnSync(bin, process.argv.slice(2), { stdio: "inherit", env });
    if (r.error) throw r.error;
    process.exit(r.status ?? 1);
  })
  .catch((e) => {
    console.error(`marathon: ${e.message}`);
    process.exit(1);
  });
