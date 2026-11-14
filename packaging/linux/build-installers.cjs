"use strict";
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const {execFileSync, spawnSync} = require("node:child_process");

if (process.platform !== "linux") {
  console.error("Build Linux installers on a glibc-based Linux machine or with the supplied Containerfile.");
  process.exit(1);
}
const appRoot = path.resolve(__dirname, "../..");
const linux = JSON.parse(fs.readFileSync(path.join(appRoot, "src-tauri/tauri.linux.conf.json"), "utf8"));
// Declare a conservative libc floor matching the builder. This prevents a
// package built on a new workstation from silently installing on an old OS.
const glibc = execFileSync("getconf", ["GNU_LIBC_VERSION"], {encoding: "utf8"}).trim();
const match = /^glibc (\d+\.\d+)$/.exec(glibc);
if (!match) throw new Error(`Unsupported libc: ${glibc}. Use the Debian 12 Containerfile.`);
const version = match[1];
const deb = [...(linux.bundle.linux.deb?.depends || []), `libc6 (>= ${version})`];
const rpm = [...(linux.bundle.linux.rpm?.depends || []), `glibc >= ${version}`];
const temporary = fs.mkdtempSync(path.join(os.tmpdir(), "library-linux-package-"));
try {
  const config = path.join(temporary, "libc.json");
  fs.writeFileSync(config, JSON.stringify({bundle: {linux: {deb: {depends: deb}, rpm: {depends: rpm}}}}));
  const args = process.argv.slice(2);
  const targetIndex = args.indexOf("--target");
  const target = targetIndex >= 0 ? args[targetIndex + 1] : process.arch;
  console.log(`Building ${target} installers with glibc >= ${version}`);
  const result = spawnSync(process.execPath, [
    path.join(appRoot, "node_modules/@tauri-apps/cli/tauri.js"),
    "build", "--features", "desktop", "--bundles", "deb,rpm", "--config", config,
    ...args,
  ], {cwd: appRoot, stdio: "inherit"});
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
} finally {
  fs.rmSync(temporary, {recursive: true, force: true});
}
