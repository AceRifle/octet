// A project's servers as the page says them (lib/servers.ts): a row and its
// state from the engine's fields, the menu, the questions, the commands said
// where the window cannot do it, what each form hands on and to whom, the card
// of the question a use raises (the three uses, a first connection), and a
// use's line in the transcript.

import { describe, expect, it } from "vitest";

import {
  aboutTheFile,
  addCommand,
  addElsewhere,
  addFormProblem,
  addInput,
  addressOf,
  authorizedKeysLine,
  changeFormOf,
  changeOf,
  EMPTY_ADD,
  exitWords,
  forgetIdentityQuestion,
  KEY_FILE_LOCKED,
  NEEDS_PASSPHRASE,
  portOf,
  removeServerQuestion,
  runOutput,
  serverAsk,
  serverMenu,
  serverState,
  serverTool,
  serverUse,
  serverUseHead,
  STATE_WORDS,
  unlockCommand,
  unlockElsewhere,
  WRONG_PASSPHRASE,
  type AddForm,
} from "./servers";
import { applyEvents, EMPTY } from "./transcript";
import type { OctetEvent, ServerInfo } from "./types";

const STAGING: ServerInfo = {
  id: "srv-staging",
  project: "C:\\Users\\sam\\Projects\\billing-api",
  name: "staging",
  host: "203.0.113.5",
  port: 22,
  user: "deploy",
  note: "The staging box.",
  key: { algorithm: "ssh-ed25519", public: "ssh-ed25519 AAAAC3Nz octet-staging", fingerprint: "SHA256:abc" },
  locked: false,
  host_key: { algorithm: "ssh-ed25519", fingerprint: "SHA256:host", key: "ssh-ed25519 AAAAhost" },
  rule: "ask",
  last_used: "2026-12-02T15:40:00Z",
  unlocked: true,
};

describe("a server's row", () => {
  it("says its state from the engine's fields: a changed identity first, then a locked key, then never used", () => {
    expect(serverState(STAGING)).toBe("ready");
    expect(serverState({ ...STAGING, last_used: undefined })).toBe("new");
    expect(serverState({ ...STAGING, last_used: null })).toBe("new");
    expect(serverState({ ...STAGING, locked: true, unlocked: false })).toBe("locked");
    // A locked key that is open is ready.
    expect(serverState({ ...STAGING, locked: true, unlocked: true })).toBe("ready");
    expect(serverState({ ...STAGING, locked: true, unlocked: false, last_used: undefined })).toBe("locked");
    const changed = { ...STAGING, host_key_changed: { algorithm: "ssh-ed25519", fingerprint: "SHA256:new", key: "k" } };
    expect(serverState(changed)).toBe("changed");
    expect(serverState({ ...changed, locked: true, unlocked: false })).toBe("changed");
    expect(serverState({ ...STAGING, host_key_changed: null })).toBe("ready");
    expect(STATE_WORDS).toEqual({ changed: "Its identity changed", locked: "Locked", new: "Never used yet", ready: "Ready" });
  });

  it("writes user@host, with the port only when it is not 22", () => {
    expect(addressOf(STAGING)).toBe("deploy@203.0.113.5");
    expect(addressOf({ user: "readonly", host: "db.internal.example", port: 2222 })).toBe("readonly@db.internal.example:2222");
  });

  it("offers its menu only where things may be changed, and Lock now only for an open locked key", () => {
    expect(serverMenu(STAGING, false)).toEqual([]);
    expect(serverMenu(STAGING, true).map((entry) => entry.label)).toEqual(["Show the public key", "Change…", "Remove"]);
    expect(serverMenu({ locked: true, unlocked: false }, true).map((entry) => entry.id)).toEqual(["show-key", "change", "remove"]);
    expect(serverMenu({ locked: true, unlocked: true }, true).map((entry) => entry.label)).toEqual([
      "Show the public key",
      "Change…",
      "Lock now",
      "Remove",
    ]);
    expect(serverMenu(STAGING, true).at(-1)).toMatchObject({ id: "remove", destructive: true });
  });

  it("asks before forgetting an identity and before removing, saying where the key is deleted", () => {
    expect(forgetIdentityQuestion("old-box")).toEqual({
      title: "Forget old-box's identity?",
      body: "The next use shows its new fingerprint and asks again.",
      yes: "Forget",
    });
    expect(removeServerQuestion("staging", null)).toEqual({
      title: "Remove staging?",
      body: "Its key is deleted from this computer. The server itself is not touched.",
      yes: "Remove",
      destroys: true,
    });
    expect(removeServerQuestion("staging", "PC").body).toBe("Its key is deleted from PC. The server itself is not touched.");
  });

  it("says where the public line goes, and the commands to type on the computer that keeps the keys", () => {
    expect(authorizedKeysLine("deploy")).toBe("Put this line into ~/.ssh/authorized_keys of deploy on the server.");
    expect(unlockElsewhere("PC")).toBe("Unlock it on PC:");
    expect(unlockCommand("C:\\Users\\sam\\Projects\\billing-api", "db-replica")).toBe(
      'octet server unlock "C:\\Users\\sam\\Projects\\billing-api" db-replica',
    );
    expect(addElsewhere("PC")).toBe("Add servers on PC:");
    expect(addCommand("/home/sam/my app")).toBe('octet server add "/home/sam/my app" <name> --host <host> --user <user>');
  });
});

