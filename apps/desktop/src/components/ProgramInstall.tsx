// A program that is not installed on a computer, and its Install (capability
// `provider_install`): the quiet "Not installed" in the place of its version,
// the Install button in the place of its Sign in (or the maker's page), the
// one question before it runs (also when a sign-in finds the program
// missing), and the panel that shows what an install (or an update) printed.
// Settings → Accounts uses it for the computer the page shows; Settings →
// Connect for another computer of the person's Connect, with that computer's
// versions and their updates too. What is worked out without a screen is
// lib/providerinstall.ts and lib/providerupdates.ts.

import { useEffect, useMemo, useRef, useState } from "react";

import {
  afterYes,
  fetchingWords,
  HOW_TO_INSTALL,
  INSTALL,
  installQuestion,
  installRow,
  logLabel,
  missingForSignIn,
  missingWords,
  NOT_INSTALLED,
  offersStop,
  offersTryAgain,
  programsThereRows,
  runningWords,
  STOP,
  TRY_AGAIN,
  type InstallRow,
} from "../lib/providerinstall";
import { updatable, updateLabel, updateQuestion, versionLine } from "../lib/providerupdates";
import {
  askInstall,
  closeInstallAsk,
  closeProviderRun,
  computerName,
  installProvider,
  installsOn,
  loadProgramsThere,
  openLink,
  programOn,
  runOn,
  stopProviderInstall,
  updateProvider,
  updatesOn,
  useStore,
} from "../lib/store";
import type { MachineState } from "../lib/machines";
import type { ProviderInstallWay, ProviderVersion } from "../lib/types";
import { Button, Dialog, Icon, IconButton, Spinner } from "./ui";

/** What a program's row shows about installing it on a computer (`machine`: another of Connect; `null`: the one the page shows first). */
export function useInstallRow(provider: string, machine: string | null): InstallRow {
  const version = useStore((state) => (installsOn(state, machine) ? programOn(state, machine, provider) : undefined));
  const run = useStore((state) => runOn(state, machine, provider));
  return installRow(version, run);
}

/** In the place of the version line: a quiet "Not installed", and for a program Octet does not install, its maker's page. */
export function NotInstalled({ row }: { row: InstallRow }) {
  if (row.kind === "none") return null;
  return (
    <>
      <span className="provider-missing">{NOT_INSTALLED}</span>
      {row.kind === "page" && row.page !== "" && (
        <button type="button" className="link provider-page" onClick={() => void openLink(row.page)}>
          {HOW_TO_INSTALL}
        </button>
      )}
    </>
  );
}

/** What the one question says: the maker's command, where it comes from, where it lands, what else it changes. */
export function InstallAsk({ provider, name, way, computer }: { provider: string; name: string; way: ProviderInstallWay; computer: string | null }) {
  const question = installQuestion(provider, name, way, computer);
  return (
    <>
      <code className="update-command">{question.command}</code>
      <p className="install-fact">{question.from}</p>
      <p className="install-fact">{question.lands}</p>
      {question.changes !== null && <p className="install-fact">{question.changes}</p>}
    </>
  );
}

/** The Install button (in the place of Sign in): it puts the one question on screen. */
export function InstallButton({
  provider,
  name,
  machine,
  row,
}: {
  provider: string;
  name: string;
  machine: string | null;
  row: Extract<InstallRow, { kind: "install" }>;
}) {
  return (
    <Button
      size="small"
      icon={row.running ? undefined : "download"}
      disabled={row.running}
      aria-label={`${INSTALL} ${name}`}
      onClick={() => askInstall(provider, machine)}
    >
      {row.running && <Spinner size={12} />}
      {row.running ? "Installing…" : INSTALL}
    </Button>
  );
}

/** A program's name as the page shows it (its id when the engine gave no name). */
function useProgramName(provider: string): string {
  return useStore(
    (state) =>
      state.info?.providers.find((entry) => entry.id === provider)?.name ??
      state.catalog.find((entry) => entry.provider === provider)?.name ??
      provider,
  );
}

/**
 * The one question before an install, wherever it was asked from (Install,
 * Try again, or a sign-in that found the program missing). After the yes it
 * waits, with Stop, while the engine fetches and checks the maker's
 * installer; a refusal is said here, quietly, with Try again. For a program
 * Octet does not install it shows the maker's page instead.
 */
export function InstallDialog() {
  const asked = useStore((state) => state.installAsk);
  if (asked === null) return null;
  return <InstallQuestionOn key={`${asked.provider}@${asked.machine ?? ""}`} provider={asked.provider} machine={asked.machine} signIn={asked.signIn} />;
}

