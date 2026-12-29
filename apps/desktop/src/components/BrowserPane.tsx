// A thread's browser, beside the conversation in the place of the changes
// (or in the phone layout over it). The browser runs on the thread's
// computer; this pane shows pictures of its page, and while the person has
// taken it over, passes on their clicks and keys. The page keeps its own size
// whatever the pane's (B10): its picture is scaled to fit.

import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";

import { addressFor, COULD_NOT_OPEN, isLoopbackHost } from "../lib/addressbar";
import { displayForwardedUrl, forwardedUrl, parseLoopbackPort } from "../lib/portforward";
import { isImeEvent } from "../lib/ime";
import {
  ABOUT_TITLE,
  aboutLines,
  askedLine,
  awayLine,
  barState,
  buttonOf,
  clampWidth,
  Clicks,
  DEVICE_BAR_KEY,
  dialogHeading,
  EMPTY,
  EMPTY_LOOK,
  EMPTY_TITLE,
  FIRST_SIZE,
  fitInto,
  follows,
  FORGET,
  FORGET_ASK,
  isLeaveKey,
  jpegBytes,
  KEEP_TITLE,
  keepZoom,
  KEPT_TOLD_KEY,
  keptOffers,
  keptTold,
  keyInput,
  modifiersOf,
  moreMenu,
  NO_BROWSER_SAID,
  NO_ZOOM,
  offersFor,
  Pacer,
  paneShows,
  pasted,
  phoneTyped,
  pinch,
  recentFrom,
  recentKey,
  recentLabel,
  sameSize,
  SCHEME_KEY,
  schemeDark,
  schemeShown,
  serverEntries,
  serverOffers,
  serverRow,
  SERVERS_EVERY_MS,
  setupBlocks,
  setupShows,
  shownTab,
  switchAsk,
  SIZES,
  sizeLabel,
  sizeOf,
  tabStrip,
  TAKE_OVER_TO_CHANGE,
  TAKE_OVER_TO_TYPE,
  toPage,
  wantedSize,
  wheelPixels,
  WIDTH_KEY,
  withoutRecent,
  withRecent,
  type Fit,
  type Frame,
  type MoreEntry,
  type PageSize,
  type Scheme,
  type ServerEntry,
  type SetupShows,
  type TabEntry,
  type Touch2,
  type Zoom,
} from "../lib/browser";
import {
  FIND_KEYS,
  FIND_MOST,
  FIND_WAIT_MS,
  findCount,
  HARD_RELOAD_KEYS,
  paneKey,
  savesFiles,
  SHOT_TITLE,
  ZOOM_SHOWN_MS,
  zoomIn,
  zoomOf,
  zoomOut,
  zoomWords,
  type PageFound,
  type PaneKey,
} from "../lib/browsermore";
import { awayKind, offeredFor } from "../lib/machines";
import { submenuPlace } from "../lib/menu";
import { useNarrow } from "../lib/narrow";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { atTheComputer, onPhone } from "../lib/phone";
import {
  ackBrowserFrame,
  answerBrowserDialog,
  browserInput,
  browserOf,
  browserSetupOf,
  canBrowseMore,
  findInBrowser,
  stopBrowserPage,
  stopFindingInBrowser,
  takeBrowserShot,
  zoomBrowser,
  canKeepSignIns,
  canListServers,
  canPortForward,
  canSetUpBrowser,
  cancelBrowserInstall,
  chooseBrowserTab,
  clearBrowserProblem,
  closeBrowserTab,
  connectionOf,
  followBrowser,
  forgetSignIns,
  getState,
  goInBrowser,
  installBrowser,
  keepSignedIn,
  loadBrowserServers,
  loadBrowserStatus,
  machineOf,
  nobodyHere,
  onBrowserFrame,
  openInBrowser,
  openLink,
  portForwardStart,
  portForwardStop,
  remember,
  remembered,
  localServersOf,
  setBrowserSize,
  standInName,
  takeBrowser,
  toast,
  unfollowBrowser,
  useStore,
} from "../lib/store";
import type { BrowserDialog, BrowserModifiers, BrowserState, LocalServer, ThreadSnapshot } from "../lib/types";
import { BackButton } from "./Back";
import { Button, Dialog, Icon, Popover, Spinner, type IconName } from "./ui";

// ───────────────────────── the numbers, for measuring ─────────────────────────

/**
 * What the pane counted since the window opened, for measuring in the real
 * app (`octetBrowserStats()` in the developer tools' console): pictures
 * received, drawn and dropped, pictures drawn in the last second, the time
 * decoding takes, and the time from a click to the first picture drawn after it.
 */
const stats = { received: 0, drawn: 0, dropped: 0, decodeMs: 0, drawnAt: [] as number[], clickAt: 0, clickToPicture: [] as number[] };
(globalThis as { octetBrowserStats?: unknown }).octetBrowserStats = () => {
  const now = performance.now();
  const recent = stats.drawnAt.filter((at) => now - at < 1000).length;
  const clicks = stats.clickToPicture.slice(-20);
  return {
    received: stats.received,
    drawn: stats.drawn,
    dropped: stats.dropped,
    picturesInTheLastSecond: recent,
    decodeMsAverage: stats.drawn > 0 ? Math.round((stats.decodeMs / stats.drawn) * 10) / 10 : null,
    clickToPictureMs: clicks.map((ms) => Math.round(ms)),
  };
};

// ───────────────────────── small pieces ─────────────────────────

function subscribeHidden(listener: () => void): () => void {
  if (typeof document === "undefined" || typeof document.addEventListener !== "function") return () => undefined;
  document.addEventListener("visibilitychange", listener);
  return () => document.removeEventListener("visibilitychange", listener);
}

/** Whether the window is hidden (minimised, another app in front on a phone). */
function useHidden(): boolean {
  return useSyncExternalStore(
    subscribeHidden,
    () => document.hidden,
    () => false,
  );
}

function rememberedWidth(): number {
  const kept = Number(remembered(WIDTH_KEY));
  return Number.isFinite(kept) && kept > 0 ? kept : 560;
}

/** A picture taken in: an `ImageBitmap` where there is one (it is decoded off the page's own work), else an image. */
async function decode(frame: Frame): Promise<ImageBitmap | HTMLImageElement | null> {
  const bytes = jpegBytes(frame.jpeg);
  if (bytes === null) return null;
  const blob = new Blob([bytes], { type: "image/jpeg" });
  if (typeof createImageBitmap === "function") return createImageBitmap(blob);
  const address = URL.createObjectURL(blob);
  try {
    const image = new Image();
    image.src = address;
    await image.decode();
    return image;
  } finally {
    URL.revokeObjectURL(address);
  }
}

/** Where the page asks something: its question over the picture, answered with control. */
function PageQuestion({
  dialog,
  thread,
  canAnswer,
  canTakeOver,
}: {
  dialog: BrowserDialog;
  thread: string;
  canAnswer: boolean;
  canTakeOver: boolean;
}) {
  const [text, setText] = useState(dialog.default_text ?? "");
  const [sending, setSending] = useState(false);
  useEffect(() => setText(dialog.default_text ?? ""), [dialog.tab, dialog.text, dialog.default_text]);
  const answer = async (accept: boolean) => {
    if (sending) return;
    setSending(true);
    await answerBrowserDialog(thread, dialog.tab, accept, dialog.kind === "prompt" && accept ? text : undefined);
    setSending(false);
  };
  if (!canAnswer) {
    const line = askedLine(dialog);
    return (
      <div className="browser-question browser-question-quiet" role="status">
        <Icon name="info" size={14} />
        <span>{canTakeOver ? line : line.replace(/ The AI answers it, or take over\.$/, " The AI answers it.")}</span>
      </div>
    );
  }
  return (
    <div className="browser-question" role="alertdialog" aria-label={dialogHeading(dialog.kind)}>
      <p className="browser-question-head">{dialogHeading(dialog.kind)}</p>
      <p className="browser-question-text">{dialog.text}</p>
      {dialog.kind === "prompt" && (
        <input
          className="text-input"
          value={text}
          autoFocus
          aria-label="Your answer to the page"
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (isImeEvent(event)) return;
            if (event.key === "Enter") void answer(true);
          }}
        />
      )}
      <div className="browser-question-actions">
        {dialog.kind !== "alert" && (
          <Button size="small" disabled={sending} onClick={() => void answer(false)}>
            Cancel
          </Button>
        )}
        <Button kind="primary" size="small" disabled={sending} autoFocus={dialog.kind !== "prompt"} onClick={() => void answer(true)}>
          OK
        </Button>
      </div>
    </div>
  );
}

// ───────────────────────── the picture ─────────────────────────

/** Keep a pointer's events on the picture while it is down (a pointer that is already gone cannot be captured). */
function capture(event: ReactPointerEvent<Element>): void {
  try {
    event.currentTarget.setPointerCapture(event.pointerId);
  } catch {
    // (Its events still come while it is over the picture.)
  }
}

interface PictureProps {
  thread: string;
  tab: string;
  page: PageSize;
  /** Follow the tab (the pane is seen and its computer is reached). */
  seen: boolean;
  connection: number;
  /** The person has the browser and this device may act. */
  use: boolean;
  /** This device may act there (else it only watches). */
  mayAct: boolean;
  /** Said when the picture is used without control. */
  onNudge: () => void;
  /** Take the keyboard to the address bar (F6). */
  onLeave: () => void;
  keysRef: React.RefObject<HTMLTextAreaElement | null>;
}

