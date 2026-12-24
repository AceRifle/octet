// Read-only side question drawer beside a thread (capability `side_question`).
// Starts with a snapshot of the main thread's history, has its own independent
// model picker, and never alters the main thread or its files.

import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

import { isImeEvent } from "../lib/ime";
import { sideOnlyEvents } from "../lib/sidequestion";
import {
  catalogOf,
  interrupt,
  machineOf,
  resetSideQuestion,
  sendSideQuestion,
  setSideDraft,
  setThreadModel,
  useStore,
} from "../lib/store";
import type { Item } from "../lib/transcript";
import type { Target, ThreadSnapshot } from "../lib/types";
import { Markdown } from "./Markdown";
import { Button, Icon, Spinner } from "./ui";

function targetKey(target: Target): string {
  return `${target.provider}::${target.model}`;
}

function parseTargetKey(key: string): Target | null {
  const sep = key.indexOf("::");
  if (sep <= 0) return null;
  return { provider: key.slice(0, sep), model: key.slice(sep + 2) };
}

export function SideQuestionPane({
  thread,
  onClose,
}: {
  thread: ThreadSnapshot;
  onClose: () => void;
}) {
  const parentId = thread.meta.id;
  const machine = useStore((state) => machineOf(state, parentId));
  const catalog = useStore((state) => catalogOf(state, machine?.id ?? null));
  const defaultSideTarget = useStore((state) => state.settings?.side_question_target ?? null);
  const sideId = useStore((state) => state.sideThreadByParent[parentId] ?? null);
  const sideThread = useStore((state) => (sideId !== null ? (state.threads[sideId] ?? null) : null));
  const transcript = useStore((state) => (sideId !== null ? (state.transcripts[sideId] ?? null) : null));
  const draft = useStore((state) => state.sideDraftByParent[parentId] ?? "");

  // Independent model choice before the first side question is created; once a
  // side thread exists, its own `meta.target` is the source of truth.
  const [chosenTarget, setChosenTarget] = useState<Target>(() => ({ ...(defaultSideTarget ?? thread.meta.target) }));
  const [sending, setSending] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const followingRef = useRef(true);

  useEffect(() => {
    if (sideThread === null) {
      setChosenTarget({ ...(defaultSideTarget ?? thread.meta.target) });
    }
  }, [parentId, sideThread, defaultSideTarget, thread.meta.target]);

  useEffect(() => {
    followingRef.current = true;
    inputRef.current?.focus();
  }, [parentId, sideId]);

  const activeTarget = sideThread?.meta.target ?? chosenTarget;
  const busy = sideThread !== null && (sideThread.meta.status === "running" || sideThread.meta.status === "waiting_approval");

  const visibleItems = useMemo<Item[]>(() => {
    if (transcript === null) return [];
    return sideOnlyEvents(transcript.items, sideThread?.meta.side_history_seq);
  }, [transcript, sideThread?.meta.side_history_seq]);

  const streamingText = transcript?.streaming ?? "";

  useEffect(() => {
    if (!followingRef.current) return;
    let rafId = requestAnimationFrame(() => {
      rafId = 0;
      const el = scrollRef.current;
      if (el && followingRef.current) el.scrollTop = el.scrollHeight;
    });
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
    };
  }, [visibleItems.length, streamingText, busy]);

  const modelGroups = useMemo(() => {
    const groups: { provider: string; label: string; models: { id: string; label: string }[] }[] = [];
    const seen = new Set<string>();
    for (const entry of catalog) {
      const models = entry.models.map((m) => ({
        id: m.id,
        label: m.name?.trim() || m.id,
      }));
      if (models.length === 0) continue;
      for (const m of models) seen.add(`${entry.provider}::${m.id}`);
      groups.push({ provider: entry.provider, label: entry.name || entry.provider, models });
    }
    const currentKey = targetKey(activeTarget);
    if (!seen.has(currentKey)) {
      groups.unshift({
        provider: activeTarget.provider,
        label: activeTarget.provider,
        models: [{ id: activeTarget.model, label: activeTarget.model }],
      });
    }
    return groups;
  }, [catalog, activeTarget]);

  const onModelChange = async (value: string) => {
    const next = parseTargetKey(value);
    if (next === null) return;
    setChosenTarget(next);
    if (sideThread !== null) {
      await setThreadModel(sideThread.meta.id, next);
    }
  };

  const handleSend = async () => {
    const text = draft.trim();
    if (text === "" || sending) return;
    followingRef.current = true;
    setSending(true);
    const ok = await sendSideQuestion(parentId, text, sideThread === null ? { target: chosenTarget } : undefined);
    setSending(false);
    if (ok) {
      setSideDraft(parentId, "");
      inputRef.current?.focus();
    }
  };

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (isImeEvent(event)) return;
    if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
      event.preventDefault();
      void handleSend();
    }
  };

  const handleNew = () => {
    resetSideQuestion(parentId);
    inputRef.current?.focus();
  };

  return (
    <aside className="side-question-pane" aria-label="Side question">
      <header className="side-question-head">
        <div className="side-question-title-row">
          <span className="side-question-title">Side question</span>
          <div className="side-question-actions">
            <Button
              kind="quiet"
              size="small"
              onClick={handleNew}
              disabled={sending}
              title="Start a fresh side question with the latest main thread history"
            >
              New
            </Button>
            <Button kind="quiet" size="small" onClick={onClose} title="Close side question" aria-label="Close side question">
              <Icon name="x" size={14} />
            </Button>
          </div>
        </div>
        <div className="side-question-model-row">
          <label className="side-question-model-label" htmlFor="side-question-model">
            Model
          </label>
          <select
            id="side-question-model"
            className="side-question-model-select"
            value={targetKey(activeTarget)}
            onChange={(event) => void onModelChange(event.target.value)}
            disabled={busy || sending}
          >
            {modelGroups.map((group) => (
              <optgroup key={group.provider} label={group.label}>
                {group.models.map((m) => (
                  <option key={`${group.provider}::${m.id}`} value={`${group.provider}::${m.id}`}>
                    {m.label}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        </div>
      </header>

      <div className="side-question-hint" role="note">
        Started with this thread&apos;s history (read-only — does not change the main thread)
      </div>

      <div
        className="side-question-messages"
        ref={scrollRef}
        onScroll={(event) => {
          const el = event.currentTarget;
          followingRef.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 40;
        }}
      >
        {visibleItems.length === 0 && streamingText === "" && !busy && (
          <p className="side-question-empty">
            Ask a quick question about this conversation, or type <code>/btw …</code> in the main box.
          </p>
        )}
        {visibleItems.map((item) => {
          if (item.type === "user") {
            return (
              <div key={item.key} className="side-question-msg side-question-msg-user">
                <div className="side-question-msg-body">{item.text}</div>
              </div>
            );
          }
          if (item.type === "assistant") {
            return (
              <div key={item.key} className="side-question-msg side-question-msg-ai">
                <Markdown text={item.text} />
              </div>
            );
          }
          if (item.type === "error") {
            return (
              <div key={item.key} className="side-question-msg side-question-msg-error" role="alert">
                {item.message}
              </div>
            );
          }
          return null;
        })}
        {streamingText !== "" && (
          <div className="side-question-msg side-question-msg-ai">
            <Markdown text={streamingText} />
          </div>
        )}
        {busy && streamingText === "" && (
          <div className="side-question-working" aria-live="polite">
            <Spinner size={12} /> Thinking…
          </div>
        )}
      </div>

      <div className="side-question-composer">
        <textarea
          ref={inputRef}
          className="side-question-input"
          rows={3}
          placeholder="Ask a read-only side question… (Enter to send)"
          value={draft}
          onChange={(event) => setSideDraft(parentId, event.target.value)}
          onKeyDown={handleKeyDown}
        />
        <div className="side-question-composer-foot">
          {busy && sideThread !== null ? (
            <Button size="small" onClick={() => interrupt(sideThread.meta.id)}>
              Stop
            </Button>
          ) : (
            <Button
              kind="primary"
              size="small"
              disabled={draft.trim() === "" || sending}
              onClick={() => void handleSend()}
            >
              Send
            </Button>
          )}
        </div>
      </div>
    </aside>
  );
}
