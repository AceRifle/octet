// How links in the AI's Markdown answers are checked and opened.
//
// `react-markdown`'s built-in `defaultUrlTransform` strips `file://` URLs to
// `""`, which left clickable file references (like `file:///C:/.../AGENTS.md`)
// blue in the transcript but completely dead when clicked. We allow only web,
// mail, local `file:` URLs and relative paths (never remote UNC `file://host/`
// paths or `javascript:` / `data:` URLs), and classify them so web links open
// in the browser while local files open through Octet's `open_path` command
// (which checks the path lies inside one of the user's projects and reveals
// runnable files instead of executing them).

import { joinPath } from "./format";

export type MarkdownLinkTarget =
  | { kind: "external"; url: string }
  | { kind: "file"; path: string }
  | { kind: "none" };

const CONTROL_CHARS = /[\u0000-\u001f\u007f]/;
const WINDOWS_DRIVE_PATH = /^[a-zA-Z]:[\\/]/;
const WINDOWS_DRIVE_ROOTED = /^\/[a-zA-Z]:[\\/]/;
const LOCAL_FILE_URL = /^file:\/\/(?:\/|localhost\/|[a-zA-Z]:[\\/])/i;
const EXTERNAL_URL = /^(?:https?:|mailto:)/i;

/** Whether `url` has a URL scheme before its first `/`, `?`, or `#`. */
function schemeOf(url: string): string | null {
  const colon = url.indexOf(":");
  if (colon === -1) return null;
  const slash = url.indexOf("/");
  const query = url.indexOf("?");
  const hash = url.indexOf("#");
  if ((slash !== -1 && slash < colon) || (query !== -1 && query < colon) || (hash !== -1 && hash < colon)) {
    return null;
  }
  return url.slice(0, colon).toLowerCase();
}

/**
 * URL filter passed to `ReactMarkdown`'s `urlTransform`.
 * Preserves web/mail links, local `file:` URLs, Windows drive paths, and
 * relative paths; drops unsafe schemes (`javascript:`, `data:`, …) and remote
 * network file shares (`file://server/share/...`, `//host/...`).
 */
export function markdownUrlTransform(url: string): string {
  const trimmed = url.trim();
  if (trimmed === "" || CONTROL_CHARS.test(trimmed) || trimmed.startsWith("//")) return "";
  if (WINDOWS_DRIVE_PATH.test(trimmed)) return trimmed;
  const scheme = schemeOf(trimmed);
  if (scheme === null) return trimmed;
  if (scheme === "http" || scheme === "https" || scheme === "mailto") return trimmed;
  if (scheme === "file") return LOCAL_FILE_URL.test(trimmed) ? trimmed : "";
  return "";
}

function safeDecode(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** Strip `#L10-L20` / `?query`, percent-decode, and strip trailing `:line[:col]`. */
function decodeFilePath(raw: string): string {
  const withoutHashOrQuery = raw.split(/[?#]/, 1)[0] ?? "";
  const decoded = safeDecode(withoutHashOrQuery);
  return decoded.replace(/([^:/\\]):\d+(?::\d+)?$/, "$1");
}

function normalizeWindowsPath(path: string): string {
  const unslashed = WINDOWS_DRIVE_ROOTED.test(path) ? path.slice(1) : path;
  return WINDOWS_DRIVE_PATH.test(unslashed) ? unslashed.replace(/\//g, "\\") : unslashed;
}

function extractLocalFilePath(url: string): string | null {
  const localhost = /^file:\/\/localhost(\/.*)$/i.exec(url);
  const tripleSlash = /^file:\/\/(\/.*)$/i.exec(url);
  const driveTwoSlash = /^file:\/\/([a-zA-Z]:[\\/].*)$/i.exec(url);
  const raw = localhost?.[1] ?? tripleSlash?.[1] ?? driveTwoSlash?.[1] ?? null;
  if (raw === null) return null;
  const decoded = normalizeWindowsPath(decodeFilePath(raw));
  if (decoded === "" || decoded === "/" || decoded === "\\") return null;
  return decoded;
}

/**
 * Turn a Markdown link's `href` into what clicking it should open.
 * Relative links resolve against `baseDir` (the thread's project/work folder).
 */
export function classifyMarkdownLink(href: string | undefined, baseDir: string | null): MarkdownLinkTarget {
  if (!href) return { kind: "none" };
  const trimmed = href.trim();
  if (trimmed === "" || CONTROL_CHARS.test(trimmed) || trimmed.startsWith("#") || trimmed.startsWith("//")) {
    return { kind: "none" };
  }
  if (EXTERNAL_URL.test(trimmed)) return { kind: "external", url: trimmed };

  if (/^file:/i.test(trimmed)) {
    const path = extractLocalFilePath(trimmed);
    return path === null ? { kind: "none" } : { kind: "file", path };
  }

  if (WINDOWS_DRIVE_PATH.test(trimmed)) {
    const path = normalizeWindowsPath(decodeFilePath(trimmed));
    return path === "" ? { kind: "none" } : { kind: "file", path };
  }

  // Reject any other scheme (javascript:, data:, ftp:, etc.).
  if (schemeOf(trimmed) !== null) return { kind: "none" };

  const decoded = decodeFilePath(trimmed);
  if (decoded === "") return { kind: "none" };

  // Leading `/` is an absolute Unix path unless `baseDir` is a Windows folder.
  if (decoded.startsWith("/")) {
    if (baseDir !== null && (baseDir.includes("\\") || WINDOWS_DRIVE_PATH.test(baseDir))) {
      const parts = decoded.split(/[\\/]+/).filter((part) => part !== "" && part !== ".");
      return parts.length === 0 ? { kind: "file", path: baseDir } : { kind: "file", path: joinPath(baseDir, parts.join("/")) };
    }
    return decoded === "/" ? { kind: "none" } : { kind: "file", path: decoded };
  }

  if (baseDir === null || baseDir.trim() === "") return { kind: "none" };
  const parts = decoded.split(/[\\/]+/).filter((part) => part !== "" && part !== ".");
  if (parts.length === 0) return { kind: "file", path: baseDir };
  return { kind: "file", path: joinPath(baseDir, parts.join("/")) };
}

/**
 * Format a native local path as a `file:///` URI for an `<a href>` attribute so
 * the link stays keyboard-focusable and never resolves against the app's own
 * `http://tauri.localhost/` origin.
 */
export function fileUrlFor(path: string): string {
  const normalized = path.replace(/\\/g, "/");
  if (WINDOWS_DRIVE_PATH.test(normalized)) {
    const drive = normalized.slice(0, 2);
    const rest = normalized
      .slice(2)
      .split("/")
      .map((part) => encodeURIComponent(part))
      .join("/");
    return `file:///${drive}${rest}`;
  }
  const encoded = normalized
    .split("/")
    .map((part) => encodeURIComponent(part))
    .join("/");
  return `file://${encoded.startsWith("/") ? "" : "/"}${encoded}`;
}
