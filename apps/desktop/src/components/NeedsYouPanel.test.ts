import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

const unstableSelectors: string[] = [];

vi.mock("../lib/store", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/store")>();
  return {
    ...actual,
    useStore<T>(select: (state: import("../lib/store").State) => T): T {
      const state = actual.getState();
      const first = select(state);
      const second = select(state);
      if (!Object.is(first, second)) {
        unstableSelectors.push(select.toString());
      }
      return actual.useStore(select);
    },
  };
});

import { NeedsYouPanel } from "./Sidebar";

describe("NeedsYouPanel useStore snapshot stability", () => {
  it("never passes an allocating selector to useStore (prevents useSyncExternalStore render loops)", () => {
    unstableSelectors.length = 0;
    const html = renderToStaticMarkup(createElement(NeedsYouPanel));
    expect(html).toBe("");
    expect(unstableSelectors).toEqual([]);
  });
});
