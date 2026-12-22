// The stand-in backend's Octet Connect: a joined computer with a second
// machine, "Server". (The rest of the stand-in is sample data for the eye.)

import { beforeAll, describe, expect, it, vi } from "vitest";

import type { Backend } from "./bridge";
import type { ConnectInfo, Notification, Request } from "./types";

type Mock = typeof import("./mock");
/** The switches the stand-in puts on the page for the browser's console. */
interface Switches {
  server(to: "on" | "off" | "unreachable"): string;
  connect(to: "up" | "down" | "stopped"): string;
  hub(here: boolean): string;
  others(shown: boolean): string;
  laptop(to: "on" | "off"): string;
  workshop(to: "open" | "closed"): string;
  oldConnect(old: boolean): string;
  without(name: string | null, where?: "here" | "server"): string;
  packFails(on?: boolean): string;
  unpackFails(on?: boolean): string;
}

let mock: Mock;
const switches = () => (globalThis as unknown as { octetMock: Switches }).octetMock;

/** A stand-in of its own, and everything it told the page, in order. */
async function open(): Promise<{
  api: Backend;
  said: string[];
  infos: ConnectInfo[];
  notes: Notification[];
  local: Notification[];
  uploads: [string, number, number][];
}> {
  const api = mock.mockBackend();
  const said: string[] = [];
  const infos: ConnectInfo[] = [];
  const notes: Notification[] = [];
  const local: Notification[] = [];
  const uploads: [string, number, number][] = [];
  await api.listen({
    connected: () => undefined,
    disconnected: () => undefined,
    notify: (batch) => local.push(...batch),
    engineError: () => undefined,
    connect: (info) => {
      infos.push(info);
      said.push(`connect ${info.state}`);
    },
    remoteConnected: (machine, version, copy) => said.push(`connected ${machine} ${version}${copy === true ? " copy" : ""}`),
    remoteDisconnected: (machine, why) => said.push(`disconnected ${machine}: ${why}`),
    remoteNotify: (machine, batch) => {
      expect(machine).toBe(mock.MOCK_SERVER);
      notes.push(...batch);
    },
    uploadProgress: (id, sent, size) => uploads.push([id, sent, size]),
  });
  return { api, said, infos, notes, local, uploads };
}

/** Wait until something holds, a little at a time. */
async function until(holds: () => boolean, what: string): Promise<void> {
  for (let tries = 0; tries < 100; tries += 1) {
    if (holds()) return;
    await tick(50);
  }
  throw new Error(`never happened: ${what}`);
}

const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const list: Request = { thread_list: { include_archived: false } };

async function titles(api: Backend, machine?: string | null): Promise<string[]> {
  const answer = await api.request(list, machine);
  if (typeof answer === "string" || !("threads" in answer)) throw new Error("not a list of threads");
  return answer.threads.map((thread) => thread.meta.id);
}

beforeAll(async () => {
  // The stand-in is made for a browser: it reads the page's address.
  vi.stubGlobal("location", { search: "" });
  mock = await import("./mock");
});

