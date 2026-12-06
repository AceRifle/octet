// The pretend engine's installs of a program that is not installed
// (capability `provider_install`), for the development page and the tests:
// the same on this computer and on the sample "Server". The engine answers an
// install once it has fetched and checked the maker's installer (here after
// `PRETEND_FETCH_MS`); it then prints a few lines over a few seconds and ends
// well. `failNext` makes the next one end as one that did not work,
// `fetchFailsNext` makes its fetch fail (a refusal); a stop ends it at once,
// also while it is fetched. Server's programs are updated here too. What it
// tells comes as `provider_update` and `provider_version`, as the engine tells
// it. Its sentences are the engine's as built (i1-notes.md).

import type { Notification, ProviderVersion } from "./types";

/** What a program installs as, in the pretend engine. */
const INSTALLED_AS: Record<string, string> = { claude: "2.1.400", codex: "0.172.0", antigravity: "1.5.17" };

/** Programs that update themselves: the engine reads their version once, for the end of the install, and keeps none. */
const SELF_UPDATING = new Set(["antigravity"]);

/** The maker's lines, as the engine would give them, per kind of computer. */
export function installWay(provider: string, windows: boolean): ProviderVersion["install"] {
  if (provider === "claude") {
    return windows
      ? { command: "irm https://claude.ai/install.ps1 | iex", from: "https://claude.ai/install.ps1", lands: "%USERPROFILE%\\.local\\bin" }
      : { command: "curl -fsSL https://claude.ai/install.sh | bash", from: "https://claude.ai/install.sh", lands: "~/.local/bin" };
  }
  if (provider === "codex") {
    return windows
      ? {
          command: 'powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"',
          from: "https://chatgpt.com/codex/install.ps1",
          lands: "%LOCALAPPDATA%\\Programs\\OpenAI\\Codex\\bin",
          changes: "It adds that folder to your user Path.",
        }
      : {
          command: "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
          from: "https://chatgpt.com/codex/install.sh",
          lands: "~/.local/bin",
          changes: "It adds ~/.local/bin to PATH in your shell's profile (~/.bashrc, ~/.zshrc or ~/.profile) when it is not there yet.",
        };
  }
  if (provider === "antigravity") {
    return windows
      ? {
          command: "irm https://antigravity.google/cli/install.ps1 | iex",
          from: "https://antigravity.google/cli/install.ps1",
          lands: "%LOCALAPPDATA%\\agy\\bin",
          changes: "It adds that folder to PATH in your shell's profile, and removes or updates old agy and antigravity aliases there.",
        }
      : {
          command: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
          from: "https://antigravity.google/cli/install.sh",
          lands: "~/.local/bin",
          changes: "It adds ~/.local/bin to PATH in your shell's profile, and removes or updates old agy and antigravity aliases there.",
        };
  }
  return null;
}

/** A program as an engine without `provider_install` lists it: one that is not installed is left out. */
export function listedWithout(versions: readonly ProviderVersion[]): ProviderVersion[] {
  return versions.filter((version) => !((version.installed ?? null) === null && ((version.install ?? null) !== null || (version.page ?? null) !== null)));
}

const NAMES: Record<string, string> = { claude: "Claude Code", codex: "Codex", antigravity: "Antigravity", cursor: "Cursor", kimi: "Kimi Code" };

/** The lines each maker's installer prints, in the pretend engine (Google's are its script's own). */
function installLines(provider: string, lands: string): string[] {
  if (provider === "claude") return ["Setting up Claude Code...", "Downloading the native build...", "Checking its checksum...", `Claude Code ${INSTALLED_AS.claude} installed in ${lands}`];
  if (provider === "antigravity") {
    return ["✓ Platform detected: linux_amd64", `✓ Latest available version: ${INSTALLED_AS.antigravity}`, "✓ Download complete and checksum verified.", "⠋ Configuring shell environment..."];
  }
  return ["Downloading Codex...", "Checking codex-package_SHA256SUMS...", "Unpacking into ~/.codex/packages/standalone", `Linking ${lands}/codex`];
}

/** How long the pretend engine takes to fetch and check an installer before it answers (the real one: up to a minute). */
export const PRETEND_FETCH_MS = 700;

