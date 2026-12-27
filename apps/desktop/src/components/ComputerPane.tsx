// Live Computer Use side pane beside a thread: shows who holds control,
// live streamed preview frames (with backpressure acks, never stored in global
// store), target window selection, Take Over / Hand Back / Pause / Emergency Stop
// controls, direct pointer & keyboard forwarding during takeover, approved app
// revocation chips, and isolation / sandbox status.

import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";

import {
  canUseComputerControl,
  COMPUTER_MODES,
  holderSummary,
  keyToComputerInput,
  PERMANENT_EXCLUSIONS_SUMMARY,
  SANDBOX_BACKENDS,
  toComputerCoords,
} from "../lib/computer";
import { isImeEvent } from "../lib/ime";
import { awayKind, offeredFor } from "../lib/machines";
import { useNarrow } from "../lib/narrow";
import {
  ackComputerFrame,
  computerOf,
  computerStatusOf,
  connectionOf,
  controlComputer,
  controlComputerSandbox,
  followComputer,
  loadComputerState,
  loadComputerStatus,
  loadComputerWindows,
  machineOf,
  onComputerFrame,
  openSettings,
  sendComputerInput,
  unfollowComputer,
  useStore,
} from "../lib/store";
import type { ComputerControlAction, ComputerWindow, ThreadSnapshot } from "../lib/types";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { Button, Icon, IconButton, Spinner, type IconName } from "./ui";

const FALLBACK_WIDTH = 960;
const FALLBACK_HEIGHT = 600;

interface LiveFrame {
  dataUrl: string;
  width: number;
  height: number;
  window: string;
}

function subscribeHidden(listener: () => void): () => void {
  if (typeof document === "undefined" || typeof document.addEventListener !== "function") return () => undefined;
  document.addEventListener("visibilitychange", listener);
  return () => document.removeEventListener("visibilitychange", listener);
}

/** Whether the window is hidden (minimised or in the background on a phone). */
function useHidden(): boolean {
  return useSyncExternalStore(
    subscribeHidden,
    () => (typeof document !== "undefined" ? document.hidden : false),
    () => false,
  );
}

function windowOptionLabel(entry: ComputerWindow): string {
  const sentinel = entry.sentinel ? " [High privilege]" : "";
  const virtual = entry.virtual_desktop ? " [Virtual]" : "";
  return `${entry.app} — ${entry.title}${sentinel}${virtual}`;
}

function pillIconFor(tone: "idle" | "ai" | "user" | "paused"): IconName {
  switch (tone) {
    case "ai":
      return "working";
    case "user":
      return "hand";
    case "paused":
      return "pause";
    case "idle":
      return "monitor";
  }
}

function sandboxLabel(id: string | null | undefined): string {
  if (!id) return "Sandbox";
  return SANDBOX_BACKENDS.find((entry) => entry.id === id)?.label ?? id;
}