describe("the forms", () => {
  const form = (change: Partial<AddForm>): AddForm => ({ ...EMPTY_ADD, name: " worker ", host: " worker.example ", user: " deploy ", ...change });

  it("reads a port: empty is 22, anything else must be 1 to 65535", () => {
    expect(portOf("")).toBe(22);
    expect(portOf(" 2222 ")).toBe(2222);
    expect(portOf("0")).toBeNull();
    expect(portOf("65536")).toBeNull();
    expect(portOf("22a")).toBeNull();
  });

  it("hands a new key without a passphrase to the window's program with no secret at all", () => {
    expect(addFormProblem(form({}), false)).toBeNull();
    expect(addInput("/p", form({ note: "  the worker  " }), false)).toEqual({
      project: "/p",
      name: "worker",
      host: "worker.example",
      port: 22,
      user: "deploy",
      note: "the worker",
      rule: "ask",
    });
    // A passphrase typed and then switched off is not handed on.
    expect(addInput("/p", form({ passphrase: "typed but off", repeat: "typed but off" }), false)).not.toHaveProperty("passphrase");
  });

  it("checks a passphrase before handing it on: given, long enough, and typed twice the same", () => {
    expect(addFormProblem(form({ lock: true }), false)).toBe("Type a passphrase for the key.");
    expect(addFormProblem(form({ lock: true, passphrase: "short", repeat: "short" }), false)).toBe("A passphrase needs at least 8 characters.");
    expect(addFormProblem(form({ lock: true, passphrase: "correct horse", repeat: "correct hose" }), false)).toBe("The two passphrases differ.");
    const locked = form({ lock: true, passphrase: "correct horse", repeat: "correct horse", rule: "thread", port: "2200" });
    expect(addFormProblem(locked, false)).toBeNull();
    expect(addInput("/p", locked, false)).toEqual({
      project: "/p",
      name: "worker",
      host: "worker.example",
      port: 2200,
      user: "deploy",
      rule: "thread",
      passphrase: "correct horse",
    });
  });

  it("requires the passphrase where a key must be locked, whatever the switch says", () => {
    expect(addFormProblem(form({ lock: false }), true)).toBe("Type a passphrase for the key.");
    const typed = form({ lock: false, passphrase: "correct horse", repeat: "correct horse" });
    expect(addInput("/p", typed, true).passphrase).toBe("correct horse");
  });

  it("hands the key file (and its own passphrase, when typed) to the program", () => {
    expect(addFormProblem(form({ key: "file" }), false)).toBe("Choose the key file first.");
    const file = form({ key: "file", keyFile: "C:\\keys\\id_ed25519" });
    expect(addInput("/p", file, false)).toMatchObject({ keyFile: "C:\\keys\\id_ed25519" });
    expect(addInput("/p", file, false)).not.toHaveProperty("keyFilePassphrase");
    expect(addInput("/p", { ...file, keyFilePassphrase: "its own" }, false)).toMatchObject({ keyFilePassphrase: "its own" });
    // A file chosen and then "Make a new key" again: no file goes.
    expect(addInput("/p", { ...file, key: "make" }, false)).not.toHaveProperty("keyFile");
    expect(addFormProblem(form({ port: "x" }), false)).toBe("A server's port is a number from 1 to 65535.");
  });

  it("says a refusal about the key file under the file choice, any other at the form's foot", () => {
    const file = form({ key: "file", keyFile: "C:\\keys\\id_x" });
    for (const problem of [
      "Choose the key file first.",
      KEY_FILE_LOCKED,
      WRONG_PASSPHRASE,
      "Octet does not use RSA keys. Let Octet make a new key, or use an Ed25519 key.",
      "C:\\keys\\id_x is too large to be a private key.",
      "There is no file C:\\keys\\id_x.",
    ]) {
      expect(aboutTheFile(file, problem), problem).toBe(true);
    }
    for (const problem of [NEEDS_PASSPHRASE, "Type a passphrase for the key.", "The two passphrases differ.", "A server's name is 1 to 40 letters, digits, - and _."]) {
      expect(aboutTheFile(file, problem), problem).toBe(false);
    }
    // With a new key there is no file to speak of.
    expect(aboutTheFile(form({}), "Octet could not make a key: no randomness")).toBe(false);
  });

  it("sends the engine only what Change… changed", () => {
    const start = changeFormOf(STAGING);
    expect(start).toEqual({ name: "staging", host: "203.0.113.5", port: "22", user: "deploy", note: "The staging box.", rule: "ask" });
    expect(changeOf(STAGING, start)).toEqual({ change: {} });
    expect(changeOf(STAGING, { ...start, host: " 198.51.100.7 ", port: "2200", rule: "thread" })).toEqual({
      change: { host: "198.51.100.7", port: 2200, rule: "thread" },
    });
    expect(changeOf(STAGING, { ...start, note: "" })).toEqual({ change: { note: "" } });
    expect(changeOf(STAGING, { ...start, port: "99999" })).toEqual({ problem: "A server's port is a number from 1 to 65535." });
  });
});

