// The small building blocks every screen uses.

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type CSSProperties,
  type ReactNode,
} from "react";

import { isImeEvent } from "../lib/ime";

// ───────────────────────── icons ─────────────────────────

const PATHS = {
  plus: "M12 5v14M5 12h14",
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  down: "m6 9 6 6 6-6",
  right: "m9 6 6 6-6 6",
  "chevron-left": "m15 18-6-6 6-6",
  up: "m6 15 6-6 6 6",
  send: "M12 19V5M5 12l7-7 7 7",
  stop: "M7 7h10v10H7z",
  check: "m5 12 5 5 9-10",
  x: "M6 6l12 12M18 6 6 18",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  user: "M19 21a7 7 0 0 0-14 0M12 13a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
  users:
    "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M9 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75",
  shield: "M12 3 4 6v6c0 4.5 3.2 8 8 9 4.8-1 8-4.5 8-9V6z",
  model: "M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5 18 18M18 6l-2.5 2.5M8.5 15.5 6 18",
  copy: "M9 9h10v10H9zM5 15V5h10",
  archive: "M4 8h16v11H4zM3 4h18v4H3zM10 12h4",
  pencil: "M4 20h4L19 9l-4-4L4 16zM14 6l4 4",
  external: "M14 4h6v6M20 4l-9 9M18 14v5H5V6h5",
  refresh: "M20 11a8 8 0 0 0-14.9-3M4 4v4h4M4 13a8 8 0 0 0 14.9 3M20 20v-4h-4",
  pause: "M9 5v14M15 5v14",
  play: "M7 5v14l11-7z",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6",
  bolt: "M13 3 5 13h6l-1 8 8-10h-6z",
  alert: "M12 9v4M12 17h.01M10.3 4.3 2.6 18a2 2 0 0 0 1.7 3h15.4a2 2 0 0 0 1.7-3L13.7 4.3a2 2 0 0 0-3.4 0z",
  settings:
    "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19 12a7 7 0 0 0-.1-1.2l2-1.5-2-3.4-2.3.9a7 7 0 0 0-2.1-1.2L14 3h-4l-.5 2.6a7 7 0 0 0-2.1 1.2l-2.3-.9-2 3.4 2 1.5a7 7 0 0 0 0 2.4l-2 1.5 2 3.4 2.3-.9a7 7 0 0 0 2.1 1.2L10 21h4l.5-2.6a7 7 0 0 0 2.1-1.2l2.3.9 2-3.4-2-1.5c.1-.4.1-.8.1-1.2z",
  layers: "m12 3 9 5-9 5-9-5zM3 13l9 5 9-5",
  agent: "M8 8h8v8H8zM12 4v4M12 16v4M4 12h4M16 12h4",
  download: "M12 4v11M7 10l5 5 5-5M5 20h14",
  info: "M12 11v6M12 7h.01M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z",
  branch: "M6 4v11M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 9c0 5-5 5-9 7",
  changes: "M12 4v8M8 8h8M8 18h8",
  terminal: "m4 17 6-6-6-6M12 19h8",
  back: "M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 0 11H11",
  left: "M19 12H5M12 19l-7-7 7-7",
  camera: "M4 8h3l2-3h6l2 3h3v11H4zM12 17a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
  book: "M5 4h11a3 3 0 0 1 3 3v13H8a3 3 0 0 1-3-3zM5 17a3 3 0 0 1 3-3h11",
  search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4",
  pin: "M12 16v5M9 4h6l-1 6 3 3v3H7v-3l3-3z",
  bell: "M18 8A6 6 0 0 0 6 8c0 7-3 9-3 9h18s-3-2-3-9M13.73 21a2 2 0 0 1-3.46 0",
  bellOff: "M13.73 21a2 2 0 0 1-3.46 0M18.63 13A17.9 17.9 0 0 1 18 8M6.26 6.26A5.86 5.86 0 0 0 6 8c0 7-3 9-3 9h14M18 8a6 6 0 0 0-9.33-5M2 2l20 20",
  chart: "M5 20v-8M12 20V5M19 20v-5",
  bring: "M4 5h9M4 19h9M4 5v14M20 12H9M13 8l-4 4 4 4",
  clip: "m20.5 11.5-8.6 8.6a5.5 5.5 0 0 1-7.8-7.8l8.6-8.6a3.7 3.7 0 0 1 5.2 5.2l-8.6 8.6a1.8 1.8 0 0 1-2.6-2.6l7.9-7.9",
  file: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5",
  plug: "M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4",
  clock: "M12 7v5l3 2M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z",
  mic: "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3",
  computer: "M4 5h16v11H4zM9 20h6M12 16v4",
  /** A desktop monitor: Computer Use (Lucide's monitor). */
  monitor: "M3 4h18a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM8 21h8M12 17v4",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  globe: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3 12h18M12 3c2.5 2.5 3.8 5.5 3.8 9s-1.3 6.5-3.8 9c-2.5-2.5-3.8-5.5-3.8-9s1.3-6.5 3.8-9z",
  keyboard: "M3 7h18v10H3zM7 11h.01M11 11h.01M15 11h.01M8 14h8",
  hand: "M8 13V6a1.5 1.5 0 0 1 3 0v5M11 11V4.5a1.5 1.5 0 0 1 3 0V11M14 11V6a1.5 1.5 0 0 1 3 0v7c0 4-2.5 7-6 7-2.5 0-4-1.5-5.5-3.5L3.8 14a1.5 1.5 0 0 1 2.4-1.8L8 14",
  sun: "M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4",
  moon: "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z",
  /** A tray: a message put aside. */
  tray: "M4 13h4.5l1.5 2.5h4l1.5-2.5H20M6.5 5h11L20 13v6H4v-6z",
  command: "M9 6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3z",
  /** A thread, in the command palette. */
  chat: "M5 5h14v10H10l-5 4z",
  /** A dashed square: no project folder (just a conversation). */
  "no-project": "M4 8V4h4M10 4h4M16 4h4v4M20 10v4M20 16v4h-4M14 20h-4M8 20H4v-4M4 14v-4",
  /** A pull request that is open: a branch's line, and an arrow back to the line it goes into. */
  "pull-request":
    "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 9v6M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 15V9a3 3 0 0 0-3-3h-4M13.5 3.5 11 6l2.5 2.5",
  /** A draft: the line it goes into is not drawn yet. */
  "pull-request-draft":
    "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 9v6M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 11h.01M18 6.5h.01",
  /** A closed one: an x where it would have gone in. */
  "pull-request-closed":
    "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 9v6M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 15v-3M15.5 4.5l5 5M20.5 4.5l-5 5",
  /** A merged one: the branch went into the line. */
  merged: "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 9v12M18 18a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM15 15c-5 0-9-2-9-6",
  /** The window with the thread list along its left side: hiding the list and showing it again. */
  sidebar: "M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM9.5 4v16",
  /** Three lines, each shorter: what the list shows and how. */
  filter: "M4 7h16M7 12h10M10 17h4",
  /** A folder with a plus: a new thread in a folder. */
  "folder-plus": "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10.5v5M9.5 13h5",
  /** A pencil on a square: a new thread. */
  compose: "M11 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5M16.5 4.5a2.1 2.1 0 0 1 3 3L12 15l-3.5 1 1-3.5z",
  /** A tick in a ring: finished. */
  done: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zm-3-10 2 2 4-4",
  /** A square with three lines: a thread's details card (Lucide's square-menu, as T3 Code's header has it). */
  details: "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM7 8h10M7 12h10M7 16h10",
  /** A window with a panel along its foot: the terminals (Lucide's panel-bottom). */
  "panel-bottom": "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM3 15h18",
  /** A window with a panel along its right side (Lucide's panel-right). */
  "panel-right": "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM15 3v18",
  /** A page with a plus and a line: what a thread changed (Lucide's file-diff). */
  "file-diff": "M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7zM9 10h6M12 13V7M9 17h6",
  /** A dashed ring: working (Lucide's circle-dashed). */
  working:
    "M10.1 2.182a10 10 0 0 1 3.8 0M13.9 21.818a10 10 0 0 1-3.8 0M17.609 3.721a10 10 0 0 1 2.69 2.7M2.182 13.9a10 10 0 0 1 0-3.8M20.279 17.609a10 10 0 0 1-2.7 2.69M21.818 10.1a10 10 0 0 1 0 3.8M3.721 6.391a10 10 0 0 1 2.7-2.69M6.391 20.279a10 10 0 0 1-2.69-2.7",
  /** A dashed ring with a dot: waiting (Lucide's circle-dot-dashed). */
  waiting:
    "M10.1 2.18a9.93 9.93 0 0 1 3.8 0M17.6 3.71a9.95 9.95 0 0 1 2.69 2.7M21.82 10.1a9.93 9.93 0 0 1 0 3.8M20.29 17.6a9.95 9.95 0 0 1-2.7 2.69M13.9 21.82a9.94 9.94 0 0 1-3.8 0M6.4 20.29a9.95 9.95 0 0 1-2.69-2.7M2.18 13.9a9.93 9.93 0 0 1 0-3.8M3.71 6.4a9.95 9.95 0 0 1 2.7-2.69M12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z",
  /** A shield with a question mark: asks for an OK (Lucide's shield-question). */
  "shield-question":
    "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1zM9.1 9a3 3 0 0 1 5.82 1c0 2-3 3-3 3M12 17h.01",
  /** A speech bubble with a question mark: the AI asks the person a question (Lucide's message-circle-question). */
  "message-circle-question":
    "M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3M12 17h.01",
  /** A speech bubble: a question the AI asked, answered (Lucide's message-circle). */
  "message-circle":
    "M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719",
  /** A ring with an exclamation mark: failed (Lucide's circle-alert). */
  "circle-alert": "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zM12 8v4M12 16h.01",
  /** A ring on a line: a commit. */
  commit: "M3 12h5.5M15.5 12H21M12 15.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z",
  // Lucide's, as T3 Code's message box uses them.
  /** A padlock: asks every time. */
  lock: "M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM7 11V7a5 5 0 0 1 10 0v4",
  // (Settings → Secrets, as T3 Code's settings navigation marks its Secrets.)
  "key-round":
    "M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4zM16.5 7.5h.01",
  /** A pen on a line: edits go through. */
  "pen-line":
    "M12 20h9M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z",
  /** Ticked lines: a plan first. */
  "list-checks": "M13 5h8M13 12h8M13 19h8M3 17l2 2 4-4M3 7l2 2 4-4",
  /** A shield struck through: no questions asked. */
  "shield-off":
    "m2 2 20 20M5 5a1 1 0 0 0-1 1v7c0 5 3.5 7.5 7.67 8.94a1 1 0 0 0 .67.01c2.35-.82 4.48-1.97 5.9-3.71M9.309 3.652A12.252 12.252 0 0 0 11.24 2.28a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1v7a9.784 9.784 0 0 1-.08 1.264",
  /** An eye: may only read. */
  eye: "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  paperclip:
    "m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551",
  /** Lines and a plus: queue the message. */
  "list-plus": "M11 12H3M16 6H3M16 18H3M18 9v6M21 12h-6",
  /** An arrow turning right: steer the message in. */
  "corner-up-right": "m15 14 5-5-5-5M4 20v-7a4 4 0 0 1 4-4h12",
  /** A folder with a branch: its own copy. */
  "folder-git-2":
    "M18 19a5 5 0 0 1-5-5v8M9 20H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v5M15 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0zM22 19a2 2 0 1 1-4 0 2 2 0 0 1 4 0z",
  /** Scales: decide for me. */
  scale:
    "m16 16 3-8 3 8c-.87.65-1.92 1-3 1s-2.13-.35-3-1ZM2 16l3-8 3 8c-.87.65-1.92 1-3 1s-2.13-.35-3-1ZM7 21h10M12 3v18M3 7h2c2 0 5-1 7-2 2 1 5 2 7 2h2",
  /** Three dots in a row (Lucide's ellipsis). */
  ellipsis:
    "M12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM19 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM5 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z",
  /** A branch (Lucide's git-branch). */
  "git-branch": "M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM18 9a9 9 0 0 1-9 9",
  // Lucide's, as T3 Code's browser panel uses them.
  "arrow-right": "M5 12h14M12 5l7 7-7 7",
  /** Two arrows round: load the page again (Lucide's refresh-cw). */
  "refresh-cw": "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5",
  /** Three dots in a column: more (Lucide's ellipsis-vertical). */
  "more-vertical":
    "M12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM12 4a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM12 18a1 1 0 1 0 0 2 1 1 0 0 0 0-2z",
  /** A clock going back: recently used (Lucide's history). */
  history: "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5M12 7v5l4 2",
  /** A mast sending: local servers (Lucide's radio-tower). */
  "radio-tower":
    "M4.9 16.1C1 12.2 1 5.8 4.9 1.9M7.8 4.7a6.14 6.14 0 0 0-.8 7.5M12 9a1 1 0 1 0 0 2 1 1 0 0 0 0-2zM16.2 4.8c2 2 2.26 5.11.8 7.47M19.1 1.9a9.96 9.96 0 0 1 0 14.1M9.5 18h5M8 22l4-11 4 11",
  /** A line: zoom out (Lucide's minus). */
  minus: "M5 12h14",
  /** An arrow going back round: reset the zoom (Lucide's rotate-ccw). */
  "rotate-ccw": "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5",
  /** A box with an arrow out: open elsewhere (Lucide's external-link). */
  "external-link": "M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon({ name, size = 16, className }: { name: IconName; size?: number; className?: string }) {
  return (
    <svg
      className={className ? `icon ${className}` : "icon"}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[name]} />
    </svg>
  );
}

