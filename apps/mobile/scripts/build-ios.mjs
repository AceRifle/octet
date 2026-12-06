// Builds the Octet app for iOS Simulator (unsigned, no Apple Developer account
// required), page included:
//
//   npm run build:ios:sim
//
// 1. Builds the shared frontend in apps/desktop.
// 2. Initializes the Xcode project (`src-tauri/gen/apple`) if it does not exist
//    yet, using Tauri CLI (`tauri ios init --skip-targets-install --ci`).
// 3. Ensures iOS camera and microphone usage descriptions are present in
//    Info.plist so QR pairing and voice dictation work cleanly.
// 4. Runs `tauri ios build` for the simulator with code signing switched
//    off (no Development Team needed).

import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const mobile = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(mobile, "..", "..");
const desktop = join(root, "apps", "desktop");
const genApple = join(mobile, "src-tauri", "gen", "apple");

function fail(lines) {
  console.error(["", ...lines, ""].join("\n"));
  process.exit(1);
}

if (process.platform !== "darwin") {
  fail(["Building the iOS app requires macOS with Xcode installed."]);
}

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

const version = workspaceVersion(readFileSync(join(root, "Cargo.toml"), "utf8"));
if (version === null) fail(["No version under [workspace.package] in Cargo.toml."]);

function run(what, command, args, cwd, env = process.env) {
  console.log(`\n> ${what}`);
  const done = spawnSync(command, args, { cwd, stdio: "inherit", env });
  if (done.status !== 0) fail([`${what} failed (exit ${done.status ?? done.signal}).`]);
}

const tauri = join(mobile, "node_modules", "@tauri-apps", "cli", "tauri.js");
if (!existsSync(tauri)) fail(["The Tauri CLI is missing: run `npm install` in apps/mobile."]);
if (!existsSync(join(desktop, "node_modules"))) fail(["The page's packages are missing: run `npm install` in apps/desktop."]);

// 1. Build the shared UI.
run("The page (apps/desktop)", "npm", ["run", "build"], desktop);

// 2. Generate Xcode project if missing.
// `tauri ios init --ci` expects a development team string to emit the Xcode
// project; for unsigned simulator builds, supply a placeholder when none is
// set in the environment and disable signing in `xcodebuild` below.
if (!existsSync(genApple)) {
  const initEnv = {
    ...process.env,
    APPLE_DEVELOPMENT_TEAM: process.env.APPLE_DEVELOPMENT_TEAM || "0000000000",
  };
  run(
    "Initialize iOS Xcode project",
    process.execPath,
    [tauri, "ios", "init", "--skip-targets-install", "--ci", "--config", JSON.stringify({ version })],
    mobile,
    initEnv,
  );
}

// 3. Ensure Info.plist carries camera & microphone permissions for QR pairing and voice dictation.
function patchInfoPlist(dir) {
  const entries = readdirSync(dir, { withFileTypes: true });
  for (const entry of entries) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      patchInfoPlist(full);
    } else if (entry.name === "Info.plist") {
      let text = readFileSync(full, "utf8");
      const additions = [
        ["NSCameraUsageDescription", "Octet uses the camera to scan your Octet Connect pairing QR code."],
        ["NSMicrophoneUsageDescription", "Octet uses the microphone when you dictate a message."],
      ];
      let changed = false;
      for (const [key, value] of additions) {
        if (!text.includes(`<key>${key}</key>`)) {
          text = text.replace(
            /<\/dict>\s*<\/plist>/,
            `\t<key>${key}</key>\n\t<string>${value}</string>\n</dict>\n</plist>`,
          );
          changed = true;
        }
      }
      if (changed) {
        writeFileSync(full, text, "utf8");
        console.log(`Updated iOS permissions in ${full}`);
      }
    }
  }
}
if (existsSync(genApple)) patchInfoPlist(genApple);

// 4. Build the unsigned iOS Simulator .app bundle for the host simulator arch.
// Xcode's Rust build phase talks to the Tauri CLI while it runs, so the build
// must go through `tauri ios build` (calling `xcodebuild` directly fails).
// Code signing is switched off through an xcconfig file that `xcodebuild`
// reads from XCODE_XCCONFIG_FILE: a simulator app needs no signature.
const derivedData = join(genApple, "build");
const simTarget = process.arch === "arm64" ? "aarch64-sim" : "x86_64";
const unsigned = join(genApple, "unsigned.xcconfig");
writeFileSync(
  unsigned,
  ["CODE_SIGNING_ALLOWED = NO", "CODE_SIGNING_REQUIRED = NO", "CODE_SIGN_IDENTITY =", ""].join("\n"),
  "utf8",
);
run(
  `Octet ${version} for iOS Simulator (${simTarget})`,
  process.execPath,
  [tauri, "ios", "build", "--debug", "--target", simTarget, "--ci", "--config", JSON.stringify({ version })],
  mobile,
  { ...process.env, XCODE_XCCONFIG_FILE: unsigned },
);

console.log(`\nOctet ${version} iOS simulator build finished in ${derivedData}.`);
