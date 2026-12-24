import { describe, expect, it } from "vitest";

import { pairsOf, serverInput, serverNameProblem, serverSource, serversOf, splitCommandLine, type ServerForm } from "./mcp";

const words = (line: string) => {
  const split = splitCommandLine(line);
  if ("problem" in split) throw new Error(split.problem);
  return split.words;
};

describe("taking a command line apart", () => {
  it("splits at spaces, however many", () => {
    expect(words("npx -y @modelcontextprotocol/server-github")).toEqual(["npx", "-y", "@modelcontextprotocol/server-github"]);
    expect(words("  node\tserver.js   --port  8080 ")).toEqual(["node", "server.js", "--port", "8080"]);
  });

  it("has no words in an empty line", () => {
    expect(words("")).toEqual([]);
    expect(words("   ")).toEqual([]);
  });

  it("keeps what is in double quotes together", () => {
    expect(words('"C:\\Program Files\\nodejs\\node.exe" "my server.js"')).toEqual([
      "C:\\Program Files\\nodejs\\node.exe",
      "my server.js",
    ]);
  });

  it("keeps what is in single quotes together", () => {
    expect(words("python -c 'print(1 + 2)'")).toEqual(["python", "-c", "print(1 + 2)"]);
  });

  it("lets one kind of quote stand inside the other", () => {
    expect(words(`sh -c "echo 'hi there'"`)).toEqual(["sh", "-c", "echo 'hi there'"]);
    expect(words(`sh -c 'echo "hi there"'`)).toEqual(["sh", "-c", 'echo "hi there"']);
  });

  it("joins quoted and unquoted parts of one word", () => {
    expect(words('--name="My Server" --dir=C:\\data')).toEqual(["--name=My Server", "--dir=C:\\data"]);
  });

  it("keeps an empty pair of quotes as an empty word", () => {
    expect(words('run "" last')).toEqual(["run", "", "last"]);
  });

  it("leaves backslashes alone, as Windows paths need", () => {
    expect(words("C:\\tools\\server.exe --root C:\\Users\\sam")).toEqual(["C:\\tools\\server.exe", "--root", "C:\\Users\\sam"]);
  });

  it("takes a backslash before a double quote as that quote", () => {
    expect(words('say "a \\"quoted\\" word"')).toEqual(["say", 'a "quoted" word']);
    expect(words('say \\"hi\\"')).toEqual(["say", '"hi"']);
  });

  it("says so when a quote is never closed", () => {
    expect(splitCommandLine('node "my server.js')).toHaveProperty("problem");
    expect(splitCommandLine("node 'x")).toHaveProperty("problem");
  });
});

describe("a tool server's name", () => {
  it("can have letters, digits, - and _", () => {
    for (const name of ["github", "My_Server-2", "a", "9"]) expect(serverNameProblem(name)).toBeNull();
  });

  it("cannot be empty", () => {
    expect(serverNameProblem("")).not.toBeNull();
  });

  it("cannot have anything else in it", () => {
    for (const name of ["my server", "a.b", "a/b", "nöt", "a:b", " a"]) expect(serverNameProblem(name)).not.toBeNull();
  });

  it("cannot be octet, however it is written", () => {
    expect(serverNameProblem("octet")).toContain("octet");
    expect(serverNameProblem("Octet")).not.toBeNull();
    expect(serverNameProblem("octet-2")).toBeNull();
  });

  it("cannot be one the user has already", () => {
    expect(serverNameProblem("github", ["GitHub", "db"])).not.toBeNull();
    expect(serverNameProblem("github", ["db"])).toBeNull();
  });
});