export function Logo({ size = 20 }: { size?: number }) {
  // Eight dots in a ring: the octet.
  const dots = Array.from({ length: 8 }, (_, index) => {
    const angle = (index / 8) * Math.PI * 2 - Math.PI / 2;
    return { x: 12 + Math.cos(angle) * 8, y: 12 + Math.sin(angle) * 8, opacity: 1 - index * 0.09 };
  });
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
      {dots.map((dot, index) => (
        <circle key={index} cx={dot.x} cy={dot.y} r="2.1" fill="currentColor" opacity={dot.opacity} />
      ))}
    </svg>
  );
}

export function Spinner({ size = 14 }: { size?: number }) {
  return <span className="spinner" style={{ width: size, height: size }} role="status" aria-label="Working" />;
}

// ───────────────────────── buttons and switches ─────────────────────────

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  kind?: "plain" | "primary" | "quiet" | "danger";
  size?: "normal" | "small";
  icon?: IconName;
};

export function Button({ kind = "plain", size = "normal", icon, className, children, ...rest }: ButtonProps) {
  const classes = ["button", `button-${kind}`, size === "small" ? "button-small" : "", className ?? ""].join(" ");
  return (
    <button type="button" className={classes} {...rest}>
      {icon && <Icon name={icon} size={size === "small" ? 14 : 16} />}
      {children}
    </button>
  );
}

