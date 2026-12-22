import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  addRecentSearch,
  clearRecentSearches,
  readRecentSearches,
  RECENT_SEARCHES_KEY,
  removeRecentSearch,
} from "./recentsearches";

let store: Map<string, string>;

beforeEach(() => {
  store = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, value),
    removeItem: (key: string) => void store.delete(key),
  });
});

describe("recentsearches", () => {
  it("starts empty and persists added searches newest first", () => {
    expect(readRecentSearches()).toEqual([]);
    expect(addRecentSearch("first")).toEqual(["first"]);
    expect(addRecentSearch("second")).toEqual(["second", "first"]);
    expect(readRecentSearches()).toEqual(["second", "first"]);
    expect(store.has(RECENT_SEARCHES_KEY)).toBe(true);
  });

  it("ignores empty or whitespace-only queries and trims stored values", () => {
    expect(addRecentSearch("   ")).toEqual([]);
    expect(addRecentSearch('  "exact phrase"  ')).toEqual(['"exact phrase"']);
  });

  it("deduplicates case-insensitively and moves matches to the front", () => {
    addRecentSearch("Alpha");
    addRecentSearch("Beta");
    expect(addRecentSearch("alpha")).toEqual(["alpha", "Beta"]);
  });

  it("caps stored history at 8 entries", () => {
    for (let i = 1; i <= 10; i++) addRecentSearch(`query-${i}`);
    const list = readRecentSearches();
    expect(list).toHaveLength(8);
    expect(list[0]).toBe("query-10");
    expect(list[7]).toBe("query-3");
  });

  it("removes individual entries and clears all entries", () => {
    addRecentSearch("one");
    addRecentSearch("two");
    addRecentSearch("three");
    expect(removeRecentSearch("TWO")).toEqual(["three", "one"]);
    expect(readRecentSearches()).toEqual(["three", "one"]);
    clearRecentSearches();
    expect(readRecentSearches()).toEqual([]);
    expect(store.has(RECENT_SEARCHES_KEY)).toBe(false);
  });
});