function Picture({ thread, tab, page, seen, connection, use, mayAct, onNudge, onLeave, keysRef }: PictureProps) {
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [room, setRoom] = useState<PageSize>({ width: 0, height: 0 });
  const [zoom, setZoom] = useState<Zoom>(NO_ZOOM);
  const [focused, setFocused] = useState(false);
  const fit: Fit = fitInto(page, room);
  /** The size asked of the engine, once settled (the pane's size changes in many small steps while dragged). */
  const [asked, setAsked] = useState<PageSize | null>(null);
  const wanted = fit.width > 0 ? wantedSize(fit, typeof window !== "undefined" ? window.devicePixelRatio : 1, page) : null;
  const askedRef = useRef<PageSize | null>(null);
  const following = useRef(false);
  const useRef_ = useRef(use);
  useRef_.current = use;

  // How much room there is.
  useEffect(() => {
    const element = box.current;
    if (element === null) return;
    let rafId = 0;
    const measure = () => setRoom({ width: element.clientWidth, height: element.clientHeight });
    measure();
    const observer = new ResizeObserver(() => {
      if (rafId !== 0) return;
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        measure();
      });
    });
    observer.observe(element);
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
      observer.disconnect();
    };
  }, []);

  // The size asked for follows the room, a moment after it stopped changing.
  useEffect(() => {
    if (wanted === null) return;
    if (askedRef.current === null) {
      askedRef.current = wanted;
      setAsked(wanted);
      return;
    }
    if (sameSize(askedRef.current, wanted)) return;
    const later = setTimeout(() => {
      askedRef.current = wanted;
      setAsked(wanted);
    }, 250);
    return () => clearTimeout(later);
  }, [wanted?.width, wanted?.height]);

  // A new tab starts unzoomed.
  useEffect(() => setZoom(NO_ZOOM), [tab]);

  // Follow the tab while it is seen: every picture acknowledged, only the newest drawn.
  useEffect(() => {
    if (!seen || askedRef.current === null) return;
    const pacer = new Pacer();
    let ended = false;
    const draw = async (frame: Frame) => {
      const started = performance.now();
      let picture: ImageBitmap | HTMLImageElement | null = null;
      try {
        picture = await decode(frame);
      } catch {
        picture = null;
      }
      const now = performance.now();
      const { draw: shows, next } = pacer.decoded(frame, now, picture !== null);
      const place = canvas.current;
      if (shows && !ended && picture !== null && place !== null) {
        if (place.width !== frame.width || place.height !== frame.height) {
          place.width = frame.width;
          place.height = frame.height;
        }
        const ctx = place.getContext("2d");
        if (ctx !== null) {
          ctx.imageSmoothingEnabled = true;
          ctx.imageSmoothingQuality = "high";
          ctx.drawImage(picture, 0, 0, frame.width, frame.height);
        }
        stats.drawn += 1;
        stats.decodeMs += now - started;
        stats.drawnAt = [...stats.drawnAt.filter((at) => now - at < 1000), now];
        if (stats.clickAt > 0) {
          stats.clickToPicture = [...stats.clickToPicture.slice(-49), now - stats.clickAt];
          stats.clickAt = 0;
        }
      } else {
        stats.dropped += 1;
      }
      if (picture !== null && "close" in picture) picture.close();
      if (next !== null && !ended) void draw(next);
    };
    const stop = onBrowserFrame((frame) => {
      if (frame.thread !== thread || frame.tab !== tab) return;
      stats.received += 1;
      const { ack, decode: now } = pacer.receive(frame);
      ackBrowserFrame(thread, tab, ack);
      if (now !== null) void draw(now);
    });
    const size = askedRef.current;
    following.current = true;
    void followBrowser(thread, tab, size.width, size.height);
    return () => {
      ended = true;
      following.current = false;
      stop();
      unfollowBrowser(thread, tab);
    };
  }, [thread, tab, seen, connection, asked !== null]);

  // A new size while following: asked again (following again with another size changes it).
  useEffect(() => {
    if (asked === null || !following.current) return;
    void followBrowser(thread, tab, asked.width, asked.height);
  }, [asked?.width, asked?.height]);

  // ── input: mouse, wheel, touch ──

  const clicks = useRef(new Clicks());
  const pressed = useRef<"left" | "middle" | "right" | "none">("none");
  const moveFrame = useRef(0);
  const nextMove = useRef<{ x: number; y: number; modifiers: BrowserModifiers } | null>(null);
  const touches = useRef(new Map<number, { x: number; y: number; startX: number; startY: number }>());
  const touchMode = useRef<"none" | "tap" | "scroll" | "pinch">("none");
  const pinchFrom = useRef<{ zoom: Zoom; touch: Touch2 } | null>(null);

  const pointOf = (clientX: number, clientY: number) => {
    const place = canvas.current;
    if (place === null) return null;
    const rect = place.getBoundingClientRect();
    return toPage(clientX, clientY, rect, page);
  };
  const send = (input: Parameters<typeof browserInput>[2]) => browserInput(thread, tab, input);
  const takeKeys = () => keysRef.current?.focus({ preventScroll: true });

  const flushMove = () => {
    moveFrame.current = 0;
    const move = nextMove.current;
    nextMove.current = null;
    if (move === null || !useRef_.current) return;
    send({ mouse: { action: "move", x: move.x, y: move.y, button: pressed.current, modifiers: move.modifiers } });
  };

  const onPointerDown = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (event.pointerType === "touch") return touchDown(event);
    takeKeys();
    if (!use) {
      onNudge();
      return;
    }
    const point = pointOf(event.clientX, event.clientY);
    if (point === null) return;
    event.preventDefault();
    capture(event);
    const button = buttonOf(event.button);
    pressed.current = button;
    const count = clicks.current.press(point.x, point.y, button, event.timeStamp);
    stats.clickAt = performance.now();
    send({ mouse: { action: "press", ...point, button, clicks: count, modifiers: modifiersOf(event) } });
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (event.pointerType === "touch") return touchMove(event);
    if (!use) return;
    const point = pointOf(event.clientX, event.clientY);
    if (point === null) return;
    // At most one move per frame: the newest wins.
    nextMove.current = { ...point, modifiers: modifiersOf(event) };
    if (moveFrame.current === 0) moveFrame.current = requestAnimationFrame(flushMove);
  };
  const onPointerUp = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (event.pointerType === "touch") return touchUp(event);
    if (!use || pressed.current === "none") return;
    const point = pointOf(event.clientX, event.clientY);
    const button = pressed.current;
    pressed.current = "none";
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    if (point === null) return;
    // (A move still waiting goes first.)
    if (moveFrame.current !== 0) {
      cancelAnimationFrame(moveFrame.current);
      flushMove();
    }
    send({ mouse: { action: "release", ...point, button, clicks: clicks.current.now(), modifiers: modifiersOf(event) } });
  };

  // The wheel, heard with `passive: false` so the pane itself does not scroll.
  useEffect(() => {
    const place = canvas.current;
    if (place === null) return;
    const onWheel = (event: WheelEvent) => {
      if (!useRef_.current) return;
      event.preventDefault();
      const point = pointOf(event.clientX, event.clientY);
      if (point === null) return;
      send({
        wheel: {
          ...point,
          dx: wheelPixels(event.deltaX, event.deltaMode, page.width),
          dy: wheelPixels(event.deltaY, event.deltaMode, page.height),
          modifiers: modifiersOf(event),
        },
      });
    };
    place.addEventListener("wheel", onWheel, { passive: false });
    return () => place.removeEventListener("wheel", onWheel);
  });

  // Touch: a tap is a click, one finger dragged scrolls the page, two fingers zoom and move the picture only.
  const localOf = (x: number, y: number) => {
    const rect = box.current?.getBoundingClientRect();
    return { x: x - (rect?.left ?? 0) - fit.left, y: y - (rect?.top ?? 0) - fit.top };
  };
  const twoOf = (): Touch2 | null => {
    const [a, b] = [...touches.current.values()];
    if (a === undefined || b === undefined) return null;
    const one = localOf(a.x, a.y);
    const two = localOf(b.x, b.y);
    return { ax: one.x, ay: one.y, bx: two.x, by: two.y };
  };
  const touchDown = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    event.preventDefault();
    capture(event);
    touches.current.set(event.pointerId, { x: event.clientX, y: event.clientY, startX: event.clientX, startY: event.clientY });
    if (touches.current.size === 1) touchMode.current = "tap";
    if (touches.current.size === 2) {
      touchMode.current = "pinch";
      const two = twoOf();
      pinchFrom.current = two === null ? null : { zoom, touch: two };
    }
  };
  const touchMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const known = touches.current.get(event.pointerId);
    if (known === undefined) return;
    const [dx, dy] = [event.clientX - known.x, event.clientY - known.y];
    known.x = event.clientX;
    known.y = event.clientY;
    if (touchMode.current === "pinch") {
      const two = twoOf();
      if (two !== null && pinchFrom.current !== null) setZoom(pinch(pinchFrom.current.zoom, pinchFrom.current.touch, two, fit));
      return;
    }
    if (touchMode.current === "tap" && Math.hypot(known.x - known.startX, known.y - known.startY) > 8) touchMode.current = "scroll";
    if (touchMode.current !== "scroll") return;
    if (!use) return;
    const rect = canvas.current?.getBoundingClientRect();
    const scale = rect !== undefined && rect.width > 0 ? rect.width / page.width : 1;
    const point = pointOf(event.clientX, event.clientY);
    if (point === null) return;
    // The finger drags the page: down is scrolling up.
    send({ wheel: { ...point, dx: -dx / scale, dy: -dy / scale } });
  };
  const touchUp = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const known = touches.current.get(event.pointerId);
    touches.current.delete(event.pointerId);
    if (known === undefined) return;
    if (touchMode.current === "tap" && touches.current.size === 0) {
      if (!use) onNudge();
      else {
        const point = pointOf(known.x, known.y);
        if (point !== null) {
          stats.clickAt = performance.now();
          send({ mouse: { action: "press", ...point, button: "left", clicks: 1 } });
          send({ mouse: { action: "release", ...point, button: "left", clicks: 1 } });
        }
      }
    }
    if (touches.current.size === 0) {
      touchMode.current = "none";
      pinchFrom.current = null;
      setZoom((now) => keepZoom(now, fit));
    }
  };

  // ── input: keys ──

  const composing = useRef(false);
  const onKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent;
    const like = { ...native, key: native.key, code: native.code, ctrlKey: native.ctrlKey, altKey: native.altKey, metaKey: native.metaKey, shiftKey: native.shiftKey, isComposing: native.isComposing || composing.current, keyCode: native.keyCode, altGraph: native.getModifierState?.("AltGraph") === true };
    const input = keyInput(like, true);
    if (input === "octet") {
      if (isLeaveKey(like)) {
        event.preventDefault();
        onLeave();
      }
      // The others (Ctrl+', Ctrl+`, Ctrl+N, …) are the app's.
      return;
    }
    // A paste: left to this device, whose paste event brings its own clipboard (`onPaste`), never sent as a key.
    if (input === "paste") return;
    if (input === null) return;
    // Without control the keys stay the app's (Escape goes back), and a key that would type says how to take over.
    if (!use) {
      if (native.key !== "Escape" && !native.repeat && (native.key.length === 1 || native.key === "Enter")) onNudge();
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    send(input);
  };
  const onKeyUp = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent;
    const like = { key: native.key, code: native.code, ctrlKey: native.ctrlKey, altKey: native.altKey, metaKey: native.metaKey, shiftKey: native.shiftKey, isComposing: native.isComposing || composing.current, keyCode: native.keyCode, altGraph: native.getModifierState?.("AltGraph") === true };
    const input = keyInput(like, false);
    if (input === "octet" || input === "paste" || input === null) return;
    event.preventDefault();
    event.stopPropagation();
    if (use) send(input);
  };
  /** What came into the hidden box without a key the page was sent (a phone's keyboard, dictation): sent as text. */
  const onInput = (event: FormEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent as InputEvent;
    const area = event.currentTarget;
    if (composing.current || native.isComposing) return;
    const typed = phoneTyped(native.inputType ?? "insertText", native.data ?? area.value, false);
    area.value = "";
    if (!use) {
      if (typed.length > 0) onNudge();
      return;
    }
    for (const input of typed) send(input);
  };
  /**
   * A paste into the page, however it was asked for (the keys, a menu, a
   * phone's keyboard): this device's clipboard text goes as one text input.
   * It is kept nowhere: not in the box, the state or the numbers.
   */
  const onPaste = (event: React.ClipboardEvent<HTMLTextAreaElement>) => {
    event.preventDefault();
    event.stopPropagation();
    const { send: inputs, nudge } = pasted(event.clipboardData?.getData("text/plain"), use);
    if (nudge) onNudge();
    for (const input of inputs) send(input);
  };
  const onCompositionEnd = (event: React.CompositionEvent<HTMLTextAreaElement>) => {
    composing.current = false;
    const text = event.data;
    event.currentTarget.value = "";
    if (text === "") return;
    if (!use) {
      onNudge();
      return;
    }
    send({ text: { text } });
  };

  const placed = {
    left: fit.left,
    top: fit.top,
    width: fit.width,
    height: fit.height,
    transform: zoom.scale !== 1 || zoom.x !== 0 || zoom.y !== 0 ? `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.scale})` : undefined,
  };
  return (
    <div className={`browser-picture-box ${focused ? "browser-picture-focused" : ""}`} ref={box}>
      <canvas
        ref={canvas}
        className={`browser-picture ${use ? "browser-picture-live" : ""}`}
        style={placed}
        aria-hidden="true"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onContextMenu={(event) => event.preventDefault()}
      />
      <textarea
        ref={keysRef}
        className="browser-keys browser-picture-keys"
        aria-label={
          use
            ? "The page: keys go to it. F6 takes you to the address bar."
            : mayAct
              ? "The page. Take over to click and type yourself."
              : "The page of the AI's browser."
        }
        autoCapitalize="off"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
        onFocus={() => setFocused(true)}
        onBlur={() => setFocused(false)}
        onKeyDown={onKeyDown}
        onKeyUp={onKeyUp}
        onInput={onInput}
        onCompositionStart={() => (composing.current = true)}
        onCompositionEnd={onCompositionEnd}
        onPaste={onPaste}
      />
    </div>
  );
}

