// Pictures shown in the app: the enlarged view's steps and words, and a
// picture's data for saving it or putting it on the clipboard.

/** The picture `step` away from `index` (1: the next, -1: the one before) among `count`, going round as T3 Code's viewer does. */
export function stepPicture(index: number, count: number, step: 1 | -1): number {
  if (count <= 0) return 0;
  return (((index + step) % count) + count) % count;
}

/** What the enlarged view says under a picture: its name, and "(2/5)" when the message has several. */
export function pictureCaption(name: string, index: number, count: number): string {
  return count > 1 ? `${name} (${index + 1}/${count})` : name;
}

/** The type and the base64 data of a `data:` address; `null` for anything else. */
export function dataOf(url: string): { type: string; base64: string } | null {
  const found = /^data:([\w.+-]+\/[\w.+-]+)(?:;[^,;]*)*;base64,(.*)$/s.exec(url);
  if (found === null || found[2] === "") return null;
  return { type: found[1]!.toLowerCase(), base64: found[2]! };
}

const ENDINGS: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/gif": "gif",
  "image/webp": "webp",
  "image/bmp": "bmp",
  "image/svg+xml": "svg",
};

/** The name a picture is saved under: its own, with an ending for its type when it has none. */
export function saveName(name: string, type: string): string {
  const plain = name.trim() === "" ? "image" : name.trim();
  if (/\.[A-Za-z0-9]{2,5}$/.test(plain)) return plain;
  const ending = ENDINGS[type];
  return ending === undefined ? plain : `${plain}.${ending}`;
}

/** Whether the page itself can put a picture on the clipboard (the web view's own way). */
export function pageCopiesPictures(): boolean {
  return typeof navigator !== "undefined" && typeof navigator.clipboard?.write === "function" && typeof ClipboardItem !== "undefined";
}

/** A picture as a PNG, its data in base64: as it is when it is one, else drawn anew as one. */
export async function pngOf(url: string): Promise<string> {
  const data = dataOf(url);
  if (data?.type === "image/png") return data.base64;
  const image = new Image();
  image.src = url;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = image.naturalWidth;
  canvas.height = image.naturalHeight;
  const context = canvas.getContext("2d");
  if (context === null || canvas.width === 0 || canvas.height === 0) throw new Error("The picture could not be read.");
  context.drawImage(image, 0, 0);
  const drawn = dataOf(canvas.toDataURL("image/png"));
  if (drawn === null) throw new Error("The picture could not be read.");
  return drawn.base64;
}

/** The bytes of base64 data, as a PNG for the clipboard. */
export function pngBlob(base64: string): Blob {
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let index = 0; index < text.length; index += 1) bytes[index] = text.charCodeAt(index);
  return new Blob([bytes], { type: "image/png" });
}
