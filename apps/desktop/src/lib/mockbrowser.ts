// The pretend engine's browsers (part of `mock.ts`, loaded with it, not part
// of the app): one per thread, with its tabs, who has it, a page's question,
// and a moving picture made here (a small scene that counts its pictures and
// shows the last click and what was typed into it), sent as JPEG and paced as
// the engine paces it: the next picture of a tab only after the window
// acknowledged the last one.
//
// The switches for the browser's console (beside the others of `mock.ts`):
//
//   octetMock.browserNone(true)       no browser on this computer (`false`: back)
//   octetMock.browserStops()          the browser stops by itself: every thread's tabs close
//   octetMock.browserAi("t1")         the AI opens a page in that thread (it has the browser)
//   octetMock.browserDialog("t3", "confirm")   the page of the thread's tab asks something
//   octetMock.browserPage("t3")       what the pretend page of the thread's tab shows now
//   octetMock.browserServer("t1", 5173, "node")   the thread's programs run a server there (`false` as the program: it stops)
//   octetMock.browserDownloadFails()  the next download of Google's browser stops part-way (a sentence of its own can be given)
//   octetMock.browserLacks(true)      Server lacks what the downloaded browser needs (libraries, AppArmor)
//   octetMock.browserRoot(true)       Octet runs as root on Server: no browser can run there
//   octetMock.browserSlow("t3")       the page of the thread's tab starts loading and keeps loading (Stop stops it)
//   octetMock.savesFiles(true)        the page pretends to be the program on a computer: the pane's camera shows
//
// With `browser_more` (this computer's engine): an address with `slow` in it
// keeps loading for 20 s, stop stops it, a hard reload loads again, the zoom
// draws the page larger or smaller (and clicks are divided by it, as the
// engine does), find counts the pretend page's words, and a picture (PNG) of
// the page is given.

import type {
  BrowserDialog,
  BrowserFound,
  BrowserInput,
  BrowserInstall,
  BrowserLack,
  BrowserState,
  BrowserStatus,
  BrowserTab,
  LocalServer,
  Notification,
  Request,
  Response,
} from "./types";

/** The engine's sentences (`octet-cli/src/browser.rs`, `octet-browser/src/error.rs`). */
export const NO_BROWSER = "No browser was found on this computer. Open the browser pane to download one.";
/** The download's sentences (`octet-browser/src/download.rs`, `system.rs`, the engine's `browser_download.rs`). */
export const STOPPED_PART_WAY = "The download stopped part-way. Nothing was installed. Try again.";
export const AS_ROOT = "The browser cannot run as the root user. Run Octet as an ordinary user to use it.";
export const REMOVE_WHILE_DOWNLOADING = "The browser is being downloaded. Stop the download first, or wait until it is done.";
export const TRUSTED_NOTE =
  "Google makes this browser for testing websites, not for everyday browsing, and it does not update itself: Octet offers a newer one when it has one. Use it for your own projects and sites you trust. Where Google Chrome or Microsoft Edge can be installed, that is the better choice: Octet uses an installed one first.";
export const LINUX_NOTE =
  "On Linux, the first choice is to install Google Chrome itself (from google.com/chrome, or your system's packages): Octet uses it before anything else. Downloading Google's browser for testing is the second choice.";
/** The pinned browser's sizes (Chrome for Testing 158.0.8127.36). */
export const PINNED = { version: "158.0.8127.36", windows: 214_927_656, linux: 208_062_943, windowsUnpacked: 470_514_394, linuxUnpacked: 431_953_643 };
const LACKS: BrowserLack[] = [
  {
    kind: "libraries",
    text: "This computer lacks programs the browser needs (libnss3.so, libasound.so.2). Run this in a terminal on it, then check again:",
    run: "sudo apt-get install -y libnss3 libasound2t64",
  },
  {
    kind: "sandbox",
    text: "This computer's security settings (AppArmor) keep the browser from turning on its own protection (its sandbox). Run this in a terminal on it to allow it for this browser only, then check again:",
    run: "sudo tee /etc/apparmor.d/octet-browser > /dev/null <<'EOF'\nabi <abi/4.0>,\ninclude <tunables/global>\nprofile octet-browser /home/sam/.octet/browser/chrome-linux64/chrome flags=(unconfined) {\n  userns,\n}\nEOF\nsudo apparmor_parser -r /etc/apparmor.d/octet-browser",
  },
];
export const TAKE_OVER_FIRST = "Take over first.";
export const TAB_CLOSED = "That tab is closed.";
export const FIRST_PAGE = "You opened this page, so you have the browser now. Hand it back when the AI may use it.";
export const DIED = "The browser stopped by itself, so this thread's tabs closed. Opening a page starts it again.";
export const FORGOTTEN = "The sign-ins kept for this project were forgotten, so this thread's tabs closed. Opening a page starts afresh.";
const ARCHIVED = "This thread is archived. Take it out of the archive to use its browser.";
const ASKS_FIRST = "The page is asking something. Answer it first.";
const NOT_ASKING = "That page is not asking anything now.";
const ADDRESSES = "Only http, https and about:blank addresses can be opened.";
/** What an engine from before `browser_more` says of its requests. */
const UNKNOWN = "unknown variant: this engine is older than this window";
/** How long a `slow` page loads, and any other. */
const SLOW_MS = 20_000;
const LOAD_MS = 350;
/** The levels the engine zooms to. */
const LEVELS = [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500];
/** A one-pixel PNG, where no canvas can draw. */
const TINY_PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/** The place of the pretend page's button (page pixels): clicking it makes the page ask. */
const BUTTON = { x: 40, y: 300, width: 220, height: 48 };