// ───────────────────────── the pane ─────────────────────────

/**
 * The servers the thread's own programs run, asked again every few seconds
 * while `active` (the pane is seen and its computer reached).
 */
function useServers(thread: string, active: boolean, connection: number): readonly LocalServer[] {
  const servers = useStore((from) => localServersOf(from, thread));
  useEffect(() => {
    if (!active) return;
    let ended = false;
    let later: ReturnType<typeof setTimeout> | null = null;
    const look = async () => {
      await loadBrowserServers(thread);
      if (!ended) later = setTimeout(() => void look(), SERVERS_EVERY_MS);
    };
    void look();
    return () => {
      ended = true;
      if (later !== null) clearTimeout(later);
    };
  }, [thread, active, connection]);
  return active ? servers : [];
}

/** A button that copies a command and says so for a moment. */
function CopyButton({ text, what }: { text: string; what: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <Button
      size="small"
      aria-label={`Copy ${what}`}
      onClick={() => void navigator.clipboard.writeText(text).then(() => setCopied(true), () => undefined)}
    >
      {copied ? "Copied" : "Copy"}
    </Button>
  );
}

/** What the pane shows of the computer's browser: the download of Google's, how it goes, what a server lacks. */
function BrowserSetupBlock({ thread, shows, asking }: { thread: string; shows: SetupShows; asking: boolean }) {
  if (shows.kind === "none") return null;
  if (shows.kind === "cannot" || shows.kind === "nothing") {
    return (
      <div className="browser-setup">
        <p className="browser-state-text browser-state-problem">{shows.text}</p>
      </div>
    );
  }
  if (shows.kind === "installing") {
    return (
      <div className="browser-setup" role="status">
        <p className="browser-state-text">{shows.text}</p>
        {shows.share !== null && (
          <div
            className="browser-setup-bar"
            role="progressbar"
            aria-label="How far the download is"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(shows.share * 100)}
          >
            <div className="browser-setup-bar-done" style={{ width: `${Math.round(shows.share * 100)}%` }} />
          </div>
        )}
        {shows.cancel && (
          <Button size="small" onClick={() => void cancelBrowserInstall(thread)}>
            Cancel
          </Button>
        )}
      </div>
    );
  }
  if (shows.kind === "failed") {
    return (
      <div className="browser-setup">
        <p className="browser-state-text browser-state-problem" role="alert">
          {shows.text}
        </p>
        {shows.retry && (
          <Button kind="primary" size="small" onClick={() => void installBrowser(thread)}>
            Try again
          </Button>
        )}
        {shows.from !== null && <p className="browser-setup-from">{shows.from}</p>}
      </div>
    );
  }
  if (shows.kind === "lacks") {
    return (
      <div className="browser-setup">
        <p className="browser-state-text">{shows.text}</p>
        {shows.lacks.map((lack) => (
          <div key={lack.kind} className="browser-setup-lack">
            <p>{lack.text}</p>
            {lack.run !== null && lack.run !== undefined && lack.run !== "" && (
              <div className="browser-setup-run">
                <pre className="browser-setup-command">{lack.run}</pre>
                <CopyButton text={lack.run} what={lack.kind === "sandbox" ? "the lines that allow the browser's sandbox" : "the command that installs what is missing"} />
              </div>
            )}
          </div>
        ))}
        {shows.check && (
          <Button size="small" disabled={asking} onClick={() => void loadBrowserStatus(thread)}>
            {asking ? <Spinner /> : null}
            Check again
          </Button>
        )}
      </div>
    );
  }
  if (shows.kind === "newer") {
    return (
      <div className="browser-setup">
        <p className="browser-setup-from">{shows.text}</p>
        {shows.button !== null && (
          <Button size="small" onClick={() => void installBrowser(thread)}>
            {shows.button}
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className="browser-setup">
      {shows.before !== null && <p className="browser-setup-from">{shows.before}</p>}
      <p className="browser-state-text">{shows.text}</p>
      {shows.button !== null && (
        <Button kind="primary" size="small" icon="download" onClick={() => void installBrowser(thread)}>
          {shows.button}
        </Button>
      )}
      <p className="browser-setup-from">{shows.from}</p>
      {shows.notes.map((note) => (
        <p key={note} className="browser-setup-note">
          {note}
        </p>
      ))}
    </div>
  );
}

// ───────────────────────── the bar, the tabs, the menu (T3 Code's) ─────────────────────────

/** One of the bar's small icon buttons (T3 Code's ghost `icon-xs`): its words are its tooltip. */
function BarButton({
  icon,
  label,
  title,
  pressed,
  spinning,
  className,
  buttonRef,
  ...rest
}: Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "title"> & {
  icon: IconName;
  label: string;
  /** The tooltip, when it says more than the name. */
  title?: string;
  pressed?: boolean;
  spinning?: boolean;
  buttonRef?: React.Ref<HTMLButtonElement>;
}) {
  return (
    <button
      ref={buttonRef}
      type="button"
      className={["bbtn", pressed ? "bbtn-pressed" : "", className ?? ""].filter(Boolean).join(" ")}
      title={title ?? label}
      aria-label={label}
      aria-pressed={pressed}
      {...rest}
    >
      <Icon name={icon} size={14} className={spinning ? "bbtn-spin" : undefined} />
    </button>
  );
}

/** The tabs at the top of the pane, as T3 Code's panel tabs: the page's icon (a cross while hovered, where it may be closed), its host, and "+". */
function TabStrip({
  entries,
  canClose,
  onChoose,
  onCloseTab,
  newTab,
  onCancelNew,
  onClosePane,
  plus,
  onPlus,
  title,
  back,
}: {
  entries: TabEntry[];
  canClose: boolean;
  onChoose: (tab: string) => void;
  onCloseTab: (tab: string) => void;
  newTab: boolean;
  onCancelNew: () => void;
  /** With no tab at all, the strip's one tab ("Browser") closes the pane. */
  onClosePane: () => void;
  plus: boolean;
  onPlus: () => void;
  title: string | undefined;
  back: boolean;
}) {
  const one = (key: string, words: string, active: boolean, opts: { full?: string; ai?: boolean; crashed?: boolean; close?: () => void; closeLabel?: string; choose?: () => void }) => (
    <div key={key} className={`btab ${active ? "btab-active" : ""}`} title={opts.full ?? words}>
      {opts.close !== undefined ? (
        <button type="button" className="btab-icon btab-closes" aria-label={opts.closeLabel ?? `Close ${words}`} onClick={opts.close}>
          <span className="btab-mark">
            <Icon name="globe" size={12} />
            {opts.ai && <span className="btab-ai" role="img" aria-label="The AI's tab" title="The AI works in this tab" />}
          </span>
          <Icon name="x" size={12} className="btab-x" />
        </button>
      ) : (
        <span className="btab-icon">
          <span className="btab-mark">
            <Icon name="globe" size={12} />
            {opts.ai && <span className="btab-ai" role="img" aria-label="The AI's tab" title="The AI works in this tab" />}
          </span>
        </span>
      )}
      <button type="button" role="tab" aria-selected={active} className={`btab-title ${opts.crashed ? "btab-crashed" : ""}`} onClick={opts.choose}>
        {words}
        {opts.crashed && " (stopped)"}
      </button>
    </div>
  );
  // (In the phone layout the pane covers the thread: its strip is the window's top bar then.)
  const ownFrame = useWindowFrame().own;
  return (
    <div className="browser-strip" title={title} {...dragRegion(ownFrame && back)}>
      {back && <BackButton label="Back to the thread" />}
      <div className="browser-tabs" role="tablist" aria-label="The tabs of this thread's browser">
        {entries.length === 0 && !newTab && one("browser", "Browser", true, { close: onClosePane, closeLabel: "Close the browser (its pages stay open)" })}
        {entries.map((entry) =>
          one(entry.id, entry.title, entry.shown && !newTab, {
            full: entry.full,
            ai: entry.ai,
            crashed: entry.crashed,
            close: canClose ? () => onCloseTab(entry.id) : undefined,
            closeLabel: `Close ${entry.name}`,
            choose: () => onChoose(entry.id),
          }),
        )}
        {newTab && one("new", "New tab", true, { close: onCancelNew })}
      </div>
      <BarButton icon="plus" label="New tab" title={plus ? "New tab" : TAKE_OVER_TO_TYPE.replace("type an address", "open a tab")} className="bbtn-muted" disabled={!plus} onClick={onPlus} />
    </div>
  );
}

/** A sub-menu of the "⋮" menu: beside its entry (inside it on a phone's sheet), as T3 Code's MenuSub. */
function MenuSub({ label, disabled, children }: { label: string; disabled?: boolean; children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  const row = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const later = useRef<ReturnType<typeof setTimeout> | null>(null);
  const narrow = useNarrow();
  const stay = () => {
    if (later.current !== null) clearTimeout(later.current);
    later.current = null;
  };
  const leave = () => {
    stay();
    later.current = setTimeout(() => setOpen(false), 160);
  };
  useEffect(() => stay, []);
  useLayoutEffect(() => {
    if (!open || narrow || row.current === null) return;
    const entry = row.current.getBoundingClientRect();
    const size = { width: panel.current?.offsetWidth ?? 180, height: panel.current?.offsetHeight ?? 120 };
    setPlace(submenuPlace(entry, size, { width: window.innerWidth, height: window.innerHeight }));
  }, [open, narrow]);
  const first = () => requestAnimationFrame(() => panel.current?.querySelector<HTMLElement>("button:not(:disabled)")?.focus());
  return (
    <div className="menu-sub" onMouseEnter={narrow ? undefined : () => (stay(), !disabled && setOpen(true))} onMouseLeave={narrow ? undefined : leave}>
      <button
        ref={row}
        type="button"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={open}
        className="menu-item"
        disabled={disabled}
        onClick={() => setOpen((now) => !now)}
        onKeyDown={(event) => {
          if (event.key === "ArrowRight" && !narrow) {
            event.preventDefault();
            setOpen(true);
            first();
          }
        }}
      >
        <span className="menu-item-text">{label}</span>
        <Icon name={narrow && open ? "down" : "right"} size={14} className="menu-check" />
      </button>
      {open && (
        <div
          ref={panel}
          className={narrow ? "menu menu-sub-inline" : "menu menu-sub-panel"}
          role="menu"
          aria-label={label}
          style={narrow ? undefined : { left: place?.left ?? 0, top: place?.top ?? 0, visibility: place === null ? "hidden" : "visible" }}
          onKeyDown={(event) => {
            if (event.key === "ArrowLeft") {
              event.preventDefault();
              setOpen(false);
              row.current?.focus();
            }
          }}
        >
          {children}
        </div>
      )}
    </div>
  );
}

/** The "⋮" menu (T3 Code's PreviewMoreMenu): the entries of `moreMenu`, in its groups. */
function MoreMenu({
  groups,
  onDevice,
  onScheme,
  onKeep,
  onForget,
  onServer,
  onAbout,
  onFind,
  onHardReload,
  onZoom,
}: {
  groups: MoreEntry[][];
  onFind: () => void;
  onHardReload: () => void;
  /** A step in the Zoom row (the menu stays open). */
  onZoom: (step: "in" | "out" | "reset") => void;
  onDevice: () => void;
  onScheme: (scheme: Scheme) => void;
  onKeep: (on: boolean) => void;
  onForget: () => void;
  onServer: (entry: ServerEntry) => void;
  onAbout: () => void;
}) {
  return (
    <Popover
      width={240}
      align="end"
      sheet
      label="Browser menu"
      button={({ open, toggle }) => (
        <BarButton icon="more-vertical" label="Browser menu" title="More" aria-expanded={open} aria-haspopup="menu" onClick={toggle} />
      )}
    >
      {(close) => (
        <div className="menu" role="menu" aria-label="Browser menu">
          {groups.map((group, index) => (
            <div key={index} role="group">
              {index > 0 && <div className="menu-separator" role="separator" />}
              {group.map((entry) => {
                switch (entry.kind) {
                  case "find":
                    return (
                      <button key="find" type="button" role="menuitem" className="menu-item" disabled={entry.disabled} onClick={() => (close(), onFind())}>
                        <span className="menu-item-text">Find on page</span>
                        <kbd className="menu-shortcut">{FIND_KEYS}</kbd>
                      </button>
                    );
                  case "hard_reload":
                    return (
                      <button key="hard_reload" type="button" role="menuitem" className="menu-item" disabled={entry.disabled} onClick={() => (close(), onHardReload())}>
                        <span className="menu-item-text">Hard reload</span>
                        <kbd className="menu-shortcut">{HARD_RELOAD_KEYS}</kbd>
                      </button>
                    );
                  case "zoom": {
                    // T3 Code's Zoom row: the menu stays open while the zoom is changed.
                    const smaller = zoomOut(entry.percent);
                    const larger = zoomIn(entry.percent);
                    return (
                      <div key="zoom" className="menu-zoom" role="group" aria-label="Zoom" aria-disabled={entry.disabled}>
                        <span className="menu-zoom-label">Zoom</span>
                        <span className="menu-zoom-controls">
                          <button
                            type="button"
                            role="menuitem"
                            className="menu-zoom-button menu-zoom-outline"
                            aria-label="Zoom out"
                            title="Zoom out"
                            disabled={entry.disabled || smaller === null}
                            onClick={() => onZoom("out")}
                          >
                            <Icon name="minus" size={12} />
                          </button>
                          <span className="menu-zoom-percent">{zoomWords(entry.percent)}</span>
                          <button
                            type="button"
                            role="menuitem"
                            className="menu-zoom-button menu-zoom-outline"
                            aria-label="Zoom in"
                            title="Zoom in"
                            disabled={entry.disabled || larger === null}
                            onClick={() => onZoom("in")}
                          >
                            <Icon name="plus" size={12} />
                          </button>
                          <button
                            type="button"
                            role="menuitem"
                            className="menu-zoom-button"
                            aria-label="Reset zoom"
                            title="Reset zoom"
                            disabled={entry.disabled}
                            onClick={() => onZoom("reset")}
                          >
                            <Icon name="rotate-ccw" size={12} />
                          </button>
                        </span>
                      </div>
                    );
                  }
                  case "device":
                    return (
                      <button key="device" type="button" role="menuitem" className="menu-item" onClick={() => (close(), onDevice())}>
                        <span className="menu-item-text">{entry.on ? "Hide device toolbar" : "Show device toolbar"}</span>
                      </button>
                    );
                  case "appearance":
                    return (
                      <MenuSub key="appearance" label="Appearance" disabled={entry.disabled}>
                        {(["system", "light", "dark"] as const).map((scheme) => (
                          <button
                            key={scheme}
                            type="button"
                            role="menuitemradio"
                            aria-checked={entry.chosen === scheme}
                            className="menu-item"
                            onClick={() => (close(), onScheme(scheme))}
                          >
                            <span className="menu-item-text">{scheme === "system" ? "System" : scheme === "light" ? "Light" : "Dark"}</span>
                            {entry.chosen === scheme && <Icon name="check" size={14} className="menu-check" />}
                          </button>
                        ))}
                      </MenuSub>
                    );
                  case "keep":
                    return (
                      <button
                        key="keep"
                        type="button"
                        role="menuitemcheckbox"
                        aria-checked={entry.on}
                        className="menu-item"
                        disabled={entry.disabled}
                        onClick={() => (close(), onKeep(!entry.on))}
                      >
                        <span className="menu-item-text">{KEEP_TITLE}</span>
                        {entry.on && <Icon name="check" size={14} className="menu-check" />}
                      </button>
                    );
                  case "forget":
                    return (
                      <button key="forget" type="button" role="menuitem" className="menu-item" disabled={entry.disabled} onClick={() => (close(), onForget())}>
                        <span className="menu-item-text">{FORGET}</span>
                      </button>
                    );
                  case "servers":
                    return (
                      <MenuSub key="servers" label="Local servers">
                        {entry.servers.map((server) => {
                          const row = serverRow(server);
                          return (
                            <button
                              key={server.port}
                              type="button"
                              role="menuitem"
                              className="menu-item"
                              disabled={!entry.canOpen}
                              title={entry.canOpen ? undefined : TAKE_OVER_TO_TYPE.replace("type an address", "open a page")}
                              onClick={() => (close(), onServer(server))}
                            >
                              <span className="menu-item-text">
                                <span>{row.title}</span>
                                <span className="menu-item-about">{row.description}</span>
                              </span>
                            </button>
                          );
                        })}
                      </MenuSub>
                    );
                  case "machine":
                    return (
                      <p key="machine" className="menu-group-label">
                        On {entry.name}
                      </p>
                    );
                  case "about":
                    return (
                      <button key="about" type="button" role="menuitem" className="menu-item" onClick={() => (close(), onAbout())}>
                        <span className="menu-item-text">{ABOUT_TITLE}</span>
                      </button>
                    );
                }
              })}
            </div>
          ))}
        </div>
      )}
    </Popover>
  );
}

/** The device bar under the address bar, while it is switched on: the page's sizes (T3 Code's device toolbar, with Octet's three sizes). */
function DeviceBar({ thread, state, enabled, onClose }: { thread: string; state: BrowserState | null; enabled: boolean; onClose: () => void }) {
  const now = sizeOf(state);
  return (
    <div className="browser-device" role="toolbar" aria-label="Device toolbar">
      <span className="browser-device-label">Dimensions</span>
      {SIZES.map((size) => (
        <button
          key={size.id}
          type="button"
          className={`browser-device-size ${now === size.id ? "browser-device-on" : ""}`}
          aria-pressed={now === size.id}
          disabled={!enabled}
          title={enabled ? sizeLabel(size) : TAKE_OVER_TO_CHANGE}
          onClick={() => void setBrowserSize(thread, { width: size.width, height: size.height, mobile: size.mobile })}
        >
          {size.label}
          <span className="browser-device-numbers">
            {size.width} × {size.height}
          </span>
        </button>
      ))}
      {now === null && (
        <span className="browser-device-numbers browser-device-other">
          {state?.width ?? FIRST_SIZE.width} × {state?.height ?? FIRST_SIZE.height}
        </span>
      )}
      <BarButton icon="x" label="Close device toolbar" className="browser-device-close" onClick={onClose} />
    </div>
  );
}

/** The zoom's percent, shown for a moment after it changed (T3 Code's ZoomIndicator). */
function ZoomIndicator({ percent }: { percent: number }) {
  /** How many changes were shown (0: none yet, or hidden again). */
  const [shown, setShown] = useState(0);
  const last = useRef(percent);
  useEffect(() => {
    if (last.current === percent) return;
    last.current = percent;
    setShown((now) => now + 1);
  }, [percent]);
  // Hidden a moment after the last change.
  useEffect(() => {
    if (shown === 0) return;
    const later = setTimeout(() => setShown(0), ZOOM_SHOWN_MS);
    return () => clearTimeout(later);
  }, [shown]);
  const visible = shown > 0;
  return (
    <div className={`browser-zoom-indicator ${visible ? "browser-zoom-shown" : ""}`} aria-hidden={!visible}>
      {zoomWords(percent)}
    </div>
  );
}

/**
 * The find bar over the page (T3 Code's PreviewFindBar): typing searches
 * afresh a moment after the last key, Enter goes to the next match and
 * Shift+Enter to the previous, Escape closes. Whatever closes it (Escape,
 * its cross, another tab, the pane closing) clears what it marked.
 */
function FindBar({
  thread,
  tab,
  focusAsk,
  enabled,
  onClose,
}: {
  thread: string;
  tab: string;
  /** Asked again (Ctrl+F while it is open): the field takes the keyboard and its text is selected. */
  focusAsk: number;
  /** The person has the browser: without it nothing can be searched. */
  enabled: boolean;
  onClose: () => void;
}) {
  const field = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [found, setFound] = useState<PageFound | null>(null);
  /** The newest search: an answer to an older one is dropped. */
  const asked = useRef(0);
  /** The text last searched afresh. */
  const searched = useRef("");
  const waiting = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, [focusAsk]);

  // Closed, or another tab: what was marked is cleared.
  useEffect(() => () => stopFindingInBrowser(thread, tab), [thread, tab]);
  useEffect(
    () => () => {
      if (waiting.current !== null) clearTimeout(waiting.current);
    },
    [],
  );

  const search = (query: string, forward: boolean, fresh: boolean) => {
    const mine = ++asked.current;
    if (fresh) searched.current = query;
    void findInBrowser(thread, tab, query, forward, fresh).then((answer) => {
      if (mine === asked.current) setFound(answer);
    });
  };

  const change = (next: string) => {
    setText(next);
    if (waiting.current !== null) clearTimeout(waiting.current);
    waiting.current = null;
    if (next.length === 0) {
      // T3 Code's: an empty field clears the count and the mark.
      asked.current += 1;
      setFound(null);
      if (searched.current !== "") stopFindingInBrowser(thread, tab);
      searched.current = "";
      return;
    }
    waiting.current = setTimeout(() => {
      waiting.current = null;
      search(next, true, true);
    }, FIND_WAIT_MS);
  };

  const step = (forward: boolean) => {
    if (text.length === 0 || !enabled) return;
    // Enter before the search of what was typed went: that search first.
    if (waiting.current !== null || searched.current !== text) {
      if (waiting.current !== null) clearTimeout(waiting.current);
      waiting.current = null;
      search(text, true, true);
      return;
    }
    search(text, forward, false);
  };

  const count = findCount(text, found);
  return (
    <div className="browser-find" role="search" aria-label="Find in page">
      <input
        ref={field}
        className="browser-find-field"
        type="search"
        value={text}
        placeholder="Find in page"
        aria-label="Find in page"
        maxLength={FIND_MOST}
        spellCheck={false}
        autoComplete="off"
        disabled={!enabled}
        onChange={(event) => change(event.target.value)}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === "Enter") {
            event.preventDefault();
            event.stopPropagation();
            step(!event.shiftKey);
          } else if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            onClose();
          }
        }}
      />
      <span className={`browser-find-count ${count.none ? "browser-find-none" : ""}`} aria-live="polite">
        {count.label}
      </span>
      <BarButton icon="up" label="Previous match" disabled={!count.steps || !enabled} onClick={() => step(false)} />
      <BarButton icon="down" label="Next match" disabled={!count.steps || !enabled} onClick={() => step(true)} />
      <BarButton icon="x" label="Close find" onClick={onClose} />
    </div>
  );
}

