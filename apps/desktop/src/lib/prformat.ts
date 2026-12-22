// Helpers for pull request checks and review comments (capability `pr_extras`).

import type { PrCheck, PrComment } from "./types";

const DIGITS_ONLY = /^[0-9]+$/;

/** Status checks that failed (bucket === "fail" or state indicating failure). */
export function failingChecks(checks: readonly PrCheck[]): PrCheck[] {
  return checks.filter((check) => {
    const bucket = check.bucket.trim().toLowerCase();
    if (bucket === "fail") return true;
    const state = check.state.trim().toUpperCase();
    return state === "FAILURE" || state === "ERROR" || state === "TIMED_OUT" || state === "ACTION_REQUIRED";
  });
}

/** Deduplicated numeric GitHub Actions workflow run IDs from failing checks. */
export function failedRunIds(checks: readonly PrCheck[]): string[] {
  const seen = new Set<string>();
  const ids: string[] = [];
  for (const check of failingChecks(checks)) {
    const id = check.run_id?.trim() ?? "";
    if (id !== "" && DIGITS_ONLY.test(id) && !seen.has(id)) {
      seen.add(id);
      ids.push(id);
    }
  }
  return ids;
}

/**
 * Format selected PR review comments cleanly for insertion into the thread
 * composer, including file:line for inline comments, author, and quoted body.
 */
export function formatPrCommentsForChat(prNumber: number, comments: readonly PrComment[]): string {
  if (comments.length === 0) return "";
  const header =
    comments.length === 1
      ? `Please address this review comment from PR #${prNumber}:`
      : `Please address these ${comments.length} review comments from PR #${prNumber}:`;

  const blocks = comments.map((comment) => {
    const location =
      comment.path && comment.path.trim() !== ""
        ? comment.line !== null && comment.line !== undefined
          ? ` on \`${comment.path}:${comment.line}\``
          : ` on \`${comment.path}\``
        : "";
    const author = comment.author.trim() || "reviewer";
    const lines = comment.body
      .replace(/\r\n/g, "\n")
      .replace(/\r/g, "\n")
      .trim()
      .split("\n")
      .map((line) => (line.trim() === "" ? ">" : `> ${line}`));
    return [`- **@${author}**${location}:`, ...lines].join("\n");
  });

  return `${header}\n\n${blocks.join("\n\n")}\n\n`;
}
