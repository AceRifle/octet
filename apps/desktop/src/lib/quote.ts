// Format selected text from a conversation as a Markdown blockquote for the message box.

/**
 * Turns selected text into a blockquote ready for the composer:
 * normalizes line endings, trims leading/trailing blank lines, prefixes each
 * line with `> ` (empty inner lines become `>`), and appends a blank line so
 * the user can type right below. Returns `""` when the input is empty or
 * whitespace-only.
 */
export function formatQuote(text: string): string {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  let start = 0;
  while (start < lines.length && lines[start]!.trim() === "") start += 1;
  let end = lines.length - 1;
  while (end >= start && lines[end]!.trim() === "") end -= 1;
  if (start > end) return "";
  const quoted = lines.slice(start, end + 1).map((line) => (line.trim() === "" ? ">" : `> ${line}`));
  return `${quoted.join("\n")}\n\n`;
}