describe("the stand-in's Connect", () => {
  it("plays a joined computer with a second machine that is on", async () => {
    const { api } = await open();
    const info = await api.connectInfo();
    expect(info.state).toBe("up");
    expect(info.joined).toMatchObject({ name: "This PC", device: mock.MOCK_THIS_PC, machine: true });
    expect(info.machines.map((machine) => [machine.name, machine.here, machine.online, machine.reach])).toEqual([
      ["This PC", true, true, "up"],
      ["Server", false, true, "up"],
    ]);
    expect(info.machines[1]!.id).toBe(mock.MOCK_SERVER);
    expect(info.machines[1]!.capabilities).toContain("folders");
  });

  it("answers a request to Server from Server's state, and one without a machine from this computer's", async () => {
    const { api } = await open();
    const here = await titles(api);
    const there = await titles(api, mock.MOCK_SERVER);
    expect(there).toEqual(["s1", "s2", "s3"]);
    expect(here).toContain("t1");
    expect(here.filter((id) => there.includes(id))).toEqual([]);
    // No machine, `null` and this computer's own id all mean this computer.
    expect(await titles(api, null)).toEqual(here);
    expect(await titles(api, mock.MOCK_THIS_PC)).toEqual(here);

    const accounts = await api.request("account_list", mock.MOCK_SERVER);
    expect(accounts).toMatchObject({ accounts: [{ id: "sa1" }, { id: "sa2" }] });
    const local = await api.request("account_list");
    expect(JSON.stringify(local)).not.toContain("sa1");
    expect(await api.request("profile_list", mock.MOCK_SERVER)).toMatchObject({ profiles: [{ alias: "night-shift" }] });
    const models = await api.request({ catalog: { refresh: false } }, mock.MOCK_SERVER);
    expect(models).toMatchObject({ catalog: [{ provider: "claude" }, { provider: "codex" }] });
    expect(await api.capabilities(mock.MOCK_SERVER)).toContain("folders");
    expect(await api.capabilities()).not.toContain("folders");

    await expect(api.request(list, "d_nobody")).rejects.toThrow("That computer is not part of your Connect (any more).");
  });

  it("lists Server's folders", async () => {
    const { api } = await open();
    const start = await api.request({ folders: {} }, mock.MOCK_SERVER);
    expect(start).toEqual({
      folders: {
        path: "/home/sam/projects",
        parent: "/home/sam",
        roots: ["/"],
        folders: [
          { name: "billing-api", git: true },
          { name: "ops-scripts", git: true },
          { name: "scratch", git: false },
          { name: "shop-site", git: true },
        ],
      },
    });
    const top = await api.request({ folders: { path: "/" } }, mock.MOCK_SERVER);
    expect(top).toMatchObject({ folders: { path: "/", parent: null } });
    const leaf = await api.request({ folders: { path: "/home/sam/projects/scratch/" } }, mock.MOCK_SERVER);
    expect(leaf).toMatchObject({ folders: { path: "/home/sam/projects/scratch", folders: [] } });
    await expect(api.request({ folders: { path: "/nowhere" } }, mock.MOCK_SERVER)).rejects.toThrow("no folder");
  });

  it("tells what Server's engine says as that machine's notifications", async () => {
    const { api, notes } = await open();
    const made = await api.request({ thread_create: { project_dir: "/home/sam/projects/scratch" } }, mock.MOCK_SERVER);
    if (typeof made === "string" || !("thread" in made)) throw new Error("no thread");
    const id = made.thread.meta.id;
    expect(id.startsWith("s")).toBe(true);
    expect(await api.request({ send: { thread: id, text: "Hello there" } }, mock.MOCK_SERVER)).toBe("ok");
    await tick(1100);
    const kinds = notes.flatMap((note) => ("event" in note && note.event.thread === id ? [note.event.event.kind.type] : []));
    expect(kinds).toEqual(["user_message", "turn_started", "assistant_message", "turn_completed"]);
    expect(await titles(api, mock.MOCK_SERVER)).toContain(id);
    expect(await titles(api)).not.toContain(id);
  });

  it("can be switched off and on again", async () => {
    const { api, said } = await open();
    expect(switches().server("off")).toBe("Server is off.");
    await tick();
    expect(said).toEqual([`disconnected ${mock.MOCK_SERVER}: Server is not connected right now.`, "connect up"]);
    const off = (await api.connectInfo()).machines[1]!;
    expect([off.online, off.reach, off.why]).toEqual([false, "off", null]);
    // Switched off, it rejects at once with the sentence.
    await expect(api.request(list, mock.MOCK_SERVER)).rejects.toThrow("Server is not connected right now.");
    // This computer goes on as before.
    expect(await titles(api)).toContain("t1");

    switches().server("on");
    await tick();
    expect(said.slice(2)).toEqual([`connected ${mock.MOCK_SERVER} 0.3.0`, "connect up"]);
    expect(await titles(api, mock.MOCK_SERVER)).toContain("s1");

    // Connect itself away: the machine is on, this window cannot reach it.
    switches().connect("down");
    await tick();
    const down = await api.connectInfo();
    expect([down.state, down.why]).toEqual(["down", "The connection to Connect was lost."]);
    expect([down.machines[1]!.online, down.machines[1]!.reach]).toEqual([true, "down"]);
    await expect(api.connectDevices()).rejects.toThrow("Not connected to Connect right now.");
    switches().connect("up");
    await tick();
    expect((await api.connectInfo()).machines[1]!.reach).toBe("up");
  });

  it("says what this computer calls itself", async () => {
    const { api } = await open();
    expect((await api.appInfo()).computer_name).toBe(mock.MOCK_COMPUTER_NAME);
  });

  it("can be removed from its Connect: stopped for good, with the reason", async () => {
    const { api, said } = await open();
    const removed = "This device was removed from Connect. Join again with a new pairing link.";
    expect(switches().connect("stopped")).toBe("Connect is stopped.");
    await tick();
    expect(said).toEqual([`disconnected ${mock.MOCK_SERVER}: ${removed}`, "connect stopped"]);
    const info = await api.connectInfo();
    expect([info.state, info.why]).toEqual(["stopped", removed]);
    // As the program has it: the list is what was last known, and nothing is reached.
    expect([info.machines[1]!.online, info.machines[1]!.reach, info.machines[1]!.why]).toEqual([true, "down", removed]);
    await expect(api.connectDevices()).rejects.toThrow(removed);
    switches().connect("up");
    await tick();
    expect((await api.connectInfo()).state).toBe("up");
  });

  it("leaves, joins, lists the devices and removes one", async () => {
    const { api, said, infos } = await open();
    const devices = await api.connectDevices();
    expect(devices.map((device) => device.name)).toEqual(["This PC", "Server", "Sam's phone", "Kitchen tablet"]);
    const phone = devices[2]!;
    expect((await api.connectRemoveDevice(phone.id)).map((device) => device.name)).toEqual([
      "This PC",
      "Server",
      "Kitchen tablet",
    ]);
    await expect(api.connectRemoveDevice(mock.MOCK_THIS_PC)).rejects.toThrow("leave Connect here instead");
    // The computer Connect itself runs on is marked, and is not removed.
    expect(devices.map((device) => device.hub)).toEqual([false, true, false, false]);
    await expect(api.connectRemoveDevice(mock.MOCK_SERVER)).rejects.toThrow(
      "Connect runs on Server, so Server cannot be removed from it. To take Connect off that computer, run there: octet connect remove",
    );
    expect((await api.connectDevices()).map((device) => device.name)).toContain("Server");
    switches().hub(true);
    expect((await api.connectDevices()).filter((device) => device.hub).map((device) => device.id)).toEqual([mock.MOCK_THIS_PC]);
    switches().hub(false);

    const left = await api.connectLeave();
    expect(left).toEqual({
      joined: null,
      state: "none",
      why: null,
      rights: null,
      hub: false,
      machines: [],
      shared: null,
      secrets: null,
      // (Since stage 6: nothing waits to be let in, and nothing was refused.)
      code: null,
      asking: [],
      refused: null,
    });
    await tick();
    expect(infos.at(-1)).toEqual(left);
    expect(said.at(-2)).toContain(`disconnected ${mock.MOCK_SERVER}`);
    await expect(api.request(list, mock.MOCK_SERVER)).rejects.toThrow("This computer has not joined a Connect.");
    await expect(api.connectDevices()).rejects.toThrow("This computer has not joined a Connect.");
    expect(await titles(api)).toContain("t1");

    await expect(api.connectJoin("hello", null)).rejects.toThrow("not a pairing link");
    const joined = await api.connectJoin("octet://join/eyJhIjoid3NzOi8vc2VydmVyIn0", "Desk");
    expect(joined.joined?.name).toBe("Desk");
    expect(joined.machines.map((machine) => machine.name)).toEqual(["Desk", "Server"]);
    await tick();
    expect(said.at(-2)).toBe(`connected ${mock.MOCK_SERVER} 0.3.0`);
    await expect(api.connectJoin("octet://join/eyJhIjoid3NzOi8vc2VydmVyIn0", null)).rejects.toThrow("already part");
    expect((await api.connectDevices()).map((device) => device.name)).toContain("Desk");
  });
});

