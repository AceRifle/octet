// The screens of the phone app, drawn into text (no browser here): what a
// phone shows and does not, the words it uses, and what it does differently
// (files go as data, sign-in goes the device way). A drawing is the first
// paint: what a screen fetches afterwards, and what opens only on a click
// (menus, lists), is not in it.

import { describe, expect, it, vi } from "vitest";

import { kindOf, openPhone, outsideContract, phoneSwitches, tick, until, type PhonePage } from "./phone.fixture";
import { API_KEYS_ON_A_COMPUTER, CHOSEN_KEY, NONE_ON, PHONE_TRYING, TOOL_SERVERS_ON_A_COMPUTER } from "./phone";
import type { SettingsTab } from "./store";
import { languageName } from "./voice";

vi.setConfig({ testTimeout: 20_000 });

/** What a person reads of the page: its text, and what hovering and a screen reader say. */
async function draw(page: PhonePage, what: "app" | "settings" = "app"): Promise<{ text: string; html: string }> {
  // (The terminal's library looks for `self` when it is loaded.)
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  // Settings: its column of sections (with the whole window it stands in the list's place) and the section.
  const element =
    what === "app"
      ? React.createElement((await import("../App")).App)
      : React.createElement(
          React.Fragment,
          null,
          React.createElement((await import("../components/SettingsSearch")).SettingsNav),
          React.createElement((await import("../components/SettingsView")).SettingsView),
        );
  void page;
  const html = renderToString(element);
  const said = [...html.matchAll(/\b(?:title|aria-label|placeholder|alt|value)="([^"]*)"/g)].map((match) => match[1]);
  const text = [html.replace(/<!-- -->/g, "").replace(/<[^>]+>/g, " "), ...said]
    .join(" ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/\s+/g, " ");
  return { text, html };
}

/** Every place the text speaks of "this computer" or "this PC", with a little around it. */
function computerWords(text: string): string[] {
  return [...text.matchAll(/.{0,40}\bthis (?:computer|PC)\b.{0,40}/gi)].map((match) => match[0]);
}

const TABS: SettingsTab[] = ["general", "accounts", "usage", "profiles", "skills", "tools", "agents", "connect"];

describe("the words on a phone", () => {
  it("never call the computer that stands in 'this computer' or 'This PC'", async () => {
    const page = await openPhone();
    const { store, mock } = page;
    const found: string[] = [];
    const look = async (where: string) => {
      const { text } = await draw(page);
      for (const words of computerWords(text)) found.push(`${where}: …${words}…`);
      return text;
    };

    // The list, and the start of a new thread with its "Runs on".
    store.selectThread(null);
    const list = await look("the list");
    expect(list).toContain("Server");
    // A thread of the one that stands in, and one of another computer.
    for (const thread of ["s2", "t4"]) {
      store.selectThread(thread);
      await until(() => store.getState().loaded[thread] === true, `${thread} was never loaded`);
      await look(`thread ${thread}`);
    }
    store.openAutomations();
    await look("automations");
    store.closeAutomations();
    for (const tab of TABS) {
      store.openSettings(tab);
      await tick(30);
      await look(`Settings → ${tab}`);
    }
    // Settings say whose they are.
    store.openSettings("general");
    const { text } = await draw(page, "settings");
    expect(text).toContain("These are Server's settings.");
    expect(text).toContain("Change");
    expect(found).toEqual([]);
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);

    // What only opens on a click says it too: the list's choices, where a conversation can be continued, a sign-in's line.
    const { filterChoices } = await import("./machines");
    const { destinations } = await import("./adopt");
    const { signsItself } = await import("./elsewhere");
    const { ownDeviceName, sayHere } = await import("./words");
    const state = store.getState();
    const choices = filterChoices(state.connect, state.machines, store.standInName(state));
    expect(choices[1]).toMatchObject({ id: "here", label: "Server", title: "The threads on Server" });
    expect(choices.some((choice) => /this (computer|PC)/i.test(`${choice.label} ${choice.title}`))).toBe(false);
    const where = destinations(state.connect, state.machines, mock.MOCK_THIS_PC, () => true, store.standInName(state));
    expect(where[0]).toEqual({ machine: null, name: "Server", detail: "It is on" });
    expect(signsItself("PC", "Codex")).not.toMatch(/this (computer|PC)/i);
    expect(ownDeviceName()).toBe("this phone");
    expect(sayHere("It keeps working when this PC is off.")).toBe("It keeps working when Server is off.");
    expect(store.say(state, "Keep this computer awake")).toBe("Keep Server awake");
  });

  it("are the Windows app's own words on a computer", async () => {
    // (Not in the phone app: `onPhone()` is false in a fresh module.)
    vi.resetModules();
    const { sayAbout, hereLabel } = await import("./words");
    expect(sayAbout("Server", "No threads on this PC yet.")).toBe("No threads on this PC yet.");
    expect(hereLabel("Server")).toBe("This PC");
  });
});