describe("the table of environment values or headers", () => {
  it("skips lines left empty", () => {
    expect(pairsOf([{ key: "", value: "" }, { key: " TOKEN ", value: "abc" }], "environment value")).toEqual({
      values: { TOKEN: "abc" },
    });
  });

  it("keeps a value exactly as typed", () => {
    expect(pairsOf([{ key: "Authorization", value: " Bearer x y " }], "header")).toEqual({
      values: { Authorization: " Bearer x y " },
    });
  });

  it("wants a name for every value and a value for every name", () => {
    expect(pairsOf([{ key: "", value: "abc" }], "header")).toHaveProperty("problem");
    expect(pairsOf([{ key: "TOKEN", value: "" }], "environment value")).toHaveProperty("problem");
  });

  it("refuses a name twice and names that cannot work", () => {
    expect(pairsOf([{ key: "A", value: "1" }, { key: "A", value: "2" }], "environment value")).toHaveProperty("problem");
    expect(pairsOf([{ key: "A=B", value: "1" }], "environment value")).toHaveProperty("problem");
    expect(pairsOf([{ key: "MY KEY", value: "1" }], "environment value")).toHaveProperty("problem");
    expect(pairsOf([{ key: "X-Key:", value: "1" }], "header")).toHaveProperty("problem");
  });

  it("never repeats a value in what it says", () => {
    const secret = "s3cr3t-value";
    const outcomes = [
      pairsOf([{ key: "", value: secret }], "header"),
      pairsOf([{ key: "A", value: secret }, { key: "A", value: secret }], "environment value"),
      pairsOf([{ key: "A B", value: secret }], "environment value"),
    ];
    for (const outcome of outcomes) expect(JSON.stringify(outcome)).not.toContain(secret);
  });
});

describe("the form for a tool server", () => {
  const form = (patch: Partial<ServerForm>): ServerForm => ({ name: "github", kind: "stdio", commandLine: "", url: "", pairs: [], ...patch });

  it("makes a program of a command line", () => {
    const made = serverInput(
      form({ commandLine: 'npx -y "@scope/server github"', pairs: [{ key: "TOKEN", value: "abc" }] }),
    );
    expect(made).toEqual({
      input: { name: "github", command: "npx", args: ["-y", "@scope/server github"], env: { TOKEN: "abc" } },
    });
    const eager = serverInput(form({ commandLine: "npx server", eager: true }));
    expect(eager).toEqual({
      input: { name: "github", command: "npx", args: ["server"], env: {}, eager: true },
    });
    const lazy = serverInput(form({ commandLine: "npx server", eager: false }));
    expect(lazy).toEqual({
      input: { name: "github", command: "npx", args: ["server"], env: {} },
    });
  });

  it("makes a web address with its headers", () => {
    const made = serverInput(
      form({ kind: "http", url: " https://tools.example.com/mcp ", pairs: [{ key: "Authorization", value: "Bearer x" }], commandLine: "ignored" }),
    );
    expect(made).toEqual({
      input: { name: "github", url: "https://tools.example.com/mcp", headers: { Authorization: "Bearer x" } },
    });
  });

  it("says what is missing or wrong", () => {
    expect(serverInput(form({ name: "" }))).toHaveProperty("problem");
    expect(serverInput(form({ name: "octet", commandLine: "x" }))).toHaveProperty("problem");
    expect(serverInput(form({ commandLine: "   " }))).toHaveProperty("problem");
    expect(serverInput(form({ commandLine: 'node "x' }))).toHaveProperty("problem");
    expect(serverInput(form({ kind: "http", url: "" }))).toHaveProperty("problem");
    expect(serverInput(form({ kind: "http", url: "tools.example.com" }))).toHaveProperty("problem");
    expect(serverInput(form({ commandLine: "x", pairs: [{ key: "A", value: "" }] }))).toHaveProperty("problem");
    expect(serverInput(form({ commandLine: "x" }), ["github"])).toHaveProperty("problem");
  });
});

describe("the list of tool servers", () => {
  it("says where each comes from", () => {
    expect(serverSource({ source: "user" }, "C:\\p\\shop-site")).toBe("Yours");
    expect(serverSource({ source: "project" }, "C:\\p\\shop-site")).toBe("From the project shop-site");
    expect(serverSource({ source: "project" }, null)).toBe("From the project");
  });

  it("is read with what is missing filled in and what is malformed left out", () => {
    expect(
      serversOf([
        { name: "a", source: "project", kind: "http", summary: "https://x", env_keys: ["K", 3], enabled: false, needs_trust: true },
        { name: "b" },
        { name: "c", eager: true },
        { summary: "no name" },
        null,
      ]),
    ).toEqual([
      { name: "a", source: "project", kind: "http", summary: "https://x", env_keys: ["K"], enabled: false, needs_trust: true },
      { name: "b", source: "user", kind: "stdio", summary: "", env_keys: [], enabled: true, needs_trust: false },
      { name: "c", source: "user", kind: "stdio", summary: "", env_keys: [], enabled: true, needs_trust: false, eager: true },
    ]);
    expect(serversOf(undefined)).toEqual([]);
  });
});