describe("the stand-in's stage 3", () => {
  it("has, on request, a computer that is off and one that is closed, both read from Connect's copy", async () => {
    const { api, said } = await open();
    // Not there unless asked for: the screens made for one other computer stay as they are.
    expect((await api.connectInfo()).machines.map((machine) => machine.name)).toEqual(["This PC", "Server"]);
    await expect(api.request(list, mock.MOCK_LAPTOP)).rejects.toThrow("not part of your Connect");

    switches().others(true);
    await tick();
    expect(said).toEqual([`connected ${mock.MOCK_LAPTOP} 0.3.0 copy`, `connected ${mock.MOCK_WORKSHOP} 0.3.0 copy`, "connect up"]);
    const info = await api.connectInfo();
    const shown = info.machines.map((machine) => [machine.name, machine.online, machine.reach, machine.copy, machine.closed, machine.reading]);
    expect(shown).toEqual([
      ["This PC", true, "up", false, false, "machine"],
      ["Server", true, "up", false, false, "machine"],
      ["Laptop", false, "off", true, false, "copy"],
      ["Workshop", true, "up", true, true, "copy"],
    ]);

    // What only reads is answered from the copy; everything else gets one sentence.
    expect(await titles(api, mock.MOCK_LAPTOP)).toEqual(["l1", "l2"]);
    expect(await api.capabilities(mock.MOCK_LAPTOP)).toEqual(["mirror"]);
    const found = await api.request({ search: { query: "tomatoes" } }, mock.MOCK_LAPTOP);
    expect(found).toMatchObject({ search_hits: [{ thread: "l1" }] });
    const opened = await api.request({ thread_subscribe: { thread: "l1", from_seq: 0 } }, mock.MOCK_LAPTOP);
    expect(opened).toMatchObject({ subscribed: { thread: { meta: { id: "l1" } } } });
    await expect(api.request({ send: { thread: "l1", text: "And the beans?" } }, mock.MOCK_LAPTOP)).rejects.toThrow(
      "Laptop is off. Connect's copy of its conversations can only be read.",
    );
    await expect(api.request("account_list", mock.MOCK_WORKSHOP)).rejects.toThrow(
      "Workshop is closed to other devices right now. Connect's copy of its conversations can only be read.",
    );
    expect(await titles(api, mock.MOCK_WORKSHOP)).toEqual(["w1"]);
    // Its files cannot be shown, nor can one be sent there.
    await expect(api.readImage("l1", "C:\\Users\\sam\\Pictures\\garden-plan.png", mock.MOCK_LAPTOP)).rejects.toThrow(
      "Laptop is off, so its files cannot be shown now.",
    );
    await expect(api.attachTo(mock.MOCK_LAPTOP, [{ name: "a.txt", data: "eA==" }])).rejects.toThrow("can only be read");

    // Laptop comes back: its line goes down, then up with Laptop itself.
    said.length = 0;
    switches().laptop("on");
    await tick();
    expect(said).toEqual([`disconnected ${mock.MOCK_LAPTOP}: Laptop is on again.`, `connected ${mock.MOCK_LAPTOP} 0.3.0`, "connect up"]);
    const back = (await api.connectInfo()).machines.find((machine) => machine.id === mock.MOCK_LAPTOP)!;
    expect([back.online, back.reach, back.reading]).toEqual([true, "up", "machine"]);
    expect(await api.capabilities(mock.MOCK_LAPTOP)).toContain("attachments");
    expect(await api.request({ send: { thread: "l2", text: "Add the date." } }, mock.MOCK_LAPTOP)).toBe("ok");
    switches().workshop("open");
    await tick();
    expect(said.slice(3)).toEqual([
      `disconnected ${mock.MOCK_WORKSHOP}: Workshop is open to other devices again.`,
      `connected ${mock.MOCK_WORKSHOP} 0.3.0`,
      "connect up",
    ]);
    switches().others(false);
  });

  it("shows the shared set with one kept pair, and how this computer stands with it", async () => {
    const { api } = await open();
    const info = await api.connectInfo();
    expect(info.shared).toMatchObject({ state: "in_step", unfit: [{ kind: "skill", name: "video-notes" }] });
    expect(info.secrets).toBe("has_key");

    const overview = await api.connectShared();
    expect(overview.items.map((item) => `${item.kind} ${item.name}`)).toContain("skill review");
    expect(overview.kept).toEqual([expect.objectContaining({ id: "k1", kind: "skill", name: "review", by: "Laptop", lost_to: "This PC" })]);
    const used = await api.connectSharedUse("k1");
    expect(used.kept).toEqual([]);
    expect(used.items.find((item) => item.name === "review")?.by).toBe("Laptop");
    await expect(api.connectSharedDrop("k1")).rejects.toThrow("not there any more");

    // An older Connect: one sentence, at once.
    switches().oldConnect(true);
    await expect(api.connectShared()).rejects.toThrow("does not keep what your computers have in common yet");
    switches().oldConnect(false);
    // A fresh stand-in starts with the pair again, and dropping it works.
    const again = (await open()).api;
    expect((await again.connectSharedDrop("k1")).kept).toEqual([]);
  });

  it("lists the subscriptions elsewhere and signs this computer in to one under its id", { timeout: 15_000 }, async () => {
    const { api, local } = await open();
    const elsewhere = await api.request({ accounts_elsewhere: {} });
    expect(elsewhere).toEqual({
      accounts_elsewhere: [
        expect.objectContaining({ provider: "codex", account: "sa2", devices: [mock.MOCK_SERVER] }),
        expect.objectContaining({ provider: "claude", account: "la1", devices: [mock.MOCK_LAPTOP] }),
      ],
    });
    // Server's own list of what it lacks.
    expect(await api.request({ accounts_elsewhere: {} }, mock.MOCK_SERVER)).toMatchObject({
      accounts_elsewhere: [{ account: "a2", devices: [mock.MOCK_THIS_PC] }],
    });

    // Signed in as the same person: it gets the id it has elsewhere.
    const started = await api.request({ sign_in_start: { provider: "codex", account: "sa2" } });
    if (typeof started === "string" || !("sign_in" in started)) throw new Error("no sign-in");
    await api.request({ sign_in_code: { id: started.sign_in.id, code: "good" } });
    await until(() => local.some((note) => "sign_in_done" in note), "the sign-in never ended");
    const done = local.find((note) => "sign_in_done" in note) as Extract<Notification, { sign_in_done: unknown }>;
    expect(done.sign_in_done.account?.id).toBe("sa2");
    expect(done.sign_in_done.note ?? null).toBeNull();
    await until(() => local.some((note) => "accounts_elsewhere" in note), "the list was never told again");
    expect(await api.request({ accounts_elsewhere: {} })).toEqual({
      accounts_elsewhere: [expect.objectContaining({ account: "la1" })],
    });
    await expect(api.request({ sign_in_start: { provider: "codex", account: "sa2" } })).rejects.toThrow("signed in on this computer already");

    // Signed in as somebody else: added as its own, and said so.
    local.length = 0;
    const other = await api.request({ sign_in_start: { provider: "claude", account: "la1" } });
    if (typeof other === "string" || !("sign_in" in other)) throw new Error("no sign-in");
    await api.request({ sign_in_code: { id: other.sign_in.id, code: "good" } });
    await until(() => local.some((note) => "sign_in_done" in note), "the second sign-in never ended");
    const second = local.find((note) => "sign_in_done" in note) as Extract<Notification, { sign_in_done: unknown }>;
    expect(second.sign_in_done.account?.id).not.toBe("la1");
    expect(second.sign_in_done.note).toContain("added as an account of its own");
  });

  it("clones a project with its progress, and gives a clone up", async () => {
    const { api, local, notes } = await open();
    const answer = await api.request({ project_clone: { address: "https://github.com/sam/garden.git" } });
    expect(answer).toMatchObject({ project_clone: { path: "C:\\Users\\sam\\Projects\\garden" } });
    if (typeof answer === "string" || !("project_clone" in answer)) throw new Error("no clone");
    const id = answer.project_clone.id;
    await until(() => local.some((note) => "project_clone_done" in note), "the clone never ended");
    const said = local.flatMap((note) => ("project_clone_said" in note && note.project_clone_said.id === id ? [note.project_clone_said.text] : []));
    expect(said.length).toBeGreaterThan(2);
    expect(said.at(-1)).toContain("done");
    expect(local.find((note) => "project_clone_done" in note)).toEqual({ project_clone_done: { id, path: "C:\\Users\\sam\\Projects\\garden" } });

    // On Server, given up half way.
    const far = await api.request({ project_clone: { address: "git@github.com:sam/shop-site.git" } }, mock.MOCK_SERVER);
    if (typeof far === "string" || !("project_clone" in far)) throw new Error("no clone");
    expect(far.project_clone.path).toBe("/home/sam/projects/shop-site");
    expect(await api.request({ project_clone_cancel: { id: far.project_clone.id } }, mock.MOCK_SERVER)).toBe("ok");
    await until(() => notes.some((note) => "project_clone_done" in note), "Server never said it ended");
    expect(notes.find((note) => "project_clone_done" in note)).toMatchObject({ project_clone_done: { error: expect.stringContaining("given up") } });
    await expect(api.request({ project_clone_cancel: { id: far.project_clone.id } }, mock.MOCK_SERVER)).rejects.toThrow("not under way");

    const origin = await api.request({ project_origin: { cwd: "C:\\Users\\sam\\Projects\\shop-site" } });
    expect(origin).toMatchObject({ project_origin: { address: "https://github.com/sam/shop-site.git", branch: "main", changes: true } });
  });

  it("sends a file to another computer with its progress, and shows a picture fetched from there", async () => {
    const { api, uploads } = await open();
    const data = btoa("x".repeat(500_000));
    const [path] = await api.attachTo(mock.MOCK_SERVER, [{ id: "p1", name: "shot.png", data }]);
    expect(path).toMatch(/^\/home\/sam\/\.octet\/attachments\/2026-11\/[a-z0-9]+-shot\.png$/);
    expect(uploads.length).toBeGreaterThan(1);
    expect(uploads.at(-1)).toEqual(["p1", 500_000, 500_000]);
    expect(uploads.every(([id, sent, size]) => id === "p1" && sent <= size)).toBe(true);
    // What was sent is shown from there.
    expect(await api.readImage("s1", path!, mock.MOCK_SERVER)).toBe(`data:image/png;base64,${data}`);
    // A picture a thread there names: fetched, and the same again.
    const fetched = await api.readImage("s1", "/home/sam/shots/plan.png", mock.MOCK_SERVER);
    expect(fetched.startsWith("data:image/")).toBe(true);
    expect(await api.readImage("s1", "/home/sam/shots/plan.png", mock.MOCK_SERVER)).toBe(fetched);
    // This computer: nothing travels.
    expect(await api.attachTo(mock.MOCK_THIS_PC, [{ path: "C:\\Users\\sam\\notes.md" }])).toEqual(["C:\\Users\\sam\\notes.md"]);
    // Nothing larger than the engine takes.
    await expect(api.attachTo(mock.MOCK_SERVER, [{ name: "big.zip", data: "A".repeat(36_000_000) }])).rejects.toThrow("larger than 25 MB");
  });

  it("continues a conversation read elsewhere as a new thread here", async () => {
    const { api } = await open();
    const made = await api.request({
      thread_adopt: {
        project_dir: "C:\\Users\\sam\\Projects\\shop-site",
        from: "Laptop",
        messages: [
          { role: "user", text: "Where should the tomatoes go?" },
          { role: "assistant", text: "Along the south fence." },
        ],
      },
    });
    if (typeof made === "string" || !("thread" in made)) throw new Error("no thread");
    expect(made.thread.meta.title).toBe("Where should the tomatoes go?");
    expect(await titles(api)).toContain(made.thread.meta.id);
    const opened = await api.request({ thread_subscribe: { thread: made.thread.meta.id, from_seq: 0 } });
    if (typeof opened === "string" || !("subscribed" in opened)) throw new Error("not opened");
    expect(opened.subscribed.events.map((event) => event.kind.type)).toEqual(["user_message", "assistant_message", "info"]);
    await expect(api.request({ thread_adopt: { project_dir: "C:\\x", from: "Laptop", messages: [] } })).rejects.toThrow("nothing to continue");
  });

  it("knows the settings and the skill stage 3 added", async () => {
    const { api } = await open();
    const settings = await api.request("settings");
    expect(settings).toMatchObject({ settings: { projects_dir: "C:\\Users\\sam\\Projects", local_mcp_servers: ["notes-search"] } });
    const skills = await api.request({ skills: { project_dir: null } });
    if (typeof skills === "string" || !("skills" in skills)) throw new Error("no skills");
    expect(skills.skills.find((skill) => skill.name === "video-notes")?.too_big_to_share).toBe(true);
    expect(await api.capabilities()).toEqual(expect.arrayContaining(["accounts_elsewhere", "projects", "attachments", "adopt"]));
    expect(await api.capabilities(mock.MOCK_SERVER)).toEqual(expect.arrayContaining(["projects", "attachments", "adopt"]));
  });
});

