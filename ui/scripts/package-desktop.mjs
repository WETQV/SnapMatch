import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const bundles = { linux: "deb", win32: "nsis" };
const bundle = bundles[process.platform];
const flags = process.argv.slice(2);
if (!bundle || flags.some((flag) => flag !== "--debug")) {
  throw new Error("Run npm run package:desktop [-- --debug] on Linux or Windows.");
}

const root = fileURLToPath(new URL("../../", import.meta.url));
const app = join(root, "crates", "snapmatch-app");
const debug = flags.includes("--debug");
const profile = debug ? "debug" : "release";
const suffix = process.platform === "win32" ? ".exe" : "";
const cli = join(createRequire(import.meta.url).resolve("@tauri-apps/cli/package.json"), "..", "tauri.js");
const cargo = (args) => execFileSync("cargo", args, { cwd: root, encoding: "utf8" });
const host = execFileSync("rustc", ["-vV"], { cwd: root, encoding: "utf8" }).match(/^host: (.+)$/m)?.[1];
if (!host) throw new Error("rustc did not report a host triple.");

const metadata = JSON.parse(cargo(["metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"]));
const build = ["build", "--locked", "-p", "snapmatch-calc-mcp"];
if (!debug) build.push("--release");
execFileSync("cargo", build, { cwd: root, stdio: "inherit" });

const stage = mkdtempSync(join(app, ".package-"));
try {
  const sidecar = "snapmatch-calc-mcp";
  copyFileSync(
    join(metadata.target_directory, profile, sidecar + suffix),
    join(stage, sidecar + "-" + host + suffix),
  );
  const config = JSON.stringify({
    bundle: {
      active: true,
      externalBin: [relative(app, stage).replaceAll("\\", "/") + "/" + sidecar],
    },
  });
  execFileSync(process.execPath, [cli, "build", "--ci", "--bundles", bundle, "--config", config, ...flags, "--", "--locked"], {
    cwd: app,
    stdio: "inherit",
  });
} finally {
  rmSync(stage, { recursive: true, force: true });
}
