import { beforeEach, describe, expect, it } from "vitest";
import { clearSendId, resetSendIds, sendIdFor } from "./sendid";

describe("sendIdFor", () => {
  beforeEach(() => {
    resetSendIds();
  });

  it("keeps the same request_id across failed retries of the same draft", () => {
    const first = sendIdFor("t1", "send", "hello world", ["/tmp/a.png"]);
    const retry = sendIdFor("t1", "send", "hello world", ["/tmp/a.png"]);
    expect(retry).toBe(first);
    expect(first.length).toBeGreaterThan(0);
    expect(first.length).toBeLessThanOrEqual(64);
  });

  it("mints a new request_id when text or attachments are edited", () => {
    const first = sendIdFor("t1", "send", "hello world", ["/tmp/a.png"]);
    const editedText = sendIdFor("t1", "send", "hello world!", ["/tmp/a.png"]);
    expect(editedText).not.toBe(first);

    const editedFiles = sendIdFor("t1", "send", "hello world!", ["/tmp/a.png", "/tmp/b.png"]);
    expect(editedFiles).not.toBe(editedText);
  });

  it("clears the stored request_id after a successful send or explicit clear", () => {
    const first = sendIdFor("t1", "send", "hello world", []);
    clearSendId("t1", "send");
    const next = sendIdFor("t1", "send", "hello world", []);
    expect(next).not.toBe(first);
  });

  it("keeps send and steer ids separate per thread and clears both when kind is omitted", () => {
    const sendId = sendIdFor("t1", "send", "same text", []);
    const steerId = sendIdFor("t1", "steer", "same text", []);
    expect(steerId).not.toBe(sendId);

    clearSendId("t1");
    expect(sendIdFor("t1", "send", "same text", [])).not.toBe(sendId);
    expect(sendIdFor("t1", "steer", "same text", [])).not.toBe(steerId);
  });
});
