// Scanning the pairing code with the phone's camera, without the screen: what
// counts as a pairing link, reading a code out of a picture, and the steps of
// the scanner. The camera itself is in `PhoneParts.tsx`. A link that is
// found lives in the scanner's own state until **Join** is tapped (or the
// screen is left), and nowhere else.

/** Under the live picture. */
export const POINT_AT_CODE = "Point it at the code on your computer's screen.";
/** A code was seen that is not a pairing link: said quietly, and the camera keeps looking. */
export const NOT_A_PAIRING_CODE = "That is not an Octet pairing code.";
/** The camera was refused (Android's question was answered "Don't allow", or it was turned off for Octet). */
export const CAMERA_REFUSED = "Octet may not use the camera. You can paste the link below instead.";
/** There is no camera, or it could not be started. */
export const NO_CAMERA = "No camera could be started. You can paste the link below instead.";
/** How often a picture is looked at for a code, in milliseconds (a few times a second). */
export const LOOK_EVERY_MS = 250;
/** How large a picture is looked at by the small decoder (its longer side, in pixels). */
export const LOOK_SIZE = 640;

const LINK_START = "octet://join/";

/** What a pairing link carries that the phone shows before joining. */
export interface FoundLink {
  /** The link as it was read: what `Join` sends. */
  link: string;
  /** Where Connect is reached, as the link says (`wss://…`). */
  address: string;
  /** The part of the address a person recognises: its host, and port when there is one. */
  place: string;
}

function fromBase64Url(text: string): string | null {
  if (!/^[A-Za-z0-9_-]+={0,2}$/.test(text)) return null;
  try {
    const plain = text.replace(/=+$/, "").replace(/-/g, "+").replace(/_/g, "/");
    const padded = plain + "=".repeat((4 - (plain.length % 4)) % 4);
    const bytes = Uint8Array.from(atob(padded), (char) => char.charCodeAt(0));
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

/**
 * Read a pairing link (`octet://join/…`, as `octet connect pair` and Settings
 * → Connect → Add a device make it): `null` for anything else. Only its
 * shape is checked here, as the program reads it (`Invite::parse`): an
 * address that begins `wss://` or `ws://`, a key and a code. Whether it is
 * still good is for Connect to say when joining.
 */
export function readPairingLink(text: string): FoundLink | null {
  const link = text.trim();
  if (!link.startsWith(LINK_START)) return null;
  const json = fromBase64Url(link.slice(LINK_START.length));
  if (json === null) return null;
  let said: unknown;
  try {
    said = JSON.parse(json);
  } catch {
    return null;
  }
  if (typeof said !== "object" || said === null) return null;
  const { a, k, c } = said as Record<string, unknown>;
  if (typeof a !== "string" || typeof k !== "string" || typeof c !== "string" || k === "" || c === "") return null;
  if (!/^wss?:\/\/[^\s/]+/.test(a)) return null;
  let place: string;
  try {
    place = new URL(a).host;
  } catch {
    return null;
  }
  if (place === "") return null;
  return { link, address: a, place };
}

let pixelDecoder: Promise<typeof import("./scandecode")> | null = null;

/** The text of a QR code in a picture (RGBA, row by row), loaded on demand. */
export async function decodePixelsAsync(data: Uint8ClampedArray, width: number, height: number): Promise<string | null> {
  if (pixelDecoder === null) pixelDecoder = import("./scandecode");
  const { decodePixels } = await pixelDecoder;
  return decodePixels(data, width, height);
}

/** The scanner's steps. Only `found` holds a link. */
export type Scan =
  /** The camera is off (not started yet, or stopped). */
  | { step: "off" }
  /** The camera is being asked for (Android may ask the person). */
  | { step: "starting" }
  /** The live picture is shown and looked at; `note`: what was said about the last code seen. */
  | { step: "looking"; note: string | null }
  /** A pairing link was read: the camera is off, nothing is joined until **Join**. */
  | { step: "found"; found: FoundLink }
  /** No camera: one sentence, and the field for the link. */
  | { step: "refused"; why: string };

export const OFF: Scan = { step: "off" };

/** The camera answered: the picture is there. */
export function started(scan: Scan): Scan {
  return scan.step === "starting" ? { step: "looking", note: null } : scan;
}

/** What the camera's answer means when it gave no picture (a `DOMException`, told apart by its `name`). */
export function refused(error: unknown): Scan {
  const name = typeof error === "object" && error !== null && "name" in error ? String((error as { name: unknown }).name) : "";
  return { step: "refused", why: name === "NotAllowedError" || name === "SecurityError" ? CAMERA_REFUSED : NO_CAMERA };
}

/** A code was read while looking: a pairing link ends the looking, anything else is said once and ignored. */
export function seen(scan: Scan, text: string): Scan {
  if (scan.step !== "looking") return scan;
  const found = readPairingLink(text);
  if (found !== null) return { step: "found", found };
  return scan.note === NOT_A_PAIRING_CODE ? scan : { step: "looking", note: NOT_A_PAIRING_CODE };
}