describe("the stand-in's projects", () => {
  const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
  const GONE = "C:\\Users\\sam\\Projects\\old-landing-page";
  const projects = (answer: Awaited<ReturnType<Backend["request"]>>) => {
    if (typeof answer === "string" || !("projects" in answer)) throw new Error("not the projects");
    return answer.projects;
  };

  it("lists each project's folder once, the one whose folder was deleted as not there", async () => {
    const { api } = await open();
    expect(await api.capabilities()).toContain("project_pages");
    const listed = projects(await api.request({ project_list: {} }));
    expect(listed.map((project) => [project.dir.split("\\").pop(), project.name ?? null, project.exists])).toEqual([
      ["billing-api", null, true],
      ["meeting-notes", null, true],
      ["shop-site", null, true],
      ["old-landing-page", "Spring sale page", false],
    ]);
    // Octet's own folders (a copy, a thread without a project's) are never projects.
    expect(listed.some((project) => project.dir.includes(".octet"))).toBe(false);
  });

  it("names and pins a project, and refuses what the engine refuses", async () => {
    const { api, local } = await open();
    let listed = projects(await api.request({ project_set: { dir: `${SHOP}\\`, name: "  The shop  " } }));
    expect(listed.find((project) => project.dir === SHOP)?.name).toBe("The shop");
    listed = projects(await api.request({ project_set: { dir: SHOP, pinned: true } }));
    expect(listed[0]).toEqual({ dir: SHOP, name: "The shop", pinned: true, exists: true, files_removable: true });
    await until(() => local.some((note) => "projects" in note), "the window was told");
    listed = projects(await api.request({ project_set: { dir: SHOP, name: "", pinned: false } }));
    expect(listed.find((project) => project.dir === SHOP)).toEqual({ dir: SHOP, name: null, pinned: false, exists: true, files_removable: true });
    await expect(api.request({ project_set: { dir: SHOP, name: "x".repeat(81) } })).rejects.toThrow(
      "A project's name can be at most 80 characters.",
    );
    await expect(api.request({ project_set: { dir: "shop-site", name: "x" } })).rejects.toThrow("That is not a folder's full path.");
    await expect(api.request({ project_remove: { dir: "C:\\Users\\sam\\.octet\\worktrees\\t4" } })).rejects.toThrow(
      "That folder is one of Octet's own, not a project.",
    );
  });

  it("removes a project with its threads, and forgets one that has none", async () => {
    const { api, local } = await open();
    const folder = "C:\\Users\\sam\\Projects\\scratch-pad";
    const made: string[] = [];
    for (let count = 0; count < 2; count += 1) {
      const answer = await api.request({ thread_create: { project_dir: folder } });
      if (typeof answer === "string" || !("thread" in answer)) throw new Error("no thread");
      made.push(answer.thread.meta.id);
      await tick(2);
    }
    await api.request({ archive: { thread: made[1]!, archived: true } });
    const before = await titles(api);
    const removing = api.request({ project_remove: { dir: folder } });
    // While it goes, a second removal is refused.
    await expect(api.request({ project_remove: { dir: folder } })).rejects.toThrow("This project is being removed.");
    const listed = projects(await removing);
    expect(listed.some((project) => project.dir === folder)).toBe(false);
    await until(() => local.filter((note) => "thread_deleted" in note).length === 2, "both threads were said to go");
    expect(local.filter((note) => "thread_deleted" in note)).toEqual(made.map((thread) => ({ thread_deleted: { thread } })));
    expect(local.some((note) => "projects" in note)).toBe(true);
    expect(await titles(api)).toEqual(before.filter((id) => !made.includes(id)));
    // The other projects' threads stay.
    expect(await titles(api)).toContain("t1");

    // A project with no threads (its folder gone) is simply forgotten.
    const after = projects(await api.request({ project_remove: { dir: GONE } }));
    expect(after.some((project) => project.dir === GONE)).toBe(false);
    expect(after.map((project) => project.dir.split("\\").pop())).toEqual(["billing-api", "meeting-notes", "shop-site"]);
  });
});

