// Live Helpers / swarm overview pane beside a thread: shows all active and
// finished descendant sub-agents ordered active-first with live status,
// elapsed timer, latest activity snippet, and quick Open / Stop / Force stop controls.

import { useEffect, useMemo, useRef, useState } from "react";

import { modelName } from "../lib/format";
import { buildHelpersOverview, type HelperRow } from "../lib/helperspane";
import { isImeEvent } from "../lib/ime";
import type { Offered } from "../lib/machines";
import { useNarrow } from "../lib/narrow";
import { INPUT_MARK } from "../lib/questions";
import {
  canForceStop,
  catalogOf,
  forceStopThread,
  interrupt,
  machineOf,
  selectThread,
  showHelpersPane,
  useStore,
  watchHelperTranscript,
} from "../lib/store";
import { providerWord } from "../lib/threadlist";
import type { ProviderCatalog, ThreadSnapshot } from "../lib/types";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { ProviderIcon } from "./ProviderIcon";
import { WorkingTimer } from "./Transcript";
import { Button, Icon, IconButton } from "./ui";

/** Maximum number of active helpers auto-subscribed for live activity snippets at once. */
const MAX_WATCHED_ACTIVE = 8;

function HelperStatusPill({ row }: { row: HelperRow }) {
  if (row.offline) {
    return (
      <span className="helpers-status helpers-status-done">
        <Icon name="clock" size={12} />
        <span>Offline</span>
      </span>
    );
  }
  if (row.status === "running") {
    return (
      <span className="helpers-status helpers-status-running">
        <Icon name="working" size={12} className="helpers-status-spin" />
        <span className="live-shine">
          <WorkingTimer startedAt={row.startedAt} verb={row.compacting ? "Compacting" : "Working"} />
        </span>
      </span>
    );
  }
  if (row.status === "waiting_approval") {
    return row.asksQuestion ? (
      <span className="helpers-status helpers-status-input">
        <Icon name="message-circle-question" size={12} />
        <span>{INPUT_MARK}</span>
      </span>
    ) : (
      <span className="helpers-status helpers-status-asks">
        <Icon name="shield-question" size={12} />
        <span>Approval</span>
      </span>
    );
  }
  if (row.status === "error") {
    return (
      <span className="helpers-status helpers-status-failed">
        <Icon name="circle-alert" size={12} />
        <span>Failed</span>
      </span>
    );
  }
  const label = row.lastStop === "interrupted" ? "Stopped" : "Done";
  return (
    <span className="helpers-status helpers-status-done">
      <Icon name={row.lastStop === "interrupted" ? "stop" : "done"} size={12} />
      <span>{row.updatedAgo !== "" ? `${label} · ${row.updatedAgo}` : label}</span>
    </span>
  );
}

