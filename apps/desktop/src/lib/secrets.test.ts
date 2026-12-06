// This computer's secrets as the page says them (lib/secrets.ts): the words
// of the section, the lock's line and its menu, a secret's row and its menu,
// the questions, the commands said where the window cannot do it, what the
// Add form hands on, which field a refusal belongs under, the card of the
// question a use raises, the secrets a command names, and a use's line in
// the transcript for one, two and many. Every value here is made up and says so.

import { describe, expect, it } from "vitest";

import {
  ADD_COMMAND,
  addElsewhere,
  addFormProblem,
  addInput,
  ASKS_WORDS,
  EMPTY_SECRET,
  fieldOf,
  KEEPS_PASSPHRASE,
  LOCK_WORDS,
  lockElsewhere,
  lockMenu,
  LOCKED,
  NAME_RULE,
  nameProblem,
  namesInWords,
  NEEDS_PASSPHRASE,
  newPassphraseProblem,
  NO_SECRETS,
  removePassphraseQuestion,
  removeSecretQuestion,
  replaceElsewhere,
  RULE_WORDS,
  secretAsk,
  secretChangeOf,
  secretMenu,
  secretNames,
  askOnceCommand,
  askOnceElsewhere,
  askRoad,
  secretsChoices,
  secretsShown,
  secretTool,
  secretUse,
  secretUseHead,
  SECTION_ABOUT,
  setCommand,
  VALUE_TOO_SHORT,
  valueOf,
  valueSet,
  valueStep,
  WAIT_A_MINUTE,
  WRONG_PASSPHRASE,
} from "./secrets";
import type { MachineState } from "./machines";
import { applyEvents, EMPTY } from "./transcript";
import type { OctetEvent } from "./types";

describe("whose secrets", () => {
  const machine = (id: string, name: string, change: Partial<MachineState> = {}): MachineState =>
    ({
      id,
      name,
      online: true,
      reach: "up",
      why: null,
      copy: false,
      closed: false,
      reading: "machine",
      stopped: null,
      version: "1.6.0",
      capabilities: ["secrets"],
      ...change,
    }) as MachineState;
  const here = { label: "This PC", keeps: true };

  it("offers no row of computers with no other computer, or none whose own engine answers and keeps secrets", () => {
    expect(secretsChoices([], here)).toEqual([]);
    expect(
      secretsChoices(
        [
          machine("m1", "Laptop", { capabilities: ["projects"] }),
          machine("m2", "Server", { reach: "off", online: false }),
          machine("m3", "Workshop", { reading: "copy" }),
        ],
        here,
      ),
    ).toEqual([]);
  });

  it("offers this computer first, then each other one that keeps secrets; this one only where it keeps them", () => {
    const others = [machine("m1", "Laptop", { capabilities: [] }), machine("m2", "Server")];
    expect(secretsChoices(others, here)).toEqual([
      { machine: null, label: "This PC" },
      { machine: "m2", label: "Server" },
    ]);
    expect(secretsChoices(others, { label: "PC", keeps: false })).toEqual([{ machine: "m2", label: "Server" }]);
  });

  it("shows the one chosen while it is offered, else this computer (or the first offered where this one keeps none)", () => {
    const choices = [
      { machine: null, label: "This PC" },
      { machine: "m2", label: "Server" },
    ];
    expect(secretsShown("m2", choices, true)).toBe("m2");
    expect(secretsShown("gone", choices, true)).toBeNull();
    expect(secretsShown(null, [], true)).toBeNull();
    expect(secretsShown(null, [{ machine: "m2", label: "Server" }], false)).toBe("m2");
    expect(secretsShown("gone", [], false)).toBeNull();
  });
});