describe("the stand-in's merging of a project's threads", () => {
  const API = "C:\\Users\\sam\\Projects\\billing-api";
  type Answer = Awaited<ReturnType<Backend["request"]>>;
  const work = (answer: Answer) => {
    if (typeof answer === "string" || !("project_work" in answer)) throw new Error("not the project's work");
    return answer.project_work;
  };
  const done = (answer: Answer) => {
    if (typeof answer === "string" || !("done" in answer)) throw new Error("not done");
    return answer.done.text;
  };

  it("shows the billing API's threads, each in its own state", async () => {
    const { api } = await open();
    expect(await api.capabilities()).toContain("project_merge");
    const seen = work(await api.request({ project_work: { dir: API } }));
    expect([seen.branch, seen.uncommitted, seen.to_push, seen.remote]).toEqual(["main", 0, 2, "origin"]);
    // Newest activity first.
    expect(seen.threads.map((thread) => thread.thread)).toEqual(["t15", "t11", "t12", "t13", "t14", "t4"]);
    const of = (id: string) => seen.threads.find((thread) => thread.thread === id)!;
    expect(of("t4")).toMatchObject({ ahead: 3, behind: 0, uncommitted: false, clashes: [], combining: null, working: false });
    expect(of("t11")).toMatchObject({ uncommitted: true, behind: 0 });
    expect(of("t12")).toMatchObject({ behind: 4, clashes: [] });
    expect(of("t13").clashes).toEqual(["src/customers/model.ts", "src/invoices/render.ts"]);
    expect(of("t14").combining).toEqual(["src/tax/rules.ts"]);
    expect(of("t15").working).toBe(true);
    // A folder outside git, and one without copies.
    const notes = work(await api.request({ project_work: { dir: "C:\\Users\\sam\\Documents\\meeting-notes" } }));
    expect(notes).toEqual({ branch: null, uncommitted: 0, to_push: null, remote: null, threads: [] });
    const shop = work(await api.request({ project_work: { dir: "C:\\Users\\sam\\Projects\\shop-site" } }));
    expect([shop.branch, shop.threads]).toEqual(["main", []]);
  });

  it("merges the ready threads, passes over the one combining and stops at the clash", async () => {
    const { api, local } = await open();
    const answer = await api.request({ project_merge_all: { dir: API } });
    if (typeof answer === "string" || !("merged_all" in answer)) throw new Error("not merged");
    expect(answer.merged_all).toEqual({
      merged: ["t4"],
      skipped: [{ thread: "t14", why: "is in the middle of combining" }],
      stopped: {
        thread: "t13",
        files: ["src/customers/model.ts", "src/invoices/render.ts"],
        why: "These files were changed both in this thread and in main: src/customers/model.ts, src/invoices/render.ts. Bring the project's work into the thread first (Update), then merge.",
      },
      left: ["t12", "t11", "t15"],
      check: null,
    });
    await until(() => local.some((note) => "project_work" in note), "the window was told");
    const told = local.find((note) => "project_work" in note);
    if (!told || !("project_work" in told)) throw new Error("not told");
    expect(told.project_work.dir).toBe(API);
    expect(told.project_work.work.to_push).toBe(6);
    // Chosen, in that order: one with nothing to merge says so, and the check runs after a full merge.
    const chosen = await api.request({ project_merge_all: { dir: API, threads: ["t4", "t12", "t15"] } });
    if (typeof chosen === "string" || !("merged_all" in chosen)) throw new Error("not merged");
    expect(chosen.merged_all.merged).toEqual(["t12"]);
    expect(chosen.merged_all.skipped).toEqual([
      { thread: "t4", why: "has nothing to merge" },
      { thread: "t15", why: "is still working" },
    ]);
    expect(chosen.merged_all.check?.ok).toBe(true);
    expect(done(await api.request({ project_push: { dir: API } }))).toBe("Pushed main: 9 commits.");
    expect(done(await api.request({ project_push: { dir: API } }))).toBe("Pushed main: no new commits.");
  }, 15_000);

  it("brings the project's work in, leaves a clash open, and finishes or undoes it", async () => {
    const { api } = await open();
    expect(done(await api.request({ thread_update: { thread: "t12" } }))).toBe("Brought in 4 commits from main.");
    expect(done(await api.request({ thread_update: { thread: "t4" } }))).toBe("Already has everything from main.");
    await expect(api.request({ thread_update: { thread: "t11" } })).rejects.toThrow(
      "Commit this thread's changes first, then bring in the project's.",
    );
    await expect(api.request({ thread_update: { thread: "t15" } })).rejects.toThrow("Wait until the AI has finished, or stop it first.");
    await expect(api.request({ thread_update: { thread: "t5" } })).rejects.toThrow(
      "This thread works in the project folder itself, so there is nothing to bring in.",
    );
    await expect(api.request({ thread_update: { thread: "t13" } })).rejects.toThrow(
      "These files were changed both here and in main: src/customers/model.ts, src/invoices/render.ts. Nothing was changed.",
    );
    await expect(api.request({ merge: { thread: "t13" } })).rejects.toThrow(
      "This thread and main changed the same files: src/customers/model.ts, src/invoices/render.ts. Bring the project's work into the thread first (Update), then merge.",
    );
    expect(await api.request({ thread_update: { thread: "t13", leave_open: true } })).toEqual({
      clash: { files: ["src/customers/model.ts", "src/invoices/render.ts"] },
    });
    await expect(api.request({ commit: { thread: "t14", message: "Too soon" } })).rejects.toThrow(
      "These files still have both versions in them: src/tax/rules.ts. Finish them (or undo the combining) first.",
    );
    expect(done(await api.request({ thread_update_undo: { thread: "t14" } }))).toBe("Undone: the copy is as it was before.");
    await expect(api.request({ thread_update_undo: { thread: "t14" } })).rejects.toThrow("Nothing is being combined in this thread's copy.");
    const seen = work(await api.request({ project_work: { dir: API } }));
    expect(seen.threads.find((thread) => thread.thread === "t14")?.combining).toBeNull();
    expect(seen.threads.find((thread) => thread.thread === "t13")?.combining).toEqual(["src/customers/model.ts", "src/invoices/render.ts"]);
  }, 15_000);

  it("keeps a project's check command", async () => {
    const { api } = await open();
    const set = await api.request({ project_set: { dir: API, check: "  cargo test  " } });
    if (typeof set === "string" || !("projects" in set)) throw new Error("not the projects");
    expect(set.projects.find((project) => project.dir === API)?.check).toBe("cargo test");
    await expect(api.request({ project_set: { dir: API, check: "x".repeat(501) } })).rejects.toThrow(
      "A project's check command can be at most 500 characters.",
    );
    const cleared = await api.request({ project_set: { dir: API, check: "" } });
    if (typeof cleared === "string" || !("projects" in cleared)) throw new Error("not the projects");
    expect(cleared.projects.find((project) => project.dir === API)?.check).toBeUndefined();
  });
});

