// Lightweight Ctrl+Tab recent-thread switcher overlay.

import { folderName } from "../lib/format";
import { projectNameOf, useStore } from "../lib/store";
import type { ThreadSnapshot } from "../lib/types";

export interface RecentSwitcherProps {
  threads: readonly ThreadSnapshot[];
  index: number;
  onSelect: (id: string) => void;
  onCancel: () => void;
}

export function RecentSwitcher({ threads, index, onSelect, onCancel }: RecentSwitcherProps) {
  const names = useStore((state) => {
    const map: Record<string, string> = {};
    for (const thread of threads) {
      if (thread.meta.no_project === true) map[thread.meta.id] = "No project";
      else map[thread.meta.id] = projectNameOf(state, thread.meta.project_dir, state.home[thread.meta.id] ?? null) || folderName(thread.meta.project_dir);
    }
    return map;
  });

  if (threads.length === 0) return null;

  return (
    <div className="recent-switcher-backdrop" onMouseDown={onCancel} role="presentation">
      <div
        className="recent-switcher"
        role="listbox"
        aria-label="Recent threads"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="recent-switcher-head">Recent threads</div>
        {threads.map((thread, i) => {
          const active = i === index;
          const status = thread.meta.status;
          const dotClass =
            status === "running"
              ? "dot-running"
              : status === "waiting_approval"
                ? "dot-asks"
                : status === "error"
                  ? "dot-failed"
                  : "dot-idle";
          return (
            <button
              key={thread.meta.id}
              type="button"
              role="option"
              aria-selected={active}
              className={`recent-switcher-row ${active ? "recent-switcher-row-active" : ""}`}
              onClick={() => onSelect(thread.meta.id)}
            >
              <span className={`dot ${dotClass}`} aria-hidden="true" />
              <span className="recent-switcher-title">{thread.meta.title || "New thread"}</span>
              <span className="recent-switcher-project">{names[thread.meta.id] ?? ""}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
