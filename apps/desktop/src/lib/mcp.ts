// What the "Tool servers" screen accepts in its form, and how a command line
// is taken apart. Kept apart from the screen so it can be tested.

import { folderName } from "./format";
import type { McpServerInfo } from "./types";

/** The name Octet's own tool server has; nobody else can take it. */
const RESERVED = "octet";

/**
 * Take a command line apart the way a shell would: words are separated by
 * spaces, and quotes (single or double) keep a word with spaces together.
 * A backslash is an ordinary character (Windows paths are full of them),
 * except in front of a double quote, where it makes the quote part of the word.
 * Rejects with a sentence when a quote is never closed.
 */
export function splitCommandLine(line: string): { words: string[] } | { problem: string } {
  const words: string[] = [];
  let word = "";
  /** Whether a word has started (an empty pair of quotes is a word too). */
  let started = false;
  let quote: '"' | "'" | null = null;
  for (let at = 0; at < line.length; at++) {
    const char = line[at]!;
    if (quote !== null) {
      if (char === quote) quote = null;
      else if (char === "\\" && quote === '"' && line[at + 1] === '"') {
        word += '"';
        at += 1;
      } else word += char;
      continue;
    }
    if (char === '"' || char === "'") {
      quote = char;
      started = true;
    } else if (char === "\\" && line[at + 1] === '"') {
      word += '"';
      started = true;
      at += 1;
    } else if (/\s/.test(char)) {
      if (started) words.push(word);
      word = "";
      started = false;
    } else {
      word += char;
      started = true;
    }
  }
  if (quote !== null) return { problem: `A quote (${quote}) in the command line is never closed.` };
  if (started) words.push(word);
  return { words };
}

/** What is wrong with a tool server's name, as a sentence; `null` when it is fine. */
export function serverNameProblem(name: string, taken: readonly string[] = []): string | null {
  if (name === "") return "Give the tool server a name.";
  if (!/^[A-Za-z0-9_-]+$/.test(name)) return "The name can only have letters, digits, - and _.";
  if (name.toLowerCase() === RESERVED) return "The name octet is taken by Octet's own tools. Choose another.";
  if (taken.some((other) => other.toLowerCase() === name.toLowerCase())) {
    return "You already have a tool server with this name.";
  }
  return null;
}

/** One line of the table of environment values or headers. */
export interface Pair {
  key: string;
  value: string;
}

/**
 * The table as the program takes it. Lines left completely empty are skipped.
 * `what` names a line in a sentence: "environment value" or "header".
 */
export function pairsOf(
  rows: readonly Pair[],
  what: "environment value" | "header",
): { values: Record<string, string> } | { problem: string } {
  const values: Record<string, string> = {};
  for (const row of rows) {
    const key = row.key.trim();
    if (key === "" && row.value === "") continue;
    if (key === "") return { problem: `Every ${what} needs a name.` };
    const bad = what === "header" ? /[\s:]/.test(key) : /[\s=]/.test(key);
    if (bad) return { problem: `The name “${key}” cannot be used for ${what === "header" ? "a header" : "an environment value"}.` };
    if (key in values) return { problem: `“${key}” is in the list twice.` };
    // Never say what the value is: it is usually a secret.
    if (row.value === "") return { problem: `Enter the value for “${key}”, or remove that line.` };
    values[key] = row.value;
  }
  return { values };
}

export type ServerKind = "stdio" | "http";

export interface ServerForm {
  name: string;
  kind: ServerKind;
  /** The whole command line, for a program on this computer. */
  commandLine: string;
  /** The address, for a tool server on the web. */
  url: string;
  /** Environment values (a program) or headers (a web address). */
  pairs: readonly Pair[];
  /** Start immediately instead of waiting for the first tool call (stdio only). */
  eager?: boolean;
}

/** What is handed to the program around the page to be written down. */
export interface ServerInput {
  name: string;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  eager?: boolean;
  url?: string;
  headers?: Record<string, string>;
}

/**
 * The form as it is saved, or the sentence saying what is wrong with it.
 * `taken`: the names of the user's other tool servers.
 */
export function serverInput(form: ServerForm, taken: readonly string[] = []): { input: ServerInput } | { problem: string } {
  const name = form.name.trim();
  const nameProblem = serverNameProblem(name, taken);
  if (nameProblem !== null) return { problem: nameProblem };
  if (form.kind === "stdio") {
    const split = splitCommandLine(form.commandLine);
    if ("problem" in split) return split;
    const [command, ...args] = split.words;
    if (command === undefined || command === "") return { problem: "Enter the command that starts the program." };
    const env = pairsOf(form.pairs, "environment value");
    if ("problem" in env) return env;
    return { input: { name, command, args, env: env.values, ...(form.eager === true ? { eager: true } : {}) } };
  }
  const url = form.url.trim();
  if (url === "") return { problem: "Enter the tool server's web address." };
  if (!/^https?:\/\/[^\s/]+/i.test(url) || /\s/.test(url)) {
    return { problem: "The address has to start with https:// (or http://)." };
  }
  const headers = pairsOf(form.pairs, "header");
  if ("problem" in headers) return headers;
  return { input: { name, url, headers: headers.values } };
}

/** Where a tool server comes from, in words. */
export function serverSource(server: Pick<McpServerInfo, "source">, project: string | null): string {
  if (server.source !== "project") return "Yours";
  return project !== null ? `From the project ${folderName(project)}` : "From the project";
}

/** What the engine sent as the list of tool servers, with anything malformed left out. */
export function serversOf(value: unknown): McpServerInfo[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((entry: unknown): McpServerInfo[] => {
    if (entry === null || typeof entry !== "object") return [];
    const raw = entry as Record<string, unknown>;
    if (typeof raw.name !== "string" || raw.name === "") return [];
    return [
      {
        name: raw.name,
        source: raw.source === "project" ? "project" : "user",
        kind: raw.kind === "http" ? "http" : "stdio",
        summary: typeof raw.summary === "string" ? raw.summary : "",
        env_keys: Array.isArray(raw.env_keys) ? raw.env_keys.filter((key): key is string => typeof key === "string") : [],
        enabled: raw.enabled !== false,
        needs_trust: raw.needs_trust === true,
        ...(raw.eager === true ? { eager: true } : {}),
      },
    ];
  });
}
