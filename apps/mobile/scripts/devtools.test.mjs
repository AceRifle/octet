// Tests of devtools.mjs against a stand-in debugging socket on this computer:
// a page that answers, and every way one can fail to (the smoke test once
// waited for ever on a socket that closed without answering).
//
//   node --test scripts/

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { after, test } from "node:test";
import assert from "node:assert/strict";

import { readPage, within } from "./devtools.mjs";

/** Short, so that the waits that must run out do so quickly. */
const LIMIT = 300;

/** One text frame from the server (not masked). */
function frame(text) {
  const body = Buffer.from(text);
  const head = body.length < 126 ? Buffer.from([0x81, body.length]) : Buffer.from([0x81, 126, body.length >> 8, body.length & 0xff]);
  return Buffer.concat([head, body]);
}

/** The text frames in what a client sent (masked), and what is left over. */
function frames(buffer) {
  const texts = [];
  let at = 0;
  while (buffer.length - at >= 6) {
    let size = buffer[at + 1] & 0x7f;
    let start = at + 2;
    if (size === 126) {
      size = buffer.readUInt16BE(at + 2);
      start = at + 4;
    }
    if (buffer.length < start + 4 + size) break;
    const mask = buffer.subarray(start, start + 4);
    const body = Buffer.from(buffer.subarray(start + 4, start + 4 + size));
    for (let i = 0; i < body.length; i++) body[i] ^= mask[i % 4];
    if ((buffer[at] & 0x0f) === 1) texts.push(body.toString());
    at = start + 4 + size;
  }
  return { texts, rest: buffer.subarray(at) };
}

const servers = [];
after(() => {
  for (const { server, sockets } of servers) {
    for (const socket of sockets) socket.destroy();
    server.close();
  }
});

/**
 * A stand-in debugging socket. `list`: what `/json` says (`"hang"`: nothing,
 * ever); `upgrade`: whether the page's socket opens; `answer(message, send,
 * socket)`: what it does with each call.
 */
async function standIn({ list = "page", upgrade = true, answer = () => undefined } = {}) {
  const sockets = new Set();
  const server = createServer((request, response) => {
    if (list === "hang") return;
    const port = server.address().port;
    const page = { type: "page", url: "http://tauri.localhost/", webSocketDebuggerUrl: `ws://127.0.0.1:${port}/devtools/page/1` };
    const body = list === "page" ? [page] : list === "no-socket" ? [{ ...page, webSocketDebuggerUrl: undefined }] : [];
    response.setHeader("content-type", "application/json");
    response.end(JSON.stringify(body));
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });
  server.on("upgrade", (request, socket) => {
    if (!upgrade) return;
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    let pending = Buffer.alloc(0);
    socket.on("data", (data) => {
      const { texts, rest } = frames(Buffer.concat([pending, data]));
      pending = rest;
      for (const text of texts) answer(JSON.parse(text), (message) => socket.write(frame(JSON.stringify(message))), socket);
    });
    socket.on("error", () => undefined);
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  servers.push({ server, sockets });
  return server.address().port;
}

/** A page that answers, with an error and a console error from before. */
function answering(text) {
  return (message, send) => {
    if (message.method === "Runtime.enable") {
      send({
        method: "Runtime.exceptionThrown",
        params: { exceptionDetails: { text: "Uncaught", url: "http://tauri.localhost/assets/index.js", lineNumber: 0, columnNumber: 9, exception: { description: "TypeError: x is not a function\n    at start" } } },
      });
      send({ method: "Runtime.consoleAPICalled", params: { type: "error", args: [{ type: "string", value: "it broke" }] } });
      send({ method: "Runtime.consoleAPICalled", params: { type: "log", args: [{ type: "string", value: "only a log" }] } });
    }
    if (message.method === "Runtime.evaluate") send({ id: message.id, result: { result: { type: "string", value: text } } });
    else send({ id: message.id, result: {} });
  };
}

/** `readPage`, and how long it took. */
async function timed(port) {
  const begun = Date.now();
  const read = await readPage(port, { limit: LIMIT });
  return { ...read, took: Date.now() - begun };
}

test("a page that answers gives its text and its errors (not its logs)", async () => {
  const read = await timed(await standIn({ answer: answering("Join your Connect") }));
  assert.equal(read.text, "Join your Connect");
  assert.deepEqual(read.errors, ["TypeError: x is not a function at start (http://tauri.localhost/assets/index.js:1:10)", "console.error: it broke"]);
});

test("a socket that closes without answering gives null at once", async () => {
  const read = await timed(await standIn({ answer: (message, send, socket) => socket.destroy() }));
  assert.deepEqual([read.text, read.errors], [null, null]);
  assert.ok(read.took < LIMIT, `took ${read.took} ms`);
});

test("a page that closes after its errors still gives the errors", async () => {
  const errorsThenGone = (message, send, socket) => (message.method === "Runtime.evaluate" ? socket.destroy() : answering("")(message, send));
  const read = await timed(await standIn({ answer: errorsThenGone }));
  assert.equal(read.text, null);
  assert.equal(read.errors?.length, 2);
});

test("a socket that never answers gives null once the time is up", async () => {
  const read = await timed(await standIn({ answer: () => undefined }));
  assert.deepEqual([read.text, read.errors], [null, null]);
  assert.ok(read.took < 4 * LIMIT + 500, `took ${read.took} ms`);
});

test("a socket that never opens gives null once the time is up", async () => {
  const read = await timed(await standIn({ upgrade: false }));
  assert.equal(read.text, null);
  assert.ok(read.took < 2 * LIMIT + 500, `took ${read.took} ms`);
});

test("a list of pages that never comes gives null once the time is up", async () => {
  const read = await timed(await standIn({ list: "hang" }));
  assert.equal(read.text, null);
  assert.ok(read.took < LIMIT + 500, `took ${read.took} ms`);
});

test("no page, or a page without a socket, gives null", async () => {
  assert.equal((await timed(await standIn({ list: "none" }))).text, null);
  assert.equal((await timed(await standIn({ list: "no-socket" }))).text, null);
});

test("an error answer (the page changing just then) gives null", async () => {
  const navigated = (message, send) =>
    message.method === "Runtime.evaluate" ? send({ id: message.id, error: { code: -32000, message: "Inspected target navigated or closed" } }) : send({ id: message.id, result: {} });
  const read = await timed(await standIn({ answer: navigated }));
  assert.equal(read.text, null);
  assert.deepEqual(read.errors, []);
});

test("nothing listening gives null", async () => {
  const port = await standIn();
  const { server, sockets } = servers.pop();
  for (const socket of sockets) socket.destroy();
  await new Promise((ok) => server.close(ok));
  assert.equal((await timed(port)).text, null);
});

test("within gives null for a promise that rejects or is late, and lets its timer go", async () => {
  assert.equal(await within(50, Promise.reject(new Error("no"))), null);
  assert.equal(await within(20, new Promise(() => undefined)), null);
  assert.equal(await within(1000, Promise.resolve(7)), 7);
});