/** One computer's pretend installer (and, for Server, its updates). */
export function pretendInstaller(programs: Map<string, ProviderVersion>, tell: (...notes: Notification[]) => void) {
  let failNext = false;
  let fetchFailsNext = false;
  const running = new Map<string, { timers: ReturnType<typeof setTimeout>[] }>();
  /** Installs whose installer is still being fetched: a stop ends them with the engine's refusal. */
  const fetching = new Map<string, () => void>();
  const nameOf = (provider: string) => NAMES[provider] ?? provider;

  const start = (provider: string, known: ProviderVersion, fails: boolean) => {
    const name = nameOf(provider);
    const all = installLines(provider, known.install?.lands ?? "");
    // One that does not work stops before its last line.
    const said = fails ? all.slice(0, -1) : all;
    const timers = said.map((line, at) => setTimeout(() => tell({ provider_update: { provider, lines: [line] } }), 600 * (at + 1)));
    timers.push(
      setTimeout(() => {
        running.delete(provider);
        known.busy = false;
        if (fails) {
          tell(
            { provider_update: { provider, lines: ["error: the download was cut off"], end: { ok: false, version: null, text: "The install did not work (it ended with code 1). What it printed is above." } } },
            { provider_version: { ...known } },
          );
          return;
        }
        const version = INSTALLED_AS[provider] ?? "1.0.0";
        known.install = null;
        if (!SELF_UPDATING.has(provider)) {
          known.installed = version;
          known.newest = version;
          known.update = { command: `${provider} update`, kind: "native" };
        }
        tell({ provider_update: { provider, lines: [], end: { ok: true, version, text: `Installed ${name} ${version}.` } } }, { provider_version: { ...known } });
      }, 600 * (said.length + 1)),
    );
    running.set(provider, { timers });
  };

  /** Answered once the installer is fetched and checked and runs, as the engine answers; a refusal with its one sentence. */
  const install = async (provider: string): Promise<"ok"> => {
    const known = programs.get(provider);
    const name = nameOf(provider);
    if (known === undefined) throw new Error(`Octet does not know a subscription called \`${provider}\`.`);
    if ((known.installed ?? null) !== null) throw new Error(`${name} is installed already.`);
    if ((known.install ?? null) === null) throw new Error(`Octet does not install ${name} itself. Install it from ${known.page ?? "its maker's page"}`);
    if (known.busy === true || running.has(provider) || fetching.has(provider)) throw new Error(`${name} is being installed already.`);
    const fails = failNext;
    failNext = false;
    const fetchFails = fetchFailsNext;
    fetchFailsNext = false;
    known.busy = true;
    tell({ provider_version: { ...known } });
    const stopped = await new Promise<boolean>((resolve) => {
      const timer = setTimeout(() => {
        fetching.delete(provider);
        resolve(false);
      }, PRETEND_FETCH_MS);
      fetching.set(provider, () => {
        clearTimeout(timer);
        fetching.delete(provider);
        resolve(true);
      });
    });
    if (stopped || fetchFails) {
      known.busy = false;
      tell({ provider_version: { ...known } });
      throw new Error(stopped ? "The install was stopped." : `Octet could not fetch ${name}'s installer from ${known.install?.from ?? ""}: it did not answer.`);
    }
    start(provider, known, fails);
    return "ok";
  };

  // Stopping twice is stopping once: answered ok also when nothing of it runs.
  const cancel = (provider: string): "ok" => {
    const whileFetched = fetching.get(provider);
    if (whileFetched !== undefined) {
      whileFetched();
      return "ok";
    }
    const run = running.get(provider);
    const known = programs.get(provider);
    if (run === undefined || known === undefined) return "ok";
    for (const timer of run.timers) clearTimeout(timer);
    running.delete(provider);
    known.busy = false;
    tell(
      { provider_update: { provider, lines: [], end: { ok: false, version: null, text: "The install was stopped, with everything it started." } } },
      { provider_version: { ...known } },
    );
    return "ok";
  };

  /** An update of an installed program (Server's: `provider_update` from a device that may act), as the engine reports one. */
  const update = (provider: string): "ok" => {
    const known = programs.get(provider);
    const name = nameOf(provider);
    if (known === undefined || (known.installed ?? null) === null) throw new Error("Octet has not found that program on this computer.");
    if (known.busy === true || running.has(provider)) throw new Error(`${name} is being updated already.`);
    if ((known.update ?? null) === null) throw new Error("Octet knows no way to update it as it is installed here. Update it the way you installed it.");
    const fails = failNext;
    failNext = false;
    known.busy = true;
    tell({ provider_version: { ...known } });
    const said = ["Checking for updates…", `Current version: ${known.installed ?? ""}`, `Updating to ${known.newest ?? ""}…`, "Installed."];
    const timers = said.map((line, at) => setTimeout(() => tell({ provider_update: { provider, lines: [line] } }), 500 * (at + 1)));
    timers.push(
      setTimeout(() => {
        running.delete(provider);
        known.busy = false;
        if (!fails) known.installed = known.newest ?? known.installed;
        const end = fails
          ? { ok: false, version: known.installed, text: "The update did not work (it ended with code 1). What it printed is above." }
          : { ok: true, version: known.installed, text: `Updated to ${known.installed ?? ""}.` };
        tell({ provider_update: { provider, lines: [], end } }, { provider_version: { ...known } });
      }, 500 * (said.length + 1)),
    );
    running.set(provider, { timers });
    return "ok";
  };

  return {
    install,
    cancel,
    update,
    failNext: (fails: boolean) => {
      failNext = fails;
    },
    fetchFailsNext: (fails: boolean) => {
      fetchFailsNext = fails;
    },
  };
}
