// "Continue on…": a conversation read from Connect's copy (its computer is
// off or closed), or one of a computer that is on, continued as a new
// thread on another computer, in a folder there.

import { useMemo, useState } from "react";

import { carriedOf, destinations, EARLIEST_LEFT_OUT, NOTHING_TO_CONTINUE, type Destination } from "../lib/adopt";
import { folderName, shortPath } from "../lib/format";
import { askForFolder, continueOn, getState, standInFolders, standInName, standInOf, useStore } from "../lib/store";
import { EMPTY } from "../lib/transcript";
import { FolderBrowser } from "./Pickers";
import { Button, Choice, Dialog, Spinner } from "./ui";

/** Where the conversation of `thread` can be continued from here; empty when nowhere. */
export function useDestinations(thread: string): Destination[] {
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const from = useStore((state) => state.home[thread] ?? null);
  const capabilities = useStore((state) => state.capabilities);
  const standIn = useStore(standInName);
  return useMemo(
    () =>
      // Only where Octet can take a conversation in (as `can` says it).
      destinations(
        connect,
        machines,
        from,
        (machine) =>
          machine === null ? (capabilities ?? []).includes("adopt") : machines[machine]?.capabilities.includes("adopt") === true,
        standIn,
      ),
    [connect, machines, from, capabilities, standIn],
  );
}

export function ContinueDialog({ thread, onClose }: { thread: string; onClose: () => void }) {
  const choices = useDestinations(thread);
  const title = useStore((state) => state.threads[thread]?.meta.title ?? "");
  const transcript = useStore((state) => state.transcripts[thread]);
  const loaded = useStore((state) => state.loaded[thread] === true);
  const machines = useStore((state) => state.machines);
  const drafted = useStore((state) => state.draft.project);
  const home = useStore((state) => state.info?.home ?? null);
  // What goes along, from the conversation as it is on screen.
  const carried = useMemo(() => carriedOf((transcript ?? EMPTY).items), [transcript]);
  /** The computer chosen: its id, `null` for this one, `undefined` while none is. */
  const [chosen, setChosen] = useState<string | null | undefined>(choices.length === 1 ? choices[0]!.machine : undefined);
  const [folder, setFolder] = useState<string | null>(null);
  const [browsing, setBrowsing] = useState(false);
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // On a phone the computer that stands in lists its folders itself, as the others do.
  const standIn = useStore(standInOf);
  const there =
    chosen === undefined
      ? undefined
      : chosen === null
        ? standIn !== null
          ? (standInFolders(getState()) ?? undefined)
          : undefined
        : machines[chosen];
  const where = choices.find((entry) => entry.machine === chosen);

  const pick = (machine: string | null) => {
    setChosen(machine);
    setProblem(null);
    // The folder used there last is offered first.
    setFolder(machine === null ? drafted : (machines[machine]?.draft.project ?? null));
    setBrowsing(
      machine !== null ? (machines[machine]?.draft.project ?? null) === null : standIn !== null && drafted === null,
    );
  };
  const chooseHere = async () => {
    const picked = await askForFolder();
    if (picked !== null) setFolder(picked);
  };
  const go = async () => {
    if (chosen === undefined || folder === null || sending) return;
    setSending(true);
    setProblem(null);
    const failed = await continueOn(thread, chosen, folder);
    setSending(false);
    if (failed === null) onClose();
    else setProblem(failed);
  };

  const empty = loaded && carried.messages.length === 0;
  return (
    <Dialog
      wide
      title="Continue this conversation on…"
      onClose={() => !sending && onClose()}
      actions={
        <>
          <Button kind="quiet" disabled={sending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            kind="primary"
            disabled={chosen === undefined || folder === null || sending || !loaded || empty}
            onClick={() => void go()}
          >
            {sending ? "Continuing…" : where !== undefined ? `Continue on ${where.name}` : "Continue"}
          </Button>
        </>
      }
    >
      <p>
        A new thread is started there with what you and the AI said in “{title}”. The steps the AI took (commands, file
        changes) stay behind, and so do attached files.
      </p>
      {!loaded ? (
        <p className="starting">
          <Spinner size={12} /> Loading the conversation…
        </p>
      ) : empty ? (
        <p className="dialog-problem">{NOTHING_TO_CONTINUE}</p>
      ) : carried.cut ? (
        <p className="continue-note" role="note">
          {EARLIEST_LEFT_OUT}
        </p>
      ) : null}
      {choices.length === 0 ? (
        <p className="dialog-problem">
          None of your computers can take it right now: they have to be on, and this device has to be allowed to do
          everything there.
        </p>
      ) : (
        <>
          <p className="field-label">Which computer</p>
          <div className="panel-list continue-where">
            {choices.map((entry) => (
              <Choice
                key={entry.machine ?? "here"}
                title={entry.name}
                detail={entry.detail}
                selected={entry.machine === chosen}
                onClick={() => pick(entry.machine)}
              />
            ))}
          </div>
        </>
      )}
      {chosen !== undefined && (
        <>
          <p className="field-label">Which folder there</p>
          {there !== undefined && browsing ? (
            <div className="continue-folders">
              <FolderBrowser
                machine={there}
                start={folder}
                onUse={(path) => setFolder(path)}
                onClose={() => setBrowsing(false)}
              />
            </div>
          ) : (
            <div className="continue-folder">
              <span className="continue-folder-name" title={folder ?? undefined}>
                {folder === null ? "No folder chosen yet" : there !== undefined ? folder : shortPath(folder, home)}
              </span>
              <Button
                size="small"
                onClick={() => (there !== undefined ? setBrowsing(true) : void chooseHere())}
                aria-label={folder === null ? "Choose a folder" : `Choose another folder than ${folderName(folder)}`}
              >
                {folder === null ? "Choose…" : "Change…"}
              </Button>
            </div>
          )}
        </>
      )}
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
    </Dialog>
  );
}