describe("the stand-in's project servers", () => {
  const API = "C:\\Users\\sam\\Projects\\billing-api";
  type Answer = Awaited<ReturnType<Backend["request"]>>;
  const listed = (answer: Answer) => {
    if (typeof answer === "string" || !("servers" in answer) || !Array.isArray(answer.servers)) throw new Error("not the servers");
    return answer.servers;
  };
  const one = (answer: Answer) => {
    if (typeof answer === "string" || !("server" in answer)) throw new Error("not a server");
    return answer.server;
  };

  it("has an unlocked server, a locked one and one with a changed identity, and no private key", async () => {
    const { api } = await open();
    expect(await api.capabilities()).toContain("project_servers");
    const servers = listed(await api.request({ servers: { project: API } }));
    expect(servers.map((server) => [server.name, server.locked, server.unlocked, server.rule, server.host_key_changed !== undefined])).toEqual([
      ["staging", false, true, "ask", false],
      ["db-replica", true, false, "thread", false],
      ["old-box", false, true, "ask", true],
    ]);
    for (const server of servers) {
      expect(server.key.public.startsWith("ssh-ed25519 AAAA")).toBe(true);
      expect(server.key.fingerprint.startsWith("SHA256:")).toBe(true);
      expect(JSON.stringify(server)).not.toContain("PRIVATE");
    }
    expect(listed(await api.request({ servers: { project: "C:\\Users\\sam\\Projects\\shop-site" } }))).toEqual([]);
  });

  it("unlocks with the passphrase, stops asking after five wrong ones, and tells the window of changes", async () => {
    const { api, local } = await open();
    listed(await api.request({ servers: { project: API } }));
    await expect(api.request({ server_unlock: { id: "srv-db", passphrase: "wrong one" } })).rejects.toThrow(
      "That passphrase does not open this key.",
    );
    const opened = one(await api.request({ server_unlock: { id: "srv-db", passphrase: mock.MOCK_SERVER_PASSPHRASE } }));
    expect(opened.unlocked).toBe(true);
    await until(() => local.some((note) => "servers" in note), "the window was told");
    expect(one(await api.request({ server_lock: { id: "srv-db" } })).unlocked).toBe(false);
    for (let tries = 0; tries < 5; tries += 1) {
      await expect(api.request({ server_unlock: { id: "srv-db", passphrase: "wrong" } })).rejects.toThrow("does not open");
    }
    await expect(api.request({ server_unlock: { id: "srv-db", passphrase: mock.MOCK_SERVER_PASSPHRASE } })).rejects.toThrow(
      "Five wrong passphrases in a row: try again in a minute.",
    );
  });

  it("adds, changes, forgets an identity and removes, refusing what the engine refuses", async () => {
    const { api } = await open();
    const added = one(
      await api.request({ server_add: { project: API, name: "worker", host: "worker.example", user: "deploy", make: true } }),
    );
    expect([added.port, added.locked, added.unlocked, added.rule, added.key.public.endsWith(" octet-worker")]).toEqual([22, false, true, "ask", true]);
    await expect(api.request({ server_add: { project: API, name: "Worker", host: "x", user: "u", make: true } })).rejects.toThrow(
      "This project already has a server called Worker.",
    );
    await expect(api.request({ server_add: { project: API, name: "my box", host: "x", user: "u", make: true } })).rejects.toThrow(
      "A server's name is 1 to 40 letters, digits, - and _.",
    );
    await expect(api.request({ server_add: { project: API, name: "x", host: "x", user: "u", make: true, locked: true } })).rejects.toThrow(
      "A locked key is made where its passphrase is typed",
    );
    const moved = one(await api.request({ server_set: { id: "srv-staging", port: 2200 } }));
    expect([moved.port, moved.host_key]).toEqual([2200, undefined]);
    await expect(api.request({ server_set: { id: "srv-staging", note: "two\nlines" } })).rejects.toThrow("A server's note is one line.");
    const forgot = one(await api.request({ server_forget_host: { id: "srv-old" } }));
    expect([forgot.host_key, forgot.host_key_changed]).toEqual([undefined, undefined]);
    expect(await api.request({ server_remove: { id: added.id } })).toBe("ok");
    await expect(api.request({ server_lock: { id: added.id } })).rejects.toThrow("There is no such server.");
  });

  it("asks before the AI uses a server, on the thread's card", async () => {
    const { api } = await open();
    const said = (switches() as unknown as { serverAsks(id?: string): string }).serverAsks("t15");
    expect(said).toBe("“Log every refund” asks to run a command on staging.");
    const opened = await api.request({ thread_subscribe: { thread: "t15", from_seq: 0 } });
    if (typeof opened === "string" || !("subscribed" in opened)) throw new Error("not subscribed");
    const question = opened.subscribed.events.map((event) => event.kind).find((kind) => kind.type === "approval_request");
    expect(question).toEqual(mock.MOCK_SERVER_QUESTION);
    expect(opened.subscribed.thread.meta.status).toBe("waiting_approval");
  });
});

