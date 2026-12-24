// Automations: work Octet starts by itself on a schedule. The list, the
// editor, and the switch that lets them run without the window open.

import { useEffect, useId, useState, type FormEvent } from "react";

import {
  automationForm,
  automationOf,
  automationProblem,
  DAYS,
  nextRunWords,
  scheduleWords,
  toDateTimeLocal,
  toggleDay,
  type AutomationForm,
  type ScheduleForm,
} from "../lib/automations";
import { ago, PERMISSIONS, permissionLabel, shortPath, targetLabel } from "../lib/format";
import {
  canAutomationExtras,
  changeSettings,
  closeAutomations,
  getState,
  loadAutomations,
  projectNameOf,
  removeAutomation,
  runAutomation,
  saveAutomation,
  selectThread,
  setAutomationEnabled,
  useSay,
  useStore,
} from "../lib/store";
import { useKeyHints, useNarrow } from "../lib/narrow";
import { sayHere } from "../lib/words";
import type { Automation } from "../lib/types";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { BackButton } from "./Back";
import { IsolationPicker, ModelPicker, PermissionPicker, ProjectPicker } from "./Pickers";
import { Button, Dialog, Icon, IconButton, Spinner, Switch } from "./ui";

const ASK_NOTE =
  "It will wait for your answer when it wants to change something. Choose Full auto for work that must finish by itself.";
const AUTO_COPY = "Its own copy when the project is in git";

// ───────────────────────── the editor ─────────────────────────

const DEFAULT_EFFORTS = ["low", "medium", "high", "xhigh"];

function ScheduleFields({
  schedule,
  canOnce,
  disabled,
  onChange,
}: {
  schedule: ScheduleForm;
  canOnce: boolean;
  disabled: boolean;
  onChange: (schedule: ScheduleForm) => void;
}) {
  const id = useId();
  const selectOnce = () =>
    onChange({
      ...schedule,
      kind: "once",
      at: schedule.at !== "" ? schedule.at : toDateTimeLocal(new Date(Date.now() + 3_600_000).toISOString()),
    });
  return (
    <fieldset className="field schedule" disabled={disabled}>
      <legend className="field-label">When it runs</legend>
      <div className="schedule-row">
        <label className="check">
          <input
            type="radio"
            name={`${id}-kind`}
            checked={schedule.kind === "every"}
            onChange={() => onChange({ ...schedule, kind: "every" })}
          />
          Every
        </label>
        <input
          className="text-input schedule-amount"
          type="number"
          min={1}
          step={1}
          inputMode="numeric"
          value={schedule.amount}
          aria-label="How often"
          onClick={() => schedule.kind !== "every" && onChange({ ...schedule, kind: "every" })}
          onChange={(event) => onChange({ ...schedule, kind: "every", amount: event.target.value })}
        />
        <select
          className="select"
          value={schedule.unit}
          aria-label="Minutes or hours"
          onChange={(event) =>
            onChange({ ...schedule, kind: "every", unit: event.target.value === "hours" ? "hours" : "minutes" })
          }
        >
          <option value="minutes">minutes</option>
          <option value="hours">hours</option>
        </select>
      </div>
      <div className="schedule-row">
        <label className="check">
          <input
            type="radio"
            name={`${id}-kind`}
            checked={schedule.kind === "daily"}
            onChange={() => onChange({ ...schedule, kind: "daily" })}
          />
          At
        </label>
        <input
          className="text-input schedule-time"
          type="time"
          value={schedule.time}
          aria-label="Time of day"
          onClick={() => schedule.kind !== "daily" && onChange({ ...schedule, kind: "daily" })}
          onChange={(event) => onChange({ ...schedule, kind: "daily", time: event.target.value })}
        />
        <span className="schedule-on">on</span>
        <span className="day-chips" role="group" aria-label="Days of the week">
          {DAYS.map((entry) => {
            const on = schedule.days.includes(entry.day);
            return (
              <button
                key={entry.day}
                type="button"
                className={`day-chip ${on ? "day-chip-on" : ""}`}
                aria-pressed={on}
                aria-label={entry.long}
                onClick={() => onChange({ ...schedule, kind: "daily", days: toggleDay(schedule.days, entry.day) })}
              >
                {entry.short}
              </button>
            );
          })}
        </span>
      </div>
      {canOnce && (
        <div className="schedule-row">
          <label className="check">
            <input
              type="radio"
              name={`${id}-kind`}
              checked={schedule.kind === "once"}
              onChange={selectOnce}
            />
            Once
          </label>
          <input
            className="text-input schedule-datetime"
            type="datetime-local"
            value={schedule.at}
            aria-label="Date and time"
            onClick={() => schedule.kind !== "once" && selectOnce()}
            onChange={(event) => onChange({ ...schedule, kind: "once", at: event.target.value })}
          />
        </div>
      )}
      <p className="field-note">
        {schedule.kind === "once"
          ? sayHere("Runs once at this date and time, then switches itself off. The time is this computer's time.")
          : schedule.kind === "daily"
            ? schedule.days.length === 0
              ? sayHere("No day selected: it runs every day. The time is this computer's time.")
              : sayHere("It runs on the selected days. The time is this computer's time.")
            : "At least every 5 minutes. A run is skipped while the one before it is still working."}
      </p>
    </fieldset>
  );
}