export function ComputerPane({ thread, onClose }: { thread: ThreadSnapshot; onClose: () => void }) {
  const { meta } = thread;
  const computer = useStore((state) => computerOf(state, meta.id));
  const machine = useStore((state) => machineOf(state, meta.id));
  const connection = useStore((state) => connectionOf(state, meta.id));
  const status = useStore((state) => computerStatusOf(state, machine?.id ?? null));
  const rights = useStore((state) => state.connect?.rights ?? null);

  const narrow = useNarrow();
  const ownFrame = useWindowFrame().own;
  const hidden = useHidden();

  const machineId = machine?.id ?? null;
  const offered = offeredFor(machine, rights);
  const reached = machine === undefined || awayKind(machine) === null;
  const isRemoteMachine = machine !== undefined;
  const controlAccess = canUseComputerControl({ canAct: offered.change, isRemoteMachine, status });
  const state = computer.state;
  const summary = holderSummary(state);
  const holder = state?.holder ?? "idle";
  const enabled = state?.enabled === true;

  const [includeVirtual, setIncludeVirtual] = useState(false);
  const [pickedWindowId, setPickedWindowId] = useState<string | null>(null);
  const [frame, setFrame] = useState<LiveFrame | null>(null);
  const [busy, setBusy] = useState(false);
  const [nudge, setNudge] = useState<string | null>(null);
  const [stageSize, setStageSize] = useState<{ width: number; height: number }>({
    width: FALLBACK_WIDTH,
    height: FALLBACK_HEIGHT,
  });

  const stageRef = useRef<HTMLDivElement>(null);
  const imgRef = useRef<HTMLImageElement>(null);
  const stageSizeRef = useRef(stageSize);
  stageSizeRef.current = stageSize;

  // Resolve target window id (explicit user pick if still available, else active window, else first listed window).
  const pickedStillExists =
    pickedWindowId !== null &&
    (computer.windows.some((entry) => entry.id === pickedWindowId) || state?.active_window?.id === pickedWindowId);
  const selectedWindowId =
    (pickedStillExists ? pickedWindowId : null) ?? state?.active_window?.id ?? computer.windows[0]?.id ?? null;
  const selectedWindowIdRef = useRef(selectedWindowId);
  selectedWindowIdRef.current = selectedWindowId;

  const selectedWindow =
    computer.windows.find((entry) => entry.id === selectedWindowId) ??
    (state?.active_window && (selectedWindowId === null || state.active_window.id === selectedWindowId)
      ? state.active_window
      : null);

  const targetWindowId = frame?.window ?? selectedWindowId ?? state?.active_window?.id ?? null;
  const canSendInput = enabled && holder === "user" && controlAccess.allowed && targetWindowId !== null;
  const activeAppLabel = selectedWindow?.app ?? state?.active_window?.app ?? "this app";

  // Load status, live thread state, and window list when mounted or reconnected.
  useEffect(() => {
    if (!reached) return;
    void loadComputerStatus(machineId);
    void loadComputerState(meta.id);
    void loadComputerWindows(meta.id, includeVirtual, machineId);
  }, [meta.id, machineId, connection, reached, includeVirtual]);

  // Clear preview bytes when Computer Use is disabled.
  useEffect(() => {
    if (!enabled) setFrame(null);
  }, [enabled]);

  // Auto-dismiss quiet nudge messages after a few seconds or once user takes control.
  useEffect(() => {
    if (holder === "user") {
      setNudge(null);
      return;
    }
    if (nudge === null) return;
    const timer = setTimeout(() => setNudge(null), 3500);
    return () => clearTimeout(timer);
  }, [nudge, holder]);

  // Measure live stage dimensions via rAF-throttled ResizeObserver (fallback 960x600).
  useEffect(() => {
    const element = stageRef.current;
    if (!enabled || element === null || typeof ResizeObserver === "undefined") return;
    let rafId = 0;
    const measure = () => {
      const width = Math.max(1, Math.round(element.clientWidth));
      const height = Math.max(1, Math.round(element.clientHeight));
      if (width > 1 && height > 1) {
        setStageSize((prev) => (prev.width === width && prev.height === height ? prev : { width, height }));
      }
    };
    measure();
    const observer = new ResizeObserver(() => {
      if (rafId !== 0) return;
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        measure();
      });
    });
    observer.observe(element);
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
      observer.disconnect();
    };
  }, [enabled]);

  // Subscribe to live preview frames and follow the selected window while visible and reached.
  useEffect(() => {
    if (!enabled || !reached || hidden) return;
    const stop = onComputerFrame((incoming) => {
      if (incoming.thread !== meta.id) return;
      ackComputerFrame(meta.id, incoming.seq);
      setFrame({
        dataUrl: `data:${incoming.mime};base64,${incoming.data}`,
        width: incoming.width,
        height: incoming.height,
        window: incoming.window,
      });
    });
    const { width, height } = stageSizeRef.current;
    void followComputer(meta.id, width, height, selectedWindowId);
    return () => {
      stop();
      unfollowComputer(meta.id);
    };
  }, [meta.id, enabled, reached, hidden, connection, selectedWindowId]);

  // Re-send follow size after stage resizing settles.
  useEffect(() => {
    if (!enabled || !reached || hidden) return;
    const timer = setTimeout(() => {
      void followComputer(meta.id, stageSize.width, stageSize.height, selectedWindowIdRef.current);
    }, 200);
    return () => clearTimeout(timer);
  }, [meta.id, enabled, reached, hidden, stageSize.width, stageSize.height]);

  const refresh = () => {
    if (!reached) return;
    void loadComputerStatus(machineId);
    void loadComputerState(meta.id);
    void loadComputerWindows(meta.id, includeVirtual, machineId);
  };

  const runControl = async (action: ComputerControlAction) => {
    if (busy) return;
    setBusy(true);
    setNudge(null);
    try {
      await controlComputer(meta.id, action);
    } finally {
      setBusy(false);
    }
  };

  const stopSandbox = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await controlComputerSandbox({ action: "stop" }, machineId);
      await loadComputerState(meta.id);
    } finally {
      setBusy(false);
    }
  };

  const showTakeoverNudge = () => {
    if (!controlAccess.allowed) {
      setNudge(controlAccess.reason ?? "Control is unavailable on this device.");
    } else {
      setNudge("Click Take over to send clicks and keys.");
    }
  };

  const onImageClick = (event: ReactMouseEvent<HTMLImageElement>) => {
    if (!canSendInput || frame === null || imgRef.current === null || targetWindowId === null) {
      showTakeoverNudge();
      return;
    }
    stageRef.current?.focus({ preventScroll: true });
    const coords = toComputerCoords(
      event.clientX,
      event.clientY,
      imgRef.current.getBoundingClientRect(),
      frame.width,
      frame.height,
    );
    if (coords === null) return;
    const count = event.detail >= 2 ? 2 : 1;
    void sendComputerInput(meta.id, targetWindowId, {
      kind: "click",
      x: coords.x,
      y: coords.y,
      button: "left",
      count,
    });
  };

  const onImageContextMenu = (event: ReactMouseEvent<HTMLImageElement>) => {
    event.preventDefault();
    if (!canSendInput || frame === null || imgRef.current === null || targetWindowId === null) {
      showTakeoverNudge();
      return;
    }
    stageRef.current?.focus({ preventScroll: true });
    const coords = toComputerCoords(
      event.clientX,
      event.clientY,
      imgRef.current.getBoundingClientRect(),
      frame.width,
      frame.height,
    );
    if (coords === null) return;
    void sendComputerInput(meta.id, targetWindowId, {
      kind: "click",
      x: coords.x,
      y: coords.y,
      button: "right",
      count: 1,
    });
  };

  const onImageWheel = (event: ReactWheelEvent<HTMLImageElement>) => {
    if (!canSendInput || frame === null || imgRef.current === null || targetWindowId === null) return;
    const coords = toComputerCoords(
      event.clientX,
      event.clientY,
      imgRef.current.getBoundingClientRect(),
      frame.width,
      frame.height,
    );
    if (coords === null) return;
    void sendComputerInput(meta.id, targetWindowId, {
      kind: "scroll",
      x: coords.x,
      y: coords.y,
      dx: Math.round(event.deltaX),
      dy: Math.round(event.deltaY),
    });
  };

  const onStageKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (isImeEvent(event)) return;
    // Always let Ctrl+Alt+Escape bubble to the global emergency stop shortcut.
    if (event.key === "Escape" && event.ctrlKey && event.altKey) return;
    if (!canSendInput || targetWindowId === null) return;
    const input = keyToComputerInput(event.key, {
      ctrl: event.ctrlKey,
      alt: event.altKey,
      shift: event.shiftKey,
      meta: event.metaKey,
    });
    if (input === null) return;
    event.preventDefault();
    void sendComputerInput(meta.id, targetWindowId, input);
  };

  const showVirtualToggle =
    status?.virtual_desktop_ready === true ||
    (state !== null && state.mode !== "scoped") ||
    computer.windows.some((entry) => entry.virtual_desktop);

  const activeWindowOption =
    state?.active_window && !computer.windows.some((entry) => entry.id === state.active_window?.id)
      ? state.active_window
      : null;

  const currentModeLabel =
    state !== null ? (COMPUTER_MODES.find((entry) => entry.id === state.mode)?.label ?? state.mode) : "";

  return (
    <aside className="computer-pane" aria-label="Computer Use">
      <header className="computer-pane-head" {...dragRegion(ownFrame && narrow)}>
        {narrow && (
          <IconButton icon="left" size={20} label="Back to thread" className="back-button" onClick={onClose} />
        )}
        <div className="computer-pane-title-wrap">
          <h2 className="computer-pane-title">Computer</h2>
          <span className={`computer-pill computer-pill-${summary.tone}`} role="status">
            <Icon
              name={pillIconFor(summary.tone)}
              size={12}
              className={summary.tone === "ai" ? "computer-pill-spin" : undefined}
            />
            <span>{summary.label}</span>
          </span>
        </div>
        <div className="computer-pane-actions">
          <IconButton
            icon="refresh"
            size={14}
            label="Refresh Computer Use"
            disabled={!reached}
            onClick={refresh}
          />
          <IconButton
            icon="settings"
            size={14}
            label="Computer Use settings"
            onClick={() => openSettings("computer")}
          />
          <IconButton icon="x" size={14} label="Close Computer Use pane" onClick={onClose} />
        </div>
      </header>

      {enabled && (
        <>
          <div className="computer-controls">
            {holder === "user" ? (
              <Button
                kind="primary"
                size="small"
                icon="play"
                disabled={!controlAccess.allowed || busy}
                onClick={() => void runControl({ action: "hand_back" })}
              >
                Hand back
              </Button>
            ) : (
              <Button
                kind="primary"
                size="small"
                icon="hand"
                disabled={!controlAccess.allowed || busy}
                onClick={() => void runControl({ action: "take_over" })}
              >
                Take over
              </Button>
            )}
            <Button
              size="small"
              icon="pause"
              disabled={!offered.change || busy || holder === "idle" || holder === "paused"}
              onClick={() => void runControl({ action: "pause" })}
            >
              Pause
            </Button>
            <Button
              kind="danger"
              size="small"
              icon="stop"
              disabled={!offered.change || busy || (holder === "idle" && !state.sandbox_active)}
              onClick={() => void runControl({ action: "emergency_stop" })}
            >
              Emergency stop
            </Button>
          </div>

          <div className="computer-window-row">
            <select
              className="select computer-window-select"
              aria-label="Target desktop window"
              value={selectedWindowId ?? ""}
              onChange={(event) => setPickedWindowId(event.target.value || null)}
            >
              {computer.windows.length === 0 && activeWindowOption === null && (
                <option value="">No visible windows</option>
              )}
              {activeWindowOption !== null && (
                <option value={activeWindowOption.id}>{windowOptionLabel(activeWindowOption)}</option>
              )}
              {computer.windows.map((entry) => (
                <option key={entry.id} value={entry.id}>
                  {windowOptionLabel(entry)}
                </option>
              ))}
            </select>
            {showVirtualToggle && (
              <label className="computer-virtual-toggle">
                <input
                  type="checkbox"
                  checked={includeVirtual}
                  onChange={(event) => setIncludeVirtual(event.target.checked)}
                />
                <span>Virtual</span>
              </label>
            )}
          </div>

          {selectedWindow?.sentinel && (
            <div className="computer-sentinel-note" role="status">
              <Icon name="shield" size={13} />
              <span>High-privilege app ({selectedWindow.sentinel}): Octet always asks before acting here.</span>
            </div>
          )}

          {holder === "user" && controlAccess.allowed && (
            <div className="computer-takeover-bar" role="status">
              <Icon name="hand" size={13} />
              <span>
                You have control — clicks and keys go directly to {activeAppLabel}. Click Hand back when done.
              </span>
            </div>
          )}
        </>
      )}

      {state === null ? (
        <div className="computer-stage computer-stage-centered">
          <div className="computer-empty-card" role="status">
            <Spinner size={16} />
            <p className="computer-empty-text">Loading Computer Use status…</p>
          </div>
        </div>
      ) : !enabled ? (
        <div className="computer-stage computer-stage-centered">
          <div className="computer-disabled-card">
            <div className="computer-disabled-head">
              <Icon name="monitor" size={18} />
              <span className="computer-disabled-title">Computer Use is turned off</span>
            </div>
            <p className="computer-disabled-text">
              Turn on Computer Use on this computer so approved threads can view and control desktop apps.
            </p>
            <p className="computer-exclusions-inline">
              <Icon name="shield" size={13} />
              <span>{PERMANENT_EXCLUSIONS_SUMMARY}</span>
            </p>
            <Button kind="primary" size="small" icon="settings" onClick={() => openSettings("computer")}>
              Open Computer Use settings
            </Button>
          </div>
        </div>
      ) : (
        <div
          ref={stageRef}
          className={`computer-stage${canSendInput ? " computer-stage-live" : ""}`}
          tabIndex={canSendInput ? 0 : -1}
          aria-label={
            canSendInput
              ? `Live preview of ${activeAppLabel} — direct input active`
              : "Live desktop window preview"
          }
          onKeyDown={onStageKeyDown}
        >
          {frame !== null ? (
            <img
              ref={imgRef}
              className="computer-frame"
              src={frame.dataUrl}
              draggable={false}
              alt={`Live preview of ${activeAppLabel}`}
              onClick={onImageClick}
              onContextMenu={onImageContextMenu}
              onWheel={onImageWheel}
            />
          ) : (
            <div className="computer-stage-empty" role="status" onClick={showTakeoverNudge}>
              <Icon name="monitor" size={26} />
              <p>Waiting for live preview… Choose a window above or wait for the AI to open an approved app.</p>
            </div>
          )}
        </div>
      )}

      {nudge !== null && (
        <p className="computer-nudge" role="status">
          {nudge}
        </p>
      )}

      {computer.problem !== null && (
        <div className="computer-problem" role="alert">
          <Icon name="alert" size={14} />
          <span>{computer.problem}</span>
        </div>
      )}

      {state !== null && enabled && (
        <footer className="computer-footer">
          <p className="computer-detail-line">{summary.detail}</p>

          {!controlAccess.allowed && controlAccess.reason !== null && (
            <div className="computer-reason" role="status">
              <Icon name="info" size={14} />
              <span>{controlAccess.reason}</span>
            </div>
          )}

          <div className="computer-approved-section">
            <div className="computer-approved-head">
              <span className="computer-section-label">Approved apps</span>
              {state.approved_apps.length > 1 && (
                <Button
                  size="small"
                  kind="quiet"
                  disabled={!controlAccess.allowed || busy}
                  onClick={() => void runControl({ action: "revoke_all" })}
                >
                  Revoke all
                </Button>
              )}
            </div>
            {state.approved_apps.length > 0 ? (
              <div className="computer-app-chips" role="list" aria-label="Approved apps for this thread">
                {state.approved_apps.map((app) => (
                  <span key={app} className="computer-app-chip" role="listitem">
                    <span>{app}</span>
                    <button
                      type="button"
                      className="computer-app-chip-remove"
                      aria-label={`Revoke ${app}`}
                      title={`Revoke ${app}`}
                      disabled={!controlAccess.allowed || busy}
                      onClick={() => void runControl({ action: "revoke_app", app })}
                    >
                      <Icon name="x" size={11} />
                    </button>
                  </span>
                ))}
              </div>
            ) : (
              <p className="computer-muted-line">No apps approved for this thread yet.</p>
            )}
          </div>

          <div className="computer-sandbox-strip">
            <div className="computer-sandbox-meta">
              <span className="computer-mode-tag">{currentModeLabel}</span>
              {state.sandbox_active && (
                <span className="computer-sandbox-badge">
                  <Icon name="check" size={11} />
                  <span>
                    {sandboxLabel(state.sandbox_backend)}
                    {state.sandbox_display ? ` · ${state.sandbox_display}` : ""}
                  </span>
                </span>
              )}
            </div>
            {state.sandbox_active ? (
              <Button
                size="small"
                kind="quiet"
                disabled={!controlAccess.allowed || busy}
                onClick={() => void stopSandbox()}
              >
                Stop sandbox
              </Button>
            ) : (
              <Button size="small" kind="quiet" onClick={() => openSettings("computer")}>
                Configure
              </Button>
            )}
          </div>
        </footer>
      )}
    </aside>
  );
}
