// The files that go with a message: waiting in the message box, shown under
// a message that was sent, and dropped onto the window.

import { useEffect, useRef, useState } from "react";

import { uploadPercent, type Pending } from "../lib/attachments";
import { pastedChipLabel } from "../lib/paste";
import { backend } from "../lib/bridge";
import { routeDroppedPaths } from "../lib/extradirs";
import { fileElsewhere, readsCopy } from "../lib/machines";
import { atTheComputer } from "../lib/phone";
import { pictureCaption, stepPicture } from "../lib/pictures";
import { menuOpen } from "../lib/showmenu";
import {
  addThreadExtraDirs,
  attachData,
  attachKey,
  attachPaths,
  canExtraDirs,
  getState,
  loadImage,
  openAttached,
  removeAttachment,
  takesFilesIn,
  toast,
  useStore,
} from "../lib/store";
import type { Attachment } from "../lib/types";
import { Icon, IconButton } from "./ui";

/**
 * A picture's address for an `<img>`: `undefined` while it is being read,
 * `null` when it cannot be shown.
 */
function useImage(thread: string | null, path: string): string | null | undefined {
  const [url, setUrl] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    let current = true;
    setUrl(undefined);
    void loadImage(thread, path).then((read) => current && setUrl(read));
    return () => {
      current = false;
    };
  }, [thread, path]);
  return url;
}

/**
 * One file waiting in the message box. One on its way to another computer
 * shows how far it is; one that was refused says why, and can only be removed.
 */
function PendingChip({ entry, onRemove }: { entry: Pending; onRemove: () => void }) {
  const upload = entry.upload;
  // A pasted picture has no path of its own here: its name is all there is to say.
  const where = entry.path.startsWith("pasted:") ? entry.name : entry.path;
  const why = upload?.why ?? null;
  const going = upload !== undefined && upload.there === null && why === null;
  const percent = upload !== undefined ? uploadPercent(upload) : 100;
  // A picture: its menu (right-click, or the Menu key on its button) copies or saves it (see ContextMenu).
  const picture = entry.kind === "image" ? pictureData(null, entry, !entry.path.startsWith("pasted:") && atTheComputer()) : {};
  return (
    <li
      className={`attach-chip${why !== null ? " attach-refused" : ""}${going ? " attach-going" : ""}`}
      title={why !== null ? `${entry.name}: ${why}` : going ? `${where} (${percent}% sent)` : where}
      {...picture}
    >
      {entry.kind === "image" ? <PendingThumb entry={entry} /> : <Icon name="file" size={14} />}
      <span className="attach-name">{pastedChipLabel(entry.name, entry.lines)}</span>
      {going && (
        <span
          className="attach-progress"
          role="progressbar"
          aria-label={`${entry.name} is being sent`}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          <span className="attach-progress-fill" style={{ width: `${percent}%` }} />
        </span>
      )}
      {going && <span className="attach-percent">{percent}%</span>}
      {why !== null && (
        <span className="attach-why" role="alert">
          {why}
        </span>
      )}
      <IconButton icon="x" size={13} label={`Remove ${entry.name}`} onClick={onRemove} />
    </li>
  );
}

function PendingThumb({ entry }: { entry: Pending }) {
  const url = useImage(null, entry.path);
  // Until it is read, and when it cannot be: the sign for a file, so nothing jumps.
  return url ? <img className="attach-thumb" src={url} alt="" /> : <Icon name="file" size={14} />;
}

/** The files attached to the message being written, each removable. */
export function PendingAttachments({ at, list }: { at: string; list: readonly Pending[] }) {
  if (list.length === 0) return null;
  return (
    <ul className="attach-list" aria-label="Attached files">
      {list.map((entry) => (
        <PendingChip key={entry.path} entry={entry} onRemove={() => removeAttachment(at, entry.path)} />
      ))}
    </ul>
  );
}