function Editor({ original, onClose }: { original: Automation | null; onClose: () => void }) {
  const canExtras = useStore(canAutomationExtras);
  const catalog = useStore((state) => state.catalog);
  const [form, setForm] = useState<AutomationForm>(() => {
    const { draft } = getState();
    return automationForm(original, { project: draft.project, target: draft.target, profile: draft.profile });
  });
  const modelEfforts =
    form.profile === null && form.target !== null
      ? (catalog
          .find((entry) => entry.provider === form.target?.provider)
          ?.models.find((entry) => entry.id === form.target?.model)?.efforts ?? DEFAULT_EFFORTS)
      : DEFAULT_EFFORTS;
  const effortOptions =
    form.effort !== "" && !modelEfforts.includes(form.effort) ? [...modelEfforts, form.effort] : modelEfforts;
  const [saving, setSaving] = useState(false);
  /** Why the engine did not take it. */
  const [problem, setProblem] = useState<string | null>(null);
  /** Whether "Save" was pressed: what is missing is only said from then on. */
  const [tried, setTried] = useState(false);
  const id = useId();

  const missing = automationProblem(form);
  const said = problem ?? (tried ? missing : null);
  const change = (patch: Partial<AutomationForm>) => {
    setForm({ ...form, ...patch });
    setProblem(null);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (saving) return;
    setTried(true);
    setProblem(null);
    if (missing !== null) return;
    setSaving(true);
    const failure = await saveAutomation(automationOf(form, original));
    setSaving(false);
    // What was filled in stays, so it can be put right.
    if (failure !== null) setProblem(failure);
    else onClose();
  };

  return (
    <Dialog
      wide
      title={original === null ? "New automation" : `Edit “${original.name}”`}
      onClose={() => !saving && onClose()}
      actions={
        <>
          {saving && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> Saving…
            </span>
          )}
          <Button disabled={saving} onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" form={id} disabled={saving}>
            Save
          </Button>
        </>
      }
    >
      <form id={id} className="automation-form" onSubmit={(event) => void submit(event)} noValidate>
        <label className="field">
          <span className="field-label">Name</span>
          <input
            className="text-input"
            value={form.name}
            readOnly={saving}
            autoFocus
            autoComplete="off"
            spellCheck={false}
            placeholder="Morning summary"
            onChange={(event) => change({ name: event.target.value })}
          />
        </label>
        <label className="field">
          <span className="field-label">What to do</span>
          <textarea
            className="text-area"
            rows={4}
            value={form.prompt}
            readOnly={saving}
            placeholder="Look at yesterday's commits and write a short summary of what changed."
            onChange={(event) => change({ prompt: event.target.value })}
          />
          <span className="field-note">
            {form.reuseThread
              ? "This is sent in the same thread each time, starting a fresh conversation before each run. You can start with /name to use a skill or one of your commands."
              : "This is sent as the first message of a new thread each time. You can start with /name to use a skill or one of your commands."}
          </span>
        </label>
        <div className="field">
          <span className="field-label">Where and how it works</span>
          <div className="pills automation-pills">
            <ProjectPicker value={form.project} onChoose={(project) => change({ project })} />
            <ModelPicker
              target={form.target}
              profile={form.profile}
              emptyLabel="The default model"
              onTarget={(target) => change({ target, profile: null })}
              onProfile={(profile) => change({ profile, target: null })}
            />
            {canExtras && (
              <select
                className="select"
                aria-label="Effort"
                disabled={saving}
                value={form.effort}
                onChange={(event) => change({ effort: event.target.value })}
              >
                <option value="">Default effort</option>
                {effortOptions.map((level) => (
                  <option key={level} value={level}>
                    Effort: {level}
                  </option>
                ))}
              </select>
            )}
            <PermissionPicker mode={form.permission} onChoose={(permission) => change({ permission })} />
            <IsolationPicker
              isolation={form.isolation}
              autoAbout={AUTO_COPY}
              onChoose={(isolation) => change({ isolation })}
            />
          </div>
          {canExtras && (
            <>
              <label className="check">
                <input
                  type="checkbox"
                  checked={form.reuseThread}
                  disabled={saving}
                  onChange={(event) => change({ reuseThread: event.target.checked })}
                />
                Reuse the same thread (start fresh each run)
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={form.quietIfUnchanged}
                  disabled={saving}
                  onChange={(event) => change({ quietIfUnchanged: event.target.checked })}
                />
                Stay quiet when nothing needs action
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={form.singlePin}
                  disabled={saving}
                  onChange={(event) => change({ singlePin: event.target.checked })}
                />
                Keep only latest run pinned
              </label>
              {form.profile === null && form.target !== null && (
                <label className="check">
                  <input
                    type="checkbox"
                    checked={form.followModel}
                    disabled={saving}
                    onChange={(event) => change({ followModel: event.target.checked })}
                  />
                  Auto-upgrade to newest model in family
                </label>
              )}
            </>
          )}
          <span className="field-note">
            {form.permission === "ask"
              ? ASK_NOTE
              : form.permission === "full_auto"
                ? "No questions asked: it finishes by itself."
                : `${PERMISSIONS.find((entry) => entry.mode === form.permission)?.about ?? ""}. It waits for your answer when it asks.`}
            {form.isolation === "auto" && " It works in its own copy when the project is in git, so your folder is untouched until you merge."}
          </span>
        </div>
        {canExtras && (
          <label className="field">
            <span className="field-label">Gate command (optional)</span>
            <input
              className="text-input"
              value={form.gateCommand}
              readOnly={saving}
              autoComplete="off"
              spellCheck={false}
              placeholder="git status --porcelain | grep -q ."
              onChange={(event) => change({ gateCommand: event.target.value })}
            />
            <span className="field-note">
              Runs first; if it exits non-zero, this scheduled run is skipped without using AI tokens.
            </span>
          </label>
        )}
        <ScheduleFields
          schedule={form.schedule}
          canOnce={canExtras}
          disabled={saving}
          onChange={(schedule) => change({ schedule })}
        />
        {said !== null && (
          <p className="dialog-problem" role="alert">
            {said}
          </p>
        )}
      </form>
    </Dialog>
  );
}

