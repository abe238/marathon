// Downloads the prebuilt Marathon release that matches this package's version
// into vendor/, after checking its SHA-256. Runs on `npm install` and, if that
// was skipped, the first time `marathon` runs.
"use strict";
const { createHash } = require("node:crypto");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const { version } = require("./package.json");
const asset = "Marathon-macos-arm64.tar.gz";
const url = `https://github.com/abe238/marathon/releases/download/v${version}/${asset}`;
const vendor = path.join(__dirname, "vendor");
const binary = path.join(vendor, "Marathon.app", "Contents", "Helpers", "marathon");

async function get(u) {
  const res = await fetch(u, { redirect: "follow" });
  if (!res.ok) throw new Error(`${res.status} ${res.statusText} for ${u}`);
  return Buffer.from(await res.arrayBuffer());
}

async function install() {
  if (fs.existsSync(binary)) return binary;
  if (process.platform !== "darwin" || process.arch !== "arm64") {
    throw new Error("Marathon needs an Apple Silicon Mac.");
  }
  const [tgz, sum] = await Promise.all([get(url), get(`${url}.sha256`)]);
  const want = sum.toString().trim().split(/\s+/)[0];
  const got = createHash("sha256").update(tgz).digest("hex");
  if (want !== got) throw new Error(`checksum mismatch (expected ${want}, got ${got})`);
  fs.rmSync(vendor, { recursive: true, force: true });
  fs.mkdirSync(vendor, { recursive: true });
  const file = path.join(vendor, asset);
  fs.writeFileSync(file, tgz);
  execFileSync("tar", ["-xzf", file, "-C", vendor]);
  fs.rmSync(file);
  return binary;
}

module.exports = { install, binary };

if (require.main === module) {
  install().catch((e) => {
    console.error(`marathon-mac: ${e.message}`);
    process.exit(1);
  });
}
