// The terminals of a thread: real shells in the folder the thread works in,
// shown below the conversation. They run in Octet's engine, not in this
// window: closing the window (or updating Octet) leaves them running, and
// what they printed lately is shown again when the window comes back.

import type { FitAddon } from "@xterm/addon-fit";
import type { ITheme, Terminal } from "@xterm/xterm";
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

import { pathShown } from "../lib/format";
import { matchesShortcut } from "../lib/shortcuts";
import { useNarrow } from "../lib/narrow";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import {
  bringTerminalToFront,
  closeTerminal,
  followTerminal,
  machineOf,
  onTerminalOutput,
  openTerminal,
  resizeTerminal,
  showTerminals,
  typeInTerminal,
  useStore,
  type TerminalPiece,
} from "../lib/store";
import { onPhone } from "../lib/phone";
import { bytesOf, clampHeight, COLOURS, isNewPiece, PhoneKeys, tabNames } from "../lib/terminal";
import type { TerminalInfo } from "../lib/types";
import { BackButton } from "./Back";
import { Icon, IconButton, Spinner } from "./ui";

/** One terminal as this window shows it. It lives on while it is hidden. */
interface Session {
  term: Terminal;
  fit: FitAddon;
  /** What the terminal draws in; it moves into whichever pane shows it. */
  screen: HTMLDivElement;
  /** Whether it was put on the screen at least once (it can only be drawn from then on). */
  opened: boolean;
  /** The connection to the engine it was last followed on (0: never). */
  connection: number;
  /** The number of the last piece that was written. */
  seq: number;
  /** Pieces that arrive while what was printed before is being fetched. */
  early: TerminalPiece[] | null;
  /** Counts the times following was started: an older answer is dropped. */
  round: number;
  /**
   * What was printed before is being written again. Programs ask their
   * terminal questions as they print; the answers to old questions must not
   * be typed into the shell a second time.
   */
  replaying: boolean;
  /** On a phone only: the letter keys, read as they come (see `PhoneKeys`). */
  phoneKeys: PhoneKeys | null;
}

const sessions = new Map<string, Session>();
const pendingSessions = new Map<string, Promise<Session>>();
let listening = false;
/** The user asked for a terminal: the next one shown takes the keyboard. */
let focusNext = false;

interface XtermModules {
  Terminal: typeof import("@xterm/xterm").Terminal;
  FitAddon: typeof import("@xterm/addon-fit").FitAddon;
}

/** Loaded once on first terminal open so startup never parses xterm when unused. */
let xtermLoading: Promise<XtermModules> | null = null;
function loadXterm(): Promise<XtermModules> {
  if (xtermLoading === null) {
    xtermLoading = Promise.all([
      import("@xterm/xterm"),
      import("@xterm/addon-fit"),
      import("@xterm/xterm/css/xterm.css"),
    ]).then(([xterm, fit]) => ({ Terminal: xterm.Terminal, FitAddon: fit.FitAddon }));
  }
  return xtermLoading;
}

const WINDOWS = typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent);
const LIGHT = "(prefers-color-scheme: light)";
const HEIGHT_KEY = "octet.terminalHeight";

/** Make the terminal that is shown next take the keyboard (the user asked for it). */
export function focusTerminalSoon(): void {
  focusNext = true;
}

/** What the right-click menu does with a terminal: copy what is selected in it, and paste into it. */
export interface TerminalReach {
  selection(): string;
  /** Type `text` in, as a paste with Ctrl+V does. */
  paste(text: string): void;
}

/** The terminals that are not a thread's (the sign-in dialog's), and what they draw in. */
const lent = new Map<HTMLElement, Terminal>();

/** The terminal `element` is part of, if it is one. */
export function terminalAt(element: Element): TerminalReach | null {
  const drawn: [HTMLElement, Terminal][] = [...[...sessions.values()].map((session): [HTMLElement, Terminal] => [session.screen, session.term]), ...lent];
  for (const [screen, term] of drawn) {
    if (!screen.contains(element)) continue;
    return {
      selection: () => (term.hasSelection() ? term.getSelection() : ""),
      paste: (text) => {
        term.focus();
        term.paste(text);
      },
    };
  }
  return null;
}

