// Experimental on-demand tool loading switches in Settings → Tool servers:
// off by default, synced across Connect, gated by the `tool_search` capability,
// drawn in Settings → Tool servers, and carried to the engine and back.

import { describe, expect, it, vi } from "vitest";

import { openWithOthers, tick, until } from "./others.fixture";
import { TOOLS } from "./settingstexts";
import { SHARED_SETTINGS } from "./shared";
import {
  CLAUDE_TOOL_SEARCH_TITLE,
  claudeToolSearchOn,
  MCP_TOOL_GATEWAY_TITLE,
  mcpToolGatewayOn,
  TOOL_SEARCH,
  TOOL_SEARCH_API_TITLE,
  TOOL_SEARCH_HEADING,
  toolSearchApiOn,
} from "./toolsearch";
import type { Settings } from "./types";

vi.setConfig({ testTimeout: 20_000 });

/** The active Settings page as a person reads it (first paint only). */
async function settingsText(): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const html = renderToString(React.createElement((await import("../components/SettingsView")).SettingsView));
  return html
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

describe("experimental on-demand tool loading switches", () => {
  it("default to off for null, missing fields, and false, and read true when enabled", () => {
    expect(toolSearchApiOn(null)).toBe(false);
    expect(toolSearchApiOn({})).toBe(false);
    expect(toolSearchApiOn({ tool_search_api: false })).toBe(false);
    expect(toolSearchApiOn({ tool_search_api: true })).toBe(true);

    expect(claudeToolSearchOn(null)).toBe(false);
    expect(claudeToolSearchOn({})).toBe(false);
    expect(claudeToolSearchOn({ claude_tool_search: false })).toBe(false);
    expect(claudeToolSearchOn({ claude_tool_search: true })).toBe(true);

    expect(mcpToolGatewayOn(null)).toBe(false);
    expect(mcpToolGatewayOn({})).toBe(false);
    expect(mcpToolGatewayOn({ mcp_tool_gateway: false })).toBe(false);
    expect(mcpToolGatewayOn({ mcp_tool_gateway: true })).toBe(true);
  });

  it("are listed among synced Connect settings", () => {
    const names = SHARED_SETTINGS.map((entry) => entry.name);
    expect(names).toContain("tool_search_api");
    expect(names).toContain("claude_tool_search");
    expect(names).toContain("mcp_tool_gateway");
  });

  it("gate all four Settings → Tool servers entries behind the tool_search capability", () => {
    expect(TOOLS.experimentalOnDemand.needs).toBe(TOOL_SEARCH);
    expect(TOOLS.toolSearchApi.needs).toBe(TOOL_SEARCH);
    expect(TOOLS.claudeToolSearch.needs).toBe(TOOL_SEARCH);
    expect(TOOLS.mcpToolGateway.needs).toBe(TOOL_SEARCH);
  });

  it("are drawn in Settings → Tool servers when the engine has tool_search, and hidden otherwise", async () => {
    const page = await openWithOthers();
    const { store } = page;
    expect(store.getState().capabilities).toContain(TOOL_SEARCH);
    store.openSettings("tools");
    const shown = await settingsText();
    expect(shown).toContain("Experimental");
    expect(shown).toContain(TOOL_SEARCH_HEADING);
    expect(shown).toContain(TOOL_SEARCH_API_TITLE);
    expect(shown).toContain(CLAUDE_TOOL_SEARCH_TITLE);
    expect(shown).toContain(MCP_TOOL_GATEWAY_TITLE);

    // An engine from before tool_search.
    const stand = (globalThis as unknown as { octetMock: { without(name: string | null): string } }).octetMock;
    stand.without(TOOL_SEARCH);
    await until(
      () => store.getState().capabilities !== null && !store.getState().capabilities!.includes(TOOL_SEARCH),
      "the engine went on listing tool_search",
    );
    const hidden = await settingsText();
    expect(hidden).not.toContain(TOOL_SEARCH_HEADING);
    expect(hidden).not.toContain(TOOL_SEARCH_API_TITLE);
    expect(hidden).not.toContain(CLAUDE_TOOL_SEARCH_TITLE);
    expect(hidden).not.toContain(MCP_TOOL_GATEWAY_TITLE);
    stand.without(null);
    await tick(100);
  });

  it("round-trip all three settings through the engine", async () => {
    vi.stubGlobal("location", { search: "" });
    const mock = await import("./mock");
    const api = mock.mockBackend();
    const initial = (await api.request("settings")) as { settings: Settings };
    expect(toolSearchApiOn(initial.settings)).toBe(false);
    expect(claudeToolSearchOn(initial.settings)).toBe(false);
    expect(mcpToolGatewayOn(initial.settings)).toBe(false);

    await api.request({
      set_settings: {
        settings: {
          ...initial.settings,
          tool_search_api: true,
          claude_tool_search: true,
          mcp_tool_gateway: true,
        },
      },
    });
    const enabled = (await api.request("settings")) as { settings: Settings };
    expect(enabled.settings.tool_search_api).toBe(true);
    expect(enabled.settings.claude_tool_search).toBe(true);
    expect(enabled.settings.mcp_tool_gateway).toBe(true);

    await api.request({
      set_settings: {
        settings: {
          ...enabled.settings,
          tool_search_api: false,
          claude_tool_search: false,
          mcp_tool_gateway: false,
        },
      },
    });
    const disabled = (await api.request("settings")) as { settings: Settings };
    expect(disabled.settings.tool_search_api).toBe(false);
    expect(disabled.settings.claude_tool_search).toBe(false);
    expect(disabled.settings.mcp_tool_gateway).toBe(false);
  });
});
