// Pure helpers for forwarding a remote Connect machine's loopback dev server
// into this computer's browser pane via an ephemeral local 127.0.0.1:<port>.

/**
 * Extract the loopback port and path/query/hash from an HTTP loopback URL
 * (`http://localhost:<port>...`, `http://127.0.0.1:<port>...`, or
 * `http://[::1]:<port>...`). Returns `null` for non-loopback hosts, non-HTTP
 * schemes, or missing/invalid ports.
 */
export function parseLoopbackPort(url: string): { port: number; path: string } | null {
  let parsed: URL;
  try {
    parsed = new URL(url.trim());
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:") return null;
  const host = parsed.hostname.toLowerCase();
  if (host !== "localhost" && host !== "127.0.0.1" && host !== "[::1]" && host !== "::1") {
    return null;
  }
  if (!parsed.port) return null;
  const port = Number(parsed.port);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  const path = `${parsed.pathname || "/"}${parsed.search}${parsed.hash}`;
  return { port, path };
}

/** Build the local loopback URL pointing at the local port forwarder. */
export function forwardedUrl(localPort: number, path: string): string {
  const normalized = path.startsWith("/") ? path : `/${path}`;
  return `http://127.0.0.1:${localPort}${normalized}`;
}

/** Friendly display URL for a forwarded remote dev server. */
export function displayForwardedUrl(remotePort: number, machineName: string, path: string): string {
  const normalized = path.startsWith("/") ? path : `/${path}`;
  return `http://localhost:${remotePort}${normalized} (on ${machineName})`;
}