describe("which computer a thread is on, on a phone", () => {
  it("is named on every row, the stand-in's too, in search results and in the thread's header", async () => {
    const page = await openPhone();
    const { store, mock } = page;
    store.selectThread(null);
    const { html } = await draw(page);
    const rows = [...html.matchAll(/<button[^>]*class="thread-row [^"]*"[\s\S]*?<\/button>/g)].map((match) => match[0]);
    expect(rows.length).toBeGreaterThan(0);
    const title = (row: string) => /class="thread-title">([^<]*)</.exec(row)?.[1];
    const machineOf = (row: string) => /class="thread-machine">([^<]*)</.exec(row.replace(/<!-- -->/g, ""))?.[1];
    // Every row says its computer, and it is the thread's own.
    const state = store.getState();
    const nameOf = (id: string) => (id in state.home ? state.machines[state.home[id]!]?.name : "Server");
    const byTitle = new Map(Object.values(state.threads).map((thread) => [thread.meta.title, nameOf(thread.meta.id)]));
    for (const row of rows) expect([title(row), machineOf(row)]).toEqual([title(row), byTitle.get(title(row)!)]);
    const named = rows.map(machineOf);
    expect(named).toContain("Server");
    expect(named).toContain("PC");

    // A search result of the stand-in's (it names no machine) says so as well.
    const React = await import("react");
    const { renderToString } = await import("react-dom/server");
    const { HitMark } = await import("../components/Sidebar");
    expect(renderToString(React.createElement(HitMark, { machine: null }))).toMatch(/>Server</);
    expect(renderToString(React.createElement(HitMark, { machine: mock.MOCK_THIS_PC }))).toMatch(/>PC</);

    // The thread's header: on Server, or on PC.
    for (const [thread, name] of [["s2", "Server"], ["t4", "PC"]] as const) {
      store.selectThread(thread);
      await until(() => store.getState().loaded[thread] === true, `${thread} was never loaded`);
      expect((await draw(page)).text).toContain(`On ${name}`);
    }
  });
});

describe("while the phone itself is not connected to Connect", () => {
  it("says Octet keeps trying, never that no computer is on, and what is on screen stays", async () => {
    const page = await openPhone();
    const { store, mock } = page;
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    const titles = (html: string) => [...html.matchAll(/class="thread-title">([^<]*)</g)].map((match) => match[1]);
    const before = await draw(page);
    expect(before.text).not.toContain(PHONE_TRYING);
    phoneSwitches().connect("down");
    await until(() => store.phoneTrying(store.getState()), "the page never saw the phone's connection drop");
    await tick(300);
    const { text, html } = await draw(page);
    expect(text).toContain(PHONE_TRYING);
    expect(text).not.toContain(NONE_ON);
    // The thread and the list are still there, the stand-in with them.
    expect(text).toContain("On Server");
    expect(titles(html)).toEqual(titles(before.html));
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_SERVER);
  });
});