/** What a picture's menu needs to know of it (`data-picture-*`, see ContextMenu). */
function pictureData(thread: string | null, entry: { path: string; name: string }, here: boolean) {
  return {
    "data-picture-path": entry.path,
    "data-picture-name": entry.name,
    "data-picture-thread": thread ?? "",
    "data-picture-here": here ? "yes" : "no",
  };
}

/**
 * The pictures of a message at their full size over the window, as T3
 * Code's enlarged view: one at a time, with Previous and Next (also the
 * arrow keys) among several, its name with "(2/5)" under it, and its menu on
 * a right-click or the Menu key. Escape, or a click beside it, closes it.
 */
function PictureViewer({
  thread,
  pictures,
  start,
  here,
  onClose,
}: {
  thread: string;
  pictures: readonly Attachment[];
  start: number;
  /** The files are on this computer, and this is one. */
  here: boolean;
  onClose: () => void;
}) {
  const [index, setIndex] = useState(start);
  const entry = pictures[index] ?? pictures[0];
  const url = useImage(thread, entry?.path ?? "");
  const box = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const [before] = useState(() => (document.activeElement instanceof HTMLElement ? document.activeElement : null));
  // The newest `onClose` without listening afresh every time this draws itself.
  const done = useRef(onClose);
  done.current = onClose;
  const count = pictures.length;

  useEffect(() => {
    close.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      // (A menu that is open has the keys first.)
      if (event.defaultPrevented || menuOpen()) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        done.current();
      } else if ((event.key === "ArrowLeft" || event.key === "ArrowRight") && count > 1) {
        event.preventDefault();
        event.stopPropagation();
        setIndex((now) => stepPicture(now, count, event.key === "ArrowLeft" ? -1 : 1));
      } else if (event.key === "Tab") {
        // The keyboard stays in the view: it goes round its buttons.
        const stops = [...(box.current?.querySelectorAll<HTMLElement>("button") ?? [])];
        if (stops.length === 0) return;
        event.preventDefault();
        const at = stops.indexOf(document.activeElement as HTMLElement);
        stops[(at + (event.shiftKey ? -1 : 1) + stops.length) % stops.length]?.focus();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      if (before?.isConnected) before.focus();
    };
  }, [before, count]);

  if (entry === undefined) return null;
  return (
    <div
      ref={box}
      className="lightbox"
      role="dialog"
      aria-modal="true"
      aria-label="Expanded image preview"
      // (Its menu is the picture's, also on the buttons around it.)
      {...pictureData(thread, entry, here)}
      onMouseDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div className="lightbox-media">
        {url ? (
          <img src={url} alt={entry.name} />
        ) : url === null ? (
          <div className="lightbox-gone" role="alert">
            Image unavailable. The file may have been moved or deleted.
          </div>
        ) : (
          <div className="lightbox-gone" aria-busy="true" />
        )}
        <span className="lightbox-caption" aria-live="polite" aria-atomic="true">
          {pictureCaption(entry.name, index, count)}
        </span>
      </div>
      {count > 1 && (
        <>
          <button
            type="button"
            className="lightbox-step lightbox-previous"
            aria-label="Previous media"
            onClick={() => setIndex((now) => stepPicture(now, count, -1))}
          >
            <Icon name="chevron-left" size={20} />
          </button>
          <button
            type="button"
            className="lightbox-step lightbox-next"
            aria-label="Next media"
            onClick={() => setIndex((now) => stepPicture(now, count, 1))}
          >
            <Icon name="right" size={20} />
          </button>
        </>
      )}
      <button type="button" className="lightbox-close" ref={close} aria-label="Close image preview" onClick={onClose}>
        <Icon name="x" size={16} />
      </button>
    </div>
  );
}

