// Reading a page through a WebView's (or Chrome's) debugging socket, for the
// smoke test: its text, and the uncaught errors and console errors it had.
// Nothing here can hang: every wait has a time limit, and anything that goes
// wrong (no page, a socket that never opens, closes, or never answers; the
// page changing just then, as it does while the app starts) gives `null`.

/** What `promise` resolves with, or `null` when it rejects or `ms` pass first. */
export function within(ms, promise) {
  let timer;
  const late = new Promise((ok) => {
    timer = setTimeout(() => ok(null), ms);
  });
  return Promise.race([Promise.resolve(promise).catch(() => null), late]).finally(() => clearTimeout(timer));
}

/** One line for an uncaught error the page had (`Runtime.exceptionThrown`). */
function exceptionLine(details) {
  const what = details?.exception?.description ?? details?.text ?? "an error";
  const where = details?.url ? ` (${details.url}:${(details.lineNumber ?? 0) + 1}:${(details.columnNumber ?? 0) + 1})` : "";
  // (The message and the first two places of its stack.)
  const lines = String(what)
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");
  return `${lines.slice(0, 3).join(" ")}${where}`.slice(0, 400);
}

/** One line for an event of the page that says an error, or `null` for any other event. */
function errorOf(message) {
  if (message.method === "Runtime.exceptionThrown") return exceptionLine(message.params?.exceptionDetails);
  if (message.method === "Runtime.consoleAPICalled" && message.params?.type === "error") {
    const said = (message.params.args ?? []).map((arg) => arg.value ?? arg.description ?? "").join(" ");
    return `console.error: ${said}`.slice(0, 400);
  }
  if (message.method === "Log.entryAdded" && message.params?.entry?.level === "error") {
    const entry = message.params.entry;
    return `${entry.text ?? ""}${entry.url ? ` (${entry.url})` : ""}`.slice(0, 400);
  }
  return null;
}

/**
 * The page served by the debugging socket at `127.0.0.1:<port>`:
 * - `text`: its `document.body.innerText`, or `null` when it could not be had;
 * - `errors`: its uncaught errors and console errors so far (the page hands a
 *   new reader those that came before), at most 20, or `null` when they could
 *   not be had.
 * Each step (the list of pages, the socket opening, each answer) may take at
 * most `limit` milliseconds, so this settles within about four times that.
 */
export async function readPage(port, { limit = 4000 } = {}) {
  const nothing = { text: null, errors: null };
  let socket = null;
  try {
    const targets = await within(
      limit,
      fetch(`http://127.0.0.1:${port}/json`, { signal: AbortSignal.timeout(limit) }).then((response) => response.json()),
    );
    const page = Array.isArray(targets) ? targets.find((target) => target?.type === "page" && target.webSocketDebuggerUrl) : undefined;
    if (page === undefined) return nothing;

    socket = new WebSocket(page.webSocketDebuggerUrl);
    const ws = socket;
    /** The calls still waiting for their answer, by id; all get `null` once the socket closes. */
    const waiting = new Map();
    const errors = [];
    let closed = false;
    const opened = new Promise((ok) => {
      ws.onopen = () => ok(true);
      ws.onerror = () => ok(false);
      ws.onclose = () => ok(false);
    });
    if ((await within(limit, opened)) !== true) return nothing;
    ws.onclose = ws.onerror = () => {
      closed = true;
      for (const answer of waiting.values()) answer(null);
      waiting.clear();
    };
    ws.onmessage = (event) => {
      let message;
      try {
        message = JSON.parse(String(event.data));
      } catch {
        return;
      }
      if (typeof message?.id === "number") {
        waiting.get(message.id)?.(message);
        waiting.delete(message.id);
        return;
      }
      const error = message ? errorOf(message) : null;
      if (error !== null) errors.push(error);
    };
    let next = 0;
    /** One call: its result, or `null` (an error answer, a closed socket, or no answer in time). */
    const call = async (method, params = {}) => {
      if (closed) return null;
      const id = ++next;
      const answer = new Promise((ok) => waiting.set(id, ok));
      try {
        ws.send(JSON.stringify({ id, method, params }));
      } catch {
        waiting.delete(id);
        return null;
      }
      const message = await within(limit, answer);
      waiting.delete(id);
      return message && !message.error ? (message.result ?? {}) : null;
    };

    // (Enabling them hands over the errors and console messages that came before.)
    const told = (await call("Runtime.enable")) !== null;
    await call("Log.enable");
    const read = await call("Runtime.evaluate", { expression: "document.body ? document.body.innerText : ''", returnByValue: true });
    return {
      text: read === null || read.exceptionDetails ? null : String(read.result?.value ?? ""),
      errors: told ? errors.slice(0, 20) : null,
    };
  } catch {
    return nothing;
  } finally {
    try {
      socket?.close();
    } catch {
      // (Already closed.)
    }
  }
}