/** A small drawing of a browser window: where T3 Code shows a site's icon it has none for. */
function BrowserMockup() {
  return (
    <span className="mockup" aria-hidden="true">
      <span className="mockup-dots">
        <span />
        <span />
        <span />
      </span>
      <span className="mockup-line" />
      <span className="mockup-line mockup-line-short" />
    </span>
  );
}

/** The pane without a page, as T3 Code's PreviewEmptyState: the globe and one sentence, or the addresses used and the servers running. */
function EmptyView({
  sentence,
  recent,
  servers,
  canOpen,
  onOpen,
  onOpenLocal,
  onRemove,
}: {
  sentence: string;
  recent: string[];
  servers: ServerEntry[];
  canOpen: boolean;
  onOpen: (address: string) => void;
  onOpenLocal?: (server: ServerEntry) => void;
  onRemove: (address: string) => void;
}) {
  if (recent.length === 0 && servers.length === 0) {
    return (
      <div className="browser-empty">
        <div className="empty-media" aria-hidden="true">
          <span className="empty-media-card empty-media-left" />
          <span className="empty-media-card empty-media-right" />
          <span className="empty-media-card empty-media-front">
            <Icon name="globe" size={18} />
          </span>
        </div>
        <p className="browser-empty-title">{EMPTY_TITLE}</p>
        <p className="browser-empty-text">{sentence}</p>
      </div>
    );
  }
  return (
    <div className="browser-discovery">
      <div className="browser-discovery-inner">
        {recent.length > 0 && (
          <section className="browser-discovery-part" aria-label="Recently used">
            <h2 className="browser-discovery-head">
              <Icon name="history" size={16} />
              Recently used
            </h2>
            <div className="discovery-list">
              {recent.map((url) => {
                const label = recentLabel(url);
                return (
                  <div key={url} className="discovery-row-wrap">
                    <button type="button" className="discovery-row discovery-row-removable" disabled={!canOpen} title={url} onClick={() => onOpen(url)}>
                      <BrowserMockup />
                      <span className="discovery-row-text">
                        <span className="discovery-row-title">{label}</span>
                      </span>
                    </button>
                    <button type="button" className="discovery-remove" aria-label={`Remove ${label} from history`} title="Remove from history" onClick={() => onRemove(url)}>
                      <Icon name="x" size={14} />
                    </button>
                  </div>
                );
              })}
            </div>
          </section>
        )}
        {servers.length > 0 && (
          <section className="browser-discovery-part" aria-label="Local servers">
            <h2 className="browser-discovery-head">
              <Icon name="radio-tower" size={16} />
              Local servers
            </h2>
            <div className="discovery-list">
              {servers.map((server) => {
                const row = serverRow(server);
                return (
                  <div key={server.port} className="discovery-row-wrap">
                    <button
                      type="button"
                      className="discovery-row"
                      disabled={!canOpen && onOpenLocal === undefined}
                      aria-label={canOpen || onOpenLocal !== undefined ? `Open ${server.label}` : undefined}
                      onClick={() => (canOpen ? onOpen(server.address) : onOpenLocal?.(server))}
                    >
                      <BrowserMockup />
                      <span className="discovery-row-text">
                        <span className="discovery-row-title">{row.title}</span>
                        <span className="discovery-row-about">{row.description}</span>
                      </span>
                    </button>
                    {onOpenLocal !== undefined && (
                      <button
                        type="button"
                        className="discovery-row-local"
                        title="Open in this computer's browser via Connect"
                        onClick={() => onOpenLocal(server)}
                      >
                        Open on this computer
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
            {canOpen && <p className="browser-discovery-note">Select a live local server to open it in this browser tab.</p>}
          </section>
        )}
      </div>
    </div>
  );
}

/** What the pane said last of a thread's browser, so that a sentence is told once (a pane opened again does not say it again). */
const toldSaid = new Map<string, string>();

export function BrowserPane({ thread, onClose }: { thread: ThreadSnapshot; onClose: () => void }) {
  const id = thread.meta.id;
  const [forwarded, setForwarded] = useState<{
    machineId: string;
    machineName: string;
    remotePort: number;
    localPort: number;
    path: string;
  } | null>(null);
  const browserId = forwarded !== null ? `fwd:${id}` : id;
  const browser = useStore((state) => browserOf(state, browserId));
  const machine = useStore((state) => machineOf(state, id));
  const home = useStore((state) => state.home[id] ?? null);
  const rights = useStore((state) => state.connect?.rights ?? null);
  const connection = useStore((state) => connectionOf(state, browserId));
  const opening = useStore((state) => state.browserOpening[browserId] === true);
  const problem = useStore((state) => state.browserProblem[browserId] ?? null);
  const chosen = useStore((state) => state.browserTab[browserId]);
  const nobody = useStore((state) => (machine === undefined && onPhone() ? nobodyHere(state) : null));
  const narrow = useNarrow();
  const hidden = useHidden();
  const offered = offeredFor(machine, rights);
  const mayAct = offered.change;
  const kind = machine !== undefined ? awayKind(machine) : null;
  const away = kind !== null && machine !== undefined ? awayLine(machine.name, kind) : nobody;
  const canForwardRemote = useStore((from) => canPortForward(from, machine?.id));
  const canForwardHere = machine !== undefined && atTheComputer() && mayAct && canForwardRemote && away === null;
  const { tabs, current, state } = browser;
  const offers = offersFor(mayAct, state, tabs.length);
  const shown = shownTab(tabs, current, chosen);
  const tab = tabs.find((entry) => entry.id === shown);
  const strip = tabStrip(tabs, current, shown);
  const page: PageSize = state !== null && state.width > 0 && state.height > 0 ? { width: state.width, height: state.height } : FIRST_SIZE;
  const dialog = (state?.dialogs ?? []).find((entry) => entry.tab === shown);
  const said = (state?.said ?? "").trim();
  const shows = paneShows({
    away,
    known: forwarded !== null ? true : browser.heard === connection && browser.heard !== 0,
    tabs: tabs.length,
    opening,
    refused: tabs.length === 0 ? problem : null,
    said,
    mayAct,
  });
  const listsServers = useStore((from) => canListServers(from, id));
  const keepsSignIns = useStore((from) => canKeepSignIns(from, browserId));
  const servers = useServers(id, listsServers && !hidden && away === null, connection);
  const entries = serverEntries(servers);
  const serving = serverOffers(listsServers, mayAct, offers.open || canForwardHere);
  const kept = keptOffers(keepsSignIns, mayAct, state);
  // Which browser the thread's computer uses: asked while no page is open.
  const setsUp = useStore((from) => canSetUpBrowser(from, id));
  const setup = useStore((from) => browserSetupOf(from, id));
  const noPage = shows.kind === "empty";
  // The computer by the name the person gave it in Connect (on a phone, the one that stands in); else as it calls itself.
  const standIn = useStore((from) => standInName(from));
  const machineName = machine?.name ?? standIn ?? (setup.status?.machine || "this computer");
  const setupNow = setsUp && noPage && forwarded === null ? setupShows({ setup, machine: machineName, mayAct }) : ({ kind: "none" } as const);
  const blocked = setupBlocks(setupNow);
  const noBrowserSaid = problem !== null && problem.startsWith(NO_BROWSER_SAID);
  useEffect(() => {
    if (setsUp && noPage && forwarded === null) void loadBrowserStatus(id);
  }, [id, setsUp, noPage, connection, noBrowserSaid, forwarded]);

  // Keep a ref to the active forward so unmount / thread change / disconnect always tears it down.
  const forwardedRef = useRef(forwarded);
  forwardedRef.current = forwarded;
  const stopForwarded = () => {
    const active = forwardedRef.current;
    if (active === null) return;
    forwardedRef.current = null;
    setForwarded(null);
    const fwdId = `fwd:${id}`;
    for (const openTab of browserOf(getState(), fwdId).tabs) {
      void closeBrowserTab(fwdId, openTab.id);
    }
    void portForwardStop(active.machineId, active.remotePort);
  };
  useEffect(() => {
    if (away !== null && forwardedRef.current !== null) stopForwarded();
  }, [away]);
  useEffect(() => () => stopForwarded(), [id]);

  const [newTab, setNewTab] = useState(false);
  const [draft, setDraft] = useState("");
  const [focused, setFocused] = useState(false);
  const [going, setGoing] = useState(0);
  const [nudged, setNudged] = useState(false);
  const [width, setWidth] = useState(rememberedWidth);
  const [deviceBar, setDeviceBar] = useState(() => remembered(DEVICE_BAR_KEY) === "1");
  const [asking, setAsking] = useState<null | { kind: "switch"; keep: boolean } | { kind: "forget" } | { kind: "about" }>(null);
  const [keptBusy, setKeptBusy] = useState(false);
  const pane = useRef<HTMLElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const keys = useRef<HTMLTextAreaElement>(null);
  const takeRef = useRef<HTMLButtonElement>(null);
  /** An address is being opened from here: what goes wrong is said as "Could not open this address". */
  const addressing = useRef(false);
  const where = machine?.name ?? null;
  const phone = onPhone();
  const loading = going > 0 || opening;
  const pageShown = shows.kind === "page" && !newTab && tab !== undefined;

  // ── the browser's more (`browser_more`): stop, hard reload, zoom, find, a screenshot ──
  const more = useStore((from) => canBrowseMore(from, browserId));
  const zoom = zoomOf(state);
  const pageLoading = more && pageShown && tab?.loading === true;
  /** The find bar: 0 closed; else open, and each Ctrl+F asks its field to take the keyboard again. */
  const [finding, setFinding] = useState(0);
  const [shooting, setShooting] = useState(false);
  const findOpen = finding > 0 && more && pageShown && mayAct;
  // Another tab, or no page: the find bar closes (and clears what it marked).
  useEffect(() => setFinding(0), [shown, pageShown]);
  const closeFind = () => {
    setFinding(0);
    requestAnimationFrame(() => keys.current?.focus({ preventScroll: true }));
  };
  /** The zoom asked for and not told back yet: steps taken quickly go on from it, not from the old one. */
  const zoomAsked = useRef<{ percent: number; at: number } | null>(null);
  const zoomFrom = () => {
    const asked = zoomAsked.current;
    return asked !== null && asked.percent !== zoom && Date.now() - asked.at < 2000 ? asked.percent : zoom;
  };
  const zoomTo = (percent: number | null) => {
    if (percent === null || percent === zoomFrom()) return;
    zoomAsked.current = { percent, at: Date.now() };
    void zoomBrowser(browserId, percent);
  };
  const zoomStep = (step: "in" | "out" | "reset") => zoomTo(step === "in" ? zoomIn(zoomFrom()) : step === "out" ? zoomOut(zoomFrom()) : 100);
  const hardReload = () => tab && void loads(goInBrowser(browserId, tab.id, { hard_reload: {} }));
  const shoot = async () => {
    if (tab === undefined || shooting) return;
    setShooting(true);
    try {
      await takeBrowserShot(browserId, tab.id, tab.url);
    } finally {
      setShooting(false);
    }
  };
  /** The pane's own shortcuts while it has the keyboard: Ctrl+F, Ctrl+Shift+R, Ctrl+plus, Ctrl+minus, Ctrl+0. */
  const onPaneKey = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (!more || !pageShown || !mayAct) return;
    const native = event.nativeEvent;
    const key: PaneKey | null = paneKey({
      key: native.key,
      code: native.code,
      ctrlKey: native.ctrlKey,
      altKey: native.altKey,
      metaKey: native.metaKey,
      shiftKey: native.shiftKey,
      altGraph: native.getModifierState?.("AltGraph") === true,
    });
    if (key === null) return;
    // Never the page's, nor the web view's own (its find, its zoom).
    event.preventDefault();
    event.stopPropagation();
    if (!offers.use) {
      nudge();
      return;
    }
    if (key === "find") setFinding((now) => now + 1);
    else if (key === "hard_reload") hardReload();
    else if (key === "zoom_in") zoomStep("in");
    else if (key === "zoom_out") zoomStep("out");
    else zoomStep("reset");
  };

  // ── recently used: the addresses opened in this project's threads, kept by this window ──
  const recentAt = recentKey(home, thread.meta.no_project === true ? null : thread.meta.project_dir, id);
  const [recent, setRecent] = useState(() => recentFrom(remembered(recentAt)));
  const seenUrls = useRef(new Set<string>());
  const urls = tabs.map((entry) => entry.url).join("\n");
  useEffect(() => {
    // Do not persist ephemeral 127.0.0.1:<localPort> URLs from a forwarded session into recent history.
    if (forwarded !== null) return;
    const fresh = tabs.map((entry) => entry.url).filter((url) => !seenUrls.current.has(url));
    if (fresh.length === 0) return;
    for (const url of fresh) seenUrls.current.add(url);
    let list = recentFrom(remembered(recentAt));
    for (const url of fresh) list = withRecent(list, url);
    remember(recentAt, list);
    setRecent(list);
  }, [urls, recentAt, forwarded]);
  const forgetRecent = (url: string) => {
    const list = withoutRecent(recentFrom(remembered(recentAt)), url);
    remember(recentAt, list);
    setRecent(list);
  };

  // ── what goes wrong is a toast; what the browser says (the person has it now, its tabs closed) too ──
  useEffect(() => {
    if (problem === null) return;
    // The download in the pane says it better than "no browser was found".
    if (!(setsUp && problem.startsWith(NO_BROWSER_SAID))) toast("error", problem, addressing.current ? { title: COULD_NOT_OPEN } : {});
    clearBrowserProblem(browserId);
  }, [problem]);
  useEffect(() => {
    const before = toldSaid.get(browserId);
    toldSaid.set(browserId, said);
    // What was said before the pane opened stays unsaid; with no page open, the empty pane says it.
    if (before !== undefined && said !== "" && said !== before && tabs.length > 0) toast("info", said);
  }, [said]);

  // Being told to take over lasts a moment.
  useEffect(() => {
    if (!nudged) return;
    const later = setTimeout(() => setNudged(false), 2500);
    return () => clearTimeout(later);
  }, [nudged]);

  // Opening the pane takes the keyboard there.
  useEffect(() => pane.current?.focus({ preventScroll: true }), []);

  // A new tab ends when there is none to start from, or the browser cannot be used.
  useEffect(() => {
    if (newTab && (!offers.open || shows.kind !== "page")) setNewTab(false);
  }, [newTab, offers.open, shows.kind]);

  // *Appearance* ▸ System: the page follows this device's light or dark while the pane is open.
  const [scheme, setScheme] = useState<Scheme | null>(() => (remembered(SCHEME_KEY + id) as Scheme | null) ?? null);
  const systemDark = useSystemDark();
  const schemeNow = schemeShown(scheme, state?.dark, systemDark);
  useEffect(() => {
    if (scheme !== "system" || !offers.use || state === null) return;
    if ((state.dark === true) !== systemDark) void setBrowserSize(browserId, { dark: systemDark });
  }, [scheme, systemDark, offers.use]);
  const chooseScheme = (choice: Scheme) => {
    setScheme(choice);
    remember(SCHEME_KEY + id, choice);
    void setBrowserSize(browserId, { dark: schemeDark(choice, systemDark) });
  };

  /** Something that loads a page: the loading bar shows until it is done. */
  const loads = async <T,>(work: Promise<T>): Promise<T> => {
    setGoing((now) => now + 1);
    try {
      return await work;
    } finally {
      setGoing((now) => now - 1);
    }
  };

  /** Forward a remote Connect loopback port to 127.0.0.1 and open it in this computer's browser pane. */
  const openForwarded = async (remotePort: number, path: string) => {
    if (machine === undefined) return;
    addressing.current = true;
    try {
      const localPort = await loads(portForwardStart(machine.id, remotePort));
      const prev = forwardedRef.current;
      if (prev !== null && (prev.machineId !== machine.id || prev.remotePort !== remotePort)) {
        void portForwardStop(prev.machineId, prev.remotePort);
      }
      const next = {
        machineId: machine.id,
        machineName: machine.name,
        remotePort,
        localPort,
        path,
      };
      forwardedRef.current = next;
      setForwarded(next);
      const target = forwardedUrl(localPort, path);
      const fwdId = `fwd:${id}`;
      if (prev !== null && tab !== undefined && !newTab && offers.use) {
        await loads(goInBrowser(fwdId, tab.id, { address: { address: target } }));
      } else if (await loads(openInBrowser(fwdId, target))) {
        setNewTab(false);
        requestAnimationFrame(() => keys.current?.focus({ preventScroll: true }));
      }
    } catch (err) {
      toast("error", err instanceof Error ? err.message : String(err), { title: COULD_NOT_OPEN });
    } finally {
      addressing.current = false;
    }
  };

  /** Open an address: in the tab shown (the person has the browser), else in a new tab (the thread's first page gives the person the browser). */
  const openAddress = async (address: string) => {
    const loopback = canForwardHere ? parseLoopbackPort(address) : null;
    if (loopback !== null && (blocked || noBrowserSaid || forwardedRef.current !== null)) {
      await openForwarded(loopback.port, loopback.path);
      return;
    }
    const wasForwarded = forwardedRef.current !== null;
    if (wasForwarded) {
      // Navigating to a non-loopback URL leaves forwarding and opens on the thread's own browser.
      stopForwarded();
    }
    const targetThread = wasForwarded ? id : browserId;
    addressing.current = true;
    try {
      if (!wasForwarded && tab !== undefined && !newTab && offers.use) {
        await loads(goInBrowser(targetThread, tab.id, { address: { address } }));
      } else if (offers.open) {
        if (await loads(openInBrowser(targetThread, address))) {
          setNewTab(false);
          requestAnimationFrame(() => keys.current?.focus({ preventScroll: true }));
        }
      }
    } finally {
      addressing.current = false;
    }
  };

  const submit = () => {
    const asked = addressFor(draft);
    if (asked === null) return;
    field.current?.blur();
    if ("problem" in asked) {
      toast("error", asked.problem, { title: COULD_NOT_OPEN });
      return;
    }
    void openAddress(asked.address);
  };

  /** Drag the left edge to make the pane wider or narrower. */
  const drag = (down: ReactPointerEvent<HTMLDivElement>) => {
    const grip = down.currentTarget;
    const available = pane.current?.parentElement?.clientWidth ?? window.innerWidth;
    const from = down.clientX;
    const was = pane.current?.offsetWidth ?? width;
    let now = was;
    grip.setPointerCapture(down.pointerId);
    const move = (event: PointerEvent) => {
      now = clampWidth(was + (from - event.clientX), available);
      setWidth(now);
    };
    const up = () => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
      remember(WIDTH_KEY, String(now));
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  };

  const nudge = () => {
    setNudged(true);
    if (offers.takeOver) takeRef.current?.focus({ preventScroll: true });
  };

  const bar = barState({
    shows: shows.kind,
    newTab,
    offers,
    mayAct,
    state,
    loading,
    blocked,
    machine: where,
    tabs: tabs.length,
    more,
    pageLoading,
    savesFiles: savesFiles(atTheComputer()),
  });
  const shownUrl = (() => {
    if (!pageShown || tab.url === "about:blank") return "";
    if (forwarded !== null) {
      const parsed = parseLoopbackPort(tab.url);
      if (parsed !== null && parsed.port === forwarded.localPort) {
        return displayForwardedUrl(forwarded.remotePort, forwarded.machineName, parsed.path);
      }
    }
    return tab.url;
  })();
  // "Open in your own browser": a page of this computer (or forwarded to 127.0.0.1 here) only from this computer.
  const openOwn = (() => {
    if (!pageShown || !/^https?:\/\//i.test(tab.url)) return false;
    if (forwarded !== null && !phone) return true;
    if (machine === undefined && !phone) return true;
    try {
      return !isLoopbackHost(new URL(tab.url).hostname);
    } catch {
      return false;
    }
  })();
  const remoteLoopbackOnPage =
    forwarded === null && canForwardHere && pageShown ? parseLoopbackPort(tab.url) : null;
  const groups = moreMenu({
    page: shows.kind === "page",
    mayAct,
    offers,
    deviceBar,
    scheme: schemeNow,
    kept,
    keptBusy: keptBusy || asking !== null,
    servers: entries,
    serving,
    machine: where,
    more,
    zoom,
  });
  const showDevice = deviceBar && pageShown && mayAct;

  const switchKeep = async (keep: boolean) => {
    setKeptBusy(true);
    const done = await keepSignedIn(id, keep);
    setKeptBusy(false);
    setAsking(null);
    if (done && keep && remembered(KEPT_TOLD_KEY) !== "1") {
      remember(KEPT_TOLD_KEY, "1");
      toast("info", keptTold(where));
    }
  };
  const forget = async () => {
    setKeptBusy(true);
    await forgetSignIns(id);
    setKeptBusy(false);
    setAsking(null);
  };

  const sentence = shows.kind === "empty" && shows.why === "said" ? shows.text : mayAct ? EMPTY : EMPTY_LOOK;
  const openFirst = offers.open && !blocked;

  return (
    <aside
      className="browser"
      aria-label="Browser"
      ref={pane}
      tabIndex={-1}
      style={narrow ? undefined : { width, flexBasis: width }}
      onKeyDownCapture={onPaneKey}
    >
      {!narrow && (
        <div
          className="browser-grip"
          role="separator"
          aria-orientation="vertical"
          aria-label="Drag to make the browser wider or narrower"
          onPointerDown={drag}
        />
      )}
      <TabStrip
        entries={shows.kind === "page" ? strip : []}
        canClose={offers.use}
        onChoose={(tabId) => {
          setNewTab(false);
          chooseBrowserTab(browserId, tabId);
        }}
        onCloseTab={(tabId) => void closeBrowserTab(browserId, tabId)}
        newTab={newTab}
        onCancelNew={() => setNewTab(false)}
        onClosePane={onClose}
        plus={bar.plus}
        onPlus={() => {
          setNewTab(true);
          setDraft("");
          requestAnimationFrame(() => field.current?.focus());
        }}
        title={bar.stripTitle}
        back={narrow}
      />

      <div className="browser-chrome">
        <form
          className="browser-bar"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <div className="browser-nav" role="group" aria-label="Navigation">
            <BarButton icon="left" label="Back" disabled={!bar.nav} onClick={() => tab && void loads(goInBrowser(browserId, tab.id, { back: {} }))} />
            <BarButton icon="arrow-right" label="Forward" disabled={!bar.nav} onClick={() => tab && void loads(goInBrowser(browserId, tab.id, { forward: {} }))} />
            <BarButton
              icon="refresh-cw"
              label={bar.refresh === "stop" ? "Stop" : bar.refresh === "loading" ? "Loading…" : "Refresh"}
              spinning={bar.refresh === "loading" || bar.refresh === "stop"}
              disabled={bar.refresh !== "refresh" && bar.refresh !== "stop"}
              onClick={() => {
                if (tab === undefined) return;
                // T3 Code's: while the page loads the button stops it.
                if (bar.refresh === "stop") void stopBrowserPage(browserId, tab.id);
                else void loads(goInBrowser(browserId, tab.id, { reload: {} }));
              }}
            />
          </div>
          <div className={`browser-address ${focused ? "browser-address-focused" : ""}`}>
            <input
              ref={field}
              className="browser-address-field"
              value={focused ? draft : shownUrl}
              placeholder="Search or enter URL"
              aria-label="Search or enter URL"
              title={bar.fieldTitle ?? (focused ? undefined : shownUrl || undefined)}
              readOnly={bar.field === "read"}
              disabled={bar.field === "off"}
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              autoComplete="off"
              enterKeyHint="go"
              onChange={(event) => setDraft(event.target.value)}
              onFocus={() => {
                setDraft(shownUrl);
                setFocused(true);
                queueMicrotask(() => field.current?.select());
              }}
              onBlur={() => setFocused(false)}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.keyCode === 229) {
                  if (event.key === "Enter") event.preventDefault();
                  return;
                }
                if (event.key === "Escape") {
                  event.preventDefault();
                  event.stopPropagation();
                  setDraft(shownUrl);
                  field.current?.blur();
                  if (pageShown) keys.current?.focus({ preventScroll: true });
                }
              }}
            />
            {(openOwn || remoteLoopbackOnPage !== null) && !focused && (
              <span className="browser-address-end">
                {remoteLoopbackOnPage !== null && (
                  <BarButton
                    icon="radio-tower"
                    label="Open on this computer"
                    title="Open on this computer via Connect"
                    onClick={() => void openForwarded(remoteLoopbackOnPage.port, remoteLoopbackOnPage.path)}
                  />
                )}
                {openOwn && (
                  <BarButton icon="external-link" label="Open in your own browser" onClick={() => tab && void openLink(tab.url)} />
                )}
              </span>
            )}
          </div>
          {bar.shot && (
            <BarButton
              icon="camera"
              label="Capture screenshot"
              title={SHOT_TITLE}
              disabled={shooting || dialog !== undefined}
              onClick={() => void shoot()}
            />
          )}
          {bar.take !== null && (
            <BarButton
              buttonRef={takeRef}
              icon="hand"
              label={bar.take.label}
              title={bar.take.tooltip}
              pressed={bar.take.pressed}
              disabled={bar.take.disabled}
              className={nudged && offers.takeOver ? "bbtn-nudged" : undefined}
              onClick={() => void takeBrowser(browserId, !bar.take!.pressed)}
            />
          )}
          <MoreMenu
            groups={groups}
            onDevice={() => {
              remember(DEVICE_BAR_KEY, deviceBar ? "0" : "1");
              setDeviceBar(!deviceBar);
            }}
            onScheme={chooseScheme}
            onKeep={(keep) => (tabs.length > 0 ? setAsking({ kind: "switch", keep }) : void switchKeep(keep))}
            onForget={() => setAsking({ kind: "forget" })}
            onServer={(entry) => void openAddress(entry.address)}
            onAbout={() => setAsking({ kind: "about" })}
            onFind={() => setFinding((now) => now + 1)}
            onHardReload={hardReload}
            onZoom={zoomStep}
          />
        </form>
        <div className="browser-loading" data-loading={loading || pageLoading} aria-hidden="true" />
      </div>
      {forwarded !== null && (
        <div className="browser-forwarded" role="status">
          <span className="browser-forwarded-label">
            <Icon name="radio-tower" size={12} />
            Via Connect from {forwarded.machineName} (localhost:{forwarded.remotePort})
          </span>
          <button type="button" className="browser-forwarded-stop" onClick={stopForwarded}>
            Stop forwarding
          </button>
        </div>
      )}
      {showDevice && (
        <DeviceBar
          thread={browserId}
          state={state}
          enabled={offers.use}
          onClose={() => {
            remember(DEVICE_BAR_KEY, "0");
            setDeviceBar(false);
          }}
        />
      )}
      {bar.look !== null && <p className={`browser-look ${nudged ? "browser-look-nudged" : ""}`}>{bar.look}</p>}

      <div className="browser-view">
        {pageShown && (
          <>
            <Picture
              key={`${browserId}-${tab.id}`}
              thread={browserId}
              tab={tab.id}
              page={page}
              seen={follows({ open: true, selected: true, hidden, away: away !== null, tab: shown })}
              connection={connection}
              use={offers.use && dialog === undefined}
              mayAct={mayAct}
              onNudge={nudge}
              onLeave={() => field.current?.focus()}
              keysRef={keys}
            />
            {dialog !== undefined && <PageQuestion dialog={dialog} thread={browserId} canAnswer={offers.use} canTakeOver={offers.takeOver} />}
            {more && <ZoomIndicator percent={zoom} />}
            {findOpen && <FindBar key={`find-${browserId}-${tab.id}`} thread={browserId} tab={tab.id} focusAsk={finding} enabled={offers.use} onClose={closeFind} />}
          </>
        )}
        {shows.kind === "page" && newTab && (
          <EmptyView
            sentence={sentence}
            recent={recent}
            servers={serving.list ? entries : []}
            canOpen={offers.open}
            onOpen={(address) => void openAddress(address)}
            onOpenLocal={canForwardHere ? (server) => void openForwarded(server.port, "/") : undefined}
            onRemove={forgetRecent}
          />
        )}
        {(shows.kind === "starting" || shows.kind === "loading" || shows.kind === "away") && (
          <div className="browser-state" role="status">
            <p className="browser-state-text">
              {shows.kind === "away" ? <span className="dot dot-away" aria-hidden="true" /> : <Spinner />} {shows.text}
            </p>
          </div>
        )}
        {shows.kind === "empty" &&
          (blocked ? (
            <>
              <div className="browser-state">
                <BrowserSetupBlock thread={id} shows={setupNow} asking={setup.asking} />
              </div>
              {canForwardHere && serving.list && entries.length > 0 && (
                <EmptyView
                  sentence={sentence}
                  recent={[]}
                  servers={entries}
                  canOpen={false}
                  onOpen={(address) => void openAddress(address)}
                  onOpenLocal={(server) => void openForwarded(server.port, "/")}
                  onRemove={forgetRecent}
                />
              )}
            </>
          ) : (
            <>
              {setupNow.kind !== "none" && (
                <div className="browser-setup-notice">
                  <BrowserSetupBlock thread={id} shows={setupNow} asking={setup.asking} />
                </div>
              )}
              <EmptyView
                sentence={sentence}
                recent={mayAct ? recent : []}
                servers={serving.list ? entries : []}
                canOpen={openFirst}
                onOpen={(address) => void openAddress(address)}
                onOpenLocal={canForwardHere ? (server) => void openForwarded(server.port, "/") : undefined}
                onRemove={forgetRecent}
              />
            </>
          ))}
      </div>

      {phone && pageShown && offers.use && (
        <div className="browser-phone-bar">
          <Button size="small" icon="keyboard" onClick={() => keys.current?.focus()}>
            Keyboard
          </Button>
        </div>
      )}

      {asking !== null && asking.kind === "about" && (
        <Dialog title={ABOUT_TITLE} onClose={() => setAsking(null)} actions={<Button onClick={() => setAsking(null)}>Close</Button>}>
          {aboutLines(kept.on, where).map((line) => (
            <p key={line} className="browser-about-line">
              {line}
            </p>
          ))}
        </Dialog>
      )}
      {asking !== null && asking.kind !== "about" && (
        <Dialog
          title={asking.kind === "forget" ? FORGET : asking.keep ? KEEP_TITLE : "Stop keeping sign-ins here"}
          onClose={() => !keptBusy && setAsking(null)}
          actions={
            <>
              <Button disabled={keptBusy} onClick={() => setAsking(null)}>
                Cancel
              </Button>
              <Button
                kind={asking.kind === "forget" ? "danger" : "primary"}
                disabled={keptBusy}
                onClick={() => void (asking.kind === "forget" ? forget() : switchKeep(asking.keep))}
              >
                {keptBusy ? <Spinner /> : null}
                {asking.kind === "forget" ? "Forget" : "Switch"}
              </Button>
            </>
          }
        >
          <p>{asking.kind === "forget" ? FORGET_ASK : switchAsk(asking.keep)}</p>
        </Dialog>
      )}
    </aside>
  );
}

function subscribeScheme(listener: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => undefined;
  const query = window.matchMedia("(prefers-color-scheme: dark)");
  query.addEventListener?.("change", listener);
  return () => query.removeEventListener?.("change", listener);
}

/** Whether this device is set to dark. */
function useSystemDark(): boolean {
  return useSyncExternalStore(
    subscribeScheme,
    () => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches,
    () => false,
  );
}

/** The hint of the Browser button and of the picture: how the keyboard gets in and out. */
export function browserHint(_shown: boolean, hints: boolean): string {
  // (T3 Code's words for its panel toggles; the pages stay open when it is hidden.)
  return `Toggle browser${hints ? " (Ctrl+')" : ""}`;
}
