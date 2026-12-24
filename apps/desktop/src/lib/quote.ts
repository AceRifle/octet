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

const THINKING_SELECTOR = ".thinking-text, [data-thinking='true']";

type NodeLike = {
  parentElement?: { closest?: (selector: string) => Element | null } | null;
  closest?: (selector: string) => Element | null;
};

/** Whether `node` (an Element or a descendant such as a Text node) lies inside a thinking block. */
export function isInsideThinking(node: NodeLike | null | undefined): boolean {
  if (!node) return false;
  if (typeof node.closest === "function") {
    return node.closest(THINKING_SELECTOR) !== null;
  }
  const parent = node.parentElement;
  if (parent && typeof parent.closest === "function") {
    return parent.closest(THINKING_SELECTOR) !== null;
  }
  return false;
}

type RangeLike = {
  startContainer: NodeLike | null;
  endContainer: NodeLike | null;
  commonAncestorContainer: (NodeLike & { querySelectorAll?: (selector: string) => Iterable<Node> }) | null;
  intersectsNode: (node: Node) => boolean;
};

/** Whether a selection range starts, ends, is contained in, or intersects any thinking block. */
export function rangeTouchesThinking(
  range: RangeLike,
  root?: { querySelectorAll: (selector: string) => Iterable<Node> } | null,
): boolean {
  if (
    isInsideThinking(range.startContainer) ||
    isInsideThinking(range.endContainer) ||
    isInsideThinking(range.commonAncestorContainer)
  ) {
    return true;
  }
  const scope =
    root ??
    (typeof range.commonAncestorContainer?.querySelectorAll === "function"
      ? (range.commonAncestorContainer as { querySelectorAll: (selector: string) => Iterable<Node> })
      : null);
  if (scope) {
    for (const el of scope.querySelectorAll(THINKING_SELECTOR)) {
      if (range.intersectsNode(el)) return true;
    }
  }
  return false;
}
