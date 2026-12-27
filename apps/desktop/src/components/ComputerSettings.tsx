// Settings → Computer Use: opt-in desktop control toggles (strictly per-machine,
// never synced across Connect), default isolation mode, extra excluded apps,
// platform readiness & permissions diagnostics, and sandboxed desktop launcher.

import { useEffect, useId, useState } from "react";

import {
  COMPUTER_MODES,
  formatExcludedApps,
  parseExcludedApps,
  PERMANENT_EXCLUSIONS_SUMMARY,
  SANDBOX_BACKENDS,
  type SandboxBackendId,
} from "../lib/computer";
import { COMPUTER } from "../lib/settingstexts";
import {
  changeSettings,
  computerStatusOf,
  controlComputerSandbox,
  loadComputerStatus,
  openSettings,
  useStore,
} from "../lib/store";
import type { ComputerMode } from "../lib/types";
import { Row, RowText, SettingBox, SubHead } from "./SettingRow";
import { SectionTitle } from "./SettingsSearch";
import { Button, Icon, Spinner, Switch } from "./ui";

const EMPTY_EXCLUDED: readonly string[] = [];

function formatOsName(os: string): string {
  switch (os.toLowerCase()) {
    case "windows":
      return "Windows";
    case "macos":
    case "darwin":
      return "macOS";
    case "linux":
      return "Linux";
    default:
      return os;
  }
}

function sandboxBackendLabel(id: string | null | undefined): string {
  if (!id) return "Sandbox";
  return SANDBOX_BACKENDS.find((entry) => entry.id === id)?.label ?? id;
}

function isSandboxBackendId(value: string | null | undefined): value is SandboxBackendId {
  return SANDBOX_BACKENDS.some((entry) => entry.id === value);
}

