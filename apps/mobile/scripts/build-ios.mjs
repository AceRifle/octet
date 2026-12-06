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
// 4. Invokes `xcodebuild` directly for `generic/platform=iOS Simulator` with
//    code signing disabled (bypassing `tauri ios build`'s Development Team
//    requirement while still running Tauri's Rust build phase).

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

// 4. Locate the generated .xcodeproj and its iOS scheme.
const projectEntry = readdirSync(genApple).find((name) => name.endsWith(".xcodeproj"));
if (!projectEntry) fail([`No .xcodeproj found inside ${genApple}.`]);
const projectPath = join(genApple, projectEntry);

const listOut = spawnSync("xcodebuild", ["-list", "-json", "-project", projectPath], {
  cwd: genApple,
  encoding: "utf8",
});
if (listOut.status !== 0) fail([`xcodebuild -list failed:\n${listOut.stderr}`]);
const schemes = JSON.parse(listOut.stdout)?.project?.schemes ?? [];
const scheme = schemes.find((name) => /_iOS$/i.test(name)) ?? schemes[0];
if (!scheme) fail([`No Xcode scheme found in ${projectPath}.`]);

// 5. Build the unsigned iOS Simulator .app bundle for the host simulator arch.
const derivedData = join(genApple, "build");
const simArch = process.arch === "arm64" ? "arm64" : "x86_64";
run(
  `Octet ${version} for iOS Simulator (${scheme}, ${simArch})`,
  "xcodebuild",
  [
    "build",
    "-project",
    projectPath,
    "-scheme",
    scheme,
    "-destination",
    "generic/platform=iOS Simulator",
    "-configuration",
    "Debug",
    "-derivedDataPath",
    derivedData,
    `ARCHS=${simArch}`,
    "ONLY_ACTIVE_ARCH=YES",
    "CODE_SIGNING_ALLOWED=NO",
    "CODE_SIGNING_REQUIRED=NO",
    "CODE_SIGN_IDENTITY=",
    "DEVELOPMENT_TEAM=",
  ],
  genApple,
);

console.log(`\nOctet ${version} iOS simulator build finished in ${derivedData}.`);