function HelperCard({
  row,
  catalog,
  isLoaded,
  canControl,
}: {
  row: HelperRow;
  catalog: readonly ProviderCatalog[];
  isLoaded: boolean;
  canControl: boolean;
}) {
  const forceStoppable = useStore((state) => canForceStop(state, row.id));
  const helperMachineId = useStore((state) => state.home[row.id] ?? null);
  const helperCatalog = useStore((state) => catalogOf(state, helperMachineId));
  const effectiveCatalog = helperCatalog.length > 0 ? helperCatalog : catalog;
  const isActive = !row.offline && (row.status === "running" || row.status === "waiting_approval");
  const catalogEntryName = effectiveCatalog.find((entry) => entry.provider === row.provider)?.name ?? null;
  const providerTitle = providerWord(row.provider, catalogEntryName);
  const shortModel = row.provider !== "" ? modelName(effectiveCatalog, { provider: row.provider, model: row.model }) : "";

  const cardClasses = [
    "helpers-card",
    !row.offline && row.status === "waiting_approval" ? "helpers-card-asks" : "",
    !row.offline && row.status === "running" ? "helpers-card-running" : "",
    !row.offline && row.status === "error" ? "helpers-card-failed" : "",
    row.depth > 1 ? "helpers-card-nested" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const openHelper = () => {
    showHelpersPane(false);
    selectThread(row.id);
  };

  return (
    <article className={cardClasses} data-helper-id={row.id}>
      <div className="helpers-card-head">
        <span className="helpers-role-badge" title={`Role: ${row.role}`}>
          {row.role}
        </span>
        {row.depth > 1 && (
          <span className="helpers-depth-badge" title={`Nested sub-agent (depth ${row.depth})`}>
            nested
          </span>
        )}
        <HelperStatusPill row={row} />
      </div>

      <h3 className="helpers-card-title" title={row.title}>
        {row.title}
      </h3>

      <div className="helpers-card-meta">
        {row.provider !== "" && (
          <span className="helpers-model-group" title={`${providerTitle} · ${shortModel}`}>
            <ProviderIcon provider={row.provider} name={catalogEntryName} size={13} title={providerTitle} />
            <span className="helpers-model">{shortModel}</span>
          </span>
        )}
        {row.machineName !== null && <span className="thread-machine">{row.machineName}</span>}
        {row.readOnly && <span className="helpers-tag">Read-only</span>}
        {row.branch !== null && (
          <span className="helpers-branch mono" title={`Branch: ${row.branch}`}>
            <Icon name="branch" size={11} />
            <span className="helpers-branch-name">{row.branch}</span>
          </span>
        )}
      </div>

      <div className="helpers-card-activity-row">
        {row.latestActivity !== null ? (
          <p className={`helpers-activity${row.offline ? " helpers-activity-muted" : ""}`} title={row.latestActivity}>
            {row.latestActivity}
          </p>
        ) : (
          <p className="helpers-activity helpers-activity-muted">
            {isLoaded ? (isActive ? "Starting…" : "No activity yet") : isActive ? "Watching live…" : "Open to inspect"}
          </p>
        )}
        {row.stepCount > 0 && (
          <span className="helpers-steps">{row.stepCount === 1 ? "1 step" : `${row.stepCount} steps`}</span>
        )}
      </div>

      {!row.offline && (
        <div className="helpers-card-actions">
          <Button size="small" kind="quiet" onClick={openHelper}>
            Open
          </Button>
          {isActive && canControl && (
            <>
              <Button
                size="small"
                kind="quiet"
                title="Stop this sub-agent"
                onClick={() => interrupt(row.id)}
              >
                Stop
              </Button>
              {forceStoppable && (
                <Button
                  size="small"
                  kind="danger"
                  title="Force stop immediately without waiting"
                  onClick={() => forceStopThread(row.id)}
                >
                  Force stop
                </Button>
              )}
            </>
          )}
        </div>
      )}
    </article>
  );
}

export function HelpersPane({
  thread,
  offered = { here: true, change: true, send: true },
  onClose,
}: {
  thread: ThreadSnapshot;
  offered?: Offered;
  onClose: () => void;
}) {
  const parentId = thread.meta.id;
  const threads = useStore((state) => state.threads);
  const transcripts = useStore((state) => state.transcripts);
  const loaded = useStore((state) => state.loaded);
  const home = useStore((state) => state.home);
  const machines = useStore((state) => state.machines);
  const machine = useStore((state) => machineOf(state, parentId));
  const catalog = useStore((state) => catalogOf(state, machine?.id ?? null));
  const narrow = useNarrow();
  const ownFrame = useWindowFrame().own;
  const paneRef = useRef<HTMLElement>(null);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    paneRef.current?.focus();
  }, [parentId]);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (isImeEvent(event) || event.key !== "Escape") return;
      if (document.querySelector(".popover, .dialog-backdrop") !== null) return;
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const machineNames = useMemo(() => {
    const parentHome = home[parentId];
    let names: Record<string, string> | undefined;
    for (const [id, where] of Object.entries(home)) {
      if (where === parentHome) continue;
      const label = machines[where]?.name;
      if (label) {
        names ??= {};
        names[id] = label;
      }
    }
    return names;
  }, [home, machines, parentId]);

  const overview = useMemo(
    () => buildHelpersOverview(threads, transcripts, parentId, now, machineNames),
    [threads, transcripts, parentId, now, machineNames],
  );

  // Quietly subscribe to active online helpers (capped) so live activity lines populate without manual opening.
  const activeIdsKey = useMemo(
    () =>
      overview.rows
        .filter((row) => !row.offline && (row.status === "running" || row.status === "waiting_approval"))
        .slice(0, MAX_WATCHED_ACTIVE)
        .map((row) => row.id)
        .join(","),
    [overview.rows],
  );

  useEffect(() => {
    if (activeIdsKey === "") return;
    for (const id of activeIdsKey.split(",")) {
      watchHelperTranscript(id);
    }
  }, [activeIdsKey]);

  const canControl = offered.change && !thread.meta.archived;

  return (
    <aside
      ref={paneRef}
      className="helpers-pane"
      aria-label="Helpers and swarm overview"
      tabIndex={-1}
    >
      <header className="helpers-pane-head" {...dragRegion(ownFrame && narrow)}>
        {narrow && (
          <IconButton
            icon="left"
            size={20}
            label="Back to the thread"
            className="back-button"
            onClick={onClose}
          />
        )}
        <div className="helpers-pane-title-wrap">
          <h2 className="helpers-pane-title">Helpers</h2>
          {overview.counts.total > 0 && (
            <span className="helpers-pane-summary" aria-live="polite">
              {overview.summaryLine}
            </span>
          )}
        </div>
        <IconButton
          icon="x"
          size={14}
          label="Close helpers overview"
          className="helpers-pane-close"
          onClick={onClose}
        />
      </header>

      <div className="helpers-pane-body">
        {overview.rows.length === 0 ? (
          <p className="helpers-pane-empty">
            No sub-agents in this thread yet. Ask the AI to delegate or run <code>/swarm</code>.
          </p>
        ) : (
          <div className="helpers-list" role="list" aria-label="Sub-agents in this thread">
            {overview.rows.map((row) => (
              <div key={row.id} role="listitem">
                <HelperCard
                  row={row}
                  catalog={catalog}
                  isLoaded={loaded[row.id] === true}
                  canControl={canControl}
                />
              </div>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
