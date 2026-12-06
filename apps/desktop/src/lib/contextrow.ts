// The "Context" row of a thread's details card, as T3 Code's thread details
// show the context window (MIT, see THIRD-PARTY-NOTICES.md): a thin bar that
// fills as the AI's memory is used, "used / max" at its end, and a tooltip.
// It took the place of the ring that was beside the Send button.

import type { Usage } from "./types";

/** Tokens in short, as T3 Code writes them: 950, 9.5k, 95k, 1.2m. */
export function tokensShort(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "0";
  if (value < 1_000) return `${Math.round(value)}`;
  if (value < 10_000) return `${(value / 1_000).toFixed(1).replace(/\.0$/u, "")}k`;
  if (value < 999_500) return `${Math.round(value / 1_000)}k`;
  return `${(value / 1_000_000).toFixed(1).replace(/\.0$/u, "")}m`;
}

export interface ContextRow {
  label: "Context";
  /** How much of the bar is filled, 0–100; `null`: no bar (the size is not known). */
  fill: number | null;
  /** The bar's colour: past 80% a warning, past 90% an error. */
  tone: "warning" | "error" | null;
  /** At the row's end: "used / max". */
  value: string;
  /** Said by a screen reader. */
  aria: string;
  /** The tooltip's lines. */
  lines: string[];
}

/** The row; `null` while the provider has said nothing of the thread's memory. */
export function contextRow(usage: Usage | null | undefined): ContextRow | null {
  const used = usage?.context_used ?? null;
  if (usage === null || usage === undefined || used === null || used <= 0) return null;
  const max = usage.context_window !== null && usage.context_window !== undefined && usage.context_window > 0 ? usage.context_window : null;
  const percent = max !== null ? Math.round(Math.max(0, Math.min(100, (used * 100) / max))) : null;
  const short = tokensShort(used);
  return {
    label: "Context",
    fill: percent,
    tone: percent === null ? null : percent >= 90 ? "error" : percent >= 80 ? "warning" : null,
    value: max !== null ? `${short} / ${tokensShort(max)}` : short,
    aria: percent !== null ? `Context: ${percent}% used` : `Context: ${short} tokens used`,
    lines: [
      percent !== null ? `Context: ${percent}% used` : `Context: ${short} tokens used`,
      ...(max !== null ? [`${used.toLocaleString("en-US")} of ${max.toLocaleString("en-US")} tokens`] : []),
      "Long chats are compacted when it fills up.",
    ],
  };
}
