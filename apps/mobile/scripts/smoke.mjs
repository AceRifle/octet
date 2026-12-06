// A smoke test of the Octet app for Android on a running emulator or a phone
// on the cable: install the file, start the app, and pass when its page shows
// the pairing screen within a time limit. Fails with what was seen.
//
//   node scripts/smoke.mjs <Octet.apk> [--fresh] [--seconds 90] [--serial <device>]
//
// --fresh   remove the app first (and with it what it kept), so that the page
//           must come up on the pairing screen. Without it an app that has
//           already joined a Connect shows its list instead, and fails.
//
// What is on the screen is read the way Android's accessibility sees it
// (`uiautomator dump`; the WebView's page is in it), and on a debug build
// also through the WebView's debugging socket when the first finds nothing.
// Every wait has a time limit, so the script always ends with its own
// sentence; on a failure it says the page's uncaught errors and console
// errors, as read through that socket (or else as Android's log has them).
// Needs ANDROID_HOME (adb in platform-tools) or `adb` on the PATH.

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

import { readPage } from "./devtools.mjs";

const PACKAGE = "app.octet.mobile";
/** What only the pairing screen says (`PhoneParts.tsx`). */
const PAIRING = ["Scan the code", "Add a device"];

function fail(lines) {
  console.error(["", "SMOKE TEST FAILED", ...lines, ""].join("\n"));
  process.exit(1);
}

let apk = null;
let fresh = false;
let seconds = 90;
let serial = null;
for (const args = process.argv.slice(2); args.length > 0; ) {
  const arg = args.shift();
  if (arg === "--fresh") fresh = true;
  else if (arg === "--seconds") seconds = Number(args.shift()) || 90;
  else if (arg === "--serial") serial = args.shift() ?? null;
  else apk = arg;
}
if (!apk || !existsSync(resolve(apk))) fail([`Say which file to try (not "${apk ?? ""}").`]);

