// Builds the Octet app for iOS without an Apple Developer account, page
// included: for the iOS Simulator, or as an unsigned file for iPhones.
//
//   npm run build:ios:sim    the app for the simulator on a Mac
//   npm run build:ios:ipa    Octet-unsigned.ipa, for iPhones and iPads
//
// An iPhone runs no unsigned app: whoever installs the .ipa signs it on
// the way, with a tool such as Sideloadly or AltStore and their own Apple ID.
//
// 1. Builds the shared frontend in apps/desktop.
// 2. Initializes the Xcode project (`src-tauri/gen/apple`) if it does not exist
//    yet, using Tauri CLI (`tauri ios init --skip-targets-install --ci`).
// 3. Ensures iOS camera and microphone usage descriptions are present in
//    Info.plist so QR pairing and voice dictation work cleanly.
// 4. Runs `tauri ios build` with code signing switched off (no Development
//    Team needed).
// 5. For the .ipa: packs the app the build made the way an .ipa is laid out
//    (a zip with the app in a folder `Payload`).

import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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

// 4. Build with code signing switched off.
// Xcode's Rust build phase talks to the Tauri CLI while it runs, so the build
// must go through `tauri ios build` (calling `xcodebuild` directly fails).
// Code signing is switched off through an xcconfig file that `xcodebuild`
// reads from XCODE_XCCONFIG_FILE.
const built = join(genApple, "build");
const unsigned = join(genApple, "unsigned.xcconfig");
writeFileSync(
  unsigned,
  ["CODE_SIGNING_ALLOWED = NO", "CODE_SIGNING_REQUIRED = NO", "CODE_SIGN_IDENTITY =", ""].join("\n"),
  "utf8",
);
const env = { ...process.env, XCODE_XCCONFIG_FILE: unsigned };
const config = ["--ci", "--config", JSON.stringify({ version })];

const mode = process.argv[2] ?? "sim";
if (mode === "sim") {
  const simTarget = process.arch === "arm64" ? "aarch64-sim" : "x86_64";
  run(
    `Octet ${version} for iOS Simulator (${simTarget})`,
    process.execPath,
    [tauri, "ios", "build", "--debug", "--target", simTarget, ...config],
    mobile,
    env,
  );
  console.log(`\nOctet ${version} iOS simulator build finished in ${built}.`);
} else if (mode === "ipa") {
  // Every .app below a folder, the folders it is in included.
  const apps = (dir) =>
    readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
      if (!entry.isDirectory()) return [];
      const full = join(dir, entry.name);
      return entry.name.endsWith(".app") ? [full] : apps(full);
    });
  // What an earlier build left is not taken for this one's.
  rmSync(built, { recursive: true, force: true });
  // For an iPhone, Xcode asks for an Apple account and a profile unless the
  // project itself says that nothing is signed: its signing settings are
  // taken out, and "not signed" is put into every set of build settings.
  const xcodeproj = readdirSync(genApple).find((name) => name.endsWith(".xcodeproj"));
  if (!xcodeproj) fail([`No .xcodeproj found inside ${genApple}.`]);
  const pbxproj = join(genApple, xcodeproj, "project.pbxproj");
  const signing =
    /^[ \t]*"?(CODE_SIGNING_ALLOWED|CODE_SIGNING_REQUIRED|CODE_SIGN_IDENTITY|CODE_SIGN_ENTITLEMENTS|CODE_SIGN_STYLE|DEVELOPMENT_TEAM|PROVISIONING_PROFILE_SPECIFIER)(\[[^\]]*\])?"? = .*;\n/gm;
  const notSigned =
    '\t\t\t\tCODE_SIGNING_ALLOWED = NO;\n\t\t\t\tCODE_SIGNING_REQUIRED = NO;\n\t\t\t\tCODE_SIGN_IDENTITY = "";\n';
  const project = readFileSync(pbxproj, "utf8")
    .replace(signing, "")
    .replace(/buildSettings = \{\n/g, (line) => line + notSigned);
  if (!project.includes(notSigned)) fail([`No build settings found in ${pbxproj}.`]);
  writeFileSync(pbxproj, project, "utf8");
  // Tauri builds the app, archives it, and then asks Xcode to export a
  // signed .ipa, which cannot work without a signature. So its last step
  // may fail: what counts is the app in the archive it made before that.
  console.log(`\n> Octet ${version} for iPhones (unsigned)`);
  const done = spawnSync(process.execPath, [tauri, "ios", "build", "--target", "aarch64", ...config], {
    cwd: mobile,
    stdio: "inherit",
    env,
  });
  const found = existsSync(built) ? apps(built) : [];
  const app = found.find((path) => path.includes(".xcarchive")) ?? found.find((path) => !/simulator/i.test(path));
  if (!app) {
    fail([`The build made no app for iPhones (tauri ios build: exit ${done.status ?? done.signal}).`]);
  }
  if (done.status !== 0) {
    console.log(`\n(tauri ios build ended with ${done.status ?? done.signal} after it made the app: used as it is.)`);
  }
  // 5. An .ipa is a zip with the app in a folder `Payload`.
  const staging = join(built, "ipa");
  rmSync(staging, { recursive: true, force: true });
  mkdirSync(join(staging, "Payload"), { recursive: true });
  cpSync(app, join(staging, "Payload", "Octet.app"), { recursive: true, verbatimSymlinks: true });
  const ipa = join(built, "Octet-unsigned.ipa");
  rmSync(ipa, { force: true });
  run("Octet-unsigned.ipa", "zip", ["-qry", ipa, "Payload"], staging);
  console.log(`\nOctet ${version} for iPhones, unsigned: ${ipa} (from ${app}).`);
} else {
  fail([`Unknown kind of build: ${mode}. Use sim or ipa.`]);
}