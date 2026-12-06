// Signs the Octet app for Android with the app's key: what the release job
// runs, and what can be tried on a computer with a scratch key.
//
//   node scripts/sign.mjs [unsigned.apk] [Octet.apk]
//
// 1. zipalign: every file on a 4-byte boundary, native libraries on 16 KB
//    pages (phones with 16 KB pages need that).
// 2. apksigner sign with the keystore (APK signature schemes v2 and v3).
// 3. apksigner verify: the signed file is checked before it is called done.
//
// By default it takes the file `npm run build:release` makes and writes
// dist/Octet.apk here. What it needs comes from the environment, and no
// secret is ever on a command line or in the output (apksigner reads the
// passwords from the environment itself, `env:`):
//
//   ANDROID_HOME (or ANDROID_SDK_ROOT)  the Android SDK, with build-tools
//   ANDROID_BUILD_TOOLS                 which build-tools (default: the newest there)
//   JAVA_HOME                           a JDK (or `java` on the PATH)
//   ANDROID_KEYSTORE                    the keystore file
//   ANDROID_KEYSTORE_PASSWORD           its password
//   ANDROID_KEY_ALIAS                   the key's alias in it
//   ANDROID_KEY_PASSWORD                the key's password

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const mobile = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const windows = process.platform === "win32";

function fail(lines) {
  console.error(["", ...lines, ""].join("\n"));
  process.exit(1);
}

// (An empty word is the default too: the release job names only where it goes.)
const input = resolve(
  process.argv[2] ||
    join(mobile, "src-tauri", "gen", "android", "app", "build", "outputs", "apk", "universal", "release", "app-universal-release-unsigned.apk"),
);
const output = resolve(process.argv[3] || join(mobile, "dist", "Octet.apk"));

const missing = [];
const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
if (!sdk) missing.push("ANDROID_HOME: the Android SDK folder.");
if (!existsSync(input)) missing.push(`The file to sign: ${input} does not exist (npm run build:release makes it).`);
for (const name of ["ANDROID_KEYSTORE", "ANDROID_KEYSTORE_PASSWORD", "ANDROID_KEY_ALIAS", "ANDROID_KEY_PASSWORD"]) {
  if (!process.env[name]) missing.push(`${name} is not set.`);
}
if (process.env.ANDROID_KEYSTORE && !existsSync(process.env.ANDROID_KEYSTORE)) missing.push("ANDROID_KEYSTORE names a file that does not exist.");
if (missing.length > 0) fail(["The app cannot be signed yet. Missing:", ...missing.map((what) => `  - ${what}`)]);

/** The build-tools to use: the one asked for, else the newest. */
function buildTools() {
  const folder = join(sdk, "build-tools");
  const asked = process.env.ANDROID_BUILD_TOOLS;
  if (asked) return join(folder, asked);
  const versions = existsSync(folder) ? readdirSync(folder) : [];
  versions.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  if (versions.length === 0) fail([`No build-tools in ${folder}.`]);
  return join(folder, versions.at(-1));
}

const tools = buildTools();
const zipalign = join(tools, windows ? "zipalign.exe" : "zipalign");
// apksigner as the jar it is: the same on every system, and no script shell in between.
const apksigner = join(tools, "lib", "apksigner.jar");
const java = process.env.JAVA_HOME ? join(process.env.JAVA_HOME, "bin", windows ? "java.exe" : "java") : "java";
for (const needed of [zipalign, apksigner]) if (!existsSync(needed)) fail([`Not found: ${needed}`]);

function run(what, command, args) {
  console.log(`\n> ${what}`);
  const done = spawnSync(command, args, { stdio: "inherit" });
  if (done.status !== 0) fail([`${what} failed (exit ${done.status ?? done.signal}).`]);
}

mkdirSync(dirname(output), { recursive: true });
const aligned = `${output}.aligned`;
rmSync(aligned, { force: true });
rmSync(output, { force: true });
try {
  run("Align (zipalign)", zipalign, ["-P", "16", "-f", "4", input, aligned]);
  run("Check the alignment", zipalign, ["-c", "-P", "16", "4", aligned]);
  run("Sign (apksigner)", java, [
    "-jar",
    apksigner,
    "sign",
    "--ks",
    process.env.ANDROID_KEYSTORE,
    "--ks-key-alias",
    process.env.ANDROID_KEY_ALIAS,
    "--ks-pass",
    "env:ANDROID_KEYSTORE_PASSWORD",
    "--key-pass",
    "env:ANDROID_KEY_PASSWORD",
    "--out",
    output,
    aligned,
  ]);
  run("Verify the signature (apksigner)", java, ["-jar", apksigner, "verify", "--verbose", output]);
} finally {
  rmSync(aligned, { force: true });
  rmSync(`${output}.idsig`, { force: true });
}
console.log(`\nSigned: ${output}`);
