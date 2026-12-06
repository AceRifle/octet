// Builds the Octet app for Android, page included, in one go:
//
//   npm run build:debug     the debug file for the emulator (x86_64)
//   npm run build:release   the file for phones (64-bit ARM only, unsigned)
//
// 1. The page is built in apps/desktop (the same page as the Windows app's).
// 2. The version is read from the workspace's Cargo.toml and handed to
//    Tauri on every build: without it the file says 1.0, or whatever an
//    earlier build left in gen/android/app/tauri.properties. (For trying an
//    update in the virtual phone, OCTET_APP_VERSION builds a debug file as
//    another version: one lower, then one higher. A release build refuses
//    it and stops before anything is built: a release is always the
//    workspace's version, the one its signature names.)
// 3. `tauri android build --apk` for the one target.
//
// What it needs is read from the environment and never set anywhere else:
// ANDROID_HOME (or ANDROID_SDK_ROOT), NDK_HOME, and a JDK 17 or newer
// (JAVA_HOME, or `java` on the PATH).
//
// A debug build made with OCTET_UPDATE_PUBLIC_KEY in the environment trusts
// that key for updates instead of Octet's own (a scratch key, for trials);
// a release build ignores it (src-tauri/src/update.rs).

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const mobile = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(mobile, "..", "..");
const desktop = join(root, "apps", "desktop");

const KINDS = {
  debug: { target: "x86_64", args: ["--debug"], out: ["universal", "debug", "app-universal-debug.apk"] },
  release: {
    target: "aarch64",
    args: [],
    out: ["universal", "release", "app-universal-release-unsigned.apk"],
  },
};

function fail(lines) {
  console.error(["", ...lines, ""].join("\n"));
  process.exit(1);
}

const kind = KINDS[process.argv[2]];
if (kind === undefined) fail([`Say which build: debug or release (not "${process.argv[2] ?? ""}").`]);
if (process.argv[2] === "release" && (process.env.OCTET_APP_VERSION ?? "").trim() !== "")
  fail(["A release is always built as the version in Cargo.toml: remove OCTET_APP_VERSION (it is only for debug builds)."]);

/** The workspace's version, from `[workspace.package]` in Cargo.toml. */
function workspaceVersion(text) {
  let inPackage = false;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith("[")) inPackage = line === "[workspace.package]";
    else if (inPackage) {
      const found = /^version\s*=\s*"([^"]+)"/.exec(line);
      if (found) return found[1];
    }
  }
  return null;
}

// ───────────── what is missing, said plainly ─────────────

const missing = [];
const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
if (!sdk) missing.push("ANDROID_HOME: the Android SDK folder (for example %LOCALAPPDATA%\\Android\\Sdk).");
else if (!existsSync(sdk)) missing.push(`ANDROID_HOME points to ${sdk}, which does not exist.`);
const ndk = process.env.NDK_HOME;
if (!ndk) missing.push("NDK_HOME: the Android NDK folder (for example <SDK>\\ndk\\29.0.14206865).");
else if (!existsSync(ndk)) missing.push(`NDK_HOME points to ${ndk}, which does not exist.`);
const java = process.env.JAVA_HOME
  ? join(process.env.JAVA_HOME, "bin", process.platform === "win32" ? "java.exe" : "java")
  : "java";
if (spawnSync(java, ["-version"], { stdio: "ignore" }).status !== 0)
  missing.push("A JDK (17 or newer): set JAVA_HOME, or put java on the PATH.");
if (!existsSync(join(mobile, "node_modules", "@tauri-apps", "cli")))
  missing.push("The Tauri command line: run `npm install` in apps/mobile.");
if (!existsSync(join(desktop, "node_modules")))
  missing.push("The page's packages: run `npm install` in apps/desktop.");
if (missing.length > 0) fail(["The Android app cannot be built yet. Missing:", ...missing.map((what) => `  - ${what}`)]);

const asked = (process.env.OCTET_APP_VERSION ?? "").trim();
if (asked !== "" && !/^\d+\.\d+\.\d+$/.test(asked)) fail([`OCTET_APP_VERSION must look like 1.2.3 (not "${asked}").`]);
const version = asked !== "" ? asked : workspaceVersion(readFileSync(join(root, "Cargo.toml"), "utf8"));
if (version === null) fail(["No version under [workspace.package] in Cargo.toml."]);
if (asked !== "") console.log(`(Built as version ${asked}, from OCTET_APP_VERSION: for trials only.)`);

/** `shell`: only for npm, which is a script on Windows; its arguments are fixed words. */
function run(what, command, args, cwd, shell = false) {
  console.log(`\n> ${what}`);
  const done = shell
    ? spawnSync([command, ...args].join(" "), { cwd, stdio: "inherit", shell })
    : spawnSync(command, args, { cwd, stdio: "inherit" });
  if (done.status !== 0) fail([`${what} failed (exit ${done.status ?? done.signal}).`]);
}

// ───────────── the page, then the app ─────────────

run("The page (apps/desktop)", "npm", ["run", "build"], desktop, process.platform === "win32");
const tauri = join(mobile, "node_modules", "@tauri-apps", "cli", "tauri.js");
run(
  `Octet ${version} for Android (${process.argv[2]}, ${kind.target})`,
  process.execPath,
  [tauri, "android", "build", "--apk", "--target", kind.target, ...kind.args, "--config", JSON.stringify({ version })],
  mobile,
);

const apk = join(mobile, "src-tauri", "gen", "android", "app", "build", "outputs", "apk", ...kind.out);
console.log(`\nOctet ${version}: ${apk}`);
