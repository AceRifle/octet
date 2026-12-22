import { describe, expect, it } from "vitest";
import { applyEvents, EMPTY, helperSilentText } from "./transcript";
import { canForceStop, type State } from "./store";

describe("helper silent watchdog & force stop", () => {
  it("maps helper_silent events into transcript items and formats clear copy", () => {
    const t = applyEvents(EMPTY, [
      {
        seq: 1,
        ts: "2026-12-21T20:00:00Z",
        kind: {
          type: "helper_silent",
          child: "child-1",
          title: "code-reviewer: audit auth",
          silent_secs: 600,
          started: true,
        },
      },
    ]);
    expect(t.items).toHaveLength(1);
    const item = t.items[0];
    expect(item?.type).toBe("helper_silent");
    if (item !== undefined && item.type === "helper_silent") {
      expect(item.child).toBe("child-1");
      expect(item.title).toBe("code-reviewer: audit auth");
      expect(item.silentSecs).toBe(600);
      expect(item.started).toBe(true);
      expect(helperSilentText(item)).toContain("code-reviewer: audit auth");
      expect(helperSilentText(item)).toContain("10 minutes");
    }
  });

  it("formats never-started helper_silent events distinctly", () => {
    const text = helperSilentText({
      title: "researcher: check docs",
      silentSecs: 600,
      started: false,
    });
    expect(text).toContain("researcher: check docs");
    expect(text.toLowerCase()).toContain("never started");
  });

  it("gates canForceStop on the force_stop capability", () => {
    const withoutCap = {
      capabilities: ["terminals"],
      home: {},
      machines: {},
    } as unknown as State;
    const withCap = {
      capabilities: ["terminals", "force_stop"],
      home: {},
      machines: {},
    } as unknown as State;
    expect(canForceStop(withoutCap, "t1")).toBe(false);
    expect(canForceStop(withCap, "t1")).toBe(true);
  });
});