describe("what a phone does not offer", () => {
  it("has no API key to add, no tool server to set up, no chats to bring in, no updates, speech models to download or dropping", async () => {
    const page = await openPhone();
    const { store } = page;
    const app = await draw(page);
    expect(app.text).not.toContain("Bring in a chat");
    expect(app.text).not.toContain("drop files on the window");
    // Dictation is offered: Server writes the recording down (stage 4 T8; an older Octet: `phone.voice.test.ts`).
    expect(app.text).toContain("Dictate");
    expect(app.text).not.toContain("Octet's engine could not be reached");
    expect(app.text).not.toContain("Update available");
    // The paperclip opens the browser's own file field.
    expect(app.html).toMatch(/<input[^>]*type="file"[^>]*multiple/);

    store.openSettings("general");
    const settings = (await draw(page, "settings")).text;
    expect(settings).toContain("Voice");
    store.openSettings("voice");
    const voice = (await draw(page, "settings")).text;
    expect(voice).not.toMatch(/\bDownload\b(?! one in Octet)/);
    // (Only a spoken language is removed here: every "Remove …" names one
    // the person speaks, which until they say are the computer's own.)
    const spoken = store.getState().voice.spoken.map(languageName);
    const removing = voice.split("Remove ").slice(1);
    expect(removing.length).toBeGreaterThan(0);
    const others = removing.filter((rest) => !spoken.some((name) => rest.startsWith(name)));
    expect(others.map((rest) => rest.slice(0, 40))).toEqual([]);
    store.openSettings("general");
    // No Updates page: only the About line says where a phone's updates come from (stage 4 T7).
    expect(settings).toContain("Octet 0.3.0. Updates come through your Connect.");
    expect(settings.replace("Updates come through your Connect.", "")).not.toContain("Updates");

    store.openSettings("accounts");
    const accounts = (await draw(page, "settings")).text;
    expect(accounts).toContain(API_KEYS_ON_A_COMPUTER);
    expect(accounts).not.toMatch(/Add an? (API )?key/i);

    store.openSettings("tools");
    const tools = (await draw(page, "settings")).text;
    expect(tools).not.toContain("Add a tool server");
    expect(tools).toContain(TOOL_SERVERS_ON_A_COMPUTER);

    store.openSettings("connect");
    const connect = (await draw(page, "settings")).text;
    expect(connect).toContain("Remove this phone from your Connect");
    expect(connect).not.toContain("What Connect may do here");
    expect(connect).not.toContain("Join your Connect");
    expect(connect).not.toContain("octet connect remove");
    expect(connect).not.toContain("Leave this Connect");
    expect(outsideContract(page.used)).toEqual([]);
  });
});