/** A one-pixel JPEG, where no canvas can draw (the tests run without a screen). */
const TINY_JPEG =
  "/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////wgALCAABAAEBAREA/8QAFBABAAAAAAAAAAAAAAAAAAAAAP/aAAgBAQABPxA=";

interface Scene {
  /** How many pictures were made of it. */
  frames: number;
  click: string;
  typed: string;
  scrolled: number;
  answer: string;
}

interface Tab {
  id: string;
  url: string;
  title: string;
  history: string[];
  at: number;
  scene: Scene;
  /** Something changed since the last picture. */
  dirty: boolean;
  /** Its page is loading: stopping it ends the wait (`browser_more`). */
  loading: { stop: () => void } | null;
  /** What finding marked (`browser_more`). */
  find: { text: string; current: number } | null;
  /** Hard reloads done, for the picture. */
  hard: number;
}

interface Follower {
  width: number;
  height: number;
  /** The picture sent and not acknowledged yet. */
  waiting: number | null;
  seq: number;
  /** A sharp still was sent since the page last changed. */
  still: boolean;
}

interface Browser {
  tabs: Tab[];
  current: string | null;
  state: BrowserState;
  named: number;
  followers: Map<string, Follower>;
}

/** The pretend computers: this one, and Server (a Linux server). */
export type Place = "here" | "server";

/** Which browser a pretend computer has, and its download. */
interface Setup {
  downloaded: boolean;
  installing: BrowserInstall | null;
  /** The download under way is to stop. */
  stop: boolean;
  lacks: boolean;
  root: boolean;
  /** The next download stops part-way with this sentence. */
  fails: string | null;
}

export interface PretendBrowsers {
  /** The answer to a browser request on that computer (this one when not said); `null` for a request that is not one. */
  request(req: Request, place?: Place): Promise<Response> | null;
  /** Put a tab in a thread's browser at the start (as the AI opened it). */
  seed(thread: string, urls: string[], control?: "ai" | "person"): void;
  /** The servers a thread's programs run at the start. */
  serve(thread: string, servers: LocalServer[]): void;
  switches: Record<string, (...args: never[]) => string>;
}

const fresh = (thread: string): BrowserState => ({
  thread,
  control: "ai",
  dialogs: [],
  width: 1280,
  height: 800,
  dark: false,
  mobile: false,
});