describe("the stand-in's GitHub accounts", () => {
  const API = "C:\\Users\\sam\\Projects\\billing-api";
  const SHOP = "C:\\Users\\sam\\Projects\\shop-site";
  type Answer = Awaited<ReturnType<Backend["request"]>>;
  const accounts = (answer: Answer) => {
    if (typeof answer === "string" || !("github_accounts" in answer)) throw new Error("not the GitHub accounts");
    return answer.github_accounts;
  };
  const projects = (answer: Answer) => {
    if (typeof answer === "string" || !("projects" in answer)) throw new Error("not the projects");
    return answer.projects;
  };
  const done = (answer: Answer) => {
    if (typeof answer === "string" || !("done" in answer)) throw new Error("not done");
    return answer.done.text;
  };

  it("has two accounts, one of them not usable, and a project with its repository and account", async () => {
    const { api } = await open();
    expect(await api.capabilities()).toContain("github_accounts");
    const listed = accounts(await api.request({ github_accounts: {} }));
    expect(listed.map((account) => [account.label, account.kind, account.usable])).toEqual([
      ["Work", "token", true],
      ["Personal", "gh", false],
    ]);
    const logins = await api.request({ github_logins: {} });
    if (typeof logins === "string" || !("github_logins" in logins)) throw new Error("not gh's logins");
    expect(logins.github_logins).toEqual([{ host: "github.com", login: "sam-builds", active: true }]);

    const all = projects(await api.request({ project_list: {} }));
    const billing = all.find((project) => project.dir === API)!;
    expect([billing.repository, billing.remote, billing.github_account]).toEqual([
      { host: "github.com", owner: "acme", name: "billing-api" },
      "origin",
      "gh-work",
    ]);
    const shop = all.find((project) => project.dir === SHOP)!;
    expect([shop.repository, shop.github_account]).toEqual([undefined, undefined]);
    const work = await api.request({ project_work: { dir: API } });
    if (typeof work === "string" || !("project_work" in work)) throw new Error("not the work");
    expect([work.project_work.to_push, work.project_work.to_pull]).toEqual([2, 1]);
  });

  it("adds a login of gh, lists repositories, and refuses what the engine refuses", async () => {
    const { api, local } = await open();
    accounts(await api.request({ github_accounts: {} }));
    const added = await api.request({ github_account_add: { id: "gh-new", label: "Builds", login: "sam-builds", kind: "gh" } });
    if (typeof added === "string" || !("github_account" in added)) throw new Error("not added");
    expect(added.github_account).toEqual({ id: "gh-new", label: "Builds", host: "github.com", login: "sam-builds", kind: "gh", usable: true });
    await until(() => local.some((note) => "github_accounts" in note), "the window was told");
    await expect(api.request({ github_account_add: { id: "gh-x", label: "work", login: "sam-builds", kind: "gh" } })).rejects.toThrow(
      "There is already a GitHub account called work.",
    );
    await expect(api.request({ github_account_add: { id: "gh-y", label: "Other", login: "nobody", kind: "gh" } })).rejects.toThrow(
      "The gh program on this computer has no login nobody on github.com.",
    );
    const found = await api.request({ github_repositories: { account: "gh-work", search: "api" } });
    if (typeof found === "string" || !("github_repositories" in found)) throw new Error("not the repositories");
    expect(found.github_repositories.map((repo) => [repo.owner, repo.name, repo.private])).toEqual([["acme", "billing-api", true]]);
    await expect(api.request({ github_repositories: { account: "gh-personal" } })).rejects.toThrow("cannot be used now");
    await expect(api.request({ project_clone: { address: "acme/shop-site" } })).rejects.toThrow("Choose a GitHub account");
  });

  it("brings in what GitHub got, sets a repository and forgets a removed account", async () => {
    const { api } = await open();
    // Both have new work until the project's is pushed.
    await expect(api.request({ project_pull: { dir: API } })).rejects.toThrow("both have new work");
    done(await api.request({ project_push: { dir: API } }));
    expect(done(await api.request({ project_pull: { dir: API } }))).toBe("Brought in 1 commit from GitHub.");
    expect(done(await api.request({ project_pull: { dir: API } }))).toBe("Nothing new on GitHub to bring in.");
    await expect(api.request({ project_repository_set: { dir: API, repository: "acme/other" } })).rejects.toThrow(
      "This folder already points at acme/billing-api.",
    );
    await expect(
      api.request({ project_repository_set: { dir: "C:\\Users\\sam\\Documents\\meeting-notes", repository: "sam/notes" } }),
    ).rejects.toThrow("This folder is not a git repository yet.");
    expect(await api.request({ github_account_remove: { id: "gh-work" } })).toBe("ok");
    const after = projects(await api.request({ project_list: {} }));
    expect(after.find((project) => project.dir === API)?.github_account).toBeUndefined();
    expect(after.find((project) => project.dir === API)?.repository?.name).toBe("billing-api");
  });
});

