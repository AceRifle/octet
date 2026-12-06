// What the browser pane's address field makes of what was typed: an address
// when it looks like one, else a search. The rule is T3 Code's
// (`packages/shared/src/preview.ts`, `resolveAddressBarInput` and
// `normalizePreviewUrl`, MIT; see THIRD-PARTY-NOTICES.md), ported as it is:
//
// - an address when it has a scheme with `://`, or, without any space, when
//   it is `host:port`, `localhost`, an IP address (`[::1]` too) or a dotted
//   name; `http://` for this computer's own addresses, `https://` for the rest;
// - a known scheme that is not a web page (`mailto:`, `ftp:`, `data:` …) is
//   refused;
// - everything else is a search, with DuckDuckGo.
//
// The engine still decides which addresses it opens (`octet-browser`'s
// `address.rs`); this only turns typing into an address.

/** Where a search goes; `%s` is the words searched for, encoded. */
export const SEARCH_TEMPLATE = "https://duckduckgo.com/?q=%s";

/** Said when what was typed cannot be opened (T3 Code's words, with Octet's "address"). */
export const COULD_NOT_OPEN = "Could not open this address";
export const WEB_ONLY = "Enter an http or https address.";

/** Why what was typed is not an address that can be opened. */
export class AddressError extends Error {
  constructor(
    readonly reason: "empty" | "parse" | "unsupported-protocol",
    readonly protocol?: string,
  ) {
    super(reason === "empty" ? "No address was given." : WEB_ONLY);
    this.name = "AddressError";
  }
}

const LOOPBACK_PREFIX = /^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::|\/|$)/i;
const ADDRESS_HOST = /^(?:localhost|\d{1,3}(?:\.\d{1,3}){3}|\[[\da-f:.]+\])$/i;
const BARE_HOST_PORT = /^[^/?#:@]+:\d+(?:[/?#]|$)/;
const SCHEME_WITH_AUTHORITY = /^[a-z][a-z\d+.-]*:\/\//i;
const NOT_WEB: ReadonlySet<string> = new Set([
  "about:",
  "blob:",
  "chrome:",
  "data:",
  "file:",
  "ftp:",
  "javascript:",
  "mailto:",
  "sms:",
  "ssh:",
  "tel:",
  "view-source:",
  "ws:",
  "wss:",
]);

function protocolOf(raw: string): string | undefined {
  return /^([A-Za-z][A-Za-z\d+.-]*):/.exec(raw)?.[1]?.toLowerCase().concat(":");
}

function hostName(host: string): string {
  return host
    .toLowerCase()
    .replace(/^\[|\]$/g, "")
    .replace(/\.+$/u, "");
}

function ipv4(host: string): readonly number[] | null {
  const parts = hostName(host).split(".").map(Number);
  return parts.length === 4 && parts.every((part) => Number.isInteger(part) && part >= 0 && part <= 255) ? parts : null;
}

/**
 * This computer's own host: `localhost`, `::1`, or an address in 127.0.0.0/8;
 * and, as the engine counts them (`address.rs`, `is_local`), any `*.localhost`
 * (T3 Code's rule does not have that one).
 */
export function isLoopbackHost(host: string): boolean {
  const name = hostName(host);
  if (name === "localhost" || name.endsWith(".localhost") || name === "::1") return true;
  return ipv4(name)?.[0] === 127;
}

function searchFor(template: string, words: string): string {
  return template.replaceAll("%s", encodeURIComponent(words));
}

/** A whole web address from one with or without its scheme (`http` for this computer's own, else `https`). */
export function normalizeAddress(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length === 0) throw new AddressError("empty");
  const explicit = protocolOf(trimmed);
  if (explicit !== undefined && NOT_WEB.has(explicit)) throw new AddressError("unsupported-protocol", explicit);
  const useHttp = LOOPBACK_PREFIX.test(trimmed);
  const hasScheme = SCHEME_WITH_AUTHORITY.test(trimmed);
  const candidate = hasScheme ? trimmed : `${useHttp ? "http" : "https"}://${trimmed}`;
  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    throw new AddressError("parse", protocolOf(candidate));
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") throw new AddressError("unsupported-protocol", parsed.protocol);
  // Read again rather than swap the scheme, so that an explicit :443 stays a port of http.
  if (!hasScheme && !useHttp && isLoopbackHost(parsed.hostname)) return new URL(`http://${trimmed}`).href;
  return parsed.href;
}

/**
 * What the address field opens for what was typed: the address it names, or
 * a search for it. Throws `AddressError` for nothing typed and for a scheme
 * that is not a web page.
 */
export function resolveAddressBarInput(raw: string, template: string = SEARCH_TEMPLATE): string {
  const trimmed = raw.trim();
  if (SCHEME_WITH_AUTHORITY.test(trimmed) || trimmed.length === 0) return normalizeAddress(trimmed);
  if (!/\s/.test(trimmed)) {
    // A scheme said outright is refused before it could be read as a host with a password (`mailto:a@b`).
    const protocol = protocolOf(trimmed);
    if (protocol !== undefined && (NOT_WEB.has(protocol) || !BARE_HOST_PORT.test(trimmed))) {
      if (protocol !== "http:" && protocol !== "https:") throw new AddressError("unsupported-protocol", protocol);
      return normalizeAddress(trimmed);
    }
    const authority = trimmed.split(/[/?#]/, 1)[0] ?? "";
    const withoutUser = authority.replace(/^[^@]*@/, "");
    const host = withoutUser.replace(/:\d+$/, "");
    const hasPort = host.length < withoutUser.length;
    if (hasPort || ADDRESS_HOST.test(host) || /^[^.]+(?:\.[^.]+)+\.?$/.test(host)) {
      try {
        return normalizeAddress(trimmed);
      } catch {
        // Not an address after all: searched for.
      }
    }
  }
  return searchFor(template, trimmed);
}

/** What was typed, as the pane uses it: the address to open, `null` for nothing, or why it cannot be opened. */
export function addressFor(typed: string): { address: string } | { problem: string } | null {
  if (typed.trim() === "") return null;
  try {
    return { address: resolveAddressBarInput(typed) };
  } catch (err) {
    return { problem: err instanceof Error ? err.message : WEB_ONLY };
  }
}
