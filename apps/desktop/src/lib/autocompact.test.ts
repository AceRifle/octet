import { describe, expect, it } from "vitest";

import {
  AUTO_COMPACT,
  AUTO_COMPACT_PERCENTS,
  autoCompactFor,
  autoCompactLabel,
  globalAutoCompactValue,
  providerAutoCompactValue,
  withGlobalAutoCompact,
  withProviderAutoCompact,
} from "./autocompact";
import { AUTO_COMPACT_TEXTS, GENERAL } from "./settingstexts";
import { canAutoCompact, type State } from "./store";

describe("auto-compact settings helpers and wording", () => {
  it("exposes capability name and keeps all Settings wording in settingstexts.ts", () => {
    expect(AUTO_COMPACT).toBe("auto_compact");
    expect(AUTO_COMPACT_PERCENTS).toEqual([70, 75, 80, 85, 90]);
    expect(GENERAL.autoCompact.needs).toBe(AUTO_COMPACT);
    expect(GENERAL.autoCompact.title.length).toBeGreaterThan(0);
    expect(GENERAL.autoCompact.about.length).toBeGreaterThan(0);
    expect(AUTO_COMPACT_TEXTS.off).toBe("Off");
    expect(AUTO_COMPACT_TEXTS.followDefault).toBe("Follow default");
    expect(AUTO_COMPACT_TEXTS.percent(80)).toBe("80%");
    expect(AUTO_COMPACT_TEXTS.byProgramHeading.length).toBeGreaterThan(0);
  });

  it("resolves threshold precedence across global and per-provider overrides", () => {
    expect(autoCompactFor(null, "claude")).toBeNull();
    expect(autoCompactFor({}, "claude")).toBeNull();
    expect(autoCompactFor({ auto_compact_percent: 80 }, "claude")).toBe(80);
    expect(
      autoCompactFor({ auto_compact_percent: 80, auto_compact_by_provider: { claude: null } }, "claude"),
    ).toBeNull();
    expect(
      autoCompactFor({ auto_compact_percent: 80, auto_compact_by_provider: { claude: null } }, "codex"),
    ).toBe(80);
    expect(
      autoCompactFor({ auto_compact_percent: 80, auto_compact_by_provider: { claude: 90 } }, "claude"),
    ).toBe(90);
    expect(
      autoCompactFor({ auto_compact_percent: null, auto_compact_by_provider: { codex: 75 } }, "codex"),
    ).toBe(75);
  });

  it("maps select values and produces clean Settings patches", () => {
    expect(globalAutoCompactValue(null)).toBe("off");
    expect(globalAutoCompactValue({ auto_compact_percent: null })).toBe("off");
    expect(globalAutoCompactValue({ auto_compact_percent: 85 })).toBe("85");

    expect(withGlobalAutoCompact("off")).toEqual({ auto_compact_percent: null });
    expect(withGlobalAutoCompact("80")).toEqual({ auto_compact_percent: 80 });

    const base = { auto_compact_percent: 80, auto_compact_by_provider: { codex: 75 } };
    expect(providerAutoCompactValue(base, "claude")).toBe("default");
    expect(providerAutoCompactValue(base, "codex")).toBe("75");

    const disabled = withProviderAutoCompact(base, "claude", "off");
    expect(disabled.auto_compact_by_provider).toEqual({ codex: 75, claude: null });
    expect(providerAutoCompactValue(disabled, "claude")).toBe("off");

    const overridden = withProviderAutoCompact(disabled, "claude", "90");
    expect(overridden.auto_compact_by_provider).toEqual({ codex: 75, claude: 90 });

    const reset = withProviderAutoCompact(overridden, "claude", "default");
    expect(reset.auto_compact_by_provider).toEqual({ codex: 75 });
  });

  it("formats display labels for off and percentage thresholds", () => {
    expect(autoCompactLabel(null)).toBe("Off");
    expect(autoCompactLabel(80)).toBe("80%");
  });

  it("checks the auto_compact engine capability via canAutoCompact", () => {
    const withCap = { capabilities: ["auto_compact"], machines: {} } as unknown as State;
    const withoutCap = { capabilities: ["clear"], machines: {} } as unknown as State;
    expect(canAutoCompact(withCap)).toBe(true);
    expect(canAutoCompact(withoutCap)).toBe(false);
  });
});
