import { useEffect, useRef, useState } from "react";

import { DropZone } from "./components/Attachments";
import { AutomationsView } from "./components/AutomationsView";
import { ProjectsView } from "./components/ProjectsView";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { MoveThreadModal } from "./components/MoveThreadModal";
import { focusSearch, Palette } from "./components/Palette";
import { RecentSwitcher } from "./components/RecentSwitcher";
import { Sidebar, useListHidden } from "./components/Sidebar";
import { SettingsView } from "./components/SettingsView";
import { focusSettingsSearch, SettingsNav } from "./components/SettingsSearch";
import { isSettingsFind } from "./lib/settingssearch";
import { SignInDialog } from "./components/SignInDialog";
import { InstallDialog } from "./components/ProgramInstall";
import { VoiceDialogs } from "./components/VoiceDialogs";
import { ThreadView } from "./components/ThreadView";
import { NoneOnLine, PairingScreen, PhoneUpdate, StoppedScreen } from "./components/PhoneParts";
import { LetInDialog, Waiting } from "./components/LetIn";
import { ProviderIcon } from "./components/ProviderIcon";
import { waitingCode } from "./lib/letin";
import { escapeGoesBack, pressBack, stepBack } from "./components/Back";
import { Button, Icon, IconButton, Spinner } from "./components/ui";
import { WindowButtons } from "./components/WindowButtons";
import { backend } from "./lib/bridge";
import { dragRegion, loadWindowFrame, useWindowFrame } from "./lib/windowframe";
import { boxOnScreen, cancelDictation, dictationHidden, finishDictationNow, toggleDictation } from "./lib/dictation";
import { isImeEvent } from "./lib/ime";
import { followViewport, isNarrow, useNarrow } from "./lib/narrow";
import { hideList, listHidden } from "./lib/threadlist";
import { recentList, stepRecent } from "./lib/recentthreads";
import { getShortcut, hasHeldModifier, matchesShortcut } from "./lib/shortcuts";
import type { ThreadSnapshot } from "./lib/types";
import { atTheComputer, dictationOffered, onPhone } from "./lib/phone";
import { createDesktopActiveThrottle } from "./lib/alertcontrols";
import { computerBanner } from "./lib/computer";
import { offeredFor } from "./lib/machines";
import {
  can,
  canAlertControls,
  catalogOf,
  closeAutomations,
  closeProjects,
  closeSettings,
  controlComputer,
  copyBrowserShot,
  copyBrowserShotPath,
  dismissToast,
  dismissUpdate,
  getState,
  installUpdate,
  jumpToLastUserMessage,
  newThread,
  notifyDesktopActive,
  openLink,
  openPath,
  openSettings,
  probeConnect,
  projectsList,
  selectThread,
  setThreadModel,
  shown,
  showBrowserShot,
  showComputer,
  showPalette,
  showProviderUpdate,
  start,
  useStore,
} from "./lib/store";

