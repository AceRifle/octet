import { describe, expect, it } from "vitest";

import { dropRecent, evictableTranscripts, touchRecent } from "./transcriptcache";

describe("transcript cache eviction", () => {
  it("tracks recency newest-first without duplicates", () => {
    let order: string[] = [];
    order = touchRecent(order, "t1");
    order = touchRecent(order, "t2");
    order = touchRecent(order, "t3");
    order = touchRecent(order, "t1");
    expect(order).toEqual(["t1", "t3", "t2"]);
    expect(dropRecent(order, ["t3"])).toEqual(["t1", "t2"]);
  });

  it("evicts nothing when at or under the limit", () => {
    expect(
      evictableTranscripts({
        cached: ["t1", "t2", "t3"],
        recent: ["t3", "t2", "t1"],
        limit: 3,
        keep: () => false,
      }),
    ).toEqual([]);
  });

  it("evicts least-recently-viewed idle threads first and never evicts kept threads", () => {
    const evicted = evictableTranscripts({
      cached: ["t1", "t2", "t3", "t4", "t5"],
      recent: ["t5", "t4", "t3", "t2", "t1"],
      limit: 3,
      keep: (id) => id === "t1" || id === "t5",
    });
    // t1 is protected even though oldest, so t2 and t3 are evicted instead.
    expect(evicted).toEqual(["t2", "t3"]);
  });

  it("evicts threads absent from the recency list before recently viewed ones", () => {
    const evicted = evictableTranscripts({
      cached: ["t1", "t2", "t3", "t4"],
      recent: ["t4", "t3"],
      limit: 2,
      keep: () => false,
    });
    expect(new Set(evicted)).toEqual(new Set(["t1", "t2"]));
  });
});