function colours(): ITheme {
  const style = getComputedStyle(document.documentElement);
  const pick = (name: string, fallback: string) => style.getPropertyValue(name).trim() || fallback;
  const light = window.matchMedia(LIGHT).matches;
  const background = pick("--bg", light ? "#fcfcfb" : "#0f1113");
  const text = pick("--text", light ? "#1c1f22" : "#e6e8ea");
  return {
    ...(light ? COLOURS.light : COLOURS.dark),
    background,
    foreground: text,
    cursor: text,
    cursorAccent: background,
    selectionBackground: light ? "rgba(13, 148, 136, 0.28)" : "rgba(94, 234, 212, 0.3)",
  };
}

function printed(piece: TerminalPiece): void {
  const session = sessions.get(piece.id);
  if (session === undefined) return;
  if (session.early !== null) {
    session.early.push(piece);
    return;
  }
  if (!isNewPiece(piece.seq, session.seq)) return;
  if (piece.seq !== undefined && piece.seq !== 0) session.seq = piece.seq;
  session.term.write(bytesOf(piece.data));
}

/** Every terminal that is drawn: they all change colours with the system's light or dark. */
const living = new Set<Terminal>();
let themed = false;

/**
 * A terminal as every terminal of the app is set up: its font, colours and
 * keys (Ctrl+C copies what is selected, Ctrl+V pastes, Ctrl+` is left to the
 * thread). `keys`: a first look at each key pressed; `false` keeps it from
 * the terminal. Give it up with `dropTerminal`.
 */
export async function makeTerminal(keys?: (event: KeyboardEvent) => boolean): Promise<{ term: Terminal; fit: FitAddon }> {
  const { Terminal, FitAddon } = await loadXterm();
  if (!themed) {
    themed = true;
    window.matchMedia(LIGHT).addEventListener("change", () => {
      for (const term of living) term.options.theme = colours();
    });
  }
  const term = new Terminal({
    fontFamily: getComputedStyle(document.documentElement).getPropertyValue("--mono").trim() || "monospace",
    fontSize: 13,
    lineHeight: 1.2,
    cursorBlink: true,
    scrollback: 5000,
    theme: colours(),
    // Colours a program chose for another background stay readable.
    minimumContrastRatio: 4.5,
    ...(WINDOWS ? { windowsPty: { backend: "conpty" as const } } : {}),
  });
  living.add(term);
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown") return true;
    if (keys !== undefined && !keys(event)) return false;
    const key = event.key.toLowerCase();
    const command = event.ctrlKey && !event.altKey && !event.metaKey;
    const macCommand = event.metaKey && !event.ctrlKey && !event.altKey;
    // Toggle terminal shortcut: hide the terminals (handled by the thread).
    if (matchesShortcut(event, "toggle_terminal")) return false;
    // Ctrl+C (with selection/Shift) or Cmd+C (macOS) copies; bare Ctrl+C sends SIGINT.
    if ((command && key === "c" && (event.shiftKey || term.hasSelection())) || (macCommand && key === "c" && term.hasSelection())) {
      const selected = term.getSelection();
      if (selected !== "") void navigator.clipboard.writeText(selected).catch(() => undefined);
      term.clearSelection();
      event.preventDefault();
      return false;
    }
    // Ctrl+V or Cmd+V pastes: the page does it, and the terminal takes what was pasted.
    if ((command || macCommand) && key === "v") return false;
    return true;
  });
  return { term, fit };
}

/** A terminal made with `makeTerminal` is not drawn any more. */
export function dropTerminal(term: Terminal): void {
  living.delete(term);
  for (const [screen, lentTerm] of lent) if (lentTerm === term) lent.delete(screen);
  // A terminal measures itself once just after it is opened (a timer of its
  // own); given up before that, the timer finds it taken apart and throws.
  setTimeout(() => term.dispose(), 0);
}

/** A terminal that is not a thread's is drawn in `screen`: the right-click menu copies from it and pastes into it too. */
export function lendTerminal(screen: HTMLElement, term: Terminal): void {
  lent.set(screen, term);
}

async function sessionFor(id: string): Promise<Session | null> {
  const existing = sessions.get(id);
  if (existing !== undefined) return existing;
  const inflight = pendingSessions.get(id);
  if (inflight !== undefined) return inflight;
  if (!listening) {
    listening = true;
    onTerminalOutput(printed);
  }
  const loading = (async (): Promise<Session> => {
    // (`session` is there before the first key can be pressed.)
    let session: Session;
    const { term, fit } = await makeTerminal(
      (event) => session.phoneKeys === null || session.phoneKeys.keydown(event, term.textarea?.value ?? ""),
    );
    const screen = document.createElement("div");
    screen.className = "terminal-screen";
    session = {
      term,
      fit,
      screen,
      opened: false,
      connection: 0,
      seq: 0,
      early: null,
      round: 0,
      replaying: false,
      phoneKeys: null,
    };
    term.onData((text) => {
      if (!session.replaying) typeInTerminal(id, text);
    });
    term.onResize(({ cols, rows }) => resizeTerminal(id, cols, rows));
    return session;
  })();
  pendingSessions.set(id, loading);
  const session = await loading;
  if (pendingSessions.get(id) !== loading) {
    // Swept before xterm finished loading.
    dropTerminal(session.term);
    session.screen.remove();
    return null;
  }
  pendingSessions.delete(id);
  sessions.set(id, session);
  return session;
}

