// No browser on the thread's computer: Google's browser downloaded into
// Octet's own folder, from the pane (`setupShows`), against the stand-in's
// pretend engine (`mockbrowser.ts`): the button and where it comes from, how
// the download goes with Cancel, a download that failed with Try again, what a
// Linux server lacks with Copy and Check again, root, a device that may only
// look, and the phone. The screens are drawn into text (no browser here): a
// drawing is the first paint.

import { describe, expect, it, vi } from "vitest";

import {
  aboutMegabytes,
  downloadLabel,
  fromLine,
  installEnded,
  NO_SETUP,
  progressLine,
  progressShare,
  setupBlocks,
  setupShows,
  STOPPED_HERE,
  withInstall,
  withStatus,
  type BrowserSetup,
} from "./browser";
import { AS_ROOT, LINUX_NOTE, NO_BROWSER, PINNED, STOPPED_PART_WAY, TRUSTED_NOTE } from "./mockbrowser";
import { kindOf, openWithOthers, switches, until } from "./others.fixture";
import { openPhone, outsideContract } from "./phone.fixture";
import type { BrowserStatus } from "./types";

vi.setConfig({ testTimeout: 20_000 });

/** Whether the bar's address field can be typed into (it is always drawn; it is off while no page can be opened). */
async function addressOpen(): Promise<boolean> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../App")).App));
  const field = html.match(/<input[^>]*placeholder="Search or enter URL"[^>]*>/)?.[0];
  if (field === undefined) throw new Error("the address field is not drawn");
  return !/\sdisabled=""/.test(field);
}

/** What a person reads of the page: its text, and what hovering and a screen reader say. */
async function draw(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../App")).App));
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value)="([^"]*)"/g)].map((match) => match[1]);
  return [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
}

interface SetupSwitches {
  browserNone(none: boolean): string;
  browserDownloadFails(text?: string, place?: string): string;
  browserLacks(lacks: boolean): string;
  browserRoot(root: boolean, place?: string): string;
}
const pretend = () => (globalThis as unknown as { octetMock: SetupSwitches }).octetMock;

const OFFER = { version: PINNED.version, bytes: PINNED.windows, unpacked: PINNED.windowsUnpacked, from: "https://storage.googleapis.com/x.zip" };
const known = (status: BrowserStatus): BrowserSetup => withStatus(NO_SETUP, status, 1);

