// Copying a project from this PC to another computer, played through the store
// against the sample engine.

import { describe, expect, it } from "vitest";

import { kindOf, openWithOthers, switches, tick, until } from "./others.fixture";
import { openPhone } from "./phone.fixture";
import { alreadyThereWords, besideProblem, SEND_STOPPED, skippedLine } from "./projects";
import type { Request } from "./types";

interface SendSwitches {
  packFails(on?: boolean): string;
  unpackFails(on?: boolean): string;
  without(name: string | null, where?: "here" | "server"): string;
}

const sendSwitches = () => (globalThis as unknown as { octetMock: SendSwitches }).octetMock;

const PROJECT = "C:\\Users\\sam\\Projects\\octet";
const NEIGHBOUR = "C:\\Users\\sam\\Projects\\project-notes";
const EXISTING_ON_SERVER = "C:\\Users\\sam\\Projects\\shop-site";
const EXISTING_NEIGHBOUR = "C:\\Users\\sam\\Projects\\scratch";

const packsAsked = (asked: { req: Request; machine: string | null }[]) =>
  asked.filter((entry) => kindOf(entry.req) === "project_pack");

const dropsAsked = (asked: { req: Request; machine: string | null }[]) =>
  asked.filter((entry) => kindOf(entry.req) === "project_pack_drop");

const cancelsAsked = (asked: { req: Request; machine: string | null }[]) =>
  asked.filter((entry) => kindOf(entry.req) === "project_clone_cancel");

const OTHER_PROJECT = "C:\\Users\\sam\\Projects\\other-app";