// ───────────────────────── the list ─────────────────────────

function AutomationCard({
  automation,
  now,
  onEdit,
  onRemove,
}: {
  automation: Automation;
  now: number;
  onEdit: () => void;
  onRemove: () => void;
}) {
  const catalog = useStore((state) => state.catalog);
  const home = useStore((state) => state.info?.home ?? null);
  const projectName = useStore((state) => projectNameOf(state, automation.project_dir, null));
  const lastThread = useStore((state) =>
    typeof automation.last_thread === "string" ? state.threads[automation.last_thread] : undefined,
  );
  const [starting, setStarting] = useState(false);
  const next = nextRunWords(automation.next_run, now);
  const gateSkippedAt =
    typeof automation.last_gate_skipped_at === "string" && automation.last_gate_skipped_at !== ""
      ? Date.parse(automation.last_gate_skipped_at)
      : Number.NaN;
  const lastRunAt =
    typeof automation.last_run === "string" && automation.last_run !== "" ? Date.parse(automation.last_run) : Number.NaN;
  const showGateSkipped =
    !Number.isNaN(gateSkippedAt) && (Number.isNaN(lastRunAt) || gateSkippedAt > lastRunAt);
  const model =
    typeof automation.profile === "string" && automation.profile !== ""
      ? `Profile ${automation.profile}`
      : automation.target
        ? targetLabel(catalog, automation.target)
        : "The default model";

  const run = async () => {
    if (starting) return;
    setStarting(true);
    await runAutomation(automation.id);
    setStarting(false);
  };

  return (
    <li className={`card automation ${automation.enabled ? "" : "automation-off"}`}>
      <div className="automation-main">
        <p className="automation-name">
          {automation.name}
          {!automation.enabled && <span className="tag">switched off</span>}
        </p>
        <p className="automation-when">{scheduleWords(automation.schedule)}</p>
        <p className="automation-facts">
          <span title={shortPath(automation.project_dir, home)}>{projectName}</span>
          <span>{model}</span>
          {typeof automation.effort === "string" && automation.effort !== "" && <span>Effort: {automation.effort}</span>}
          <span>{permissionLabel(automation.permission ?? "ask")}</span>
          {automation.reuse_thread === true && <span>Same thread</span>}
        </p>
        {typeof automation.last_error === "string" && automation.last_error !== "" && (
          <p className="field-note" role="status">
            {automation.last_error}
          </p>
        )}
        {showGateSkipped && (
          <p className="field-note" role="status">
            Skipped by gate · {ago(automation.last_gate_skipped_at!, now)}
          </p>
        )}
        <p className="automation-runs">
          <span>{automation.enabled ? `Next run: ${next ?? "not planned yet"}` : "No next run while it is switched off"}</span>
          <span>
            {automation.last_run ? `Last run: ${ago(automation.last_run, now)}` : "Has not run yet"}
            {lastThread !== undefined && (
              <>
                {" — "}
                <button type="button" className="link" onClick={() => selectThread(lastThread.meta.id)}>
                  open its thread
                </button>
              </>
            )}
          </span>
        </p>
        <div className="automation-actions">
          <Button size="small" icon="play" disabled={starting} onClick={() => void run()}>
            Run now
          </Button>
          <Button size="small" icon="pencil" onClick={onEdit}>
            Edit
          </Button>
          <Button size="small" icon="trash" onClick={onRemove}>
            Remove
          </Button>
        </div>
      </div>
      <Switch
        label={`${automation.name}: run on its schedule`}
        checked={automation.enabled}
        onChange={(enabled) => setAutomationEnabled(automation.id, enabled)}
      />
    </li>
  );
}

