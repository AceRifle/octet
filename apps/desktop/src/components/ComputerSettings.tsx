// Settings → Computer Use: opt-in direct whole-screen desktop control (strictly
// per-machine, never synced across Connect), extra excluded apps, and platform
// readiness & permissions diagnostics.

import { useEffect, useId, useState } from "react";

import { formatExcludedApps, parseExcludedApps, PERMANENT_EXCLUSIONS_SUMMARY } from "../lib/computer";
import { COMPUTER } from "../lib/settingstexts";
import {
  changeSettings,
  computerStatusOf,
  loadComputerStatus,
  openSettings,
  useStore,
} from "../lib/store";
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

export function ComputerSettings() {
  const settings = useStore((state) => state.settings);
  const status = useStore((state) => computerStatusOf(state, null));

  const excludedId = useId();

  const savedExcluded = formatExcludedApps(settings?.computer_excluded_apps ?? EMPTY_EXCLUDED);
  const [draftExcluded, setDraftExcluded] = useState(savedExcluded);
  const [refreshing, setRefreshing] = useState(false);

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

  const excludedDirty = formatExcludedApps(parseExcludedApps(draftExcluded)) !== savedExcluded;

  const saveExcluded = () => {
    const parsed = parseExcludedApps(draftExcluded);
    const normalized = formatExcludedApps(parsed);
    setDraftExcluded(normalized);
    if (normalized !== savedExcluded) {
      changeSettings({ computer_excluded_apps: parsed });
    }
  };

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
              {status.active_app ? ` ${status.active_app}` : " whole screen"}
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
    </section>
  );
}