function InstallQuestionOn({ provider, machine, signIn }: { provider: string; machine: string | null; signIn: boolean }) {
  const name = useProgramName(provider);
  const version = useStore((state) => programOn(state, machine, provider));
  const computer = useStore((state) => computerName(state, machine));
  const canInstall = useStore((state) => installsOn(state, machine));
  const [phase, setPhase] = useState<{ at: "asking" } | { at: "fetching"; stopping: boolean } | { at: "refused"; said: string }>({ at: "asking" });
  const stopping = useRef(false);
  // The program as it was when the question came (the panel takes over once it runs).
  const row = useMemo(() => missingForSignIn(version), [version]);
  const [shown] = useState(row);
  const missing = shown ?? row;
  useEffect(() => {
    // Nothing to install (it is there after all): there is no question.
    if (missing === null) closeInstallAsk();
  }, [missing]);
  if (missing === null) return null;
  const lead = signIn ? missingWords(name, computer, missing) : null;

  if (missing.kind === "page") {
    const words = missingWords(name, computer, missing);
    return (
      <Dialog
        title={words.title ?? name}
        onClose={closeInstallAsk}
        actions={
          <>
            <Button onClick={closeInstallAsk}>Close</Button>
            {missing.page !== "" && (
              <Button kind="primary" onClick={() => void openLink(missing.page)}>
                {HOW_TO_INSTALL}
              </Button>
            )}
          </>
        }
      >
        <p>{words.lead}</p>
      </Dialog>
    );
  }

  const question = installQuestion(provider, name, missing.way, computer);
  const yes = async () => {
    stopping.current = false;
    setPhase({ at: "fetching", stopping: false });
    const refusal = await installProvider(provider, machine);
    const next = afterYes(refusal, stopping.current);
    if (next.close) closeInstallAsk();
    else if (next.said !== null) setPhase({ at: "refused", said: next.said });
  };
  const stop = () => {
    stopping.current = true;
    setPhase({ at: "fetching", stopping: true });
    void stopProviderInstall(provider, machine);
  };
  const fetching = phase.at === "fetching";
  return (
    <Dialog
      title={question.title}
      // While the installer is fetched the question stays (Stop ends it); else closing is Cancel.
      onClose={fetching ? () => undefined : closeInstallAsk}
      actions={
        fetching ? (
          <>
            <span className="dialog-status" role="status">
              <Spinner size={12} /> {phase.stopping ? "Stopping…" : fetchingWords(provider, name, missing.way)}
            </span>
            <Button onClick={stop} disabled={phase.stopping}>
              {STOP}
            </Button>
          </>
        ) : (
          <>
            <Button onClick={closeInstallAsk}>{phase.at === "refused" ? "Close" : "Cancel"}</Button>
            {canInstall && (
              <Button kind="primary" onClick={() => void yes()}>
                {phase.at === "refused" ? TRY_AGAIN : INSTALL}
              </Button>
            )}
          </>
        )
      }
    >
      {lead !== null && <p className="install-lead">{lead.lead}</p>}
      <InstallAsk provider={provider} name={name} way={missing.way} computer={computer} />
      {!canInstall && <p className="install-fact">This device may only look at {computer ?? "this computer"}: install it there, or from a device that may change things.</p>}
      {phase.at === "refused" && (
        <p className="install-refused" role="status">
          {phase.said}
        </p>
      )}
    </Dialog>
  );
}

/** What an update or an install printed, under the program's name, ending with how it ended (Stop while an install runs, Try again after one that failed). */
export function RunPanel({ provider, name, machine }: { provider: string; name: string; machine: string | null }) {
  const run = useStore((state) => runOn(state, machine, provider));
  if (run === undefined) return null;
  const failed = run.end !== null && !run.end.ok;
  return (
    <div className={`update-panel${failed ? " update-panel-failed" : ""}`}>
      {run.lines.length > 0 && (
        <pre className="update-output" role="log" aria-label={logLabel(run.kind, name)}>
          {run.lines.join("\n")}
        </pre>
      )}
      <div className="update-end">
        {run.end === null ? (
          <Spinner size={14} />
        ) : (
          <Icon name={run.end.ok ? "check" : "circle-alert"} size={14} className={run.end.ok ? "update-ok" : "update-failed"} />
        )}
        <p role="status">{run.end === null ? runningWords(run.kind, name) : run.end.text}</p>
        {offersStop(run) && (
          <Button size="small" className="button-xs" onClick={() => void stopProviderInstall(provider, machine)}>
            {STOP}
          </Button>
        )}
        {offersTryAgain(run) && (
          <Button size="small" className="button-xs" icon="refresh-cw" onClick={() => askInstall(provider, machine)}>
            {TRY_AGAIN}
          </Button>
        )}
        {run.end !== null && <IconButton icon="x" size={14} label="Close" onClick={() => closeProviderRun(provider, machine)} />}
      </div>
    </div>
  );
}

