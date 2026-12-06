// Updating another computer's programs from Settings → Connect → Computers
// (its engine has `provider_install`, and takes `provider_update` from a
// device that may act there): its installed programs with their versions and
// "Update to …", the same question (naming the computer) and the same panel
// as at the computer itself; a device that may only look gets neither.

import { describe, expect, it, vi } from "vitest";

import { openWithOthers, switches, until } from "./others.fixture";

vi.setConfig({ testTimeout: 30_000 });

/** Server's part of Settings → Connect → Computers, as text (first paint). */
async function serverPrograms(store: typeof import("./store"), server: string): Promise<string> {
  vi.stubGlobal("self", globalThis);
  const React = await import("react");
  const { renderToString } = await import("react-dom/server");
  const { ProgramsThere } = await import("../components/ProgramInstall");
  const machine = store.getState().machines[server]!;
  const programs = (store.getState().info?.providers ?? []).map((program) => ({ id: program.id, name: program.name }));
  return renderToString(React.createElement(ProgramsThere, { machine, programs, acts: true }))
    .replace(/&#x27;/g, "'")
    .replace(/<!-- -->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/\s+/g, " ");
}

describe("another computer's programs", () => {
  it("shows the installed ones' versions with Update, and updates one there after the question", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;
    expect(store.updatesOn(store.getState(), server)).toBe(true);
    await store.loadProgramsThere(server);
    const shown = await serverPrograms(store, server);
    expect(shown).toContain("Claude Code 2.1.320 Update to 2.1.400");
    expect(shown).toContain("Codex Not installed Install");

    // The question names the computer.
    const { updateQuestion } = await import("./providerupdates");
    const version = store.getState().programsThere[server]!.versions.claude!;
    expect(updateQuestion("Claude Code", version, "Server").title).toBe("Update Claude Code on Server?");

    await store.updateProvider("claude", server);
    expect(asked.filter((entry) => typeof entry.req === "object" && "provider_update" in entry.req)).toEqual([
      { req: { provider_update: { provider: "claude" } }, machine: server },
    ]);
    await until(() => store.getState().programsThere[server]?.runs.claude?.end != null, "the update there never ended", 10_000);
    expect(store.getState().programsThere[server]!.runs.claude).toMatchObject({
      lines: expect.arrayContaining(["Updating to 2.1.400…"]),
      end: { ok: true, text: "Updated to 2.1.400." },
    });
    expect(store.getState().programsThere[server]!.versions.claude?.installed).toBe("2.1.400");
    // This computer's own panel and versions are not touched.
    expect(store.getState().providerUpdates.claude).toBeUndefined();
    expect((await serverPrograms(store, server))).toContain("Updated to 2.1.400.");
    store.closeProviderRun("claude", server);
    expect(await serverPrograms(store, server)).not.toContain("Update to");
  });

  it("says a refusal in the panel, as at the computer itself", async () => {
    const { store, mock } = await openWithOthers();
    const server = mock.MOCK_SERVER;
    await store.loadProgramsThere(server);
    await store.updateProvider("claude", server);
    // A second update while the first runs is refused there.
    await store.updateProvider("claude", server);
    expect(store.getState().programsThere[server]!.runs.claude?.end).toEqual({ ok: false, text: "Claude Code is being updated already." });
  });

  it("gives a device that may only look neither versions nor updates", async () => {
    const { store, mock, asked } = await openWithOthers();
    const server = mock.MOCK_SERVER;
    switches().rights("look");
    await until(() => store.getState().connect?.rights === "look", "the rights never changed");
    expect(store.updatesOn(store.getState(), server)).toBe(false);
    await store.updateProvider("claude", server);
    expect(asked.some((entry) => typeof entry.req === "object" && "provider_update" in entry.req)).toBe(false);
    expect(await serverPrograms(store, server)).toBe("");
  });
});