describe("the question a use raises", () => {
  it("is the card of a command: its head, user@host, the command exactly as written", () => {
    const command = "cd /srv/app && git pull\nsystemctl restart app   # and wait";
    expect(serverAsk("server_run", "Run a command on staging (deploy@203.0.113.5)", command)).toEqual({
      head: "Run on staging",
      address: "deploy@203.0.113.5",
      detail: command,
      firstTime: null,
    });
  });

  it("is the card of a file sent and of a file fetched", () => {
    expect(serverAsk("server_upload", "Send a file to staging (deploy@203.0.113.5)", "Send dist/app.tar.gz to /srv/app.tar.gz")).toEqual({
      head: "Send a file to staging",
      address: "deploy@203.0.113.5",
      detail: "Send dist/app.tar.gz to /srv/app.tar.gz",
      firstTime: null,
    });
    expect(serverAsk("server_download", "Fetch a file from db-replica (readonly@db.internal.example)", "Fetch /var/log/x.log into logs/x.log")).toEqual({
      head: "Fetch a file from db-replica",
      address: "readonly@db.internal.example",
      detail: "Fetch /var/log/x.log into logs/x.log",
      firstTime: null,
    });
  });

  it("says the fingerprint the first time, under the command", () => {
    const asked = serverAsk(
      "server_run",
      "Run a command on worker (deploy@198.51.100.40)",
      "uptime\n\nFirst time: its fingerprint is SHA256:Qm4Lr8Tz1Xc6",
    );
    expect(asked).toEqual({
      head: "Run on worker",
      address: "deploy@198.51.100.40",
      detail: "uptime",
      firstTime: "First time connecting. The server's fingerprint is SHA256:Qm4Lr8Tz1Xc6",
    });
  });

  it("is not a server's card for another tool, nor for the list", () => {
    expect(serverAsk("Bash", "Run a command on staging (deploy@x)", "ls")).toBeNull();
    expect(serverAsk("browser_open", "Open example.com", "https://example.com")).toBeNull();
    expect(serverAsk("server_list", "x", "")).toBeNull();
    // A summary of another shape: said as it is.
    expect(serverAsk("server_run", "Something else", "ls")).toMatchObject({ head: "Something else", address: "", detail: "ls" });
  });

  it("is the card of a workspace sync, with or without a command", () => {
    const syncDetail = "Server: deploy@203.0.113.5:22\nDestination: .octet-offload/app";
    expect(serverAsk("server_sync", "Sync workspace to buildbox (deploy@203.0.113.5)", syncDetail)).toEqual({
      head: "Sync workspace to buildbox",
      address: "deploy@203.0.113.5",
      detail: syncDetail,
      firstTime: null,
    });
    expect(
      serverAsk(
        "mcp__octet__server_sync",
        "Sync workspace & run on buildbox (deploy@203.0.113.5)",
        `${syncDetail}\nCommand: cargo test\n\nFirst time: its fingerprint is SHA256:Qm4Lr8Tz1Xc6`,
      ),
    ).toEqual({
      head: "Sync & run on buildbox",
      address: "deploy@203.0.113.5",
      detail: `${syncDetail}\nCommand: cargo test`,
      firstTime: "First time connecting. The server's fingerprint is SHA256:Qm4Lr8Tz1Xc6",
    });
  });

  it("knows the tools by every program's naming", () => {
    for (const name of ["server_run", "mcp__octet__server_run", "octet.server_run", "octet/server_run", "octet__server_run", "server_run (octet MCP Server)"]) {
      expect(serverTool(name), name).toBe("run");
    }
    expect(serverTool("mcp__octet__server_download")).toBe("download");
    expect(serverTool("mcp__octet__server_sync")).toBe("sync");
    expect(serverTool("server_sync (octet MCP Server)")).toBe("sync");
    expect(serverTool("mcp__other__server_run")).toBeNull();
    expect(serverTool("server_runs")).toBeNull();
  });
});