function RemoveDialog({ automation, onClose }: { automation: Automation; onClose: () => void }) {
  const [removing, setRemoving] = useState(false);
  const remove = async () => {
    if (removing) return;
    setRemoving(true);
    const removed = await removeAutomation(automation.id);
    setRemoving(false);
    if (removed) onClose();
  };
  return (
    <Dialog
      title={`Remove “${automation.name}”?`}
      onClose={() => !removing && onClose()}
      actions={
        <>
          <Button disabled={removing} onClick={onClose}>
            Cancel
          </Button>
          <Button kind="danger" disabled={removing} onClick={() => void remove()}>
            Remove
          </Button>
        </>
      }
    >
      <p>It will not run again. The threads it started stay where they are.</p>
    </Dialog>
  );
}

export function AutomationsView() {
  const automations = useStore((state) => state.automations);
  const problem = useStore((state) => state.automationsProblem);
  const settings = useStore((state) => state.settings);
  const say = useSay();
  /** The id being edited; "" for a new one; `null` for none. */
  const [editing, setEditing] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  // "in 12 min" moves on by itself.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 20_000);
    return () => clearInterval(timer);
  }, []);

  const narrow = useNarrow();
  const hints = useKeyHints();
  const ownFrame = useWindowFrame().own;
  const edited = editing === null || editing === "" ? null : (automations?.find((entry) => entry.id === editing) ?? null);
  const removed = removing === null ? null : (automations?.find((entry) => entry.id === removing) ?? null);

  return (
    <div className="settings">
      <header className="settings-head" {...dragRegion(ownFrame)}>
        {narrow && <BackButton label="Close automations" />}
        <h1>Automations</h1>
        <IconButton
          icon="x"
          label={hints ? "Close automations (Esc)" : "Close automations"}
          className="settings-close"
          onClick={closeAutomations}
        />
      </header>
      <div className="settings-page automations-page">
        <section>
          <p className="settings-lead">
            Work that Octet starts by itself, on a schedule. Each run is a new thread you can look at afterwards.
          </p>
          {automations === null ? (
            problem !== null ? (
              <div className="card automations-problem" role="alert">
                <Icon name="info" size={16} />
                <p>{problem}</p>
                <Button size="small" onClick={() => void loadAutomations()}>
                  Try again
                </Button>
              </div>
            ) : (
              <p className="starting">
                <Spinner /> Loading…
              </p>
            )
          ) : (
            <>
              {automations.length === 0 ? (
                <div className="card automations-empty">
                  <p className="setting-title">Nothing is scheduled yet</p>
                  <p className="setting-about">
                    For example: every weekday at 9, look at yesterday's commits and write a summary. The result waits
                    in the thread list, marked as something to look at.
                  </p>
                </div>
              ) : (
                <ul className="automation-list">
                  {automations.map((automation) => (
                    <AutomationCard
                      key={automation.id}
                      automation={automation}
                      now={now}
                      onEdit={() => setEditing(automation.id)}
                      onRemove={() => setRemoving(automation.id)}
                    />
                  ))}
                </ul>
              )}
              <Button icon="plus" onClick={() => setEditing("")}>
                New automation
              </Button>
              {settings !== null && (
                <div className="card automations-start">
                  <div className="setting">
                    <div className="setting-text">
                      <p className="setting-title">
                        {say("Start Octet when I sign in to this computer, so automations run without opening it")}
                      </p>
                      <p className="setting-about">
                        Otherwise they run only while Octet is open; one missed run is caught up when you start it.
                      </p>
                    </div>
                    <div className="setting-control">
                      <Switch
                        label={say("Start Octet when I sign in to this computer")}
                        checked={settings.start_with_computer === true}
                        onChange={(start_with_computer) => changeSettings({ start_with_computer })}
                      />
                    </div>
                  </div>
                </div>
              )}
            </>
          )}
        </section>
      </div>
      {editing !== null && (editing === "" || edited !== null) && (
        <Editor key={editing} original={edited} onClose={() => setEditing(null)} />
      )}
      {removed !== null && <RemoveDialog automation={removed} onClose={() => setRemoving(null)} />}
    </div>
  );
}