/**
 * On a phone, read the letter keys as they come (see `PhoneKeys`): once the
 * terminal is on the screen and has its hidden text box. Not on a computer.
 */
function readKeysAsTheyCome(session: Session): void {
  const box = session.term.textarea;
  if (!onPhone() || box === undefined || session.phoneKeys !== null) return;
  const keys = new PhoneKeys();
  session.phoneKeys = keys;
  box.addEventListener("input", () => {
    const typed = keys.input(box.value);
    if (typed !== null) session.term.input(typed);
  });
  box.addEventListener("keyup", () => keys.keyup());
  box.addEventListener("compositionstart", () => keys.compositionStart());
  // xterm sends the composed word after its own setTimeout(0), started by its
  // listener on this same event, which was added first: this one runs after it.
  box.addEventListener("compositionend", () => setTimeout(() => keys.sent(), 0));
}

/** Forget the terminals that are not open any more. */
function sweep(open: Readonly<Record<string, readonly TerminalInfo[]>>): void {
  const alive = new Set<string>();
  for (const list of Object.values(open)) for (const terminal of list) alive.add(terminal.id);
  for (const id of pendingSessions.keys()) {
    if (!alive.has(id)) pendingSessions.delete(id);
  }
  for (const [id, session] of sessions) {
    if (alive.has(id)) continue;
    session.round += 1;
    dropTerminal(session.term);
    session.screen.remove();
    sessions.delete(id);
  }
}

/** Follow a terminal on this connection: show what it printed lately, then what it prints. */
async function follow(id: string, session: Session, connection: number): Promise<void> {
  session.connection = connection;
  const round = ++session.round;
  session.early = [];
  const caught = await followTerminal(id);
  if (session.round !== round || sessions.get(id) !== session) return;
  const early = session.early ?? [];
  session.early = null;
  if (caught === null) return;
  session.term.reset();
  session.seq = caught.seq;
  if (caught.output.length > 0) {
    session.replaying = true;
    caught.output.forEach((piece, at) => {
      const last = at === caught.output.length - 1;
      session.term.write(bytesOf(piece), last ? () => (session.replaying = false) : undefined);
    });
  }
  for (const piece of early) printed(piece);
}

/** Make the terminal as large as the place it is shown in, and tell its shell. */
function fitNow(id: string, session: Session): void {
  if (!session.screen.isConnected || session.screen.clientHeight === 0) return;
  try {
    session.fit.fit();
  } catch {
    return;
  }
  // Also when nothing changed here: the engine may think otherwise.
  resizeTerminal(id, session.term.cols, session.term.rows);
}

function rememberedHeight(): number {
  try {
    const kept = Number(localStorage.getItem(HEIGHT_KEY));
    return Number.isFinite(kept) && kept > 0 ? kept : 280;
  } catch {
    return 280;
  }
}

const NONE: readonly TerminalInfo[] = [];

