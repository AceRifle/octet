// Files for a thread on another computer: each is sent there with its
// progress on its chip, a refused one says why, and the message goes only
// once all of them are there. Against the stand-in, with Server on.

import { describe, expect, it } from "vitest";

import { uploadPercent, uploadsProblem } from "./attachments";
import { kindOf, openWithOthers, until } from "./others.fixture";
import type { Request } from "./types";

const HUGE = "C:\\Users\\sam\\Videos\\holiday.mkv";
const REFUSED = "holiday.mkv is larger than 25 MB, which is the most that can be sent to another computer.";

describe("files for a thread on another computer", () => {
  it("shows how far each file is, says why one was refused, and sends the message only with all files there", async () => {
    const { store, mock, asked } = await openWithOthers((api) => {
      const attachTo = api.attachTo.bind(api);
      api.attachTo = async (machine, files) => {
        if (files.some((file) => "path" in file && file.path === HUGE)) throw new Error(REFUSED);
        return attachTo(machine, files);
      };
    });
    store.selectThread("s3");
    await until(() => store.getState().loaded.s3 === true, "s3 was never loaded");
    const files = () => store.getState().attached.s3 ?? [];
    store.attachPaths("s3", ["C:\\Users\\sam\\Pictures\\plan.png", HUGE, "C:\\Users\\sam\\Documents\\notes.txt"]);
    expect(files().map((entry) => entry.name)).toEqual(["plan.png", "holiday.mkv", "notes.txt"]);
    // None is there yet: the message waits for them.
    expect(uploadsProblem(files(), "Server")).toBe("Wait until the files have arrived on Server.");

    // On its way: part of it is there, and the message cannot go yet.
    await until(
      () => files().some((entry) => entry.upload !== undefined && entry.upload.sent > 0 && entry.upload.there === null),
      "no progress was ever shown",
    );
    const going = files().find((entry) => entry.upload!.sent > 0 && entry.upload!.there === null)!;
    expect(uploadPercent(going.upload!)).toBeGreaterThan(0);
    expect(uploadPercent(going.upload!)).toBeLessThan(100);

    // The refused one says why, on its chip.
    await until(() => files().some((entry) => entry.upload?.why != null), "the file was never refused");
    expect(files().find((entry) => entry.name === "holiday.mkv")!.upload!.why).toBe(REFUSED);
    expect(uploadsProblem(files(), "Server")).toBe("Remove the files that could not be sent first.");
    asked.length = 0;
    expect(await store.send("Here is the plan", files())).toBe(false);
    expect(store.getState().toasts.at(-1)?.text).toBe("Remove the files that could not be sent first.");
    expect(asked.some((entry) => kindOf(entry.req) === "send")).toBe(false);

    // Removed, the others are still on their way: still nothing goes.
    store.removeAttachment("s3", HUGE);
    expect(files().map((entry) => entry.name)).toEqual(["plan.png", "notes.txt"]);
    if (files().some((entry) => entry.upload!.there === null)) {
      expect(await store.send("Here is the plan", files())).toBe(false);
      expect(store.getState().toasts.at(-1)?.text).toBe("Wait until the files have arrived on Server.");
    }

    await until(() => files().every((entry) => entry.upload!.there !== null), "the files never arrived on Server");
    for (const entry of files()) expect(uploadPercent(entry.upload!)).toBe(100);
    expect(uploadsProblem(files(), "Server")).toBeNull();
    const there = files().map((entry) => entry.upload!.there!);
    for (const path of there) expect(path).toMatch(/^\/home\/sam\/\.octet\/attachments\/2026-11\//);
    asked.length = 0;
    expect(await store.send("Here is the plan", files())).toBe(true);
    // The message carries the paths on Server, not those of this computer.
    const sent = asked.filter((entry) => kindOf(entry.req) === "send");
    expect(sent.map((entry) => entry.machine)).toEqual([mock.MOCK_SERVER]);
    expect((sent[0]!.req as Extract<Request, { send: unknown }>).send.attachments).toEqual(there);
  });

  it("sends a pasted picture there, and fetches pictures of the thread through its computer", async () => {
    const seen: { path: string; machine: string | null | undefined }[] = [];
    const { store, mock } = await openWithOthers((api) => {
      const readImage = api.readImage.bind(api);
      api.readImage = (thread, path, machine) => {
        seen.push({ path, machine });
        return readImage(thread, path, machine);
      };
    });
    store.selectThread("s3");
    // A tiny picture, as the clipboard hands it over.
    const data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    await store.attachDataTo("s3", mock.MOCK_SERVER, "pasted.png", data, 70);
    const [pasted] = store.getState().attached.s3 ?? [];
    expect(pasted?.name).toBe("pasted.png");
    expect(pasted?.path).toMatch(/^pasted:\d+\/pasted\.png$/);
    expect(pasted?.upload?.there).toMatch(/^\/home\/sam\/\.octet\/attachments\/2026-11\/.*pasted\.png$/);
    // Its chip shows it at once, without asking for it.
    expect(await store.loadImage(null, pasted!.path)).toBe(`data:image/png;base64,${data}`);
    store.clearAttachments("s3");

    // A picture sent with a message there is fetched from there.
    expect(await store.loadImage("s3", pasted!.upload!.there!)).toBe(`data:image/png;base64,${data}`);
    expect(seen.at(-1)).toEqual({ path: pasted!.upload!.there!, machine: mock.MOCK_SERVER });
  });

  it("attaches nothing while the computer is read from Connect's copy", async () => {
    const { store } = await openWithOthers();
    store.selectThread("l1");
    expect(store.takesFilesIn(store.getState(), "l1")).toBe(false);
    store.attachPaths("l1", ["C:\\Users\\sam\\Pictures\\plan.png"]);
    expect(store.getState().attached.l1 ?? []).toEqual([]);
    expect(store.getState().toasts.at(-1)?.text).toBe("Laptop is off. To send a message here, it has to be on.");
    expect(store.takesFilesIn(store.getState(), "s3")).toBe(true);
  });
});
