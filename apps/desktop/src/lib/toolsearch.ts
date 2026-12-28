// Opt-in experimental switches for on-demand tool loading
// (`octet-core`: capability `tool_search`, `Settings::tool_search_api`,
// `Settings::claude_tool_search`, `Settings::mcp_tool_gateway`). All three are
// off by default and synced across Connect with per-machine overrides.

import type { Settings } from "./types";

/** The capability of an engine that has the on-demand tool loading switches. */
export const TOOL_SEARCH = "tool_search";

export const TOOL_SEARCH_HEADING = "Experimental — on-demand tool loading";

export const TOOL_SEARCH_HEADING_ABOUT =
  "Load tool definitions only when the AI needs them to save context window tokens. These options are experimental and off by default; new conversations pick up a change.";

export const TOOL_SEARCH_API_TITLE = "Load tools on demand for API-key accounts";

export const TOOL_SEARCH_API_ABOUT =
  "Experimental. Keeps extra Octet tools and MCP tool definitions out of the initial prompt on API-key accounts (uses Anthropic's native Tool Search on Anthropic API, and Octet's built-in tool search on OpenAI-compatible services). Core file and shell tools stay loaded.";

export const CLAUDE_TOOL_SEARCH_TITLE = "Always defer MCP tools in Claude Code";

export const CLAUDE_TOOL_SEARCH_ABOUT =
  "Experimental. Sets ENABLE_TOOL_SEARCH=true for Claude Code so MCP tool definitions defer right away instead of waiting for Claude Code's 10% context threshold.";

export const MCP_TOOL_GATEWAY_TITLE = "On-demand tool gateway for other AI programs";

export const MCP_TOOL_GATEWAY_ABOUT =
  "Experimental. For Codex, Cursor, OpenCode, and similar CLIs (Claude Code and Antigravity already load MCP schemas lazily on their own), puts non-core Octet tools and non-eager local MCP servers behind lightweight search-and-call tools so their full schemas only load when needed. Servers marked “Start immediately” still load upfront.";

/** Whether API-key on-demand tool loading is on: an engine from before it, or a setting it never wrote, counts as off. */
export function toolSearchApiOn(settings: Pick<Settings, "tool_search_api"> | null): boolean {
  return settings?.tool_search_api === true;
}

/** Whether Claude Code always defers MCP tools: an engine from before it, or a setting it never wrote, counts as off. */
export function claudeToolSearchOn(settings: Pick<Settings, "claude_tool_search"> | null): boolean {
  return settings?.claude_tool_search === true;
}

/** Whether the on-demand tool gateway for Codex and ACP programs is on: an engine from before it, or a setting it never wrote, counts as off. */
export function mcpToolGatewayOn(settings: Pick<Settings, "mcp_tool_gateway"> | null): boolean {
  return settings?.mcp_tool_gateway === true;
}