function titleOf(url: string): string {
  try {
    const at = new URL(url);
    if (at.protocol === "about:") return "";
    if (at.hostname === "localhost" && at.pathname.startsWith("/signup")) return "Shop — Sign up";
    if (at.hostname === "localhost") return at.pathname.includes("still") ? "Shop — Order 1042" : "Shop — Products";
    return at.hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}

/** The pretend page does not stand still unless its address says `still`. */
const moves = (tab: Tab) => !tab.url.includes("still") && !tab.url.startsWith("about:");

export function pretendBrowsers(options: {
  /** How to tell the windows about a thread (this computer's engine, or Server's). */
  tellFor: (thread: string) => (...notes: Notification[]) => void;
  /** How to tell the windows about a computer (its download). */
  tellAt?: (place: Place) => (...notes: Notification[]) => void;
  /** The computer a thread is of. */
  placeOf?: (thread: string) => Place;
  exists: (thread: string) => boolean;
  pause: (ms: number) => Promise<void>;
  /** The project of a thread (its folder), and whether it is archived: for the sign-ins kept per project. */
  projectOf?: (thread: string) => string | null;
  archived?: (thread: string) => boolean;
  /** The threads there are (for telling a project's threads that what was kept is gone). */
  threads?: () => string[];
  /** The engine on that computer has stop, hard reload, zoom, find and the picture (`browser_more`). */
  more?: (place: Place) => boolean;
}): PretendBrowsers {
  const { tellFor, exists, pause } = options;
  const projectOf = options.projectOf ?? (() => null);
  const browsers = new Map<string, Browser>();
  /** The servers each thread's programs run. */
  const servers = new Map<string, LocalServer[]>();
  /** The projects whose sign-ins are kept (a browser of theirs ran with a thread that keeps them). */
  const keptFor = new Set<string>();
  let noBrowser = false;
  /** Whether the pretend browser program has started (the first page waits for it). */
  let started = false;
  const setups = new Map<Place, Setup>();
  const setupOf = (place: Place): Setup => {
    let found = setups.get(place);
    if (found === undefined) {
      found = { downloaded: false, installing: null, stop: false, lacks: false, root: false, fails: null };
      setups.set(place, found);
    }
    return found;
  };
  const placeOf = (thread: string): Place => options.placeOf?.(thread) ?? "here";
  const tellPlace = (place: Place, ...notes: Notification[]) => (options.tellAt ?? (() => () => undefined))(place)(...notes);

  /** What `browser_status` says of a pretend computer. */
  const statusOf = (place: Place): BrowserStatus => {
    const setup = setupOf(place);
    const linux = place === "server";
    const folder = linux ? "/home/sam/.octet/browser/chrome-linux64/chrome" : "C:\\Users\\pat\\.octet\\browser\\chrome-win64\\chrome.exe";
    const downloaded: BrowserFound | null = setup.downloaded
      ? { kind: "downloaded", name: "Google Chrome for Testing", path: folder, version: PINNED.version }
      : null;
    const installed: BrowserFound | null = noBrowser
      ? null
      : linux
        ? { kind: "chrome", name: "Google Chrome", path: "/usr/bin/google-chrome", version: "142.0.7444.59" }
        : { kind: "edge", name: "Microsoft Edge", path: "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe", version: "142.0.3595.53" };
    const using = installed ?? downloaded;
    const offer = setup.root
      ? null
      : {
          version: PINNED.version,
          bytes: linux ? PINNED.linux : PINNED.windows,
          unpacked: linux ? PINNED.linuxUnpacked : PINNED.windowsUnpacked,
          from: `https://storage.googleapis.com/chrome-for-testing-public/${PINNED.version}/${linux ? "linux64" : "win64"}/chrome-${linux ? "linux64" : "win64"}.zip`,
        };
    const downloads = using === null || using.kind === "downloaded";
    const notes = offer !== null && downloads ? [...(linux && using === null ? [LINUX_NOTE] : []), TRUSTED_NOTE] : [];
    return {
      ...(using !== null ? { using } : {}),
      ...(downloaded !== null ? { downloaded } : {}),
      ...(offer !== null ? { offer } : {}),
      ...(setup.root ? { cannot: AS_ROOT } : {}),
      lacks: setup.downloaded && linux && setup.lacks && !setup.root ? structuredClone(LACKS) : [],
      ...(setup.installing !== null ? { installing: { ...setup.installing } } : {}),
      notes,
      machine: linux ? "server" : "PRETEND-PC",
      system: linux ? "linux" : "windows",
    };
  };

  /** The pretend download: a few pieces, checked, unpacked, told to every window as it goes. */
  const download = async (place: Place) => {
    const setup = setupOf(place);
    const total = place === "server" ? PINNED.linux : PINNED.windows;
    const unpacked = place === "server" ? PINNED.linuxUnpacked : PINNED.windowsUnpacked;
    const say = (install: BrowserInstall) => {
      setup.installing = install;
      tellPlace(place, { browser_install: { ...install } });
    };
    const fails = setup.fails;
    setup.fails = null;
    for (let piece = 1; piece <= 10; piece++) {
      await pause(50);
      if (setup.stop) return say({ step: "cancelled", have: 0, total: 0, version: PINNED.version });
      if (fails !== null && piece === 5) return say({ step: "failed", have: 0, total: 0, version: PINNED.version, error: fails });
      say({ step: "fetching", have: Math.round((total * piece) / 10), total, version: PINNED.version });
    }
    say({ step: "checking", have: total, total, version: PINNED.version });
    await pause(50);
    for (let piece = 1; piece <= 4; piece++) {
      await pause(50);
      if (setup.stop) return say({ step: "cancelled", have: 0, total: 0, version: PINNED.version });
      say({ step: "unpacking", have: Math.round((unpacked * piece) / 4), total: unpacked, version: PINNED.version });
    }
    setup.downloaded = true;
    say({ step: "done", have: unpacked, total: unpacked, version: PINNED.version });
  };
  const running = (setup: Setup) => setup.installing !== null && ["fetching", "checking", "unpacking"].includes(setup.installing.step);

  const browserOf = (thread: string): Browser => {
    let found = browsers.get(thread);
    if (found === undefined) {
      found = { tabs: [], current: null, state: fresh(thread), named: 0, followers: new Map() };
      browsers.set(thread, found);
    }
    return found;
  };
  const shape = (tab: Tab): BrowserTab => ({ id: tab.id, url: tab.url, title: tab.title, crashed: false, ...(tab.loading !== null ? { loading: true } : {}) });
  const moreAt = (thread: string) => options.more?.(placeOf(thread)) === true;
  const tellTabs = (thread: string) => {
    const browser = browserOf(thread);
    tellFor(thread)({
      browser_tabs: { thread, tabs: browser.tabs.map(shape), ...(browser.current !== null ? { current: browser.current } : {}) },
    });
  };
  /** The state as the engine says it: with whether sign-ins are kept for its project. */
  const dressed = (thread: string): BrowserState => {
    const state = structuredClone(browserOf(thread).state);
    const project = projectOf(thread);
    const any = project !== null && keptFor.has(project);
    return { ...state, kept: state.kept === true, ...(any ? { kept_any: true } : { kept_any: false }) };
  };
  const tellState = (thread: string) => tellFor(thread)({ browser_state: dressed(thread) });
  const needControl = (browser: Browser) => {
    if (browser.state.control !== "person") throw new Error(TAKE_OVER_FIRST);
  };
  const tabIn = (browser: Browser, id: string): Tab => {
    const tab = browser.tabs.find((entry) => entry.id === id);
    if (tab === undefined) throw new Error(TAB_CLOSED);
    return tab;
  };
  const addTab = (browser: Browser, url: string): Tab => {
    browser.named += 1;
    const tab: Tab = {
      id: `t${browser.named}`,
      url,
      title: titleOf(url),
      history: [url],
      at: 0,
      scene: { frames: 0, click: "nothing yet", typed: "", scrolled: 0, answer: "" },
      dirty: true,
      loading: null,
      find: null,
      hard: 0,
    };
    browser.tabs.push(tab);
    return tab;
  };
  /**
   * The tab's page loads for `ms` (with `browser_more` the tabs say so while
   * it does), unless it is stopped first: resolves with how it ended.
   */
  const load = (thread: string, tab: Tab, ms: number): Promise<"loaded" | "stopped"> => {
    if (!moreAt(thread)) return pause(ms).then(() => "loaded");
    tab.loading?.stop();
    return new Promise((resolve) => {
      let ended = false;
      const end = (how: "loaded" | "stopped") => {
        if (ended) return;
        ended = true;
        if (tab.loading === mark) tab.loading = null;
        changed(tab);
        if (browserOf(thread).tabs.includes(tab)) tellTabs(thread);
        resolve(how);
      };
      const mark = { stop: () => end("stopped") };
      tab.loading = mark;
      changed(tab);
      tellTabs(thread);
      void pause(ms).then(() => end("loaded"));
    });
  };
  const loadMs = (url: string) => (url.includes("slow") ? SLOW_MS : LOAD_MS);
  /** The pretend page's words, as finding reads them (lower case, one space between). */
  const words = (tab: Tab): string =>
    [
      tab.title || "A blank page",
      "A pretend page of the preview",
      tab.url,
      `Picture ${tab.scene.frames}`,
      `Last click: ${tab.scene.click}`,
      "Delete this order",
      tab.scene.typed === "" ? "Type here once you have taken over." : tab.scene.typed,
      tab.scene.answer !== "" ? `The page's question was answered: ${tab.scene.answer}` : "",
    ]
      .join("\n")
      .toLowerCase();
  /** How many times `text` is on the pretend page (not overlapping, as the engine counts). */
  const countOf = (tab: Tab, text: string): number => {
    const needle = text.toLowerCase().replace(/\s+/g, " ");
    if (needle.trim() === "") return 0;
    const hay = words(tab).replace(/[ \t]+/g, " ");
    let count = 0;
    for (let at = hay.indexOf(needle); at !== -1 && count < 1000; at = hay.indexOf(needle, at + needle.length)) count += 1;
    return count;
  };
  const zoomOf = (browser: Browser) => (browser.state.zoom ?? 100) / 100;
  const nearest = (percent: number) => LEVELS.reduce((best, level) => (Math.abs(level - percent) < Math.abs(best - percent) ? level : best), LEVELS[0]!);
  const needMore = (thread: string) => {
    if (!moreAt(thread)) throw new Error(UNKNOWN);
  };
  const changed = (tab: Tab) => {
    tab.dirty = true;
  };
  const go = (tab: Tab, url: string) => {
    tab.history = [...tab.history.slice(0, tab.at + 1), url];
    tab.at = tab.history.length - 1;
    tab.url = url;
    tab.title = titleOf(url);
    tab.scene = { ...tab.scene, scrolled: 0 };
    // A new page starts afresh: nothing is marked on it.
    tab.find = null;
    changed(tab);
  };
  const addressOf = (asked: { address?: string; port?: number }): string => {
    const address = asked.address?.trim() ?? (asked.port !== undefined ? `http://localhost:${asked.port}/` : "");
    if (!/^https?:\/\//i.test(address) && address !== "about:blank") throw new Error(ADDRESSES);
    return address;
  };

  // ───────── the pictures ─────────

  /** The picture of a tab at `width` × `height`, as base64 JPEG (`png`: as PNG, for `browser_shot`). */
  const picture = (browser: Browser, tab: Tab, width: number, height: number, sharp: boolean, png = false): string => {
    const make = typeof document !== "undefined" && typeof (document as { createElement?: unknown }).createElement === "function";
    if (!make) return png ? TINY_PNG : TINY_JPEG;
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width));
    canvas.height = Math.max(1, Math.round(height));
    const draw = canvas.getContext("2d");
    if (draw === null) return png ? TINY_PNG : TINY_JPEG;
    const { width: viewW, height: viewH, dark } = browser.state;
    draw.scale(canvas.width / viewW, canvas.height / viewH);
    const ink = dark ? "#e8eaed" : "#1d2329";
    const quiet = dark ? "#9aa3ad" : "#5b646e";
    draw.fillStyle = dark ? "#16191d" : "#fbfaf7";
    draw.fillRect(0, 0, viewW, viewH);
    // Zoomed: the page is laid out smaller (or larger) and drawn at the view's size, as the engine does.
    const zoom = zoomOf(browser);
    draw.scale(zoom, zoom);
    const pageW = viewW / zoom;
    const pageH = viewH / zoom;
    // The site's own bar.
    draw.fillStyle = dark ? "#23303a" : "#0f766e";
    draw.fillRect(0, 0, pageW, 64);
    draw.fillStyle = "#ffffff";
    draw.font = "600 26px system-ui, sans-serif";
    draw.fillText(tab.title || "A blank page", 32, 42);
    const y0 = 64 - tab.scene.scrolled;
    draw.fillStyle = ink;
    draw.font = "600 34px system-ui, sans-serif";
    draw.fillText("A pretend page of the preview", 40, y0 + 80);
    draw.font = "20px system-ui, sans-serif";
    draw.fillStyle = quiet;
    draw.fillText(tab.url, 40, y0 + 116);
    draw.fillStyle = ink;
    draw.font = "22px system-ui, sans-serif";
    draw.fillText(`Picture ${tab.scene.frames}${sharp ? " (sharp)" : ""}`, 40, y0 + 170);
    draw.fillText(`Last click: ${tab.scene.click}`, 40, y0 + 204);
    // The button that makes the page ask.
    draw.fillStyle = dark ? "#b91c1c" : "#dc2626";
    draw.fillRect(BUTTON.x, y0 + BUTTON.y - 64, BUTTON.width, BUTTON.height);
    draw.fillStyle = "#ffffff";
    draw.font = "600 20px system-ui, sans-serif";
    draw.fillText("Delete this order", BUTTON.x + 24, y0 + BUTTON.y - 64 + 31);
    // A text field with what was typed.
    draw.strokeStyle = quiet;
    draw.lineWidth = 2;
    draw.strokeRect(40, y0 + 330, Math.min(560, pageW - 80), 48);
    draw.fillStyle = ink;
    draw.fillText(tab.scene.typed === "" ? "" : tab.scene.typed.slice(-40), 52, y0 + 362);
    draw.fillStyle = quiet;
    draw.font = "18px system-ui, sans-serif";
    draw.fillText(tab.scene.typed === "" ? "Type here once you have taken over." : "", 52, y0 + 362);
    if (tab.scene.answer !== "") draw.fillText(`The page's question was answered: ${tab.scene.answer}`, 40, y0 + 420);
    // What `browser_more` did, so that it can be seen.
    const notes = [
      ...(tab.hard > 0 ? [`Hard reloaded ${tab.hard === 1 ? "once" : `${tab.hard} times`}`] : []),
      ...(tab.loading !== null ? ["Loading…"] : []),
      ...(tab.find !== null && tab.find.current > 0 ? [`Marked: "${tab.find.text}", match ${tab.find.current} of ${countOf(tab, tab.find.text)}`] : []),
    ];
    if (notes.length > 0) {
      draw.fillStyle = dark ? "#fde68a" : "#92400e";
      draw.font = "18px system-ui, sans-serif";
      draw.fillText(notes.join(" · "), 40, y0 + 450);
    }
    // Something that moves, as a CSS animation would.
    if (moves(tab)) {
      const span = Math.max(100, pageW - 160);
      const step = (tab.scene.frames * 9) % (span * 2);
      const x = 80 + (step < span ? step : span * 2 - step);
      draw.fillStyle = "#f59e0b";
      draw.beginPath();
      draw.arc(x, Math.min(pageH - 60, y0 + 500), 26, 0, Math.PI * 2);
      draw.fill();
    }
    const data = canvas.toDataURL(png ? "image/png" : "image/jpeg", sharp ? 0.85 : 0.6);
    return data.slice(data.indexOf(",") + 1);
  };

  /** Send each follower that may have one a new picture (the newest; never a backlog). */
  const pictures = () => {
    for (const [thread, browser] of browsers) {
      for (const [id, follower] of browser.followers) {
        if (follower.waiting !== null) continue;
        const tab = browser.tabs.find((entry) => entry.id === id);
        if (tab === undefined) continue;
        const moving = moves(tab);
        if (!moving && !tab.dirty && follower.still) continue;
        // While the page changes: a smaller, rougher picture; once it settled: one sharp still.
        const sharp = !moving;
        const shrink = sharp ? 1 : 0.5;
        const width = Math.max(1, Math.round(follower.width * shrink));
        const height = Math.max(1, Math.round(follower.height * shrink));
        tab.scene.frames += 1;
        tab.dirty = false;
        follower.still = sharp;
        follower.seq += 1;
        follower.waiting = follower.seq;
        const jpeg = picture(browser, tab, width, height, sharp);
        tellFor(thread)({ browser_frame: { thread, tab: id, seq: follower.seq, width, height, sharp, jpeg } });
      }
    }
  };
  let ticking: ReturnType<typeof setInterval> | null = null;
  const tick = () => {
    const anyone = [...browsers.values()].some((browser) => browser.followers.size > 0);
    if (anyone && ticking === null) ticking = setInterval(pictures, 33);
    if (!anyone && ticking !== null) {
      clearInterval(ticking);
      ticking = null;
    }
  };

  // ───────── what is done to the page ─────────

  const inputOn = (browser: Browser, tab: Tab, input: BrowserInput) => {
    if ((browser.state.dialogs ?? []).some((dialog) => dialog.tab === tab.id)) throw new Error(ASKS_FIRST);
    const scene = tab.scene;
    // Positions come as at 100%: the engine divides them by the zoom.
    const zoom = zoomOf(browser);
    if ("mouse" in input) {
      const { action, button, clicks } = input.mouse;
      const [x, y] = [input.mouse.x / zoom, input.mouse.y / zoom];
      if (action !== "press") return;
      const which = button === "right" ? "right click" : (clicks ?? 1) >= 2 ? "double click" : "click";
      scene.click = `${which} at ${Math.round(x)}, ${Math.round(y)}`;
      const top = BUTTON.y - scene.scrolled;
      if (button === "left" && x >= BUTTON.x && x <= BUTTON.x + BUTTON.width && y >= top && y <= top + BUTTON.height) {
        ask(browser, tab, "confirm", "Delete order 1042? This cannot be undone.");
      }
    } else if ("wheel" in input) {
      scene.scrolled = Math.max(0, Math.min(400, scene.scrolled + input.wheel.dy / zoom));
    } else if ("key" in input) {
      const { key, down, modifiers } = input.key;
      if (!down || modifiers?.ctrl === true || modifiers?.alt === true || modifiers?.meta === true) return;
      if (key === "Backspace") scene.typed = scene.typed.slice(0, -1);
      else if (key === "Enter") scene.typed = "";
      else if (Array.from(key).length === 1) scene.typed += key;
    } else {
      scene.typed += input.text.text;
    }
    changed(tab);
  };
  const ask = (browser: Browser, tab: Tab, kind: string, text: string) => {
    const dialog: BrowserDialog = { tab: tab.id, kind, text, default_text: kind === "prompt" ? "1042" : "" };
    browser.state = { ...browser.state, dialogs: [...(browser.state.dialogs ?? []).filter((one) => one.tab !== tab.id), dialog] };
    tellState(browser.state.thread);
  };
  const threadOf = (thread: string) => {
    if (!exists(thread)) throw new Error("There is no such thread.");
    return browserOf(thread);
  };

  const answer = async (req: Request, place: Place): Promise<Response> => {
    if (typeof req === "string") throw new Error("Not a browser request.");
    if ("browser_status" in req) {
      await pause(60);
      return { browser_status: statusOf(place) };
    }
    if ("browser_install" in req) {
      const setup = setupOf(place);
      if (setup.root) throw new Error(AS_ROOT);
      if (!running(setup)) {
        setup.stop = false;
        setup.installing = { step: "fetching", have: 0, total: place === "server" ? PINNED.linux : PINNED.windows, version: PINNED.version };
        tellPlace(place, { browser_install: { ...setup.installing } });
        void download(place);
      }
      return { browser_status: statusOf(place) };
    }
    if ("browser_install_cancel" in req) {
      const setup = setupOf(place);
      if (running(setup)) setup.stop = true;
      return "ok";
    }
    if ("browser_remove" in req) {
      const setup = setupOf(place);
      if (running(setup)) throw new Error(REMOVE_WHILE_DOWNLOADING);
      await pause(80);
      setup.downloaded = false;
      setup.installing = null;
      return { browser_status: statusOf(place) };
    }
    if ("browser_tabs" in req) {
      const { thread } = req.browser_tabs;
      const browser = threadOf(thread);
      return {
        browser_tabs: {
          thread,
          tabs: browser.tabs.map(shape),
          ...(browser.current !== null ? { current: browser.current } : {}),
          state: dressed(thread),
        },
      };
    }
    if ("browser_servers" in req) {
      const { thread } = req.browser_servers;
      threadOf(thread);
      await pause(40);
      return { browser_servers: { thread, servers: structuredClone(servers.get(thread) ?? []) } };
    }
    if ("browser_keep" in req) {
      const { thread, keep } = req.browser_keep;
      const browser = threadOf(thread);
      if (options.archived?.(thread) === true) throw new Error(ARCHIVED);
      await pause(120);
      browser.state = { ...browser.state, kept: keep };
      const project = projectOf(thread);
      // Its open tabs close and open again at their addresses, where it now opens pages.
      if (browser.tabs.length > 0) {
        const urls = browser.tabs.map((tab) => tab.url);
        browser.tabs = [];
        browser.followers.clear();
        for (const url of urls) addTab(browser, url);
        browser.current = browser.tabs[0]?.id ?? null;
        if (keep && project !== null) keptFor.add(project);
        tick();
        tellTabs(thread);
      }
      tellState(thread);
      return "ok";
    }
    if ("browser_forget" in req) {
      const { thread } = req.browser_forget;
      threadOf(thread);
      await pause(200);
      const project = projectOf(thread);
      if (project === null) return "ok";
      keptFor.delete(project);
      const all = options.threads?.() ?? [...browsers.keys()];
      for (const other of all.filter((one) => projectOf(one) === project)) {
        const browser = browserOf(other);
        // The threads whose pages were where the sign-ins were kept: their tabs closed.
        if (browser.state.kept === true && browser.tabs.length > 0) {
          browser.tabs = [];
          browser.current = null;
          browser.followers.clear();
          browser.state = { ...browser.state, control: "ai", dialogs: [], said: FORGOTTEN };
          tellTabs(other);
        }
        tellState(other);
      }
      tick();
      return "ok";
    }
    if ("browser_open" in req) {
      const { thread } = req.browser_open;
      const browser = threadOf(thread);
      const address = addressOf(req.browser_open);
      const setup = setupOf(placeOf(thread));
      if (setup.root) throw new Error(AS_ROOT);
      if (noBrowser && !setup.downloaded) {
        await pause(400);
        throw new Error(NO_BROWSER);
      }
      if (noBrowser && setup.lacks && placeOf(thread) === "server") {
        throw new Error("The browser cannot start: this computer lacks libnss3.so, which it needs. `octet browser status` says what to install.");
      }
      const first = browser.tabs.length === 0;
      if (!first) needControl(browser);
      if (!started) {
        await pause(900);
        started = true;
      } else {
        await pause(250);
      }
      if (first && browser.state.control !== "person") {
        browser.state = { ...browser.state, control: "person", said: FIRST_PAGE };
      } else {
        browser.state = { ...browser.state, said: null };
      }
      const tab = addTab(browser, address);
      // A thread that keeps its sign-ins opens its project's browser, which keeps them from now on.
      const project = projectOf(thread);
      if (browser.state.kept === true && project !== null) keptFor.add(project);
      tellTabs(thread);
      tellState(thread);
      // With `browser_more` the page loads while the tab says so, and can be stopped (`load: "stopped"`).
      const how = moreAt(thread) ? await load(thread, tab, loadMs(address)) : "loaded";
      const loaded = address.includes("refused") ? { failed: { text: "net::ERR_CONNECTION_REFUSED" } } : how;
      return { browser_tab: { tab: shape(tab), load: loaded } };
    }
    if ("browser_attach" in req) {
      const { thread, tab: id, width, height } = req.browser_attach;
      const browser = threadOf(thread);
      const tab = tabIn(browser, id);
      const before = browser.followers.get(id);
      // Following again (another size): the newest picture comes at once.
      browser.followers.set(id, { width, height, waiting: null, seq: before?.seq ?? 0, still: false });
      changed(tab);
      tick();
      return { browser_tab: { tab: shape(tab) } };
    }
    if ("browser_detach" in req) {
      const { thread, tab } = req.browser_detach;
      browsers.get(thread)?.followers.delete(tab);
      tick();
      return "ok";
    }
    if ("browser_ack" in req) {
      const { thread, tab, seq } = req.browser_ack;
      const follower = browsers.get(thread)?.followers.get(tab);
      if (follower !== undefined && follower.waiting === seq) follower.waiting = null;
      return "ok";
    }
    if ("browser_input" in req) {
      const { thread, tab: id, input } = req.browser_input;
      const browser = threadOf(thread);
      needControl(browser);
      inputOn(browser, tabIn(browser, id), input);
      return "ok";
    }
    if ("browser_control" in req) {
      const { thread, take } = req.browser_control;
      const browser = threadOf(thread);
      browser.state = { ...browser.state, control: take ? "person" : "ai", said: null };
      tellState(thread);
      return "ok";
    }
    if ("browser_go" in req) {
      const { thread, tab: id, go: where } = req.browser_go;
      const browser = threadOf(thread);
      needControl(browser);
      const tab = tabIn(browser, id);
      if ("stop" in where || "hard_reload" in where) needMore(thread);
      // Stop: the page stops loading; whatever waited for it answers (`browser_go` "ok", `browser_open` "stopped").
      if ("stop" in where) {
        tab.loading?.stop();
        return { browser_tab: { tab: shape(tab) } };
      }
      if (moreAt(thread) && ("address" in where || "reload" in where || "hard_reload" in where)) {
        // The address changes as the page starts loading; the tabs say it loads until it is done or stopped.
        if ("address" in where) go(tab, addressOf({ address: where.address.address }));
        if ("hard_reload" in where) tab.hard += 1;
        tab.find = null;
        await load(thread, tab, loadMs(tab.url));
        tellTabs(thread);
        return "ok";
      }
      // A page takes a moment to load (the pane's loading bar shows meanwhile).
      if ("address" in where || "reload" in where) await pause(LOAD_MS);
      if ("address" in where) go(tab, addressOf({ address: where.address.address }));
      else if ("back" in where) {
        if (tab.at > 0) tab.at -= 1;
      } else if ("forward" in where) {
        if (tab.at < tab.history.length - 1) tab.at += 1;
      }
      if (!("address" in where)) {
        tab.url = tab.history[tab.at] ?? tab.url;
        tab.title = titleOf(tab.url);
        changed(tab);
      }
      tellTabs(thread);
      return "ok";
    }
    if ("browser_close" in req) {
      const { thread, tab: id } = req.browser_close;
      const browser = threadOf(thread);
      needControl(browser);
      tabIn(browser, id);
      browser.tabs = browser.tabs.filter((tab) => tab.id !== id);
      browser.followers.delete(id);
      if (browser.current === id) browser.current = browser.tabs[browser.tabs.length - 1]?.id ?? null;
      const dialogs = browser.state.dialogs ?? [];
      if (dialogs.some((dialog) => dialog.tab === id)) {
        browser.state = { ...browser.state, dialogs: dialogs.filter((dialog) => dialog.tab !== id) };
        tellState(thread);
      }
      tick();
      tellTabs(thread);
      return "ok";
    }
    if ("browser_set" in req) {
      const { thread, width, height, dark, mobile, zoom } = req.browser_set;
      const browser = threadOf(thread);
      if (zoom !== undefined) needMore(thread);
      needControl(browser);
      // The zoom: the nearest level, left out of the state at 100.
      const zoomed = zoom === undefined ? browser.state.zoom : nearest(zoom);
      const { zoom: _was, ...rest } = browser.state;
      browser.state = {
        ...rest,
        ...(width !== undefined ? { width } : {}),
        ...(height !== undefined ? { height } : {}),
        ...(dark !== undefined ? { dark } : {}),
        ...(mobile !== undefined ? { mobile } : {}),
        ...(zoomed !== undefined && zoomed !== 100 ? { zoom: zoomed } : {}),
      };
      for (const tab of browser.tabs) changed(tab);
      tellState(thread);
      return "ok";
    }
    if ("browser_dialog" in req) {
      const { thread, tab: id, accept, text } = req.browser_dialog;
      const browser = threadOf(thread);
      needControl(browser);
      const tab = tabIn(browser, id);
      const dialogs = browser.state.dialogs ?? [];
      if (!dialogs.some((dialog) => dialog.tab === id)) throw new Error(NOT_ASKING);
      browser.state = { ...browser.state, dialogs: dialogs.filter((dialog) => dialog.tab !== id) };
      tab.scene.answer = accept ? (text !== undefined && text !== "" ? `OK, "${text}"` : "OK") : "Cancel";
      changed(tab);
      tellState(thread);
      return "ok";
    }
    if ("browser_find" in req) {
      const { thread, tab: id, text, forward = true, fresh: again = false } = req.browser_find;
      const browser = threadOf(thread);
      needMore(thread);
      needControl(browser);
      const tab = tabIn(browser, id);
      if ((browser.state.dialogs ?? []).some((dialog) => dialog.tab === id)) throw new Error(ASKS_FIRST);
      await pause(40);
      const matches = countOf(tab, text);
      if (matches === 0) {
        tab.find = null;
        changed(tab);
        return { browser_found: { matches: 0, current: 0 } };
      }
      const before = tab.find;
      // A new text (or `fresh`): the first match; else the next or previous, going round.
      const current =
        again || before === null || before.text !== text || before.current === 0
          ? 1
          : forward
            ? (before.current % matches) + 1
            : ((before.current - 2 + matches) % matches) + 1;
      tab.find = { text, current };
      changed(tab);
      return { browser_found: { matches, current } };
    }
    if ("browser_find_stop" in req) {
      const { thread, tab: id } = req.browser_find_stop;
      const browser = threadOf(thread);
      needMore(thread);
      needControl(browser);
      const tab = tabIn(browser, id);
      tab.find = null;
      changed(tab);
      return "ok";
    }
    if ("browser_shot" in req) {
      const { thread, tab: id } = req.browser_shot;
      const browser = threadOf(thread);
      needMore(thread);
      const tab = tabIn(browser, id);
      if ((browser.state.dialogs ?? []).some((dialog) => dialog.tab === id)) throw new Error(ASKS_FIRST);
      await pause(120);
      // The page as shown, at the view's own size (allowed whoever has the browser).
      return { browser_shot: { png: picture(browser, tab, browser.state.width, browser.state.height, true, true) } };
    }
    throw new Error("Not a browser request.");
  };

  const seed = (thread: string, urls: string[], control: "ai" | "person" = "ai") => {
    const browser = browserOf(thread);
    for (const url of urls) addTab(browser, url);
    browser.current = browser.tabs[0]?.id ?? null;
    browser.state = { ...browser.state, control };
    started = true;
  };
  const serve = (thread: string, list: LocalServer[]) => {
    servers.set(thread, structuredClone(list));
  };

  const switches = {
    browserNone: (none: boolean) => {
      noBrowser = none !== false;
      return noBrowser ? "There is no browser on the pretend computers." : "The pretend computers have a browser.";
    },
    browserStops: () => {
      started = false;
      for (const [thread, browser] of browsers) {
        const had = browser.tabs.length > 0;
        browser.tabs = [];
        browser.current = null;
        browser.followers.clear();
        browser.named = 0;
        browser.state = { ...fresh(thread), kept: browser.state.kept, ...(had ? { said: DIED } : {}) };
        if (had) {
          tellTabs(thread);
          tellState(thread);
        }
      }
      tick();
      return "The browser stopped by itself.";
    },
    browserAi: (thread = "t1") => {
      if (!exists(thread)) return `There is no thread ${thread}.`;
      const browser = browserOf(thread);
      const tab = addTab(browser, "http://localhost:3000/");
      browser.current = tab.id;
      tellTabs(thread);
      return `The AI opened ${tab.url} in ${thread} (${tab.id}).`;
    },
    browserDialog: (thread = "t3", kind = "alert") => {
      const browser = browsers.get(thread);
      const tab = browser?.tabs.find((entry) => entry.id === browser.current) ?? browser?.tabs[0];
      if (browser === undefined || tab === undefined) return `Nothing is open in ${thread}.`;
      const text = kind === "prompt" ? "Which order number?" : kind === "confirm" ? "Leave this page? What you typed is lost." : "Your session ends in 2 minutes.";
      ask(browser, tab, kind, text);
      return `The page in ${thread} asks: ${text}`;
    },
    browserPage: (thread = "t3") => {
      const browser = browsers.get(thread);
      if (browser === undefined || browser.tabs.length === 0) return `Nothing is open in ${thread}.`;
      return browser.tabs
        .map((tab) => `${tab.id} ${tab.url}: picture ${tab.scene.frames}, ${tab.scene.click}, typed "${tab.scene.typed}"${tab.scene.answer !== "" ? `, answered ${tab.scene.answer}` : ""}`)
        .join("; ");
    },
    browserServer: (thread = "t1", port = 5173, program: string | false = "node") => {
      if (!exists(thread)) return `There is no thread ${thread}.`;
      const now = (servers.get(thread) ?? []).filter((server) => server.port !== port);
      if (program !== false) now.push({ port, program, since: new Date().toISOString() });
      servers.set(thread, now.sort((a, b) => a.port - b.port));
      return program === false ? `${thread} runs no server on ${port} any more.` : `${thread} runs ${program} on ${port}.`;
    },
    browserDownloadFails: (text: string = STOPPED_PART_WAY, place: Place = "here") => {
      setupOf(place).fails = text;
      return `The next download of Google's browser stops part-way: ${text}`;
    },
    browserLacks: (lacks: boolean) => {
      setupOf("server").lacks = lacks !== false;
      return lacks !== false ? "Server lacks what the downloaded browser needs." : "Server has what the downloaded browser needs.";
    },
    browserSlow: (thread = "t3") => {
      const browser = browsers.get(thread);
      const tab = browser?.tabs.find((entry) => entry.id === browser.current) ?? browser?.tabs[0];
      if (browser === undefined || tab === undefined) return `Nothing is open in ${thread}.`;
      if (!moreAt(thread)) return "This engine cannot say that a page loads (it lacks browser_more).";
      void load(thread, tab, SLOW_MS);
      return `The page of ${tab.id} in ${thread} keeps loading for ${SLOW_MS / 1000} s (Stop stops it).`;
    },
    browserRoot: (root: boolean, place: Place = "server") => {
      setupOf(place).root = root !== false;
      return root !== false ? `Octet runs as root on ${place === "server" ? "Server" : "this computer"}.` : "Octet runs as an ordinary user.";
    },
  } as Record<string, (...args: never[]) => string>;

  return {
    request: (req, place = "here") =>
      typeof req !== "string" && Object.keys(req)[0]?.startsWith("browser_") === true ? answer(req, place) : null,
    seed,
    serve,
    switches,
  };
}
