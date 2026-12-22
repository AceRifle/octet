import { describe, expect, it } from "vitest";

import { hasExtraTroubleDetail, troubleCardFor } from "./troubles";

describe("troubleCardFor", () => {
  it("recognises Google capacity exhaustion (clean and raw)", () => {
    const clean = troubleCardFor(
      "Google is out of capacity for this model right now. Try again shortly or pick another model.",
      "overloaded",
    );
    expect(clean).toEqual({
      title: "Google is out of capacity",
      body: "Google's servers are temporarily full for this model.",
      hint: "Wait a moment and try again, or switch to another model.",
      tone: "capacity",
    });
    expect(
      hasExtraTroubleDetail(
        "Google is out of capacity for this model right now. Try again shortly or pick another model.",
      ),
    ).toBe(false);

    const raw = troubleCardFor("Error 429: MODEL_CAPACITY_EXHAUSTED — no capacity available (retry in 30s)", "backend");
    expect(raw?.tone).toBe("capacity");
    expect(raw?.title).toBe("Google is out of capacity");
    expect(hasExtraTroubleDetail("Error 429: MODEL_CAPACITY_EXHAUSTED — no capacity available (retry in 30s)")).toBe(
      true,
    );
  });

  it("recognises Google paused or suspended accounts (clean and raw)", () => {
    const clean = troubleCardFor(
      "Google paused this Antigravity account. Check your Google account status before trying again.",
      "other",
    );
    expect(clean).toEqual({
      title: "Google paused this account",
      body: "Google restricted or paused this Antigravity account.",
      hint: "Check your Google account status or switch to another provider.",
      tone: "paused",
    });
    expect(
      hasExtraTroubleDetail(
        "Google paused this Antigravity account. Check your Google account status before trying again.",
      ),
    ).toBe(false);

    const raw = troubleCardFor("PERMISSION_DENIED: Your account has been suspended for violation of terms.", "backend");
    expect(raw?.tone).toBe("paused");
    expect(raw?.title).toBe("Google paused this account");
    expect(hasExtraTroubleDetail("PERMISSION_DENIED: Your account has been suspended for violation of terms.")).toBe(
      true,
    );
  });

  it("recognises missing Antigravity subscription (clean and raw)", () => {
    const clean = troubleCardFor("This Google account does not have an active Antigravity subscription.", "other");
    expect(clean).toEqual({
      title: "Antigravity subscription needed",
      body: "This Google account does not have an active Antigravity plan.",
      hint: "Check your Google plan or sign in with another account.",
      tone: "subscription",
    });
    expect(hasExtraTroubleDetail("This Google account does not have an active Antigravity subscription.")).toBe(false);

    const raw = troubleCardFor("SUBSCRIPTION_REQUIRED: Account is not eligible for Antigravity.", "backend");
    expect(raw?.tone).toBe("subscription");
    expect(raw?.title).toBe("Antigravity subscription needed");
  });

  it("returns null for ordinary errors and personal quota limits", () => {
    expect(troubleCardFor("You have reached your Antigravity limit for now.", "limit")).toBeNull();
    expect(troubleCardFor("Individual quota reached. Resets in 24m.", "limit")).toBeNull();
    expect(troubleCardFor("Sign in to Antigravity first.", "auth")).toBeNull();
    expect(troubleCardFor("The AI declined to answer this.", "other")).toBeNull();
    expect(troubleCardFor("Connection reset by peer", "offline")).toBeNull();
    expect(troubleCardFor("The service is busy right now.", "overloaded")).toBeNull();
    expect(troubleCardFor("the model fell over", "backend")).toBeNull();
  });
});
