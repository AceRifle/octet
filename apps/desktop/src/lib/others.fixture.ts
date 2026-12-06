// For the tests of stage 3's page: a page of its own against a stand-in of
// its own, with Laptop (off, Connect keeps a copy of its conversations) and
// Workshop (closed to other devices) in the Connect beside Server.

import { vi } from "vitest";

import type { Backend } from "./bridge";
import type { Item } from "./transcript";
import type { Request } from "./types";

export type Store = typeof import("./store");
export type Mock = typeof import("./mock");

/** The stand-in's switches the tests use (`globalThis.octetMock`). */
export interface Switches {
  server(to: "on" | "off" | "unreachable"): string;
  connect(to: "up" | "down"): string;
  rights(to: "everything" | "look"): string;
  others(shown: boolean): string;
  laptop(to: "on" | "off"): string;
  workshop(to: "open" | "closed"): string;
  workshopWorks(text?: string): string;
}

export const switches = (): Switches => (globalThis as unknown as { octetMock: Switches }).octetMock;

export const tick = (ms = 0) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** Wait until something is so (the stand-in answers after a moment, as an engine does). */
export async function until(what: () => boolean, why: string, most = 5000): Promise<void> {
  for (let waited = 0; waited < most; waited += 20) {
    if (what()) return;
    await tick(20);
  }
  throw new Error(`Waited in vain: ${why}`);
}

export const kindOf = (req: Request) => (typeof req === "string" ? req : Object.keys(req)[0]!);

export interface Page {
  store: Store;
  mock: Mock;
  api: Backend;
  /** Every request the page made, with the computer it was sent to. */
  asked: { req: Request; machine: string | null }[];
  /** What the user and the AI said in a thread, as the page shows it. */
  said(thread: string): string[];
}

/**
 * Open the app anew with `?others` in the address. `before`: what is so
 * before the page starts. Resolves once the page is ready and every other
 * computer's lists have arrived.
 */
export async function openWithOthers(before: (api: Backend, mock: Mock) => void = () => undefined): Promise<Page> {
  const kept = new Map<string, string>();
  // The page is made for a browser: these are the few things of one it touches without a screen.
  vi.stubGlobal("location", { search: "?others" });
  vi.stubGlobal("window", {});
  vi.stubGlobal("document", { hidden: true });
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
  });
  vi.resetModules();
  const mock = await import("./mock");
  const api = await (await import("./bridge")).backend();
  const asked: Page["asked"] = [];
  const request = api.request.bind(api);
  api.request = (req, machine) => {
    asked.push({ req, machine: machine ?? null });
    return request(req, machine);
  };
  before(api, mock);
  const store = await import("./store");
  await store.start();
  const ready = () => {
    const { machines } = store.getState();
    return [mock.MOCK_SERVER, mock.MOCK_LAPTOP, mock.MOCK_WORKSHOP].every((id) => machines[id]?.ready === true);
  };
  await until(() => store.getState().phase === "ready" && ready(), "the other computers' lists never arrived");
  await tick(50);
  const said = (thread: string) =>
    (store.getState().transcripts[thread]?.items ?? []).flatMap((item: Item) =>
      item.type === "user" || item.type === "assistant" ? [`${item.type}: ${item.text}`] : [],
    );
  return { store, mock, api, asked, said };
}