describe("the stand-in's project_pack and sendProject", () => {
  it("packs a folder with notices, drops a pack without an end notice, and sends to Server with progress and unpacking notices", async () => {
    const { api, local, notes, uploads } = await open();
    expect(await api.capabilities()).toContain("project_send");
    expect(await api.capabilities(mock.MOCK_SERVER)).toContain("project_send");

    // Pack and drop while packing: no project_pack_done notice arrives.
    const dropped = await api.request({ project_pack: { cwd: "C:\\Users\\sam\\Projects\\early-drop" } });
    if (typeof dropped === "string" || !("project_pack" in dropped)) throw new Error("not project_pack");
    const dropId = dropped.project_pack.id;
    expect(dropId.startsWith("pk")).toBe(true);
    expect(await api.request({ project_pack_drop: { id: dropId } })).toBe("ok");
    await tick(250);
    expect(local.some((n) => "project_pack_done" in n && n.project_pack_done.id === dropId)).toBe(false);

    // Pack whole project
    const packed = await api.request({ project_pack: { cwd: "C:\\Users\\sam\\Projects\\octet" } });
    if (typeof packed === "string" || !("project_pack" in packed)) throw new Error("not project_pack");
    const packId = packed.project_pack.id;
    await until(() => local.some((n) => "project_pack_done" in n && n.project_pack_done.id === packId), "pack never finished");
    const saidLines = local
      .filter((n): n is Extract<Notification, { project_pack_said: unknown }> => "project_pack_said" in n && n.project_pack_said.id === packId)
      .map((n) => n.project_pack_said.text);
    expect(saidLines).toEqual(["Taking the files as they are now…", "Packing…"]);
    const doneNote = local.find(
      (n): n is Extract<Notification, { project_pack_done: unknown }> => "project_pack_done" in n && n.project_pack_done.id === packId,
    )!;
    const about = doneNote.project_pack_done.about!;
    expect(about).toEqual({ name: "octet", git: true, branch: "main", size: 3_400_000 });

    // Send to Server
    const dest = await api.sendProject(mock.MOCK_SERVER, packId, "tk1234567890abcdefghijkl", about, null);
    expect(dest).toBe("/home/sam/projects/octet");
    const sentSteps = uploads.filter(([id]) => id === "tk1234567890abcdefghijkl");
    expect(sentSteps).toHaveLength(4);
    expect(sentSteps.at(-1)).toEqual(["tk1234567890abcdefghijkl", 3_400_000, 3_400_000]);

    await until(
      () => notes.some((n) => "project_clone_done" in n && n.project_clone_done.id === "tk1234567890abcdefghijkl"),
      "unpack never finished",
    );
    const unpackLines = notes
      .filter((n): n is Extract<Notification, { project_clone_said: unknown }> => "project_clone_said" in n && n.project_clone_said.id === "tk1234567890abcdefghijkl")
      .map((n) => n.project_clone_said.text);
    expect(unpackLines).toEqual(["Unpacking…", "Putting the files in place…"]);
    const foldersAfter = await api.request({ folders: { path: null } }, mock.MOCK_SERVER);
    if (typeof foldersAfter === "string" || !("folders" in foldersAfter)) throw new Error("not folders");
    expect(foldersAfter.folders.folders?.some((f) => f.name === "octet")).toBe(true);
  });

  it("refuses unknown packs, this computer, read-only copies, older engines, and existing folders", async () => {
    const { api, local } = await open();
    const about = { name: "octet", git: true, branch: "main", size: 1000 };

    await expect(api.sendProject(mock.MOCK_SERVER, "pk-unknown", "tk1", about, null)).rejects.toThrow(
      "That is not a copy this window can send.",
    );

    const packed = await api.request({ project_pack: { cwd: "C:\\Users\\sam\\Projects\\shop-site" } });
    if (typeof packed === "string" || !("project_pack" in packed)) throw new Error("not project_pack");
    const packId = packed.project_pack.id;
    await until(() => local.some((n) => "project_pack_done" in n && n.project_pack_done.id === packId), "pack never finished");

    await expect(api.sendProject(mock.MOCK_THIS_PC, packId, "tk2", { ...about, name: "shop-site" }, null)).rejects.toThrow(
      "A project is copied to another computer of yours, not to this one.",
    );

    // Laptop is off (reads copy)
    switches().others(true);
    await expect(api.sendProject(mock.MOCK_LAPTOP, packId, "tk3", { ...about, name: "shop-site" }, null)).rejects.toThrow(
      "Laptop is off",
    );

    // Existing folder on Server
    await expect(api.sendProject(mock.MOCK_SERVER, packId, "tk4", { ...about, name: "shop-site" }, null)).rejects.toThrow(
      "/home/sam/projects/shop-site is already there and holds something, so nothing was copied into it. Rename or remove that folder there first, or use it as it is.",
    );

    // Older Server without project_send
    switches().without("project_send", "server");
    await expect(api.sendProject(mock.MOCK_SERVER, packId, "tk5", about, null)).rejects.toThrow(
      "Server runs an older Octet that cannot take a project from another computer. Update Octet there.",
    );
    switches().without(null);
  });
});
