import { describe, expect, it } from "vitest";

import { dataOf, pictureCaption, pngBlob, saveName, stepPicture } from "./pictures";

describe("the enlarged view", () => {
  it("goes to the next and the one before, round the ends", () => {
    expect(stepPicture(0, 3, 1)).toBe(1);
    expect(stepPicture(2, 3, 1)).toBe(0);
    expect(stepPicture(0, 3, -1)).toBe(2);
    expect(stepPicture(1, 3, -1)).toBe(0);
    // One picture: it stays; none: the first place.
    expect(stepPicture(0, 1, 1)).toBe(0);
    expect(stepPicture(0, 0, -1)).toBe(0);
  });

  it("names the picture, and where it is among several", () => {
    expect(pictureCaption("shot.png", 0, 1)).toBe("shot.png");
    expect(pictureCaption("shot.png", 1, 5)).toBe("shot.png (2/5)");
    expect(pictureCaption("last.jpg", 4, 5)).toBe("last.jpg (5/5)");
  });
});

describe("a picture's data", () => {
  it("is read from a data address only", () => {
    expect(dataOf("data:image/png;base64,iVBORw0KGgo=")).toEqual({ type: "image/png", base64: "iVBORw0KGgo=" });
    expect(dataOf("data:image/SVG+xml;charset=utf-8;base64,PHN2Zz4=")).toEqual({ type: "image/svg+xml", base64: "PHN2Zz4=" });
    expect(dataOf("data:image/png;base64,")).toBeNull();
    expect(dataOf("data:text/plain,hello")).toBeNull();
    expect(dataOf("https://example.com/a.png")).toBeNull();
  });

  it("is saved under the picture's name, with an ending for its type when it has none", () => {
    expect(saveName("shot.png", "image/png")).toBe("shot.png");
    expect(saveName("Pasted image", "image/png")).toBe("Pasted image.png");
    expect(saveName("photo", "image/jpeg")).toBe("photo.jpg");
    expect(saveName("  ", "image/webp")).toBe("image.webp");
    expect(saveName("odd", "image/x-unknown")).toBe("odd");
  });

  it("becomes the bytes of a PNG for the clipboard", async () => {
    const blob = pngBlob(btoa("\u0089PNG"));
    expect(blob.type).toBe("image/png");
    expect([...new Uint8Array(await blob.arrayBuffer())]).toEqual([0x89, 0x50, 0x4e, 0x47]);
  });
});