describe("what a phone does differently", () => {
  it("sends an attached file as data to the computer that stands in", async () => {
    const page = await openPhone();
    const { store, mock, attached } = page;
    // (A reader of files as the browser has one.)
    vi.stubGlobal(
      "FileReader",
      class {
        result: string | null = null;
        onload: (() => void) | null = null;
        onerror: (() => void) | null = null;
        readAsDataURL(blob: Blob) {
          void blob.arrayBuffer().then((bytes) => {
            this.result = `data:${blob.type};base64,${btoa(String.fromCharCode(...new Uint8Array(bytes)))}`;
            this.onload?.();
          });
        }
      },
    );
    store.selectThread("s2");
    await until(() => store.getState().loaded.s2 === true, "s2 was never loaded");
    await store.attachData("s2", [new File(["hello"], "notes.txt", { type: "text/plain" })]);
    await until(() => attached.length > 0, "nothing was attached");
    expect(attached[0]!.machine).toBe(mock.MOCK_SERVER);
    expect(attached[0]!.files[0]).toMatchObject({ name: "notes.txt" });
    expect("data" in attached[0]!.files[0]!).toBe(true);
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("signs the computer that stands in in the device way, its page opened in the phone's browser", async () => {
    const page = await openPhone();
    const { store, mock, sent, opened } = page;
    await until(() => (store.getState().info?.providers.length ?? 0) > 0, "Server's services never arrived");
    const provider = store.getState().info!.providers.find((entry) => entry.guided_sign_in === true)!;
    await store.signIn(provider.id);
    const start = sent.find((entry) => kindOf(entry.req) === "sign_in_start");
    expect(start?.machine).toBe(mock.MOCK_SERVER);
    expect((start?.req as { sign_in_start: { device: boolean } }).sign_in_start.device).toBe(true);
    const flow = store.getState().signIn!;
    expect(flow.where).toBe("Server");
    await until(() => store.getState().signIn?.step != null, "the sign-in never started");
    const step = store.getState().signIn!.step!;
    // The provider's page is one any device can open; its code is typed here.
    expect(step.address).toMatch(/^https:\/\//);
    await store.openLink(step.address!);
    expect(opened).toEqual([step.address]);
    expect(outsideContract(page.used)).toEqual([]);
  });
});

describe("pairing, being removed, leaving", () => {
  it("shows only the pairing screen before joining, with where a link comes from", async () => {
    const page = await openPhone("?phone&alone");
    const { text } = await draw(page);
    expect(text).toContain("Join your Connect");
    expect(text).toContain("Join");
    expect(text).toContain("On your computer: open Octet → Settings → Connect → Add a device");
    expect(text).toContain("or run octet connect pair where Connect runs");
    // The name it goes by there is the phone's own.
    expect(text).toContain("Sam's phone");
    expect(text).not.toContain("Close settings");
    expect(text).not.toContain("New thread");
  });

  it("says why once it has been removed, and pairs again", async () => {
    const page = await openPhone();
    const { store } = page;
    phoneSwitches().removed();
    await until(() => store.getState().connect?.state === "stopped", "the removal never arrived");
    const { text } = await draw(page);
    expect(text).toContain("This device was removed from Connect. Join again with a new pairing link.");
    expect(text).toContain("Pair again");
    expect(text).not.toContain("New thread");
    expect(await store.leaveConnect()).toBeNull();
    await until(() => store.getState().connect?.joined === null, "the phone never left");
    expect((await draw(page)).text).toContain("Join your Connect");
  });

  it("is taken out by hand from Settings → Connect, and then shows the pairing screen", async () => {
    const page = await openPhone();
    const { store } = page;
    expect(await store.leaveConnect()).toBeNull();
    await until(() => store.getState().connect?.joined === null, "the phone never left");
    expect(store.getState().threads).toEqual({});
    expect((await draw(page)).text).toContain("Join your Connect");
    expect(outsideContract(page.used)).toEqual([]);
  });

  it("may only look: nothing changes there, and it says so", async () => {
    const page = await openPhone();
    const { store } = page;
    phoneSwitches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    await tick(100);
    store.openSettings("connect");
    const { text } = await draw(page, "settings");
    expect(text).toContain("This device may only look at your other computers");
    store.selectThread(null);
    store.chooseProject("/home/sam/projects/x");
    expect(await store.send("Hello")).toBe(false);
  });
});

describe("Services", () => {
  it("fills what can be signed in to from the computer that stands in, and says so of an older one", async () => {
    const page = await openPhone("?phone", new Map([[CHOSEN_KEY, "d_thispc7k2m9q"]]));
    const { store, sent, mock } = page;
    expect(store.standInOf(store.getState())?.id).toBe(mock.MOCK_THIS_PC);
    await until(() => (store.getState().info?.providers.length ?? 0) > 0, "PC's services never arrived");
    expect(sent.some((entry) => kindOf(entry.req) === "services" && entry.machine === mock.MOCK_THIS_PC)).toBe(true);
    store.openSettings("accounts");
    expect((await draw(page, "settings")).text).not.toContain("to see its accounts here");
    // Server's Octet is from before `services`, and it stands in once PC is off: the Accounts page says what to do.
    phoneSwitches().oldServer(true);
    phoneSwitches().pc("off");
    await until(() => store.standInOf(store.getState())?.id === mock.MOCK_SERVER, "Server never stood in");
    await until(() => store.getState().capabilities !== null && !store.can(store.getState(), "services"), "Server's capabilities never arrived");
    await tick(100);
    const { text } = await draw(page, "settings");
    expect(text).toContain("Update Octet on Server to see its accounts here.");
    expect(text).not.toContain(NONE_ON);
  });
});