export function IconButton({
  icon,
  label,
  size = 16,
  className,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon: IconName; label: string; size?: number }) {
  return (
    <button type="button" className={`icon-button ${className ?? ""}`} title={label} aria-label={label} {...rest}>
      <Icon name={icon} size={size} />
    </button>
  );
}

export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      className={`switch ${checked ? "switch-on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      <span className="switch-knob" />
    </button>
  );
}

// ───────────────────────── popover ─────────────────────────

interface Place {
  style: CSSProperties;
}

/** The popovers that are open, the newest last: only the newest one hears Escape. */
const OPEN_POPOVERS: object[] = [];

/** The phone layout's width (lib/narrow.ts), where a popover with `sheet` is a sheet. */
const SHEET_QUERY = "(max-width: 719.98px)";

/**
 * A panel that opens next to its button and closes on a click elsewhere or
 * Escape. It opens to the side with more room (or above, with `side="top"`,
 * where it fits) and never leaves the window. With `sheet`, in the phone
 * layout it rises from the foot of the screen instead, full width, over a
 * dimmed page. A popover opened inside another closes first on Escape.
 */
export function Popover({
  button,
  children,
  width = 320,
  align = "start",
  side,
  sheet = false,
  className,
  label,
}: {
  button: (state: { open: boolean; toggle: () => void }) => ReactNode;
  children: (close: () => void) => ReactNode;
  width?: number;
  align?: "start" | "end";
  /** Open above the button wherever it fits there. */
  side?: "top";
  /** In the phone layout: a sheet from the foot of the screen. */
  sheet?: boolean;
  /** More classes for the panel. */
  className?: string;
  /** What a screen reader calls the panel. */
  label?: string;
}) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<Place | null>(null);
  const [asSheet, setAsSheet] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);

  useLayoutEffect(() => {
    if (!open || !anchor.current) return;
    const measure = () => {
      const narrow = sheet && typeof window.matchMedia === "function" && window.matchMedia(SHEET_QUERY).matches;
      setAsSheet(narrow);
      if (narrow) {
        setPlace({ style: { left: 0, right: 0, bottom: 0, maxHeight: Math.round(window.innerHeight * 0.85) } });
        return;
      }
      const rect = anchor.current!.getBoundingClientRect();
      const margin = 8;
      const above = rect.top - margin * 2;
      const below = window.innerHeight - rect.bottom - margin * 2;
      const up = side === "top" ? above >= Math.min(360, below) : above > below;
      const panelWidth = Math.min(width, window.innerWidth - margin * 2);
      const wanted = align === "end" ? rect.right - panelWidth : rect.left;
      const left = Math.max(margin, Math.min(wanted, window.innerWidth - panelWidth - margin));
      setPlace({
        style: {
          left,
          width: panelWidth,
          maxHeight: Math.max(160, Math.min(up ? above : below, 520)),
          ...(up ? { bottom: window.innerHeight - rect.top + 6 } : { top: rect.bottom + 6 }),
        },
      });
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [open, width, align, side, sheet]);

  useEffect(() => {
    if (!open) return;
    const me = {};
    OPEN_POPOVERS.push(me);
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!panel.current?.contains(target) && !anchor.current?.contains(target)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (isImeEvent(event) || event.key !== "Escape" || OPEN_POPOVERS[OPEN_POPOVERS.length - 1] !== me) return;
      event.stopPropagation();
      setOpen(false);
      // The keyboard goes back to the button that opened it.
      anchor.current?.querySelector<HTMLElement>("button, [tabindex]")?.focus();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      const at = OPEN_POPOVERS.indexOf(me);
      if (at >= 0) OPEN_POPOVERS.splice(at, 1);
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  return (
    <>
      <span className="popover-anchor" ref={anchor}>
        {button({ open, toggle: () => setOpen((value) => !value) })}
      </span>
      {open && place && asSheet && <div className="popover-scrim" aria-hidden="true" />}
      {open && place && (
        <div
          className={["popover", asSheet ? "popover-sheet" : "", className ?? ""].filter(Boolean).join(" ")}
          ref={panel}
          style={place.style}
          role="dialog"
          aria-label={label}
        >
          {children(close)}
        </div>
      )}
    </>
  );
}

/** One choice in a popover's list. */
export function Choice({
  title,
  detail,
  selected,
  disabled,
  onClick,
  trailing,
  hint,
}: {
  title: ReactNode;
  detail?: ReactNode;
  selected?: boolean;
  disabled?: boolean;
  onClick: () => void;
  trailing?: ReactNode;
  /** Words for the tooltip, where a line under the title would be one too many. */
  hint?: string;
}) {
  return (
    <button
      type="button"
      className={`choice ${selected ? "choice-selected" : ""}`}
      title={hint}
      disabled={disabled}
      onClick={onClick}
    >
      <span className="choice-text">
        <span className="choice-title">{title}</span>
        {detail && <span className="choice-detail">{detail}</span>}
      </span>
      {trailing}
      {selected && <Icon name="check" size={15} className="choice-check" />}
    </button>
  );
}

// ───────────────────────── dialog ─────────────────────────

const FOCUSABLE =
  'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [href], [tabindex]:not([tabindex="-1"])';

/** The dialogs that are open, the newest last: only the newest one hears Escape and Tab. */
const OPEN_DIALOGS: HTMLElement[] = [];

export function Dialog({
  title,
  children,
  onClose,
  actions,
  wide,
  noDefault,
  describedBy,
  className,
  alert,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  actions: ReactNode;
  /** Room for something to write in. */
  wide?: boolean;
  /** No button takes the keyboard when it opens (so Enter decides nothing): the dialog itself does. */
  noDefault?: boolean;
  /** The id of what a screen reader reads out after the title. */
  describedBy?: string;
  /** One more class of the dialog's own (a kind of dialog with a look of its own). */
  className?: string;
  /** A question that wants an answer (`alertdialog`). */
  alert?: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  // The newest `onClose` without listening afresh every time the dialog draws itself.
  const close = useRef(onClose);
  close.current = onClose;

  useEffect(() => {
    const own = box.current;
    if (own !== null) OPEN_DIALOGS.push(own);
    const stops = () =>
      [...(box.current?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? [])].filter((element) => element.offsetParent !== null);
    const onKey = (event: KeyboardEvent) => {
      if (isImeEvent(event)) return;
      // A dialog opened over this one has the keyboard.
      if (own !== null && OPEN_DIALOGS[OPEN_DIALOGS.length - 1] !== own) return;
      if (event.key === "Escape") {
        // Escape closes the dialog only, not the screen under it.
        event.preventDefault();
        close.current();
        return;
      }
      if (event.key !== "Tab") return;
      // Tab stays inside the dialog and goes round.
      const inside = stops();
      const first = inside[0];
      const last = inside[inside.length - 1];
      if (!first || !last) return event.preventDefault();
      const at = document.activeElement;
      if (!box.current?.contains(at)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
      } else if (event.shiftKey && at === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && at === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      const at = own === null ? -1 : OPEN_DIALOGS.indexOf(own);
      if (at >= 0) OPEN_DIALOGS.splice(at, 1);
    };
  }, []);

  // The keyboard moves into the dialog when it opens and back when it closes.
  // Where the keyboard was, noted before anything inside takes it.
  const [before] = useState(() => (document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const toItself = useRef(noDefault === true);
  useEffect(() => {
    const dialog = box.current;
    if (!dialog?.contains(document.activeElement)) {
      (toItself.current ? dialog : (dialog?.querySelector<HTMLElement>(FOCUSABLE) ?? dialog))?.focus();
    }
    return () => {
      // Once the dialog is really gone, and only if nothing else took the keyboard.
      setTimeout(() => {
        const nowhere = document.activeElement === null || document.activeElement === document.body;
        if (!dialog?.isConnected && nowhere && before?.isConnected) before.focus();
      }, 0);
    };
  }, [before]);

  return (
    <div className="dialog-backdrop" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div
        className={[wide ? "dialog dialog-wide" : "dialog", className ?? ""].join(" ").trim()}
        role={alert === true ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-label={title}
        aria-describedby={describedBy}
        ref={box}
        tabIndex={-1}
      >
        <h2>{title}</h2>
        <div className="dialog-body">{children}</div>
        <div className="dialog-actions">{actions}</div>
      </div>
    </div>
  );
}

/** A usage bar: how much of a limit is left; `null`, not known (an empty bar). */
export function Meter({ percent, label }: { percent: number | null; label?: string }) {
  if (percent === null) {
    return <span className="meter meter-empty" title={label} role="img" aria-label={label ?? "not known"} />;
  }
  const clamped = Math.max(0, Math.min(100, percent));
  const level = clamped <= 10 ? "meter-high" : clamped <= 30 ? "meter-mid" : "";
  const width = clamped <= 0 ? 0 : Math.max(2, clamped);
  return (
    <span className={`meter ${level}`} title={label} role="img" aria-label={label ?? `${Math.round(clamped)}% left`}>
      <span className="meter-fill" style={{ width: `${width}%` }} />
    </span>
  );
}