const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
const adbPath = sdk ? join(sdk, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb") : "adb";
const adbBin = sdk && existsSync(adbPath) ? adbPath : "adb";

/** adb, for the one device; given up after `limit` milliseconds (then not `ok`). */
function adbWithin(limit, ...words) {
  const done = spawnSync(adbBin, [...(serial ? ["-s", serial] : []), ...words], { encoding: "utf8", maxBuffer: 64 << 20, timeout: limit });
  const late = done.error?.code === "ETIMEDOUT" ? `(adb ${words[0]} gave no answer within ${limit / 1000} seconds)` : "";
  return { ok: done.status === 0 && !late, out: `${done.stdout ?? ""}${done.stderr ?? ""}${late}`.trim() };
}

/** adb, for the one device, given up after 30 seconds. */
function adb(...words) {
  return adbWithin(30_000, ...words);
}

const devices = adb("devices").out.split(/\r?\n/).slice(1).filter((line) => /\tdevice$/.test(line));
if (devices.length === 0) fail(["No emulator or phone is connected (adb devices lists none)."]);
if (devices.length > 1 && !serial) fail(["More than one device is connected: say which with --serial.", ...devices]);

if (fresh) adb("uninstall", PACKAGE);
console.log(`> Installing ${apk}`);
const installed = adbWithin(300_000, "install", "-r", resolve(apk));
if (!installed.ok || !installed.out.includes("Success")) fail(["The file did not install:", installed.out]);

adb("logcat", "-c");
adb("shell", "am", "force-stop", PACKAGE);
console.log("> Starting the app");
const started = adb("shell", "monkey", "-p", PACKAGE, "-c", "android.intent.category.LAUNCHER", "1");
if (!started.ok) fail(["The app did not start:", started.out]);

/** The texts Android's accessibility sees on the screen now. */
function screenTexts() {
  adb("shell", "uiautomator", "dump", "/sdcard/octet-smoke.xml");
  const xml = adb("shell", "cat", "/sdcard/octet-smoke.xml").out;
  const texts = [];
  for (const match of xml.matchAll(/(?:text|content-desc)="([^"]+)"/g)) texts.push(match[1].replace(/&amp;/g, "&").replace(/&quot;/g, '"'));
  return texts;
}

/**
 * The page's uncaught errors and console errors, as last read through its
 * debugging socket (`readPage`); `null` while they could not be read.
 */
let pageErrors = null;

/**
 * On a debug build: the page's own text, through the WebView's debugging
 * socket (its errors go to `pageErrors`). `null` whenever it cannot be had:
 * no process, no socket, no page, a socket that closes or does not answer in
 * time. Every wait is limited, so this always settles (within about 20 seconds).
 */
async function pageText() {
  const pid = adb("shell", "pidof", PACKAGE).out;
  if (!/^\d+$/.test(pid)) return null;
  const port = 9300 + Math.floor(Math.random() * 500);
  if (!adb("forward", `tcp:${port}`, `localabstract:webview_devtools_remote_${pid}`).ok) return null;
  try {
    const { text, errors } = await readPage(port);
    if (errors !== null) pageErrors = errors;
    return text;
  } finally {
    adb("forward", "--remove", `tcp:${port}`);
  }
}

/** The page's errors as Android's log has them (the app logs the page's console as `Tauri/Console`), for when the socket could not be read. */
function loggedPageErrors() {
  return adb("logcat", "-d", "-s", "Tauri/Console:E")
    .out.split(/\r?\n/)
    .filter((line) => line.includes("Tauri/Console"))
    .slice(-20)
    .map((line) => line.replace(/^.*?Tauri\/Console:\s*/, "").slice(0, 400));
}

/** What a failure says of the page's errors. */
function errorLines() {
  if (pageErrors !== null) {
    return pageErrors.length > 0 ? ["The page's errors (through its debugging socket):", ...pageErrors.map((line) => `  ${line}`)] : ["The page reported no errors."];
  }
  const logged = loggedPageErrors();
  return logged.length > 0
    ? ["The page's errors (from Android's log; its debugging socket could not be read):", ...logged.map((line) => `  ${line}`)]
    : ["The page's errors could not be read (no debugging socket answered, and Android's log has none)."];
}

const begun = Date.now();
const deadline = begun + seconds * 1000;
let seen = [];
/** The page's text as last read through its debugging socket. */
let page = null;
/** The app's process has been seen; before that it may still be starting (it is not there at once). */
let ranOnce = false;
while (Date.now() < deadline) {
  const running = /^\d+$/.test(adb("shell", "pidof", PACKAGE).out);
  ranOnce ||= running;
  if (!running && (ranOnce || Date.now() - begun > 20_000)) {
    // What Android said when it ended: the start of the last crash (its exception), not the whole stack.
    const lines = adb("logcat", "-d", "-b", "crash").out.split(/\r?\n/);
    const from = lines.findLastIndex((line) => line.includes("FATAL EXCEPTION"));
    const crash = from >= 0 ? lines.slice(from, from + 8) : lines.slice(-8);
    fail(["The app is not running any more.", ...crash, ...errorLines()]);
  }
  seen = screenTexts();
  if (seen.some((text) => PAIRING.some((wanted) => text.includes(wanted)))) {
    console.log(`\nPASSED: the pairing screen is shown ("${seen.find((text) => PAIRING.some((wanted) => text.includes(wanted)))}").`);
    process.exit(0);
  }
  // (`null`, a read that failed, keeps what was read before for the message.)
  const now = await pageText();
  if (now !== null) page = now;
  if (now !== null && PAIRING.some((wanted) => now.includes(wanted))) {
    console.log("\nPASSED: the pairing screen is shown (read through the WebView's debugging socket).");
    process.exit(0);
  }
  await new Promise((ok) => setTimeout(ok, 2000));
}
fail([
  `The pairing screen did not show within ${seconds} seconds.`,
  `On the screen: ${seen.length > 0 ? seen.join(" | ") : "(nothing Android's accessibility can read)"}`,
  page !== null ? `The page said: ${page.slice(0, 500).replace(/\s+/g, " ")}` : "The page's text could not be read through its debugging socket.",
  ...errorLines(),
]);