/** What the one question before an update says: the command, and that idle threads are put to rest first. */
export function UpdateAsk({ name, version, computer = null }: { name: string; version: ProviderVersion; computer?: string | null }) {
  const question = updateQuestion(name, version, computer);
  return (
    <>
      <p>This runs:</p>
      <code className="update-command">{version.update?.command ?? ""}</code>
      {question.rest !== null && <p className="update-rest">{question.rest}</p>}
    </>
  );
}

/**
 * A program's version beside its name (T3 Code's muted code), followed by the
 * button that updates it (after one question) when a newer one is out.
 * `machine`: another computer of Connect (`computer` its name, which the
 * question gives); `null`: the one at hand.
 */
export function VersionAndUpdate({
  provider,
  name,
  machine,
  computer,
  version,
}: {
  provider: string;
  name: string;
  machine: string | null;
  computer: string | null;
  version: ProviderVersion | undefined;
}) {
  const run = useStore((state) => runOn(state, machine, provider));
  const updates = useStore((state) => updatesOn(state, machine));
  const [asking, setAsking] = useState(false);
  const line = versionLine(name, version);
  if (version === undefined || line === null) return null;
  const running = version.busy === true || (run !== undefined && run.end === null);
  const why = version.in_use ?? null;
  const question = updateQuestion(name, version, computer);
  return (
    <>
      <code className="provider-version" title={line}>
        {version.installed}
      </code>
      {updates && updatable(version) && (
        <span className="provider-update" title={why ?? undefined}>
          <Button
            size="small"
            className="button-xs"
            icon={running ? undefined : "download"}
            disabled={running || why !== null}
            aria-label={why === null ? (computer === null ? undefined : `${updateLabel(version)} on ${computer}`) : `${updateLabel(version)}. ${why}`}
            onClick={() => setAsking(true)}
          >
            {running && <Spinner size={12} />}
            {running ? "Updating…" : updateLabel(version)}
          </Button>
        </span>
      )}
      {asking && (
        <Dialog
          title={question.title}
          onClose={() => setAsking(false)}
          actions={
            <>
              <Button onClick={() => setAsking(false)}>Cancel</Button>
              <Button
                kind="primary"
                onClick={() => {
                  setAsking(false);
                  void updateProvider(provider, machine);
                }}
              >
                Update
              </Button>
            </>
          }
        >
          <UpdateAsk name={name} version={version} computer={computer} />
        </Dialog>
      )}
    </>
  );
}

/** One of another computer's programs: its name, then its version and Update, or "Not installed" and Install; and its panel. */
function ProgramThere({ provider, name, machine }: { provider: string; name: string; machine: MachineState }) {
  const version = useStore((state) => programOn(state, machine.id, provider));
  const run = useStore((state) => runOn(state, machine.id, provider));
  const row = installRow(version, run);
  return (
    <li className="program-there">
      <div className="program-there-head">
        <span className="elsewhere-what">{name}</span>
        {row.kind === "none" ? (
          <VersionAndUpdate provider={provider} name={name} machine={machine.id} computer={machine.name} version={version} />
        ) : (
          <NotInstalled row={row} />
        )}
        <span className="program-there-button">{row.kind === "install" && <InstallButton provider={provider} name={name} machine={machine.id} row={row} />}</span>
      </div>
      <RunPanel provider={provider} name={name} machine={machine.id} />
    </li>
  );
}

/**
 * Another computer's AI programs (capability `provider_install` there): the
 * installed ones with their version and Update when a newer one is out, and
 * the ones Octet can install there with Install. `acts`: this device may
 * change things there (a device that may only look is shown nothing of it).
 */
export function ProgramsThere({ machine, programs, acts }: { machine: MachineState; programs: readonly { id: string; name: string }[]; acts: boolean }) {
  const installs = useStore((state) => acts && installsOn(state, machine.id));
  const versions = useStore((state) => state.programsThere[machine.id]?.versions);
  const runs = useStore((state) => state.programsThere[machine.id]?.runs);
  useEffect(() => {
    if (installs) void loadProgramsThere(machine.id);
  }, [installs, machine.id]);
  const rows = useMemo(() => (versions === undefined ? [] : programsThereRows(programs, versions, runs ?? {})), [programs, versions, runs]);
  if (!installs || rows.length === 0) return null;
  return (
    <ul className="elsewhere-list programs-there" aria-label={`AI programs on ${machine.name}`}>
      {rows.map((program) => (
        <ProgramThere key={program.id} provider={program.id} name={program.name} machine={machine} />
      ))}
    </ul>
  );
}