describe("copying a project from this PC to Server", () => {
  it("copies a project through packing, sending, and unpacking, chooses it on Server, links it, and drops the pack", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const phases: string[] = [];
    let reachedFullSize = false;
    const stopSub = store.subscribeStore(() => {
      const send = store.getState().clone?.send;
      if (send != null) {
        if (phases[phases.length - 1] !== send.phase) phases.push(send.phase);
        if (send.phase === "sending" && send.size > 0 && send.sent === send.size) reachedFullSize = true;
      }
    });

    await store.startSend(mock.MOCK_SERVER, PROJECT);
    stopSub();

    const flow = store.getState().clone!;
    expect(flow).not.toBeNull();
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/octet");
    expect(phases).toEqual(["packing", "sending", "unpacking"]);
    expect(reachedFullSize).toBe(true);
    expect(flow.said.slice(-2)).toEqual(["Unpacking…", "Putting the files in place…"]);

    await until(() => store.getState().machines[mock.MOCK_SERVER]?.draft.project === "/home/sam/projects/octet", "project not chosen on Server");
    expect(store.remoteLinksOf(store.getState(), mock.MOCK_SERVER)).toEqual({
      "c:/users/sam/projects/octet": "/home/sam/projects/octet",
    });

    const packed = packsAsked(asked);
    expect(packed).toHaveLength(1);
    expect(packed[0]!.machine).toBeNull();
    expect(packed[0]!.req).toEqual({ project_pack: { cwd: PROJECT } });

    const dropped = dropsAsked(asked);
    expect(dropped).toHaveLength(1);
    expect(dropped[0]!.machine).toBeNull();
  });

  it("copies a neighbour before the project, sets done only after the project, drops both packs, and remembers the neighbour", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const order: string[] = [];
    let doneDuringNeighbour = false;
    const stopSub = store.subscribeStore(() => {
      const flow = store.getState().clone;
      if (flow?.send != null) {
        if (order[order.length - 1] !== flow.send.folder) order.push(flow.send.folder);
        if (flow.send.folder === NEIGHBOUR && flow.done !== null) doneDuringNeighbour = true;
      }
    });

    await store.startSend(mock.MOCK_SERVER, PROJECT, [NEIGHBOUR]);
    stopSub();

    expect(order).toEqual([NEIGHBOUR, PROJECT]);
    expect(doneDuringNeighbour).toBe(false);
    expect(store.getState().clone!.done).toBe("/home/sam/projects/octet");
    expect(packsAsked(asked)).toHaveLength(2);
    expect(dropsAsked(asked)).toHaveLength(2);
    expect(store.besideRemembered(PROJECT)).toEqual(["project-notes"]);
  });

  it("skips a neighbour that is already on Server without packing it, and still copies the project", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    await store.startSend(mock.MOCK_SERVER, PROJECT, [EXISTING_NEIGHBOUR]);

    const flow = store.getState().clone!;
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/octet");
    expect(flow.said).toContain(skippedLine("scratch", "Server"));
    expect(packsAsked(asked)).toEqual([{ machine: null, req: { project_pack: { cwd: PROJECT } } }]);
  });

  it("refuses before packing when the project is already on Server", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    await store.startSend(mock.MOCK_SERVER, EXISTING_ON_SERVER);

    const flow = store.getState().clone!;
    expect(flow.done).toBeNull();
    expect(flow.problem).toBe(alreadyThereWords("shop-site", "/home/sam/projects", "Server"));
    expect(packsAsked(asked)).toHaveLength(0);
  });

  it("shows the engine sentence when packing the project fails, and besideProblem when packing a neighbour fails", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    sendSwitches().packFails(true);
    await store.startSend(mock.MOCK_SERVER, PROJECT);
    expect(store.getState().clone!.problem).toBe(
      "Octet could not pack octet: unable to index file 'locked.db' adding files failed",
    );
    expect(store.getState().clone!.done).toBeNull();

    asked.length = 0;
    sendSwitches().packFails(true);
    await store.startSend(mock.MOCK_SERVER, PROJECT, [NEIGHBOUR]);
    expect(store.getState().clone!.problem).toBe(
      besideProblem("project-notes", "Octet could not pack project-notes: unable to index file 'locked.db' adding files failed"),
    );
    expect(packsAsked(asked)).toEqual([{ machine: null, req: { project_pack: { cwd: NEIGHBOUR } } }]);
  });

  it("shows the engine sentence when unpacking fails and still drops the pack", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    sendSwitches().unpackFails(true);
    await store.startSend(mock.MOCK_SERVER, PROJECT);

    const flow = store.getState().clone!;
    expect(flow.done).toBeNull();
    expect(flow.problem).toBe("Octet could not unpack octet: the file did not arrive whole");
    expect(dropsAsked(asked)).toHaveLength(1);
  });

  it("stops while packing, ends with SEND_STOPPED, drops the pack, and chooses nothing on Server", async () => {
    const { store, mock, asked } = await openWithOthers();
    const beforeProject = store.getState().machines[mock.MOCK_SERVER]?.draft.project;
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => packsAsked(asked).length === 1 && store.getState().clone?.send?.phase === "packing", "packing never started");
    await tick(30);
    store.stopClone();
    await run;
    await until(() => store.getState().clone?.problem !== null, "stop never settled");

    const flow = store.getState().clone!;
    expect(flow.problem).toBe(SEND_STOPPED);
    expect(flow.stopping).toBe(false);
    expect(flow.done).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
    expect(store.getState().machines[mock.MOCK_SERVER]?.draft.project).toBe(beforeProject);
  });

  it("stops while sending, ends with SEND_STOPPED, drops the pack, and chooses nothing on Server", async () => {
    const { store, mock, asked } = await openWithOthers();
    const beforeProject = store.getState().machines[mock.MOCK_SERVER]?.draft.project;
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => store.getState().clone?.send?.phase === "sending", "sending never started");
    store.stopClone();
    await run;

    const flow = store.getState().clone!;
    expect(flow.problem).toBe(SEND_STOPPED);
    expect(flow.stopping).toBe(false);
    expect(flow.done).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
    expect(store.getState().machines[mock.MOCK_SERVER]?.draft.project).toBe(beforeProject);
  });

  it("stops while unpacking, ends with SEND_STOPPED, drops the pack, and chooses nothing on Server", async () => {
    const { store, mock, asked } = await openWithOthers();
    const beforeProject = store.getState().machines[mock.MOCK_SERVER]?.draft.project;
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => store.getState().clone?.send?.phase === "unpacking", "unpacking never started");
    store.stopClone();
    await run;

    const flow = store.getState().clone!;
    expect(flow.problem).toBe(SEND_STOPPED);
    expect(flow.stopping).toBe(false);
    expect(flow.done).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
    expect(store.getState().machines[mock.MOCK_SERVER]?.draft.project).toBe(beforeProject);
  });

  it("clears state.clone on closeClone and keeps it null when late answers arrive, dropping the pack", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => store.getState().clone?.send?.phase === "sending", "sending never started");
    store.closeClone();
    expect(store.getState().clone).toBeNull();
    await run;
    await tick(250);
    expect(store.getState().clone).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
  });

  it("offers copying only at a computer with full rights and project_send on both engines", async () => {
    const { store, mock } = await openWithOthers();
    expect(store.canSendTo(store.getState(), mock.MOCK_SERVER)).toBe(true);

    // Look-only device
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "rights did not become look");
    expect(store.canSendTo(store.getState(), mock.MOCK_SERVER)).toBe(false);
    switches().rights("everything");
    await until(() => store.getState().connect?.rights === "everything", "rights did not return");
    expect(store.canSendTo(store.getState(), mock.MOCK_SERVER)).toBe(true);

    // Server without project_send
    sendSwitches().without("project_send", "server");
    await until(() => !store.can(store.getState(), "project_send", mock.MOCK_SERVER), "Server still had project_send");
    expect(store.can(store.getState(), "project_send")).toBe(true);
    expect(store.canSendTo(store.getState(), mock.MOCK_SERVER)).toBe(false);

    // Restored, then this computer without project_send
    sendSwitches().without(null);
    await until(
      () => store.can(store.getState(), "project_send") && store.can(store.getState(), "project_send", mock.MOCK_SERVER),
      "project_send not restored",
    );
    sendSwitches().without("project_send", "here");
    await until(() => !store.can(store.getState(), "project_send"), "local still had project_send");
    expect(store.canSendTo(store.getState(), mock.MOCK_SERVER)).toBe(false);
    sendSwitches().without(null);

    // Phone (atTheComputer() is false)
    const phone = await openPhone();
    expect(phone.store.canSendTo(phone.store.getState(), phone.mock.MOCK_SERVER)).toBe(false);
  });

  it("keeps ordinary project_clone working unchanged", async () => {
    const { store, mock } = await openWithOthers();
    void store.startClone(mock.MOCK_SERVER, "https://github.com/sam/notes.git", "dev", true);
    await until(() => store.getState().clone?.done != null, "clone never ended");
    const flow = store.getState().clone!;
    expect(flow.send).toBeUndefined();
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/notes");
  });

  it("unwinds, drops its pack, and cancels on Server when closeClone is called while unpacking", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => store.getState().clone?.send?.phase === "unpacking", "unpacking never started");
    const take = store.getState().clone!.id!;
    store.closeClone();
    expect(store.getState().clone).toBeNull();
    await run;
    await tick(250);

    expect(store.getState().clone).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
    expect(cancelsAsked(asked)).toEqual([{ machine: mock.MOCK_SERVER, req: { project_clone_cancel: { id: take } } }]);
  });

  it("unwinds and drops its pack when closeClone is called while packing", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const run = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => packsAsked(asked).length === 1 && store.getState().clone?.send?.phase === "packing", "packing never started");
    await tick(30);
    store.closeClone();
    expect(store.getState().clone).toBeNull();
    await run;
    await tick(250);

    expect(store.getState().clone).toBeNull();
    expect(dropsAsked(asked)).toHaveLength(1);
  });

  it("unwinds the first run, cancels it on Server, drops both packs, and completes the second when a second startSend starts while unpacking", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const first = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => store.getState().clone?.send?.phase === "unpacking", "first unpacking never started");
    const firstTake = store.getState().clone!.id!;

    const second = store.startSend(mock.MOCK_SERVER, OTHER_PROJECT);
    await first;
    await second;
    await tick(250);

    const flow = store.getState().clone!;
    expect(flow).not.toBeNull();
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/other-app");
    expect(flow.address).toBe(OTHER_PROJECT);
    expect(packsAsked(asked)).toHaveLength(2);
    expect(dropsAsked(asked)).toHaveLength(2);
    expect(cancelsAsked(asked)).toEqual([{ machine: mock.MOCK_SERVER, req: { project_clone_cancel: { id: firstTake } } }]);
  });

  it("unwinds the first run, drops both packs, and completes the second when a second startSend starts while packing", async () => {
    const { store, mock, asked } = await openWithOthers();
    asked.length = 0;

    const first = store.startSend(mock.MOCK_SERVER, PROJECT);
    await until(() => packsAsked(asked).length === 1 && store.getState().clone?.send?.phase === "packing", "first packing never started");
    await tick(30);

    const second = store.startSend(mock.MOCK_SERVER, OTHER_PROJECT);
    await first;
    await second;
    await tick(250);

    const flow = store.getState().clone!;
    expect(flow).not.toBeNull();
    expect(flow.problem).toBeNull();
    expect(flow.done).toBe("/home/sam/projects/other-app");
    expect(flow.address).toBe(OTHER_PROJECT);
    expect(packsAsked(asked)).toHaveLength(2);
    expect(dropsAsked(asked)).toHaveLength(2);
  });
});