describe("asking only once per thread", () => {
  it("needs the passphrase only from every time to once per thread where the secrets have one: here asked, elsewhere a command", () => {
    const asks = { rule: "ask" as const };
    expect(askRoad(asks, "thread", "locked", true)).toBe("passphrase");
    expect(askRoad(asks, "thread", "open", true)).toBe("passphrase");
    expect(askRoad(asks, "thread", "locked", false)).toBe("elsewhere");
    // No passphrase, staying as it is, or asking more often: as before.
    expect(askRoad(asks, "thread", "none", true)).toBe("change");
    expect(askRoad(asks, "thread", "none", false)).toBe("change");
    expect(askRoad(asks, "ask", "locked", true)).toBe("change");
    expect(askRoad({ rule: "thread" }, "ask", "locked", false)).toBe("change");
    expect(askRoad({ rule: "thread" }, "thread", "open", true)).toBe("change");
  });

  it("says the command to type at the other computer", () => {
    expect(`${askOnceElsewhere("Server")} ${askOnceCommand("api-token")}`).toBe(
      "Let it ask once per thread on Server: octet secret change api-token --ask thread",
    );
  });
});

const MADE_UP = "not-a-real-secret-value-0001";

describe("the words of Settings → Secrets", () => {
  it("says what secrets are, the empty list, the lock's three states and how often each asks", () => {
    expect(SECTION_ABOUT).toBe("The AI can use these by name in a command. It never sees a value.");
    expect(NO_SECRETS).toBe("No secrets yet.");
    expect(LOCK_WORDS).toEqual({ none: "No passphrase", locked: "Locked", open: "Unlocked" });
    expect(RULE_WORDS).toEqual({ ask: "Every time", thread: "Once per thread" });
    expect(ASKS_WORDS).toEqual({ ask: "Asks every time", thread: "Asks once per thread" });
  });

  it("says when a value was set, and nothing for a time it cannot read", () => {
    const now = Date.parse("2026-12-04T12:00:00Z");
    expect(valueSet({ changed: "2026-12-01T12:00:00Z" }, now)).toBe("Value set 3d ago");
    expect(valueSet({ changed: "2026-12-04T11:59:30Z" }, now)).toBe("Value set just now");
    expect(valueSet({ changed: "" }, now)).toBe("");
  });

  it("offers a secret's menu only to a device that may change it", () => {
    expect(secretMenu(true).map((entry) => [entry.label, entry.destructive === true])).toEqual([
      ["Replace the value…", false],
      ["Change…", false],
      ["Remove", true],
    ]);
    expect(secretMenu(false)).toEqual([]);
  });

  it("offers the lock's menu only where there is a passphrase, and Remove only where none is required", () => {
    expect(lockMenu({ lock: "none", lock_required: false }, true)).toEqual([]);
    expect(lockMenu({ lock: "locked", lock_required: false }, true).map((entry) => entry.label)).toEqual([
      "Change the passphrase…",
      "Remove the passphrase",
    ]);
    expect(lockMenu({ lock: "open", lock_required: true }, true).map((entry) => entry.label)).toEqual(["Change the passphrase…"]);
    expect(lockMenu({ lock: "open", lock_required: false }, false)).toEqual([]);
  });

  it("asks before removing a secret or the passphrase", () => {
    expect(removeSecretQuestion("api-token", null)).toEqual({
      title: "Remove the secret api-token?",
      body: "Its value is deleted from this computer.",
      yes: "Remove",
      destroys: true,
    });
    expect(removeSecretQuestion("api-token", "PC").body).toBe("Its value is deleted from PC.");
    expect(removePassphraseQuestion()).toMatchObject({ title: "Remove the secrets' passphrase?", yes: "Remove", destroys: true });
  });

  it("says the command to type at the computer for what needs a value or the passphrase", () => {
    expect(`${addElsewhere("PC")} ${ADD_COMMAND}`).toBe("Add secrets on PC: octet secret add <name>");
    expect(`${replaceElsewhere("PC")} ${setCommand("api-token")}`).toBe("Replace its value on PC: octet secret set api-token");
    expect(lockElsewhere("unlock", "PC")).toEqual({ said: "Unlock them on PC:", command: "octet secret unlock" });
    expect(lockElsewhere("set", "PC")).toEqual({ said: "Set the passphrase on PC:", command: "octet secret passphrase" });
    expect(lockElsewhere("change", "PC")).toEqual({ said: "Change the passphrase on PC:", command: "octet secret passphrase" });
    expect(lockElsewhere("remove", "PC")).toEqual({ said: "Remove the passphrase on PC:", command: "octet secret passphrase --remove" });
  });
});