/** A picture sent with a message, small: a click shows the message's pictures large, from this one. */
function SentPicture({ thread, entry, here, onOpen }: { thread: string; entry: Attachment; here: boolean; onOpen: () => void }) {
  const url = useImage(thread, entry.path);
  // It can no longer be read (moved, deleted): its name is all there is.
  if (url === null) {
    return (
      <span className="attach-chip attach-gone" title={`${entry.path} can no longer be read`}>
        <Icon name="file" size={14} />
        <span className="attach-name">{entry.name}</span>
      </span>
    );
  }
  if (url === undefined) return <span className="sent-picture sent-picture-loading" role="img" aria-label={entry.name} />;
  return (
    <button
      type="button"
      className="sent-picture"
      title={entry.name}
      aria-label={`Preview ${entry.name}`}
      {...pictureData(thread, entry, here)}
      onClick={onOpen}
    >
      <img src={url} alt={entry.name} />
    </button>
  );
}

/**
 * What went with a message that was sent: pictures small, other files by
 * name. `machine`: the other computer the thread is on (`null`: this one).
 * Its pictures are fetched from there; its other files are there, and are
 * not opened here. While Connect's copy of it is read, only the names are
 * shown, with where the files are.
 */
export function SentAttachments({
  thread,
  list,
  machine = null,
}: {
  thread: string;
  list: readonly Attachment[];
  machine?: string | null;
}) {
  const there = useStore((state) => (machine === null ? undefined : state.machines[machine]));
  /** The picture shown large, by its place among the message's pictures. */
  const [viewing, setViewing] = useState<number | null>(null);
  if (list.length === 0) return null;
  if (machine !== null && (there === undefined || readsCopy(there))) {
    const elsewhere = there !== undefined ? fileElsewhere(there) : null;
    return (
      <div className="sent-attachments">
        <div className="sent-files">
          {list.map((entry) => (
            <span key={entry.path} className="attach-chip attach-elsewhere" title={entry.path}>
              <Icon name="file" size={14} />
              <span className="attach-name">{entry.name}</span>
              {elsewhere !== null && <span className="attach-where">{elsewhere}</span>}
            </span>
          ))}
        </div>
      </div>
    );
  }
  const pictures = list.filter((entry) => entry.kind === "image");
  const files = list.filter((entry) => entry.kind !== "image");
  /** The files are on this computer, and this is one: they can be opened here and their paths named. */
  const here = machine === null && atTheComputer();
  return (
    <div className="sent-attachments">
      {pictures.length > 0 && (
        <div className="sent-pictures">
          {pictures.map((entry, index) => (
            <SentPicture key={entry.path} thread={thread} entry={entry} here={here} onOpen={() => setViewing(index)} />
          ))}
        </div>
      )}
      {viewing !== null && (
        <PictureViewer thread={thread} pictures={pictures} start={viewing} here={here} onClose={() => setViewing(null)} />
      )}
      {files.length > 0 && there !== undefined && (
        <div className="sent-files">
          {files.map((entry) => (
            <span key={entry.path} className="attach-chip" title={`${entry.path} (on ${there.name})`}>
              <Icon name="file" size={14} />
              <span className="attach-name">{entry.name}</span>
            </span>
          ))}
        </div>
      )}
      {/* On a phone the files are on the computer that stands in: named, not opened. */}
      {files.length > 0 && machine === null && !atTheComputer() && (
        <div className="sent-files">
          {files.map((entry) => (
            <span key={entry.path} className="attach-chip" title={entry.path}>
              <Icon name="file" size={14} />
              <span className="attach-name">{entry.name}</span>
            </span>
          ))}
        </div>
      )}
      {files.length > 0 && machine === null && atTheComputer() && (
        <div className="sent-files">
          {files.map((entry) => (
            <button
              key={entry.path}
              type="button"
              className="attach-chip attach-open"
              title={`Open ${entry.path}`}
              // Its menu: open it, show it in its folder, copy its path (see ContextMenu).
              data-file-path={entry.path}
              data-file-name={entry.name}
              data-file-thread={thread}
              onClick={() => void openAttached(thread, entry.path, false)}
            >
              <Icon name="file" size={14} />
              <span className="attach-name">{entry.name}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Whether files dropped now have a message box to land in. */
function takesFiles(): boolean {
  const state = getState();
  return state.view === "chat" && state.phase !== "starting" && state.accounts.length > 0;
}

/**
 * Whether the message box on screen can be given files: on this computer,
 * or sent to the thread's computer (not while it is off, or Octet there
 * cannot take them; a drop there is answered with one sentence, and nothing
 * invites it).
 */
function invitesFiles(): boolean {
  return takesFiles() && takesFilesIn(getState(), attachKey());
}

/**
 * Files dragged onto the window are attached to the message being written.
 * Where the program reports the drop itself, the files come with their paths
 * and are used where they are; where the page is handed the files instead,
 * the program saves a copy of each first.
 */
export function DropZone() {
  const [over, setOver] = useState(false);

  useEffect(() => {
    /** The program tells about drops itself, so the page's own events are not acted on twice. */
    let fromProgram = false;
    /** How many elements the drag is inside of: leaving one of them is not leaving the window. */
    let depth = 0;
    const withFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") ?? false;

    const onEnter = (event: DragEvent) => {
      if (!withFiles(event)) return;
      depth += 1;
      if (!fromProgram && invitesFiles()) setOver(true);
    };
    const onLeave = (event: DragEvent) => {
      if (!withFiles(event)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0 && !fromProgram) setOver(false);
    };
    // A file dropped on the window must never replace the app with that file.
    const onOver = (event: DragEvent) => event.preventDefault();
    const onDrop = (event: DragEvent) => {
      event.preventDefault();
      depth = 0;
      if (fromProgram) return;
      setOver(false);
      const files = [...(event.dataTransfer?.files ?? [])];
      if (files.length > 0 && takesFiles()) void attachData(attachKey(), files);
    };
    window.addEventListener("dragenter", onEnter);
    window.addEventListener("dragleave", onLeave);
    window.addEventListener("dragover", onOver);
    window.addEventListener("drop", onDrop);

    let stop: (() => void) | null = null;
    let gone = false;
    backend()
      .then((api) =>
        api.onFileDrop({
          over: (dragging) => {
            fromProgram = true;
            setOver(dragging && invitesFiles());
          },
          dropped: (paths) => {
            fromProgram = true;
            if (!takesFiles()) return;
            const current = getState();
            const activeId = current.selected;
            const activeThread = activeId !== null ? current.threads[activeId] : undefined;
            const remote = activeId !== null && (current.home[activeId] ?? null) !== null;
            const readOnlyOrArchived =
              activeThread === undefined ||
              activeThread.meta.archived ||
              activeThread.meta.read_only ||
              activeThread.meta.parent !== null ||
              activeThread.meta.no_project === true;
            void routeDroppedPaths(paths, {
              classifyPaths: api.classifyPaths,
              attachFiles: (files) => attachPaths(attachKey(), files),
              activeThreadId: activeId,
              remote,
              canExtraDirs: activeId !== null && canExtraDirs(current, activeId),
              readOnlyOrArchived,
              linkDirs: (threadId, dirs) => addThreadExtraDirs(threadId, dirs),
              toast: (message) => toast("info", message),
            });
          },
        }),
      )
      .then(
        (unlisten) => {
          if (gone) unlisten();
          else stop = unlisten;
        },
        // No word from the program about drops: the page's own events still work.
        () => undefined,
      );

    return () => {
      gone = true;
      stop?.();
      window.removeEventListener("dragenter", onEnter);
      window.removeEventListener("dragleave", onLeave);
      window.removeEventListener("dragover", onOver);
      window.removeEventListener("drop", onDrop);
    };
  }, []);

  if (!over) return null;
  return (
    <div className="drop-overlay" role="status">
      <div className="drop-overlay-box">
        <Icon name="clip" size={22} />
        Drop files to attach, or folders to add as extra context
      </div>
    </div>
  );
}
