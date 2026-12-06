// For the tests of the page in the phone app: a page of its own against the
// stand-in playing the phone's program (`?phone`), with Server (Connect runs
// on it), PC, Laptop (off, a copy) and Workshop (closed) in its Connect.

import { vi } from "vitest";

import type { Backend } from "./bridge";
import { kindOf, tick, until, type Mock, type Store } from "./others.fixture";
import type { PhoneLayer } from "./phone";
import type { Item } from "./transcript";
import type { AttachSource, Request } from "./types";

export { kindOf, tick, until };

/** The stand-in's switches the phone's tests use (`globalThis.octetMock`). */
export interface PhoneSwitches {
  server(to: "on" | "off" | "unreachable"): string;
  pc(to: "on" | "off"): string;
  laptop(to: "on" | "off"): string;
  workshop(to: "open" | "closed"): string;
  rights(to: "everything" | "look"): string;
  removed(): string;
  oldServer(old: boolean): string;
  /** Connect keeps that version of the phone app (`null`: none). */
  phoneApp(version: string | null): string;
  /** The next fetch of it fails that way, once. */
  phoneAppFails(how: "signature" | "short" | "gone" | null): string;
  /** Whether Android lets Octet install updates without asking first. */
  mayInstall(may: boolean): string;
  /** How often the update was handed to Android's installer. */
  handed(): string;
  /** The phone's own connection to Connect. */
  connect(to: "up" | "down" | "stopped"): string;
  /** The phone's line to that machine comes back `ms` after the others. */
  late(machine: "server" | "pc" | "laptop" | "workshop", ms: number): string;
  /** Whether Android lets Octet show notifications (asked when the switch goes on). */
  notificationsAllowed(may: boolean): string;
  /** Whether the phone stays connected for notifications. */
  stay(): string;
  /** A tap on one of the phone's notifications: that thread (`null`: none) on that machine. */
  tapped(machine: "server" | "pc" | "laptop" | "workshop", thread: string | null): string;
}

export const phoneSwitches = (): PhoneSwitches => (globalThis as unknown as { octetMock: PhoneSwitches }).octetMock;

/** What the phone's program offers (the contract of stage 4 T4); nothing else of `Backend` may be used. */
export const PHONE_CONTRACT = new Set([
  "request",
  "capabilities",
  "connectInfo",
  "connectJoin",
  "connectLeave",
  "connectDevices",
  "connectRemoveDevice",
  "connectProbe",
  "connectShared",
  "connectSharedUse",
  "connectSharedDrop",
  "connectPair",
  "attachTo",
  "readImage",
  "appInfo",
  "ready",
  "openExternal",
  "record",
  "microphones",
  "listen",
  // Stage 4 T5: Back on the list.
  "leaveApp",
  // Stage 4 T7: a newer Octet for the phone, through Connect.
  "appUpdateHeld",
  "appUpdateFetch",
  "appUpdateCanInstall",
  "appUpdateInstall",
  // Stage 6 T4: letting devices into Connect.
  "connectLetIn",
  "connectRefuse",
  "connectGate",
  // Stage 6 T5: notifications while Octet is not on the screen.
  "stayConnected",
  "setStayConnected",
  "notificationOpened",
]);

export interface PhonePage {
  store: Store;
  mock: Mock;
  /** The layer, as the page uses it. */
  api: PhoneLayer;
  /** What the page asked, with the machine it named (`null`: none, the stand-in's). */
  asked: { req: Request; machine: string | null }[];
  /** What reached the phone's program, with the machine it went to. */
  sent: { req: Request; machine: string | null }[];
  /** Every function of the program the page used, by name. */
  used: Set<string>;
  /** The addresses the program was asked to open in the phone's browser. */
  opened: string[];
  /** What `attachTo` was given, with the machine. */
  attached: { machine: string; files: AttachSource[] }[];
  /** What the layer told the page about the stand-in: `connected` (a machine stands in) and `disconnected` (it stopped). */
  told: ("connected" | "disconnected")[];
  said(thread: string): string[];
  kept: Map<string, string>;
}

/**
 * Open the phone app anew. `search`: the address's query (`?phone`, or
 * `?phone&alone` for a phone that has not joined). `kept`: what the window
 * kept from before. Resolves once the page is ready (and, when joined, every
 * other machine's lists have arrived).
 */
export async function openPhone(search = "?phone", kept = new Map<string, string>()): Promise<PhonePage> {
  vi.stubGlobal("location", { search });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
  vi.resetModules();
  const mock = await import("./mock");
  const api = (await (await import("./bridge")).backend()) as PhoneLayer;
  const asked: PhonePage["asked"] = [];
  const sent: PhonePage["sent"] = [];
  const used = new Set<string>();
  const opened: string[] = [];
  const attached: PhonePage["attached"] = [];
  const told: PhonePage["told"] = [];
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push({ req, machine: machine ?? null });
    return request(req, machine);
  };
  const listen = api.listen.bind(api);
  api.listen = (handlers) =>
    listen({
      ...handlers,
      connected: (version) => {
        told.push("connected");
        handlers.connected(version);
      },
      disconnected: () => {
        told.push("disconnected");
        handlers.disconnected();
      },
    });
  const program = api.program as unknown as Record<string, unknown>;
  for (const [name, call] of Object.entries(program)) {
    if (typeof call !== "function") continue;
    program[name] = (...args: unknown[]) => {
      used.add(name);
      if (name === "request") sent.push({ req: args[0] as Request, machine: (args[1] as string | null | undefined) ?? null });
      if (name === "openExternal") opened.push(args[0] as string);
      if (name === "attachTo") attached.push({ machine: args[0] as string, files: args[1] as AttachSource[] });
      return (call as (...given: unknown[]) => unknown)(...args);
    };
  }
  const store = await import("./store");
  await store.start();
  const others = () => {
    const { machines, connect } = store.getState();
    if (connect?.joined == null) return true;
    return Object.values(machines).every((machine) => machine.ready || machine.reach !== "up");
  };
  await until(() => store.getState().phase === "ready" && others(), "the phone never got ready");
  await tick(50);
  const said = (thread: string) =>
    (store.getState().transcripts[thread]?.items ?? []).flatMap((item: Item) =>
      item.type === "user" || item.type === "assistant" ? [`${item.type}: ${item.text}`] : [],
    );
  return { store, mock, api, asked, sent, used, opened, attached, told, said, kept };
}

/** Every program function the page used is one the phone's program offers. */
export function outsideContract(used: Set<string>): string[] {
  return [...used].filter((name) => !PHONE_CONTRACT.has(name));
}

export type { Backend };