export function ComputerBanner({ drags }: { drags?: ReturnType<typeof dragRegion> }) {
  const alert = useStore((state) => state.computerAlert);
  const pausedThread = useStore((state) => {
    if (state.computerAlert?.active) return null;
    for (const [id, entry] of Object.entries(state.computers)) {
      if (entry.state?.holder === "paused") return id;
    }
    return null;
  });
  const pausedReason = useStore((state) =>
    pausedThread !== null ? (state.computers[pausedThread]?.state?.paused_reason ?? null) : null,
  );
  const pausedMachineId = useStore((state) => (pausedThread !== null ? (state.home[pausedThread] ?? null) : null));
  const rights = useStore((state) => state.connect?.rights ?? null);
  const machineId = alert?.active ? (alert.machine ?? null) : pausedMachineId;
  const machine = useStore((state) => (machineId !== null ? state.machines[machineId] : undefined));
  const banner = computerBanner(alert);

  const isPaused = !banner.visible && pausedThread !== null;
  if (!banner.visible && !isPaused) return null;

  const thread = banner.visible ? banner.thread : pausedThread;
  const isRemote = machineId !== null || !atTheComputer();
  const canStop = machine !== undefined ? offeredFor(machine, rights).change : atTheComputer() || rights !== "look";
  const openPane = () => {
    if (thread === null) return;
    const currentView = getState().view;
    if (currentView === "settings") closeSettings();
    else if (currentView === "projects") closeProjects();
    else if (currentView === "automations") closeAutomations();
    selectThread(thread);
    showComputer(true);
  };

  const title = isPaused ? "Computer Use paused" : banner.title;
  const detail = isPaused
    ? pausedReason || "Paused. Click Resume to let the AI continue on your screen, or Emergency stop to cancel."
    : banner.detail;

  return (
    <div className="banner banner-computer" role="alert" {...(drags ?? {})}>
      <Icon name="monitor" size={16} className="banner-computer-icon" />
      <div className="banner-text banner-computer-text">
        <strong className="banner-computer-title">{title}</strong>
        <span className="banner-computer-detail">{detail}</span>
      </div>
      {thread !== null && (
        <div className="banner-computer-actions">
          {isRemote && (
            <Button size="small" onClick={openPane}>
              Open
            </Button>
          )}
          {canStop && (
            <>
              {isPaused ? (
                <Button
                  kind="primary"
                  size="small"
                  icon="play"
                  onClick={() => void controlComputer(thread, { action: "hand_back" })}
                >
                  Resume
                </Button>
              ) : (
                <Button size="small" icon="pause" onClick={() => void controlComputer(thread, { action: "pause" })}>
                  Pause
                </Button>
              )}
              <Button
                kind="danger"
                size="small"
                icon="stop"
                onClick={() => void controlComputer(thread, { action: "emergency_stop" })}
              >
                Emergency stop
              </Button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

function Banners() {
  const phase = useStore((state) => state.phase);
  const engineError = useStore((state) => state.engineError);
  const update = useStore((state) => state.update);
  // (At the window's top, a banner drags the window as the top bars do.)
  const drags = dragRegion(useWindowFrame().own);
  // A phone has no engine of its own to lose, and its Octet comes through Connect.
  if (!atTheComputer()) {
    return (
      <>
        <ComputerBanner drags={drags} />
        <NoneOnLine />
        <PhoneUpdate />
      </>
    );
  }
  return (
    <>
      <ComputerBanner drags={drags} />
      {phase !== "ready" && engineError !== null && (
        <div className="banner banner-problem" role="alert" {...drags}>
          <span className="banner-text">Octet's engine could not be reached: {engineError}</span>
        </div>
      )}
      {phase === "reconnecting" && engineError === null && (
        <div className="banner banner-quiet" role="status" {...drags}>
          <Spinner size={12} />
          <span className="banner-text">Reconnecting… Your threads keep working meanwhile.</span>
        </div>
      )}
      {update.phase === "installing" ? (
        <div className="banner" role="status" {...drags}>
          <Spinner size={12} />
          <span className="banner-text">
            Installing the update. This window reopens by itself; your threads keep working.
          </span>
        </div>
      ) : (
        update.available !== null &&
        update.dismissed !== update.available && (
          <div className="banner" role="status" {...drags}>
            <span className="banner-text">
              {update.installed !== null && update.installed !== undefined
                ? `Octet ${update.installed} is ready. Restart to switch over — your threads keep working.`
                : `Update available: version ${update.available}. Installing it does not interrupt running threads.`}
            </span>
            <Button kind="primary" size="small" onClick={() => void installUpdate()}>
              {update.installed !== null && update.installed !== undefined ? "Restart now" : "Install now"}
            </Button>
            <Button kind="quiet" size="small" onClick={dismissUpdate}>
              Later
            </Button>
          </div>
        )
      )}
    </>
  );
}

/** A message's text, with any web address in it made into a link. */
function Linked({ text }: { text: string }) {
  const parts = text.split(/(https?:\/\/[^\s<>"]+)/);
  return (
    <>
      {parts.map((part, index) => {
        if (index % 2 === 0) return part;
        // A full stop or bracket after an address belongs to the sentence.
        const url = part.replace(/[.,;:!?)\]]+$/, "");
        return (
          <span key={index}>
            <button type="button" className="link toast-link" onClick={() => void openLink(url)}>
              {url}
            </button>
            {part.slice(url.length)}
          </span>
        );
      })}
    </>
  );
}

/** A saved screenshot's notice, as T3 Code's: "Copy image" first, "Copy path", then "Show in folder"; a copy says "Copied!" for two seconds. */
function ShotActions({ shot }: { shot: { path: string; png: string } }) {
  const [copied, setCopied] = useState<"image" | "path" | null>(null);
  useEffect(() => {
    if (copied === null) return;
    const later = setTimeout(() => setCopied(null), 2000);
    return () => clearTimeout(later);
  }, [copied]);
  return (
    <div className="toast-actions">
      <Button
        size="small"
        kind="primary"
        className="button-xs"
        disabled={copied === "image"}
        onClick={() => void copyBrowserShot(shot.png).then((done) => done && setCopied("image"))}
      >
        {copied === "image" ? "Copied!" : "Copy image"}
      </Button>
      <Button
        size="small"
        className="button-xs"
        disabled={copied === "path"}
        onClick={() => void copyBrowserShotPath(shot.path).then((done) => done && setCopied("path"))}
      >
        {copied === "path" ? "Copied!" : "Copy path"}
      </Button>
      <Button size="small" className="button-xs" onClick={() => void showBrowserShot(shot.path)}>
        Show in folder
      </Button>
    </div>
  );
}

function Toasts() {
  const toasts = useStore((state) => state.toasts);
  const threads = useStore((state) => state.threads);
  if (toasts.length === 0) return null;
  return (
    <div className="toasts" aria-live="polite">
      {toasts.map((entry) => (
        <div key={entry.id} className={`toast toast-${entry.kind}`}>
          {/* A program's new version: its icon leads, as T3 Code's notices lead with theirs. */}
          {entry.provider !== undefined && <ProviderIcon provider={entry.provider} size={16} className="toast-icon" />}
          <div className="toast-text">
            {entry.title && <p className="toast-title">{entry.title}</p>}
            <p>
              <Linked text={entry.text} />
              {entry.path !== undefined && !atTheComputer() && <> {entry.path}</>}
              {entry.path !== undefined && atTheComputer() && (
                <>
                  {" "}
                  <button
                    type="button"
                    className="link toast-link"
                    title="Open the file"
                    onClick={() => void openPath(entry.path!)}
                  >
                    {entry.path}
                  </button>
                </>
              )}
            </p>
            {entry.thread && entry.thread in threads && (
              <button
                type="button"
                className="link toast-open"
                onClick={() => {
                  selectThread(entry.thread!);
                  dismissToast(entry.id);
                }}
              >
                Open the thread
              </button>
            )}
            {entry.provider !== undefined && (
              <Button
                size="small"
                className="button-xs toast-action"
                onClick={() => {
                  showProviderUpdate(entry.provider!);
                  dismissToast(entry.id);
                }}
              >
                Update
              </Button>
            )}
            {entry.shot !== undefined && <ShotActions shot={entry.shot} />}
          </div>
          <IconButton icon="x" size={14} label="Dismiss" onClick={() => dismissToast(entry.id)} />
        </div>
      ))}
    </div>
  );
}

export function App() {
  const view = useStore((state) => state.view);
  const connect = useStore((state) => state.connect);
  const phase = useStore((state) => state.phase);
  const threadOpen = useStore((state) => state.threadOpen);
  // On a phone: the machine that stands in writes dictation down.
  const dictates = useStore((state) => can(state, "dictation"));
  const narrow = useNarrow();
  const listGone = useListHidden();
  const ownFrame = useWindowFrame().own;
  const [recentOverlay, setRecentOverlay] = useState<{ threads: ThreadSnapshot[]; index: number } | null>(null);
  const recentOverlayRef = useRef<{ threads: ThreadSnapshot[]; index: number } | null>(null);
  recentOverlayRef.current = recentOverlay;

  useEffect(() => {
    void start();
    // The window stays hidden until there is something to look at (with its own buttons, where it draws them).
    void loadWindowFrame(() => backend().then((api) => api.windowFrame())).then(() =>
      requestAnimationFrame(() => void shown()),
    );

    const commitRecent = (id?: string) => {
      const current = recentOverlayRef.current;
      setRecentOverlay(null);
      recentOverlayRef.current = null;
      const target = id ?? current?.threads[current.index]?.meta.id ?? null;
      if (target !== null) selectThread(target);
    };

    const cancelRecent = () => {
      setRecentOverlay(null);
      recentOverlayRef.current = null;
    };

    const onKey = (event: KeyboardEvent) => {
      if (isImeEvent(event)) return;
      const stateNow = getState();
      const computerAlert = stateNow.computerAlert;
      const alertMachine = computerAlert?.machine ? stateNow.machines[computerAlert.machine] : undefined;
      const alertRights = stateNow.connect?.rights ?? null;
      const canStopAlert =
        computerAlert?.active === true &&
        Boolean(computerAlert.thread) &&
        (alertMachine !== undefined ? offeredFor(alertMachine, alertRights).change : atTheComputer() || alertRights !== "look");
      if (canStopAlert && computerAlert?.thread) {
        if (event.key === "Escape" && event.ctrlKey && event.altKey) {
          event.preventDefault();
          void controlComputer(computerAlert.thread, { action: "emergency_stop" });
          return;
        }
      }
      // What is typed in a terminal is for its shell (Ctrl+K, Ctrl+N and Escape mean something there).
      if (event.target instanceof Element && event.target.closest(".terminal-screen") !== null) return;

      if (
        canStopAlert &&
        computerAlert?.thread &&
        event.key === "Escape" &&
        !event.defaultPrevented &&
        !event.ctrlKey &&
        !event.altKey &&
        !event.metaKey &&
        !event.shiftKey &&
        document.querySelector(".dialog-backdrop, .popover") === null &&
        !(
          event.target instanceof Element &&
          event.target.closest(".terminal-screen, .computer-stage, input, textarea, select") !== null
        )
      ) {
        event.preventDefault();
        void controlComputer(computerAlert.thread, { action: "emergency_stop" });
        return;
      }

      // Recent thread switcher active: Escape cancels, Enter commits.
      if (recentOverlayRef.current !== null) {
        if (event.key === "Escape") {
          event.preventDefault();
          cancelRecent();
          return;
        }
        if (event.key === "Enter") {
          event.preventDefault();
          commitRecent();
          return;
        }
      }

      const nextRecent = matchesShortcut(event, "recent_thread_next");
      const prevRecent = !nextRecent && matchesShortcut(event, "recent_thread_prev");
      if (nextRecent || prevRecent) {
        if (document.querySelector(".dialog-backdrop") !== null) return;
        event.preventDefault();
        const delta: 1 | -1 = nextRecent ? 1 : -1;
        const shortcutId = nextRecent ? "recent_thread_next" : "recent_thread_prev";
        const combo = getShortcut(shortcutId);
        const state = getState();
        const candidates = recentList(state.recentThreads, state.threads, state.selected);
        if (candidates.length < 2) return;
        if (hasHeldModifier(combo) && (event.ctrlKey || event.metaKey || event.altKey)) {
          const existing = recentOverlayRef.current;
          if (existing !== null && existing.threads.length > 0) {
            const nextIndex = (existing.index + delta + existing.threads.length) % existing.threads.length;
            const updated = { threads: existing.threads, index: nextIndex };
            recentOverlayRef.current = updated;
            setRecentOverlay(updated);
          } else {
            const startIndex = delta > 0 ? 1 : candidates.length - 1;
            const opened = { threads: candidates, index: startIndex };
            recentOverlayRef.current = opened;
            setRecentOverlay(opened);
          }
        } else {
          const target = stepRecent(
            candidates.map((t) => t.meta.id),
            state.selected,
            delta,
          );
          if (target !== null) selectThread(target);
        }
        return;
      }

      if (matchesShortcut(event, "new_thread")) {
        event.preventDefault();
        newThread();
      } else if (matchesShortcut(event, "command_palette")) {
        // The command palette opens (and closes again); not over a dialog, which has the keys.
        event.preventDefault();
        const state = getState();
        if (state.palette) showPalette(false);
        else if (state.phase === "ready" && document.querySelector(".dialog-backdrop") === null) showPalette(true);
      } else if (isSettingsFind(event, getState().view)) {
        // Settings is open: its search, never the window's own find.
        event.preventDefault();
        if (document.querySelector(".dialog-backdrop") === null) focusSettingsSearch();
      } else if (matchesShortcut(event, "search_threads")) {
        // The search of the thread list.
        event.preventDefault();
        focusSearch();
      } else if (matchesShortcut(event, "toggle_sidebar") && !isNarrow()) {
        // The thread list hides, and shows again (not in the phone layout, where it is a screen of its own).
        event.preventDefault();
        hideList(!listHidden.get());
      } else if (matchesShortcut(event, "open_settings")) {
        event.preventDefault();
        openSettings();
      } else if (matchesShortcut(event, "jump_last_message")) {
        if (getState().view === "chat" && document.querySelector(".dialog-backdrop") === null) {
          event.preventDefault();
          jumpToLastUserMessage();
        }
      } else if (matchesShortcut(event, "jump_prev_turn") || matchesShortcut(event, "jump_next_turn")) {
        if (getState().view === "chat" && document.querySelector(".dialog-backdrop") === null) {
          event.preventDefault();
          const direction = matchesShortcut(event, "jump_prev_turn") ? "prev" : "next";
          window.dispatchEvent(new CustomEvent("octet:jump-turn", { detail: { direction } }));
        }
      } else if (matchesShortcut(event, "effort_down") || matchesShortcut(event, "effort_up")) {
        const state = getState();
        const thread = state.selected !== null ? state.threads[state.selected] : undefined;
        if (state.view === "chat" && thread && document.querySelector(".dialog-backdrop") === null) {
          const machine = state.home[thread.meta.id] ?? null;
          const catalog = catalogOf(state, machine);
          const provider = catalog.find((entry) => entry.provider === thread.meta.target.provider);
          const model = provider?.models.find((m) => m.id === thread.meta.target.model);
          const efforts = model?.efforts ?? [];
          if (efforts.length > 1) {
            event.preventDefault();
            const current = thread.meta.target.effort ?? model?.default_effort ?? efforts[Math.floor(efforts.length / 2)];
            const idx = Math.max(0, efforts.indexOf(current ?? efforts[0]!));
            const delta = matchesShortcut(event, "effort_up") ? 1 : -1;
            const nextIdx = Math.max(0, Math.min(efforts.length - 1, idx + delta));
            const nextEffort = efforts[nextIdx];
            if (nextEffort && nextEffort !== thread.meta.target.effort) {
              void setThreadModel(thread.meta.id, { ...thread.meta.target, effort: nextEffort });
            }
          }
        }
      } else if (
        (event.ctrlKey || event.metaKey) &&
        !event.altKey &&
        !event.shiftKey &&
        event.key.toLowerCase() === "f" &&
        getState().view === "chat" &&
        getState().selected !== null &&
        document.querySelector(".dialog-backdrop") === null &&
        !(document.activeElement instanceof Element && document.activeElement.closest(".browser-pane") !== null)
      ) {
        event.preventDefault();
        window.dispatchEvent(new CustomEvent("octet:thread-find"));
      } else if (event.key === "Escape" && getState().palette) {
        // (The phone's Back, with the palette open but the keyboard elsewhere.)
        showPalette(false);
      } else if (event.key === "Escape" && (isNarrow() || onPhone())) {
        // In the phone layout, and on a phone, Escape is Back.
        if (escapeGoesBack(event)) stepBack();
      } else if (event.key === "Escape" && getState().view === "settings" && !event.defaultPrevented) {
        closeSettings();
      } else if (event.key === "Escape" && getState().view === "automations" && !event.defaultPrevented) {
        closeAutomations();
      } else if (event.key === "Escape" && getState().view === "projects" && !event.defaultPrevented) {
        // From a project's page to the list of projects, from there back to the threads.
        if (getState().projectPage !== null) projectsList();
        else closeProjects();
      }
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (recentOverlayRef.current === null) return;
      if (event.key === "Control" || event.key === "Meta" || event.key === "Alt") {
        commitRecent();
      }
    };
    // Dictation's two keys, heard before anything else on the page hears them.
    const onVoiceKey = (event: KeyboardEvent) => {
      if (isImeEvent(event)) return;
      const state = getState();
      // "Try it" in Settings → Voice is a dictation too: Escape throws it away, Ctrl+M does not start it.
      if (!can(state, "voice") || (state.view !== "chat" && state.view !== "settings")) return;
      // A dialog or an open list has the keys, and so has a terminal's shell.
      if (document.querySelector(".dialog-backdrop, .popover") !== null) return;
      if (event.target instanceof Element && event.target.closest(".terminal-screen") !== null) return;
      if (matchesShortcut(event, "dictation") && state.view === "chat") {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) toggleDictation(boxOnScreen());
      } else if (event.key === "Enter" && !event.shiftKey && state.voice.dictation.phase === "listening") {
        event.preventDefault();
        event.stopPropagation();
        finishDictationNow();
      } else if (event.key === "Escape" && state.voice.dictation.phase !== "idle") {
        // Escape throws the dictation away, and means nothing else this time.
        event.preventDefault();
        event.stopPropagation();
        cancelDictation();
      }
    };
    // Coming back: the window is in front again, or the network changed.
    // The connection to Connect is checked at once (nothing happens for a
    // computer that has not joined one).
    const network = (navigator as { connection?: EventTarget }).connection;
    const onVisible = () => {
      if (!document.hidden) probeConnect();
      // A phone that goes to the background stops listening, and nothing is written down.
      else dictationHidden();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", cancelRecent);
    window.addEventListener("keydown", onVoiceKey, true);
    window.addEventListener("focus", probeConnect);
    window.addEventListener("online", probeConnect);
    document.addEventListener("visibilitychange", onVisible);
    network?.addEventListener?.("change", probeConnect);
    // The keyboard of a phone covers the page: the app is as high as what can be seen.
    const unfollow = followViewport();
    // The phone's Back button is handed to the page (Tauri's `onBackButtonPress`), once it is known to be a phone.
    let ended = false;
    let unlisten: (() => void) | null = null;
    void backend().then(async () => {
      if (!onPhone() || !("__TAURI_INTERNALS__" in window)) return;
      try {
        const { onBackButtonPress } = await import("@tauri-apps/api/app");
        const listener = await onBackButtonPress(() => pressBack());
        if (ended) void listener.unregister();
        else unlisten = () => void listener.unregister();
      } catch {
        // Without it Back does what Android does by itself.
      }
    });
    return () => {
      ended = true;
      unlisten?.();
      unfollow();
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", cancelRecent);
      window.removeEventListener("keydown", onVoiceKey, true);
      window.removeEventListener("focus", probeConnect);
      window.removeEventListener("online", probeConnect);
      document.removeEventListener("visibilitychange", onVisible);
      network?.removeEventListener?.("change", probeConnect);
    };
  }, []);

  // Desktop presence heartbeat: tell the local engine (at most once per 30s)
  // while the user is actively interacting at this computer so phone alerts
  // pause during the quiet window.
  const hasAlertControls = useStore((state) => canAlertControls(state));
  useEffect(() => {
    if (!atTheComputer() || !hasAlertControls) return;
    const report = createDesktopActiveThrottle({
      intervalMs: 30_000,
      isHidden: () => document.hidden,
      send: notifyDesktopActive,
    });
    report();
    window.addEventListener("pointerdown", report, { passive: true });
    window.addEventListener("keydown", report, { passive: true });
    window.addEventListener("focus", report);
    return () => {
      window.removeEventListener("pointerdown", report);
      window.removeEventListener("keydown", report);
      window.removeEventListener("focus", report);
    };
  }, [hasAlertControls]);

  // A phone that has not joined, or has been taken out, shows only that.
  const phone = !atTheComputer();
  const root = ["app", phone ? "app-phone" : "", narrow ? "app-narrow" : "", ownFrame ? "app-own-frame" : ""]
    .filter(Boolean)
    .join(" ");
  if (phone && phase === "ready" && (connect === null || connect.joined === null)) {
    return (
      <div className={root}>
        <PairingScreen />
        <Toasts />
      </div>
    );
  }
  // A phone that has joined and waits to be let in: only that, until it is in.
  const waiting = waitingCode(connect);
  if (phone && phase === "ready" && connect !== null && waiting !== null) {
    return (
      <div className={root}>
        <main className="phone-screen">
          <Waiting connect={connect} code={waiting} />
        </main>
        <Toasts />
      </div>
    );
  }
  if (phone && connect?.state === "stopped") {
    return (
      <div className={root}>
        <StoppedScreen />
        <Toasts />
      </div>
    );
  }

  // In the phone layout one of the two is on screen: the list, or what lies over it.
  const listInFront = narrow && view === "chat" && !threadOpen;
  // Settings takes the whole window: its own column stands in the list's place (the list stays as it was, hidden).
  const settingsWhole = view === "settings" && !narrow;
  return (
    <div className={root}>
      <Sidebar away={narrow && !listInFront} hidden={listGone || settingsWhole} />
      {settingsWhole && <SettingsNav />}
      <main className={listInFront ? "main screen-away" : "main"} inert={listInFront}>
        <Banners />
        {view === "settings" ? (
          <SettingsView />
        ) : view === "automations" ? (
          <AutomationsView />
        ) : view === "projects" ? (
          <ProjectsView />
        ) : (
          <ThreadView />
        )}
      </main>
      <Toasts />
      {/* Every thread and action, found by typing (Ctrl+K). */}
      <Palette />
      {recentOverlay !== null && (
        <RecentSwitcher
          threads={recentOverlay.threads}
          index={recentOverlay.index}
          onSelect={(id) => {
            setRecentOverlay(null);
            selectThread(id);
          }}
          onCancel={() => setRecentOverlay(null)}
        />
      )}
      {/* Signing in to a subscription, wherever it was asked for. */}
      <SignInDialog />
      <InstallDialog />
      {/* A device that asks to come into Connect, over whatever is shown. */}
      <LetInDialog />
      {/* Getting a speech model before the first dictation on this computer. */}
      {dictationOffered(dictates) && <VoiceDialogs />}
      {/* Octet's own yes/no questions, one at a time, over everything else. */}
      <ConfirmDialog />
      <MoveThreadModal />
      {/* Files dropped on the window are attached; they never replace the app. */}
      {!phone && <DropZone />}
      {/* The window's minimize, maximize and close, where it has no title bar of Windows' own: last, so Tab comes to them last. */}
      <WindowButtons />
    </div>
  );
}