describe("what the pane makes of a computer's browser", () => {
  it("offers Google's browser where there is none, with its size and where it goes", () => {
    expect(aboutMegabytes(PINNED.windows)).toBe("about 215 MB");
    expect(aboutMegabytes(PINNED.linux)).toBe("about 210 MB");
    expect(downloadLabel(PINNED.windows)).toBe("Download Google's browser (about 215 MB)");
    expect(downloadLabel(undefined)).toBe("Download Google's browser");
    const shows = setupShows({ setup: known({ offer: OFFER, notes: [TRUSTED_NOTE] }), machine: "DESK", mayAct: true });
    expect(shows).toEqual({
      kind: "offer",
      text: "No browser was found on DESK.",
      button: "Download Google's browser (about 215 MB)",
      from: "From Google, into Octet's own folder on DESK. It is used only by Octet.",
      notes: [TRUSTED_NOTE],
      before: null,
    });
    expect(setupBlocks(shows)).toBe(true);
    // A device that may only look gets the sentence, not the button.
    expect(setupShows({ setup: known({ offer: OFFER }), machine: "DESK", mayAct: false })).toMatchObject({ kind: "offer", button: null });
    // Nothing to download for that kind of computer.
    expect(setupShows({ setup: known({}), machine: "Mac", mayAct: true })).toMatchObject({ kind: "nothing" });
    // A browser there: nothing to say, and pages can be opened.
    const edge = { kind: "edge", name: "Microsoft Edge", path: "C:\\edge.exe" };
    const none = setupShows({ setup: known({ using: edge, offer: OFFER }), machine: "DESK", mayAct: true });
    expect(none).toEqual({ kind: "none" });
    expect(setupBlocks(none)).toBe(false);
    // Not asked yet: nothing either.
    expect(setupShows({ setup: NO_SETUP, machine: "DESK", mayAct: true })).toEqual({ kind: "none" });
  });

  it("says how the download goes, its end, and a stop", () => {
    const fetching = { step: "fetching" as const, have: 107_000_000, total: PINNED.windows, version: PINNED.version };
    expect(progressLine(fetching)).toBe("Downloading Google's browser: 107 of 215 MB");
    expect(progressShare(fetching)).toBeCloseTo(0.498, 2);
    expect(progressLine({ step: "checking" })).toBe("Checking that the file is the one Octet expects…");
    expect(progressLine({ step: "unpacking", have: 1, total: 2 })).toBe("Unpacking it into Octet's folder…");
    expect(progressShare({ step: "done" })).toBeNull();
    expect(installEnded({ step: "fetching" })).toBe(false);
    expect(installEnded({ step: "cancelled" })).toBe(true);

    const base = known({ offer: OFFER });
    const going = withInstall(base, fetching);
    expect(setupShows({ setup: going, machine: "DESK", mayAct: true })).toEqual({
      kind: "installing",
      text: "Downloading Google's browser: 107 of 215 MB",
      share: fetching.have / fetching.total,
      cancel: true,
    });
    expect(setupShows({ setup: going, machine: "DESK", mayAct: false })).toMatchObject({ kind: "installing", cancel: false });
    // Stopped: the button again, and the sentence that nothing was installed.
    const stopped = withInstall(base, { step: "cancelled" });
    expect(setupShows({ setup: stopped, machine: "DESK", mayAct: true })).toMatchObject({ kind: "offer", before: STOPPED_HERE });
    // Failed: its sentence and Try again.
    const failed = withInstall(base, { step: "failed", error: STOPPED_PART_WAY });
    expect(setupShows({ setup: failed, machine: "DESK", mayAct: true })).toEqual({
      kind: "failed",
      text: STOPPED_PART_WAY,
      retry: true,
      from: fromLine("DESK"),
    });
    // Done before the computer was asked again: no button meanwhile.
    expect(setupShows({ setup: withInstall(base, { step: "done" }), machine: "DESK", mayAct: true })).toMatchObject({ kind: "installing", cancel: false });
  });

  it("says what a Linux server lacks, root, and a newer version", () => {
    const downloaded = { kind: "downloaded", name: "Google Chrome for Testing", path: "/home/sam/.octet/browser/chrome-linux64/chrome", version: "157.0.1.2" };
    const lacks = [{ kind: "libraries", text: "This computer lacks programs the browser needs.", run: "sudo apt-get install -y libnss3" }];
    const shows = setupShows({ setup: known({ using: downloaded, downloaded, offer: OFFER, lacks }), machine: "server", mayAct: true });
    expect(shows).toEqual({ kind: "lacks", text: "Google's browser is on server, but it cannot start there yet.", lacks, check: true });
    expect(setupBlocks(shows)).toBe(true);
    // What an installed browser does not need is not said.
    const chrome = { kind: "chrome", name: "Google Chrome", path: "/usr/bin/google-chrome" };
    expect(setupShows({ setup: known({ using: chrome, downloaded, lacks }), machine: "server", mayAct: true })).toEqual({ kind: "none" });
    // Root: the sentence alone.
    expect(setupShows({ setup: known({ cannot: AS_ROOT }), machine: "server", mayAct: true })).toEqual({ kind: "cannot", text: AS_ROOT });
    // A newer one: offered, and pages can still be opened.
    const newer = setupShows({ setup: known({ using: downloaded, downloaded, offer: { ...OFFER, newer: true } }), machine: "server", mayAct: true });
    expect(newer).toEqual({
      kind: "newer",
      text: `A newer version of Google's browser (${PINNED.version}) can be downloaded in place of 157.0.1.2.`,
      button: "Download the newer version (about 215 MB)",
    });
    expect(setupBlocks(newer)).toBe(false);
  });
});