export function ComputerSettings() {
  const settings = useStore((state) => state.settings);
  const status = useStore((state) => computerStatusOf(state, null));

  const excludedId = useId();
  const sandboxSelectId = useId();

  const savedExcluded = formatExcludedApps(settings?.computer_excluded_apps ?? EMPTY_EXCLUDED);
  const [draftExcluded, setDraftExcluded] = useState(savedExcluded);
  const [pickedBackend, setPickedBackend] = useState<SandboxBackendId | null>(null);
  const [readOnlyProject, setReadOnlyProject] = useState(true);
  const [allowNetwork, setAllowNetwork] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [sandboxBusy, setSandboxBusy] = useState(false);

  useEffect(() => {
    void loadComputerStatus(null);
  }, []);

  useEffect(() => {
    setDraftExcluded(savedExcluded);
  }, [savedExcluded]);

  if (settings === null) {
    return (
      <p className="starting">
        <Spinner /> Loading…
      </p>
    );
  }

  const currentMode: ComputerMode = settings.computer_use_mode ?? "scoped";
  const selectedMode = COMPUTER_MODES.find((entry) => entry.id === currentMode) ?? COMPUTER_MODES[0]!;
  const excludedDirty = formatExcludedApps(parseExcludedApps(draftExcluded)) !== savedExcluded;

  const saveExcluded = () => {
    const parsed = parseExcludedApps(draftExcluded);
    const normalized = formatExcludedApps(parsed);
    setDraftExcluded(normalized);
    if (normalized !== savedExcluded) {
      changeSettings({ computer_excluded_apps: parsed });
    }
  };

  const detectedBackends = status?.sandbox_backends ?? EMPTY_EXCLUDED;
  const defaultBackend: SandboxBackendId = isSandboxBackendId(status?.sandbox_backend)
    ? status.sandbox_backend
    : (SANDBOX_BACKENDS.find((entry) => detectedBackends.includes(entry.id))?.id ?? "virtual_desktop");
  const selectedBackend = pickedBackend ?? defaultBackend;
  const selectedBackendInfo =
    SANDBOX_BACKENDS.find((entry) => entry.id === selectedBackend) ?? SANDBOX_BACKENDS[0]!;

  const awakeOn = settings.keep_awake === true;
  const awakeAcOnly = settings.keep_awake_on_ac_only === true;
  const awakeSummary = awakeOn
    ? awakeAcOnly
      ? "On (while plugged in)"
      : "On — keeps screen awake during Computer Use"
    : "Off — PC or screen may sleep";

  const refreshStatus = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await loadComputerStatus(null);
    } finally {
      setRefreshing(false);
    }
  };

  const startSandbox = async () => {
    if (sandboxBusy) return;
    setSandboxBusy(true);
    try {
      await controlComputerSandbox(
        {
          action: "start",
          backend: selectedBackend,
          read_only_project: readOnlyProject,
          network: allowNetwork,
        },
        null,
      );
    } finally {
      setSandboxBusy(false);
    }
  };

  const stopSandbox = async () => {
    if (sandboxBusy) return;
    setSandboxBusy(true);
    try {
      await controlComputerSandbox({ action: "stop" }, null);
    } finally {
      setSandboxBusy(false);
    }
  };

  return (
    <section>
      <SectionTitle tab="computer" />
      <div className="card">
        <Row text={COMPUTER.enabled}>
          <Switch
            checked={Boolean(settings.computer_use)}
            onChange={(computer_use) => {
              changeSettings({ computer_use });
              void loadComputerStatus(null);
            }}
            label={COMPUTER.enabled.title}
          />
        </Row>

        <div className="computer-exclusions-note" role="note">
          <Icon name="shield" size={14} className="computer-exclusions-icon" />
          <div className="computer-exclusions-copy">
            <p>{PERMANENT_EXCLUSIONS_SUMMARY}</p>
            <p className="computer-local-note">
              Computer Use settings stay on this computer only and are never synced across Octet Connect.
            </p>
          </div>
        </div>

        <Row text={COMPUTER.mode} about={selectedMode.description}>
          <select
            className="select"
            aria-label={COMPUTER.mode.title}
            value={currentMode}
            onChange={(event) => {
              changeSettings({ computer_use_mode: event.target.value as ComputerMode });
              void loadComputerStatus(null);
            }}
          >
            {COMPUTER_MODES.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.label}
              </option>
            ))}
          </select>
        </Row>

        <Row text={COMPUTER.remote}>
          <Switch
            checked={Boolean(settings.computer_use_remote)}
            onChange={(computer_use_remote) => {
              changeSettings({ computer_use_remote });
              void loadComputerStatus(null);
            }}
            label={COMPUTER.remote.title}
          />
        </Row>

        <SettingBox text={COMPUTER.excludedApps} className="setting-tall">
          <RowText text={COMPUTER.excludedApps} htmlFor={excludedId} />
          <textarea
            id={excludedId}
            className="text-area computer-excluded-input"
            rows={4}
            spellCheck={false}
            placeholder="One app name per line (e.g. Signal, Keepass)"
            value={draftExcluded}
            onChange={(event) => setDraftExcluded(event.target.value)}
            onBlur={saveExcluded}
          />
          {excludedDirty && (
            <div className="computer-excluded-actions">
              <Button kind="primary" size="small" onClick={saveExcluded}>
                Save excluded apps
              </Button>
            </div>
          )}
        </SettingBox>
      </div>

      <SubHead text={COMPUTER.readiness} />
      <div className="card computer-readiness-card">
        {status === null ? (
          <p className="starting">
            <Spinner /> Checking platform readiness…
          </p>
        ) : (
          <div className="computer-readiness-grid">
            <div className="computer-readiness-item">
              <span className="computer-card-label">Operating system</span>
              <span className="computer-status-badge computer-status-muted">
                <Icon name="monitor" size={13} />
                <span>{formatOsName(status.os)}</span>
              </span>
            </div>
            <div className="computer-readiness-item">
              <span className="computer-card-label">Accessibility</span>
              <span
                className={`computer-status-badge ${status.accessibility_ready ? "computer-status-ok" : "computer-status-warn"}`}
              >
                <Icon name={status.accessibility_ready ? "check" : "alert"} size={13} />
                <span>{status.accessibility_ready ? "Ready" : "Not ready"}</span>
              </span>
            </div>
            <div className="computer-readiness-item">
              <span className="computer-card-label">Screen capture</span>
              <span
                className={`computer-status-badge ${status.screen_capture_ready ? "computer-status-ok" : "computer-status-warn"}`}
              >
                <Icon name={status.screen_capture_ready ? "check" : "alert"} size={13} />
                <span>{status.screen_capture_ready ? "Ready" : "Not ready"}</span>
              </span>
            </div>
            <div className="computer-readiness-item">
              <span className="computer-card-label">Input</span>
              <span
                className={`computer-status-badge ${status.input_ready ? "computer-status-ok" : "computer-status-warn"}`}
              >
                <Icon name={status.input_ready ? "check" : "alert"} size={13} />
                <span>{status.input_ready ? "Ready" : "Not ready"}</span>
              </span>
            </div>
            <div className="computer-readiness-item">
              <span className="computer-card-label">Virtual desktop</span>
              <span
                className={`computer-status-badge ${status.virtual_desktop_ready ? "computer-status-ok" : "computer-status-muted"}`}
              >
                <Icon name={status.virtual_desktop_ready ? "check" : "info"} size={13} />
                <span>{status.virtual_desktop_ready ? "Ready" : "Unavailable"}</span>
              </span>
            </div>
          </div>
        )}

        <div className="computer-readiness-item computer-readiness-item-wide">
          <span className="computer-card-label">Stay awake (PC &amp; display)</span>
          <div className="computer-readiness-row">
            <span className={`computer-status-badge ${awakeOn ? "computer-status-ok" : "computer-status-warn"}`}>
              <Icon name={awakeOn ? "check" : "alert"} size={13} />
              <span>{awakeSummary}</span>
            </span>
            <Button size="small" kind="quiet" onClick={() => openSettings("general")}>
              Change in General
            </Button>
          </div>
        </div>

        {status !== null && status.missing_tools.length > 0 && (
          <div className="computer-readiness-alert" role="status">
            <Icon name="alert" size={14} />
            <span>Missing platform tools: {status.missing_tools.join(", ")}</span>
          </div>
        )}

        {status !== null && status.permissions_hint && (
          <p className="computer-readiness-hint">
            <Icon name="info" size={14} />
            <span>{status.permissions_hint}</span>
          </p>
        )}

        {status !== null && (status.active_thread || status.active_app) && (
          <div className="computer-readiness-lock" role="status">
            <Icon name="working" size={13} />
            <span>
              Active control lock:
              {status.active_app ? ` ${status.active_app}` : ""}
              {status.active_thread ? ` (thread ${status.active_thread})` : ""}
            </span>
          </div>
        )}

        <div className="computer-readiness-foot">
          <Button size="small" icon="refresh" disabled={refreshing} onClick={() => void refreshStatus()}>
            Refresh status
          </Button>
        </div>
      </div>

      <SubHead text={COMPUTER.sandbox} />
      <div className="card computer-sandbox-card">
        <div className="computer-sandbox-field">
          <label className="computer-card-label" htmlFor={sandboxSelectId}>
            Sandbox backend
          </label>
          <select
            id={sandboxSelectId}
            className="select computer-sandbox-select"
            value={selectedBackend}
            onChange={(event) => setPickedBackend(event.target.value as SandboxBackendId)}
          >
            {SANDBOX_BACKENDS.map((entry) => {
              const available = detectedBackends.includes(entry.id);
              return (
                <option key={entry.id} value={entry.id}>
                  {entry.label} ({available ? "Available" : "Not detected"})
                </option>
              );
            })}
          </select>
          <p className="computer-sandbox-desc">{selectedBackendInfo.description}</p>
        </div>

        <div className="computer-sandbox-options">
          <label className="computer-check">
            <input
              type="checkbox"
              checked={readOnlyProject}
              onChange={(event) => setReadOnlyProject(event.target.checked)}
            />
            <span>Mount project read-only</span>
          </label>
          <label className="computer-check">
            <input
              type="checkbox"
              checked={allowNetwork}
              onChange={(event) => setAllowNetwork(event.target.checked)}
            />
            <span>Allow sandbox network access</span>
          </label>
        </div>

        <div className="computer-sandbox-status" role="status">
          <span
            className={`computer-status-badge ${status?.sandbox_active ? "computer-status-ok" : "computer-status-muted"}`}
          >
            <Icon name={status?.sandbox_active ? "check" : "monitor"} size={13} />
            <span>
              {status?.sandbox_active
                ? `Active: ${sandboxBackendLabel(status.sandbox_backend)}${status.sandbox_display ? ` (${status.sandbox_display})` : ""}`
                : "Sandbox stopped"}
            </span>
          </span>
          {status?.sandbox_note && <p className="computer-sandbox-note">{status.sandbox_note}</p>}
        </div>

        <div className="computer-sandbox-actions">
          <Button
            kind="primary"
            size="small"
            icon="play"
            disabled={sandboxBusy}
            onClick={() => void startSandbox()}
          >
            Start sandbox
          </Button>
          <Button
            kind="danger"
            size="small"
            icon="stop"
            disabled={sandboxBusy || !status?.sandbox_active}
            onClick={() => void stopSandbox()}
          >
            Stop sandbox
          </Button>
        </div>
      </div>
    </section>
  );
}
