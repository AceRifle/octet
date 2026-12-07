import { useEffect, useState } from "react";

import { DropZone } from "./components/Attachments";
import { AutomationsView } from "./components/AutomationsView";
import { ProjectsView } from "./components/ProjectsView";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { focusSearch, Palette } from "./components/Palette";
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
import { Button, IconButton, Spinner } from "./components/ui";
import { WindowButtons } from "./components/WindowButtons";
import { backend } from "./lib/bridge";
import { dragRegion, loadWindowFrame, useWindowFrame } from "./lib/windowframe";
import { boxOnScreen, cancelDictation, dictationHidden, toggleDictation } from "./lib/dictation";
import { followViewport, isNarrow, useNarrow } from "./lib/narrow";
import { hideList, isListKey, listHidden } from "./lib/threadlist";
import { atTheComputer, dictationOffered, onPhone } from "./lib/phone";
import {
  can,
  closeAutomations,
  closeProjects,
  closeSettings,
  copyBrowserShot,
  copyBrowserShotPath,
  dismissToast,
  dismissUpdate,
  getState,
  installUpdate,
  newThread,
  openLink,
  openPath,
  openSettings,
  probeConnect,
  projectsList,
  selectThread,
  shown,
  showBrowserShot,
  showPalette,
  showProviderUpdate,
  start,
  useStore,
} from "./lib/store";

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
        <NoneOnLine />
        <PhoneUpdate />
      </>
    );
  }
  return (
    <>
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

  useEffect(() => {
    void start();
    // The window stays hidden until there is something to look at (with its own buttons, where it draws them).
    void loadWindowFrame(() => backend().then((api) => api.windowFrame())).then(() =>
      requestAnimationFrame(() => void shown()),
    );

    const onKey = (event: KeyboardEvent) => {
      // What is typed in a terminal is for its shell (Ctrl+K, Ctrl+N and Escape mean something there).
      if (event.target instanceof Element && event.target.closest(".terminal-screen") !== null) return;
      const command = event.ctrlKey || event.metaKey;
      if (command && !event.shiftKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        newThread();
      } else if (command && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "k") {
        // The command palette opens (and closes again); not over a dialog, which has the keys.
        event.preventDefault();
        const state = getState();
        if (state.palette) showPalette(false);
        else if (state.phase === "ready" && document.querySelector(".dialog-backdrop") === null) showPalette(true);
      } else if (isSettingsFind(event, getState().view)) {
        // Settings is open: its search, never the window's own find.
        event.preventDefault();
        if (document.querySelector(".dialog-backdrop") === null) focusSettingsSearch();
      } else if (command && event.shiftKey && !event.altKey && event.code === "KeyF") {
        // The search of the thread list.
        event.preventDefault();
        focusSearch();
      } else if (isListKey(event) && !isNarrow()) {
        // The thread list hides, and shows again (not in the phone layout, where it is a screen of its own).
        event.preventDefault();
        hideList(!listHidden.get());
      } else if (command && event.key === ",") {
        event.preventDefault();
        openSettings();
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
    // Dictation's two keys, heard before anything else on the page hears them.
    const onVoiceKey = (event: KeyboardEvent) => {
      const state = getState();
      // "Try it" in Settings → Voice is a dictation too: Escape throws it away, Ctrl+M does not start it.
      if (!can(state, "voice") || (state.view !== "chat" && state.view !== "settings")) return;
      // A dialog or an open list has the keys, and so has a terminal's shell.
      if (document.querySelector(".dialog-backdrop, .popover") !== null) return;
      if (event.target instanceof Element && event.target.closest(".terminal-screen") !== null) return;
      const plain = !event.altKey && !event.shiftKey && !event.metaKey;
      if (event.ctrlKey && plain && event.key.toLowerCase() === "m" && state.view === "chat") {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) toggleDictation(boxOnScreen());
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
      window.removeEventListener("keydown", onVoiceKey, true);
      window.removeEventListener("focus", probeConnect);
      window.removeEventListener("online", probeConnect);
      document.removeEventListener("visibilitychange", onVisible);
      network?.removeEventListener?.("change", probeConnect);
    };
  }, []);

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
      {/* Signing in to a subscription, wherever it was asked for. */}
      <SignInDialog />
      <InstallDialog />
      {/* A device that asks to come into Connect, over whatever is shown. */}
      <LetInDialog />
      {/* Getting a speech model before the first dictation on this computer. */}
      {dictationOffered(dictates) && <VoiceDialogs />}
      {/* Octet's own yes/no questions, one at a time, over everything else. */}
      <ConfirmDialog />
      {/* Files dropped on the window are attached; they never replace the app. */}
      {!phone && <DropZone />}
      {/* The window's minimize, maximize and close, where it has no title bar of Windows' own: last, so Tab comes to them last. */}
      <WindowButtons />
    </div>
  );
}