describe("a use in the transcript", () => {
  it("says it ran on the server, with the command as its line", () => {
    const use = serverUse("mcp__octet__server_run", { server: "staging", command: "uptime" })!;
    expect(use).toEqual({ kind: "run", server: "staging", summary: "uptime" });
    expect(serverUseHead(use, false)).toBe("Ran on staging");
    expect(serverUseHead(use, true)).toBe("Not run on staging");
    const sent = serverUse("server_upload", { server: "staging", from: "dist/app.tar.gz", to: "/srv/app.tar.gz" })!;
    expect([serverUseHead(sent, false), sent.summary]).toEqual(["Sent a file to staging", "dist/app.tar.gz → /srv/app.tar.gz"]);
    const fetched = serverUse("server_download", { server: "db-replica", from: "/var/log/x.log", to: "x.log" })!;
    expect([serverUseHead(fetched, false), serverUseHead(fetched, true)]).toEqual(["Fetched a file from db-replica", "Not fetched from db-replica"]);
    expect(serverUseHead(serverUse("server_list", {})!, false)).toBe("Listed the project's servers");
    const syncedOnly = serverUse("mcp__octet__server_sync", { server: "buildbox", remote_dir: ".octet-offload/app" })!;
    expect(syncedOnly).toEqual({ kind: "sync", server: "buildbox", summary: ".octet-offload/app" });
    expect([serverUseHead(syncedOnly, false), serverUseHead(syncedOnly, true), serverUseHead(syncedOnly, false, false)]).toEqual([
      "Synced workspace to buildbox",
      "Not synced to buildbox",
      "Sync workspace to buildbox",
    ]);
    const syncedCmd = serverUse("server_sync", { server: "buildbox", remote_dir: "/tmp/build", command: "cargo test" })!;
    expect(syncedCmd).toEqual({ kind: "sync", server: "buildbox", summary: "/tmp/build · cargo test", hasCommand: true });
    expect([serverUseHead(syncedCmd, false), serverUseHead(syncedCmd, true), serverUseHead(syncedCmd, false, false)]).toEqual([
      "Synced & run on buildbox",
      "Not synced & run on buildbox",
      "Sync & run on buildbox",
    ]);
    const syncedCmdDefaultDir = serverUse("server_sync", { server: "buildbox", command: "cargo test" })!;
    expect(syncedCmdDefaultDir).toEqual({ kind: "sync", server: "buildbox", summary: "cargo test", hasCommand: true });
    expect(serverUse("Bash", { command: "ls" })).toBeNull();
  });

  it("says what is to be done while the use is asked or running, not that it was done", () => {
    const use = serverUse("server_run", { server: "worker", command: "uptime" })!;
    expect(serverUseHead(use, false, false)).toBe("Run on worker");
    const sent = serverUse("server_upload", { server: "staging", from: "a", to: "b" })!;
    const fetched = serverUse("server_download", { server: "staging", from: "a", to: "b" })!;
    expect([serverUseHead(sent, false, false), serverUseHead(fetched, false, false)]).toEqual(["Send a file to staging", "Fetch a file from staging"]);
    expect(serverUseHead(serverUse("server_list", {})!, false, false)).toBe("List the project's servers");
  });

  it("reads the exit code and the outputs of a command", () => {
    const ran = runOutput(JSON.stringify({ exit_code: 3, stdout: "out", stderr: "err", cut: true, timed_out: false, note: "Only the last 64 KiB of each output is shown." }))!;
    expect(ran).toEqual({ exitCode: 3, stdout: "out", stderr: "err", note: "Only the last 64 KiB of each output is shown." });
    expect(exitWords(ran)).toBe("Exit code 3");
    expect(exitWords(runOutput(JSON.stringify({ exit_code: null, stdout: "", stderr: "" }))!)).toBe("Ended before it finished");
    expect(runOutput("The user said no.")).toBeNull();
    expect(runOutput("[1,2]")).toBeNull();
  });

  it("is a tool line of the transcript with the server's use on it", () => {
    const events: OctetEvent[] = [
      { seq: 1, ts: "2026-12-03T10:00:00Z", kind: { type: "tool_call", id: "c1", name: "mcp__octet__server_run", input: { server: "staging", command: "cd /srv && ls\nmore" } } },
      { seq: 2, ts: "2026-12-03T10:00:01Z", kind: { type: "tool_result", id: "c1", output: "The user said no.", is_error: true } },
      { seq: 3, ts: "2026-12-03T10:00:02Z", kind: { type: "tool_call", id: "c2", name: "Bash", input: { command: "ls" } } },
    ] as OctetEvent[];
    const items = applyEvents(EMPTY, events).items;
    expect(items[0]).toMatchObject({
      type: "tool",
      summary: "cd /srv && ls\nmore",
      server: { kind: "run", server: "staging", summary: "cd /srv && ls\nmore" },
      result: { isError: true, output: "The user said no." },
    });
    // Any other tool is as before.
    expect(items[1]).not.toHaveProperty("server");
  });
});