describe("the Add form", () => {
  it("says the name's rule only when what was typed breaks it", () => {
    expect(nameProblem("")).toBeNull();
    expect(nameProblem("api-token")).toBeNull();
    expect(nameProblem("db2")).toBeNull();
    expect(nameProblem("API_TOKEN")).toBe(NAME_RULE);
    expect(nameProblem("-leading")).toBe(NAME_RULE);
    expect(nameProblem("a".repeat(64))).toBe(NAME_RULE);
    expect(nameProblem("a".repeat(63))).toBeNull();
  });

  it("takes one line end off what was pasted, and only one", () => {
    expect(valueOf(`${MADE_UP}\n`)).toBe(MADE_UP);
    expect(valueOf(`${MADE_UP}\r\n`)).toBe(MADE_UP);
    expect(valueOf(`${MADE_UP}\n\n`)).toBe(`${MADE_UP}\n`);
    expect(valueOf(`line one of a made-up key\nline two\n`)).toBe("line one of a made-up key\nline two");
  });

  it("checks what it can before handing anything on, and hands the program the name, the note, the rule and the value", () => {
    expect(addFormProblem({ name: "", value: MADE_UP })).toBe("Type a name for the secret.");
    expect(addFormProblem({ name: "Bad Name", value: MADE_UP })).toBe(NAME_RULE);
    expect(addFormProblem({ name: "api-token", value: "\n" })).toBe("Type the value.");
    expect(addFormProblem({ name: "api-token", value: MADE_UP })).toBeNull();
    expect(addInput({ ...EMPTY_SECRET, name: " api-token ", value: `${MADE_UP}\n`, note: "  The staging API.  ", rule: "thread" })).toEqual({
      name: "api-token",
      note: "The staging API.",
      rule: "thread",
      value: MADE_UP,
    });
    expect(addInput({ ...EMPTY_SECRET, name: "api-token", value: MADE_UP })).toEqual({ name: "api-token", rule: "ask", value: MADE_UP });
  });

  it("asks the lock first: unlocked when locked, a new passphrase where one is required and none is set", () => {
    expect(valueStep({ lock: "locked", lock_required: false }, false)).toBe("unlock");
    expect(valueStep({ lock: "none", lock_required: true }, false)).toBe("lock");
    expect(valueStep({ lock: "none", lock_required: false }, true)).toBe("lock");
    expect(valueStep({ lock: "none", lock_required: false }, false)).toBe("secret");
    expect(valueStep({ lock: "open", lock_required: true }, false)).toBe("secret");
    expect(newPassphraseProblem("", "")).toBe("Type a passphrase.");
    expect(newPassphraseProblem("short", "short")).toBe("A passphrase needs at least 8 characters.");
    expect(newPassphraseProblem("not-a-real-passphrase", "not-a-real-passphrase-typo")).toBe("The two passphrases differ.");
    expect(newPassphraseProblem("not-a-real-passphrase", "not-a-real-passphrase")).toBeNull();
  });

  it("puts each refusal under the field it belongs to, else at the foot", () => {
    expect(fieldOf(NAME_RULE)).toBe("name");
    expect(fieldOf("There is already a secret called api-token.")).toBe("name");
    expect(fieldOf(VALUE_TOO_SHORT)).toBe("value");
    expect(fieldOf("A secret's note is one line.")).toBe("note");
    expect(fieldOf(WRONG_PASSPHRASE)).toBe("passphrase");
    expect(fieldOf(WAIT_A_MINUTE)).toBe("passphrase");
    expect(fieldOf(LOCKED)).toBe("foot");
    expect(fieldOf(NEEDS_PASSPHRASE)).toBe("foot");
    expect(fieldOf(KEEPS_PASSPHRASE)).toBe("foot");
    expect(fieldOf("The key store could not be read: it is busy.")).toBe("foot");
  });

  it("changes only what Change… changed", () => {
    const secret = { note: "The staging API.", rule: "ask" as const };
    expect(secretChangeOf(secret, { note: " The staging API. ", rule: "ask" })).toEqual({});
    expect(secretChangeOf(secret, { note: "The live API.", rule: "thread" })).toEqual({ note: "The live API.", rule: "thread" });
  });
});