export function TerminalPane({ thread }: { thread: string }) {
  const list = useStore((state) => state.terminals[thread]) ?? NONE;
  const all = useStore((state) => state.terminals);
  const opening = useStore((state) => state.terminalsOpening[thread] === true);
  // Counted per computer: a terminal on another one is followed again when that one is reached again.
  const connection = useStore((state) => machineOf(state, thread)?.connection ?? state.connection);
  const chosen = useStore((state) => state.terminalInFront[thread]);
  const home = useStore((state) => state.info?.home ?? null);
  /** A terminal of this computer: only its folders are shortened with `~`. */
  const here = useStore((state) => machineOf(state, thread) === undefined);
  const front = list.find((terminal) => terminal.id === chosen) ?? list[list.length - 1];
  const frontId = front?.id ?? null;
  const names = tabNames(list);
  const narrow = useNarrow();
  const ownFrame = useWindowFrame().own;
  const pane = useRef<HTMLElement>(null);
  const place = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(rememberedHeight);

  useEffect(() => sweep(all), [all]);

  useEffect(() => {
    const box = place.current;
    if (frontId === null || box === null) return;
    let active = true;
    let mounted: Session | null = null;
    let frame = 0;
    let observer: ResizeObserver | null = null;
    void sessionFor(frontId).then((session) => {
      if (!active || session === null) return;
      mounted = session;
      box.replaceChildren(session.screen);
      if (!session.opened) {
        session.opened = true;
        session.term.open(session.screen);
        readKeysAsTheyCome(session);
      }
      fitNow(frontId, session);
      if (session.connection !== connection) void follow(frontId, session, connection);
      if (focusNext) {
        focusNext = false;
        session.term.focus();
      }
      observer = new ResizeObserver(() => {
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(() => fitNow(frontId, session));
      });
      observer.observe(box);
    });
    return () => {
      active = false;
      cancelAnimationFrame(frame);
      observer?.disconnect();
      mounted?.screen.remove();
    };
  }, [frontId, connection]);

  /** Drag the upper edge to make the terminals taller or lower. */
  const drag = (down: ReactPointerEvent<HTMLDivElement>) => {
    const grip = down.currentTarget;
    const available = pane.current?.parentElement?.clientHeight ?? window.innerHeight;
    const from = down.clientY;
    const was = pane.current?.offsetHeight ?? height;
    let now = was;
    grip.setPointerCapture(down.pointerId);
    const move = (event: PointerEvent) => {
      now = clampHeight(was + (from - event.clientY), available);
      setHeight(now);
    };
    const up = () => {
      grip.removeEventListener("pointermove", move);
      grip.removeEventListener("pointerup", up);
      grip.removeEventListener("pointercancel", up);
      try {
        localStorage.setItem(HEIGHT_KEY, String(now));
      } catch {
        // Not remembered, then.
      }
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up);
    grip.addEventListener("pointercancel", up);
  };

  const another = () => {
    focusTerminalSoon();
    void openTerminal(thread);
  };

  return (
    <section className="terminals" ref={pane} style={{ height }} aria-label="Terminals">
      <div
        className="terminals-grip"
        role="separator"
        aria-orientation="horizontal"
        aria-label="Drag to make the terminals taller or lower"
        onPointerDown={drag}
      />
      {/* (In the phone layout the terminals cover the thread: their head is the window's top bar then.) */}
      <div className="terminals-head" {...dragRegion(ownFrame && narrow)}>
        {narrow && <BackButton label="Back to the thread" />}
        <div className="terminal-tabs" role="tablist" aria-label="The terminals of this thread">
          {list.map((terminal, at) => {
            const inFront = terminal.id === frontId;
            return (
              <div key={terminal.id} className={`terminal-tab ${inFront ? "terminal-tab-front" : ""}`}>
                <button
                  type="button"
                  role="tab"
                  aria-selected={inFront}
                  className="terminal-tab-name"
                  onClick={() => {
                    focusTerminalSoon();
                    bringTerminalToFront(thread, terminal.id);
                    // The one in front already: only the keyboard moves.
                    if (inFront) sessions.get(terminal.id)?.term.focus();
                  }}
                >
                  <Icon name="terminal" size={13} />
                  {names[at]}
                </button>
                <button
                  type="button"
                  className="terminal-tab-close"
                  title="Close this terminal (what is running in it is stopped)"
                  aria-label={`Close ${names[at]}`}
                  onClick={() => closeTerminal(terminal.id)}
                >
                  <Icon name="x" size={12} />
                </button>
              </div>
            );
          })}
          <IconButton icon="plus" label="Open another terminal" size={14} disabled={opening} onClick={another} />
        </div>
        {front !== undefined && (
          <span className="terminals-where" title={`This terminal started in ${front.cwd}`}>
            {pathShown(front.cwd, home, here)}
          </span>
        )}
        <IconButton
          icon="down"
          className="terminals-hide"
          label="Hide the terminals (they keep running)"
          onClick={() => showTerminals(thread, false)}
        />
      </div>
      {frontId !== null ? (
        <div className="terminal-place" ref={place} role="tabpanel" aria-label={names[list.indexOf(front!)]} />
      ) : (
        <div className="terminals-empty">
          {opening ? (
            <>
              <Spinner /> Opening a terminal…
            </>
          ) : (
            <>
              No terminal is open in this thread.
              <button type="button" className="link" onClick={another}>
                Open one
              </button>
            </>
          )}
        </div>
      )}
    </section>
  );
}
