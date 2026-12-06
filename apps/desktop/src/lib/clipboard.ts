// The clipboard, as the web view lets the page reach it.

/** The clipboard's text as the web view gives it to the page, if it does (`null` otherwise). */
export async function pageClipboard(): Promise<string | null> {
  try {
    const text = await navigator.clipboard.readText();
    return text === "" ? null : text;
  } catch {
    return null;
  }
}

/** Put text on the clipboard; `false` when the web view would not. */
export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
