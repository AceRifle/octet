import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The program's own menus, played: each popup stays open until it is closed
// here, and what happens to them is written down in order.
const popups: Array<{ name: number; close: () => void }> = [];
const log: string[] = [];
let made = 0;
vi.mock("@tauri-apps/api/menu", () => ({
  Menu: {
    new: async () => {
      const name = ++made;
      return {
        popup: () =>
          new Promise<void>((resolve) => {
            log.push(`open ${name}`);
            popups.push({ name, close: resolve });
          }),
        close: async () => {
          log.push(`let go ${name}`);
        },
      };
    },
  },
}));
vi.mock("@tauri-apps/api/dpi", () => ({ LogicalPosition: class {} }));

const { drawMenusWith, menuOpen, showMenu } = await import("./showmenu");

const ask = (onClose = () => undefined) => ({
  entries: [{ id: "a", label: "A" }],
  at: { x: 0, y: 0 },
  atPointer: true,
  byKey: false,
  onChoose: () => undefined,
  onClose,
});

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

/** The popup open now is closed (as by Escape), and the menu's promise comes back. */
async function closeOpen(shown: Promise<void>) {
  const open = popups.at(-1);
  open?.close();
  await shown;
  log.push(`closed ${open?.name}`);
}

describe("the program's own menus", () => {
  beforeEach(() => {
    popups.length = 0;
    log.length = 0;
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    drawMenusWith(null);
  });

  it("are shown one at a time: one asked for while another is open is let go", async () => {
    const page = vi.fn();
    drawMenusWith(page);
    const first = showMenu(ask());
    await settle();
    expect(popups).toHaveLength(1);
    expect(menuOpen()).toBe(true);

    // (A second popup inside the first one's loop would hold the window for good.)
    const closed = vi.fn();
    await showMenu(ask(closed));
    expect(popups).toHaveLength(1);
    expect(closed).toHaveBeenCalledOnce();
    expect(page).not.toHaveBeenCalled();

    await closeOpen(first);
    expect(menuOpen()).toBe(false);
    const again = showMenu(ask());
    await settle();
    expect(popups).toHaveLength(2);
    await closeOpen(again);
  });

  it("are let go only while none is open: the next one lets the one before go before it opens", async () => {
    vi.useFakeTimers();
    const a = showMenu(ask());
    await vi.advanceTimersByTimeAsync(0);
    await closeOpen(a);
    // Opened again at once, before the one before was let go.
    const b = showMenu(ask());
    await vi.advanceTimersByTimeAsync(0);
    const [nameA, nameB] = [popups.at(-2)?.name, popups.at(-1)?.name];
    expect(log.slice(-2)).toEqual([`let go ${nameA}`, `open ${nameB}`]);
    // A's own time to be let go comes while B is open: nothing is let go then.
    await vi.advanceTimersByTimeAsync(5000);
    expect(log.at(-1)).toBe(`open ${nameB}`);
    await closeOpen(b);
    await vi.advanceTimersByTimeAsync(2000);
    expect(log.at(-1)).toBe(`let go ${nameB}`);
  });

  it("are not asked for when there is nothing in them", async () => {
    await showMenu({ ...ask(), entries: [{ id: "x", label: "X", children: [] }] });
    expect(popups).toHaveLength(0);
  });
});
