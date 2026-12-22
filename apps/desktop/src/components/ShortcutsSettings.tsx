// Settings -> Shortcuts: customize, unassign, or reset desktop keyboard shortcuts.

import { useEffect, useState } from "react";

import {
  comboFromEvent,
  findConflict,
  formatShortcut,
  getShortcut,
  hasCustomShortcuts,
  isShortcutCustomized,
  resetAllShortcuts,
  resetShortcut,
  setShortcut,
  SHORTCUT_DEFS,
  useShortcutsVersion,
  type ShortcutId,
} from "../lib/shortcuts";
import { SHORTCUTS } from "../lib/settingstexts";
import { Row } from "./SettingRow";
import { SectionTitle } from "./SettingsSearch";
import { Button } from "./ui";

interface ConflictPrompt {
  forId: ShortcutId;
  combo: string;
  otherId: ShortcutId;
}

export function ShortcutsSettings() {
  useShortcutsVersion();
  const [recording, setRecording] = useState<ShortcutId | null>(null);
  const [conflict, setConflict] = useState<ConflictPrompt | null>(null);

  useEffect(() => {
    if (recording === null) return;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") {
        setRecording(null);
        setConflict(null);
        return;
      }
      const combo = comboFromEvent(event);
      if (combo === null) return;
      const other = findConflict(recording, combo);
      if (other !== null) {
        setConflict({ forId: recording, combo, otherId: other });
        setRecording(null);
        return;
      }
      setShortcut(recording, combo);
      setRecording(null);
      setConflict(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording]);

  const anyCustom = hasCustomShortcuts();
  const labelOf = (id: ShortcutId) => SHORTCUT_DEFS.find((def) => def.id === id)?.label ?? id;

  return (
    <section>
      <SectionTitle tab="shortcuts" />
      <div className="card">
        <Row text={SHORTCUTS.keyboard}>
          {anyCustom && (
            <Button
              size="small"
              kind="quiet"
              onClick={() => {
                setRecording(null);
                setConflict(null);
                resetAllShortcuts();
              }}
            >
              Reset all
            </Button>
          )}
        </Row>
        <div className="shortcut-list" role="list">
          {SHORTCUT_DEFS.map((def) => {
            const active = getShortcut(def.id);
            const customized = isShortcutCustomized(def.id);
            const isRecording = recording === def.id;
            const rowConflict = conflict !== null && conflict.forId === def.id ? conflict : null;
            return (
              <div key={def.id} className="shortcut-row-wrap" role="listitem">
                <div className="shortcut-row">
                  <span className="shortcut-label">{def.label}</span>
                  <div className="shortcut-controls">
                    {isRecording ? (
                      <span className="shortcut-recording" role="status">
                        Press keys… (Esc cancels)
                      </span>
                    ) : (
                      <kbd className={`shortcut-kbd ${active === null ? "shortcut-unassigned" : ""}`}>
                        {formatShortcut(active)}
                      </kbd>
                    )}
                    <Button
                      size="small"
                      kind={isRecording ? "primary" : "quiet"}
                      onClick={() => {
                        setConflict(null);
                        setRecording(isRecording ? null : def.id);
                      }}
                    >
                      {isRecording ? "Cancel" : "Change"}
                    </Button>
                    <Button
                      size="small"
                      kind="quiet"
                      disabled={active === null}
                      onClick={() => {
                        setRecording(null);
                        setConflict(null);
                        setShortcut(def.id, null);
                      }}
                    >
                      Unassign
                    </Button>
                    {customized && (
                      <Button
                        size="small"
                        kind="quiet"
                        onClick={() => {
                          setRecording(null);
                          setConflict(null);
                          resetShortcut(def.id);
                        }}
                      >
                        Reset
                      </Button>
                    )}
                  </div>
                </div>
                {rowConflict !== null && (
                  <div className="shortcut-conflict" role="alert">
                    <span>
                      {formatShortcut(rowConflict.combo)} is already assigned to “{labelOf(rowConflict.otherId)}”.
                    </span>
                    <div className="shortcut-conflict-actions">
                      <Button
                        size="small"
                        kind="primary"
                        onClick={() => {
                          setShortcut(rowConflict.otherId, null);
                          setShortcut(rowConflict.forId, rowConflict.combo);
                          setConflict(null);
                        }}
                      >
                        Replace
                      </Button>
                      <Button size="small" kind="quiet" onClick={() => setConflict(null)}>
                        Cancel
                      </Button>
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}