describe("downloading Google's browser from the pane", () => {
  it("offers it on this computer, shows how it goes with Cancel, and opens pages with it after", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().browserNone(true);
    store.selectThread("t1");
    await until(() => store.getState().loaded["t1"] === true, "t1 was never loaded");
    await store.loadBrowser("t1");
    expect(store.canSetUpBrowser(store.getState(), "t1")).toBe(true);
    // A page that cannot be opened says so, to the person.
    expect(await store.openInBrowser("t1", "http://localhost:3000/")).toBe(false);
    expect(store.getState().browserProblem["t1"]).toBe(NO_BROWSER);
    await store.loadBrowserStatus("t1");
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_status")?.machine).toBeNull();
    store.showBrowser(true);
    let text = await draw();
    expect(text).toContain("No browser was found on PRETEND-PC.");
    expect(text).toContain("Download Google's browser (about 215 MB)");
    expect(text).toContain("From Google, into Octet's own folder on PRETEND-PC. It is used only by Octet.");
    expect(text).toContain("for testing websites, not for everyday browsing");
    // The download says it: no second sentence about no browser, and no address field.
    expect(text).not.toContain("Open the browser pane to download one.");
    expect(await addressOpen()).toBe(false);

    await store.installBrowser("t1");
    expect(page.asked.filter(({ req }) => kindOf(req) === "browser_install").length).toBe(1);
    await until(() => (store.browserSetupOf(store.getState(), "t1").installing?.have ?? 0) > 0, "no progress was told");
    text = await draw();
    expect(text).toMatch(/Downloading Google's browser: \d+ of 215 MB/);
    expect(text).toContain("Cancel");
    expect(text).toContain("How far the download is");
    expect(text).not.toContain("Download Google's browser (about");

    // At its end the computer is asked again: the downloaded browser is used.
    await until(() => store.browserSetupOf(store.getState(), "t1").status?.using?.kind === "downloaded", "it never came into use");
    expect(store.getState().browserProblem["t1"]).toBeUndefined();
    text = await draw();
    expect(await addressOpen()).toBe(true);
    expect(text).not.toContain("Download Google's browser");
    expect(await store.openInBrowser("t1", "http://localhost:3000/")).toBe(true);
  });

  it("stops when Cancel is pressed, and says a download that failed with Try again", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().browserNone(true);
    store.selectThread("t1");
    await until(() => store.getState().loaded["t1"] === true, "t1 was never loaded");
    await store.loadBrowser("t1");
    await store.loadBrowserStatus("t1");
    store.showBrowser(true);

    await store.installBrowser("t1");
    await until(() => (store.browserSetupOf(store.getState(), "t1").installing?.have ?? 0) > 0, "no progress was told");
    await store.cancelBrowserInstall("t1");
    await until(() => store.browserSetupOf(store.getState(), "t1").installing?.step === "cancelled", "it never stopped");
    let text = await draw();
    expect(text).toContain(STOPPED_HERE);
    expect(text).toContain("Download Google's browser (about 215 MB)");
    expect(store.browserSetupOf(store.getState(), "t1").status?.using ?? null).toBeNull();

    pretend().browserDownloadFails();
    await store.installBrowser("t1");
    await until(() => store.browserSetupOf(store.getState(), "t1").installing?.step === "failed", "it never failed");
    text = await draw();
    expect(text).toContain(STOPPED_PART_WAY);
    expect(text).toContain("Try again");
    expect(text).not.toContain("Cancel");
    // Trying again is a new download.
    await store.installBrowser("t1");
    await until(() => store.browserSetupOf(store.getState(), "t1").status?.using?.kind === "downloaded", "trying again did not work");
    expect(page.asked.filter(({ req }) => kindOf(req) === "browser_install").length).toBe(3);
  });

  it("downloads onto a Linux server from here, and says what the server lacks with Copy and Check again", async () => {
    const page = await openWithOthers();
    const { store, mock } = page;
    pretend().browserNone(true);
    store.selectThread("s1");
    await until(() => store.getState().loaded["s1"] === true, "s1 was never loaded");
    await store.loadBrowser("s1");
    await store.loadBrowserStatus("s1");
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_status")?.machine).toBe(mock.MOCK_SERVER);
    store.showBrowser(true);
    let text = await draw();
    // Server's name as the Connect knows it, its size, and the better way first.
    expect(text).toContain("No browser was found on Server.");
    expect(text).toContain("Download Google's browser (about 210 MB)");
    expect(text).toContain("From Google, into Octet's own folder on Server.");
    expect(text).toContain(LINUX_NOTE);

    pretend().browserLacks(true);
    await store.installBrowser("s1");
    expect(page.asked.find(({ req }) => kindOf(req) === "browser_install")?.machine).toBe(mock.MOCK_SERVER);
    // The progress is Server's, kept apart from this computer's.
    await until(() => (store.browserSetupOf(store.getState(), "s1").installing?.have ?? 0) > 0, "no progress came from Server");
    expect(store.browserSetupOf(store.getState(), "t1").installing).toBeNull();
    await until(() => store.browserSetupOf(store.getState(), "s1").status?.using?.kind === "downloaded", "it never came into use");
    text = await draw();
    expect(text).toContain("Google's browser is on Server, but it cannot start there yet.");
    expect(text).toContain("sudo apt-get install -y libnss3 libasound2t64");
    expect(text).toContain("sudo apparmor_parser -r /etc/apparmor.d/octet-browser");
    expect(text).toContain("Copy the command that installs what is missing");
    expect(text).toContain("Copy the lines that allow the browser's sandbox");
    expect(text).toContain("Check again");
    expect(await addressOpen()).toBe(false);

    // Installed there: checking again shows the pane as usual.
    pretend().browserLacks(false);
    await store.loadBrowserStatus("s1");
    text = await draw();
    expect(text).not.toContain("cannot start there yet");
    expect(await addressOpen()).toBe(true);
  });

  it("says that no browser runs as root, and offers nothing", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().browserNone(true);
    pretend().browserRoot(true);
    store.selectThread("s1");
    await until(() => store.getState().loaded["s1"] === true, "s1 was never loaded");
    await store.loadBrowser("s1");
    await store.loadBrowserStatus("s1");
    store.showBrowser(true);
    const text = await draw();
    expect(text).toContain(AS_ROOT);
    expect(text).not.toContain("Download Google's browser");
  });

  it("only says it to a device that may only look there", async () => {
    const page = await openWithOthers();
    const { store } = page;
    pretend().browserNone(true);
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    store.selectThread("s1");
    await until(() => store.getState().loaded["s1"] === true, "s1 was never loaded");
    await store.loadBrowser("s1");
    await store.loadBrowserStatus("s1");
    expect(store.browserSetupOf(store.getState(), "s1").status).not.toBeNull();
    store.showBrowser(true);
    const text = await draw();
    expect(text).toContain("No browser was found on Server.");
    expect(text).not.toContain("Download Google's browser");
    expect(text).toContain("only look");
    // Even asked, Server refuses.
    await store.installBrowser("s1");
    expect(store.browserSetupOf(store.getState(), "s1").problem).toBeTruthy();
  });

  it("is the same on the phone", async () => {
    const page = await openPhone();
    const { store } = page;
    pretend().browserNone(true);
    store.selectThread("s1");
    await until(() => store.getState().loaded["s1"] === true, "s1 was never loaded");
    await store.loadBrowser("s1");
    await store.loadBrowserStatus("s1");
    store.showBrowser(true);
    const text = await draw();
    expect(text).toContain("Download Google's browser (about 210 MB)");
    // Named as the person named it in Connect (the computer that stands in), not as it calls itself.
    expect(store.browserSetupOf(store.getState(), "s1").status?.machine).toBe("server");
    expect(text).toContain("No browser was found on Server.");
    expect(text).toContain("From Google, into Octet's own folder on Server. It is used only by Octet.");
    expect(text).not.toContain("on server.");
    await store.installBrowser("s1");
    await until(() => store.browserSetupOf(store.getState(), "s1").status?.using?.kind === "downloaded", "it never came into use on the phone");
    expect(outsideContract(page.used)).toEqual([]);
  });
});
