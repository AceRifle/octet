// Bring in a chat from Claude Code or Codex: the chats those programs keep on
// this computer, to choose one from. It becomes an Octet thread.

import { useEffect, useMemo, useState } from "react";

import { ago, shortPath } from "../lib/format";
import { filterImportable, IMPORT_SOURCES, importSourceName } from "../lib/library";
import { importChat, loadImportable, useStore } from "../lib/store";
import type { ImportableChat } from "../lib/types";
import { Button, Dialog, Spinner } from "./ui";

const keyOf = (chat: ImportableChat) => `${chat.source}\n${chat.id}`;

export function ImportDialog({ onClose }: { onClose: () => void }) {
  const home = useStore((state) => state.info?.home ?? null);
  /** `null` until the list has arrived. */
  const [chats, setChats] = useState<ImportableChat[] | null>(null);
  /** Why there is no list. */
  const [problem, setProblem] = useState<string | null>(null);
  const [source, setSource] = useState<string | null>(null);
  const [text, setText] = useState("");
  /** The chat being brought in. */
  const [busy, setBusy] = useState<string | null>(null);
  /** The chat that could not be brought in, and why. */
  const [failed, setFailed] = useState<{ key: string; why: string } | null>(null);

  useEffect(() => {
    let current = true;
    loadImportable().then(
      (list) => current && setChats(list),
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, []);

  const shown = useMemo(() => filterImportable(chats ?? [], source, text), [chats, source, text]);

  const bring = async (chat: ImportableChat) => {
    if (busy !== null) return;
    setBusy(keyOf(chat));
    setFailed(null);
    const why = await importChat(chat);
    setBusy(null);
    if (why === null) onClose();
    else setFailed({ key: keyOf(chat), why });
  };

  return (
    <Dialog wide title="Bring in a chat from Claude Code or Codex" onClose={onClose} actions={<Button onClick={onClose}>Close</Button>}>
      <p>The chat is copied into Octet; the original stays where it is. The next message continues it on any model.</p>
      {problem !== null ? (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      ) : chats === null ? (
        <p className="starting">
          <Spinner /> Looking for chats on this computer…
        </p>
      ) : chats.length === 0 ? (
        <p className="import-none">No chats from Claude Code or Codex were found on this computer.</p>
      ) : (
        <>
          <div className="import-filter">
            <input
              className="text-input"
              type="search"
              value={text}
              autoFocus
              spellCheck={false}
              placeholder="Filter by title or folder"
              aria-label="Filter by title or folder"
              onChange={(event) => setText(event.target.value)}
            />
            <div className="segments" role="group" aria-label="Which program">
              {[{ id: null as string | null, name: "All" }, ...IMPORT_SOURCES].map((entry) => (
                <button
                  key={entry.id ?? "all"}
                  type="button"
                  className={`segment ${source === entry.id ? "segment-selected" : ""}`}
                  aria-pressed={source === entry.id}
                  onClick={() => setSource(entry.id)}
                >
                  {entry.name}
                </button>
              ))}
            </div>
          </div>
          {shown.length === 0 ? (
            <p className="import-none">No chat matches.</p>
          ) : (
            <ul className="import-list">
              {shown.map((chat) => {
                const key = keyOf(chat);
                return (
                  <li key={key} className="import-chat">
                    <div className="import-text">
                      <p className="import-title">{chat.title}</p>
                      <p className="import-about">
                        {importSourceName(chat.source)} · {chat.messages} {chat.messages === 1 ? "message" : "messages"} ·{" "}
                        {ago(chat.updated_at)}
                      </p>
                      <p className="import-about import-folder" title={chat.project_dir ?? undefined}>
                        {chat.project_dir ? shortPath(chat.project_dir, home) : "No project folder recorded"}
                      </p>
                      {failed?.key === key && (
                        <p className="import-problem" role="alert">
                          {failed.why}
                        </p>
                      )}
                    </div>
                    {busy === key ? (
                      <span className="import-busy">
                        <Spinner size={12} /> Bringing in…
                      </span>
                    ) : (
                      <Button
                        size="small"
                        disabled={busy !== null}
                        aria-label={`Bring in “${chat.title}”`}
                        onClick={() => void bring(chat)}
                      >
                        Bring in
                      </Button>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </>
      )}
    </Dialog>
  );
}