describe("the AI's secret tools", () => {
  it("knows them under every program's naming", () => {
    for (const name of ["secret_run", "mcp__octet__secret_run", "octet__secret_run", "octet.secret_run", "octet/secret_run", "secret_run (octet MCP Server)"]) {
      expect(secretTool(name), name).toBe("run");
    }
    expect(secretTool("mcp__octet__secret_list")).toBe("list");
    expect(secretTool("mcp__octet__server_run")).toBeNull();
    expect(secretTool("Bash")).toBeNull();
  });

  it("reads the names a command gives, each once, in the order they first stand", () => {
    expect(secretNames('curl -H "Authorization: Bearer $secret(api-token)" https://example.com')).toEqual(["api-token"]);
    expect(secretNames("psql \"postgres://billing:$secret(db-password)@db/billing\" -c 'select 1' && echo $secret(api-token) $secret(db-password)")).toEqual([
      "db-password",
      "api-token",
    ]);
    expect(secretNames("echo $secret()")).toEqual([]);
    expect(secretNames("ls -la")).toEqual([]);
  });

  it("says names in a sentence", () => {
    expect(namesInWords(["a"])).toBe("a");
    expect(namesInWords(["a", "b"])).toBe("a and b");
    expect(namesInWords(["a", "b", "c"])).toBe("a, b and c");
  });

  it("reads the question as the contract shapes it: the summary as its head, the command whole", () => {
    const command = 'curl -s -H "Authorization: Bearer $secret(api-token)" https://staging.example.com/api/health';
    expect(secretAsk("secret_run", "Run a command with the secret api-token", command)).toEqual({
      head: "Run a command with the secret api-token",
      names: ["api-token"],
      command,
    });
    expect(secretAsk("secret_run", "Run a command with the secrets api-token and db-password", "echo $secret(api-token) $secret(db-password)")).toMatchObject({
      head: "Run a command with the secrets api-token and db-password",
      names: ["api-token", "db-password"],
    });
    // A command that does not say them: the names from the summary.
    expect(secretAsk("secret_run", "Run a command with the secrets a, b and c", "")?.names).toEqual(["a", "b", "c"]);
    expect(secretAsk("server_run", "Run a command on staging (deploy@203.0.113.5)", "uptime")).toBeNull();
    expect(secretAsk("secret_list", "", "")).toBeNull();
  });

  it("titles a use's line for one secret, two and many; a refused one; and a look at the list", () => {
    const one = secretUse("mcp__octet__secret_run", { command: "echo $secret(api-token)" })!;
    const two = secretUse("mcp__octet__secret_run", { command: "echo $secret(api-token) $secret(db-password)" })!;
    const three = secretUse("mcp__octet__secret_run", { command: "echo $secret(a) $secret(b) $secret(c)" })!;
    expect(secretUseHead(one, false)).toBe("Ran with api-token");
    expect(secretUseHead(two, false)).toBe("Ran with api-token and db-password");
    expect(secretUseHead(three, false)).toBe("Ran with 3 secrets");
    expect(secretUseHead(one, true)).toBe("Not run with api-token");
    expect(secretUseHead(one, false, false)).toBe("Run with api-token");
    expect(secretUseHead(secretUse("secret_run", { command: "ls" })!, true)).toBe("Not run");
    const list = secretUse("mcp__octet__secret_list", {})!;
    expect(secretUseHead(list, false)).toBe("Looked at the secrets");
    expect(secretUse("Bash", { command: "echo $secret(api-token)" })).toBeNull();
  });

  it("draws a use in the transcript with the command as its line, never the tool's name", () => {
    const events = [
      { seq: 1, ts: "2026-12-04T10:00:00Z", kind: { type: "tool_call", id: "c1", name: "mcp__octet__secret_run", input: { command: "echo $secret(api-token)" } } },
      { seq: 2, ts: "2026-12-04T10:00:01Z", kind: { type: "tool_result", id: "c1", output: '{"exit_code":0,"stdout":"[secret api-token]","stderr":"","cut":false,"timed_out":false}' } },
    ] as OctetEvent[];
    const [item] = applyEvents(EMPTY, events).items;
    expect(item).toMatchObject({ type: "tool", summary: "echo $secret(api-token)", secret: { kind: "run", names: ["api-token"] } });
    expect(item).not.toHaveProperty("server");
  });
});
