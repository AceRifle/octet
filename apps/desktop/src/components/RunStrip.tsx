// The strip under the box, as T3 Code's BranchToolbar has it (MIT, see
// THIRD-PARTY-NOTICES.md). A new thread: one control whose menu has "Run on"
// and "Workspace", then the project folder, and at the right the folder's
// branch when it is in git, then the permission mode (T3 Code's
// ComposerContextPermissions). A started thread: its branch and the
// permission mode alone. lib/runstrip.ts says what the strip and the menus hold.

import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";

import { awayShort, type MachineState } from "../lib/machines";
import {
  PERMISSIONS_LABEL,
  permissionControl,
  permissionRows,
  stripMenu,
  type PermissionRow,
  type StripContents,
  type StripItem,
  type StripPermission,
} from "../lib/runstrip";
import {
  chooseIsolation,
  choosePermission,
  chooseRunsOn,
  draftFolderOn,
  draftOf,
  hereName,
  offersRunsOn,
  runsOnNow,
  useSay,
  useStore,
} from "../lib/store";
import type { Isolation, PermissionMode, ThreadMeta } from "../lib/types";
import { hereLabel } from "../lib/words";
import { PERMISSION_ICON } from "./ComposerModelPicker";
import { ProjectPicker, RemoteProjectPicker } from "./Pickers";
import { Icon, Popover } from "./ui";

/** T3 Code's RunContextSelector: where the next thread runs, and where it makes its changes. */
function RunContext() {
  const machines = useStore((state) => state.machines);
  const here = hereLabel(useStore(hereName));
  const say = useSay();
  const runsOn = useStore(runsOnNow);
  const offers = useStore(offersRunsOn);
  const isolation = useStore((state) => draftOf(state).isolation);
  const noProject = useStore((state) => draftFolderOn(state, runsOnNow(state)).kind === "none");
  const [hovered, setHovered] = useState<string | null>(null);
  const menu = stripMenu({
    here,
    machines: Object.values(machines).map((machine) => ({ id: machine.id, name: machine.name, away: awayShort(machine) })),
    runsOn,
    offersRunsOn: offers,
    isolation,
    noProject,
    keepsWorking: say("It keeps working when this PC is off."),
  });
  if (menu === null) return null;
  const choose = (kind: "run_on" | "workspace", item: StripItem) => {
    if (kind === "run_on") chooseRunsOn(item.key === "here" ? null : item.key);
    else chooseIsolation(item.key as Isolation);
  };
  return (
    <Popover
      width={300}
      side="top"
      sheet
      label="Where it runs"
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`cc cc-xs strip-run ${open ? "cc-open" : ""} ${menu.warn ? "cc-warn" : ""}`}
          title={menu.title}
          aria-expanded={open}
          onClick={() => {
            setHovered(null);
            toggle();
          }}
        >
          <Icon name={menu.icon} size={12} />
          <span className="cc-text">{menu.label}</span>
          <Icon name="down" size={12} className="cc-caret" />
        </button>
      )}
    >
      {(close) => (
        <div className="menu" role="menu" onMouseLeave={() => setHovered(null)}>
          {menu.groups.map((group, index) => (
            <div key={group.kind} role="group" aria-label={group.label}>
              {index > 0 && <div className="menu-separator" role="separator" />}
              <p className="menu-group-label">{group.label}</p>
              {group.items.map((item) => {
                const key = `${group.kind}:${item.key}`;
                // The description only on the row that is hovered, as T3 Code's.
                const about = hovered === key ? item.about : null;
                return (
                  <button
                    key={item.key}
                    type="button"
                    role="menuitemradio"
                    aria-checked={item.selected}
                    disabled={item.disabled}
                    title={item.about ?? undefined}
                    className={`menu-item menu-radio ${item.selected ? "menu-radio-on" : ""}`}
                    onMouseEnter={() => setHovered(key)}
                    onFocus={() => setHovered(key)}
                    onClick={() => {
                      choose(group.kind, item);
                      close();
                    }}
                  >
                    <Icon name={item.icon} size={12} className="menu-item-icon" />
                    <span className="menu-item-text">
                      <span>{item.label}</span>
                      {about !== null && <span className="menu-item-about">{about}</span>}
                    </span>
                    {item.selected && <Icon name="check" size={14} className="menu-check" />}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      )}
    </Popover>
  );
}

/**
 * T3 Code's ComposerContextPermissions: at the strip's right end, the mode's mark and name
 * (no caret), the tooltip "Permissions", and a menu opening upward with a row per mode.
 * A read-only thread has "Read-only" here as plain text.
 */
export function PermissionControl({
  mode,
  permission,
  compact,
}: {
  mode: PermissionMode;
  permission: StripPermission;
  compact: boolean;
}) {
  const control = permissionControl(mode, permission);
  if (permission === "read-only") {
    return (
      <span className="strip-perm">
        <span className="cc cc-xs cc-static" title={control.title} aria-label={control.ariaLabel}>
          <Icon name="eye" size={12} />
          <span className="cc-text">{control.label}</span>
        </span>
      </span>
    );
  }
  const marks = [control.set ? "cc-set" : "", control.warn ? "cc-warn" : ""].filter(Boolean).join(" ");
  return (
    <span className="strip-perm">
      <Popover
        width={288}
        align="end"
        side="top"
        sheet
        label={PERMISSIONS_LABEL}
        button={({ open, toggle }) => (
          <button
            type="button"
            className={`cc cc-xs ${marks} ${open ? "cc-open" : ""}`}
            title={control.title}
            aria-label={control.ariaLabel}
            aria-expanded={open}
            aria-haspopup="menu"
            onClick={toggle}
          >
            <Icon name={PERMISSION_ICON[mode]} size={12} />
            {/* In a full strip the mark alone (T3 Code's compact strip); the label above names it to a screen reader. */}
            {!compact && <span className="cc-text">{control.label}</span>}
          </button>
        )}
      >
        {(close) => <PermissionMenu mode={mode} onChosen={close} />}
      </Popover>
    </span>
  );
}

/** A click on a row: the same as before, the next thread's mode or the open thread's (`choosePermission`). */
export function chooseRow(row: PermissionRow): void {
  if (!row.selected) choosePermission(row.mode);
}

/** The control's menu: the heading "Permissions", then a row per mode with its mark, name and a check. */
function PermissionMenu({ mode, onChosen }: { mode: PermissionMode; onChosen: () => void }) {
  const [hovered, setHovered] = useState<PermissionMode | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const rows = permissionRows(mode);
  // The keyboard starts on the mode chosen, as T3 Code's menu does.
  useEffect(() => {
    list.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
  }, []);
  const onKey = (event: ReactKeyboardEvent) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const items = [...(list.current?.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]') ?? [])];
    const at = items.findIndex((item) => item === document.activeElement);
    const next = items[(at + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length];
    if (next === undefined) return;
    event.preventDefault();
    next.focus();
  };
  return (
    <div className="menu" role="menu" aria-label={PERMISSIONS_LABEL} ref={list} onKeyDown={onKey} onMouseLeave={() => setHovered(null)}>
      <p className="menu-group-label" aria-hidden="true">
        {PERMISSIONS_LABEL}
      </p>
      {rows.map((row) => (
        <button
          key={row.mode}
          type="button"
          role="menuitemradio"
          aria-checked={row.selected}
          aria-description={row.about}
          className={`menu-item menu-radio ${row.selected ? "menu-radio-on" : ""}`}
          onMouseEnter={() => setHovered(row.mode)}
          onFocus={() => setHovered(row.mode)}
          onClick={() => {
            chooseRow(row);
            onChosen();
          }}
        >
          <Icon name={PERMISSION_ICON[row.mode]} size={12} className="menu-item-icon" />
          <span className="menu-item-text">
            <span>{row.label}</span>
            {/* The description only on the row hovered or focused, as T3 Code's. */}
            {hovered === row.mode && <span className="menu-item-about">{row.about}</span>}
          </span>
          {row.selected && <Icon name="check" size={14} className="menu-check" />}
        </button>
      ))}
    </div>
  );
}

/**
 * Under the box. A new thread: where it runs, its project folder, and the
 * permission mode. A started thread: its permission mode alone.
 */
export function RunStrip({
  machine,
  canFolders,
  contents,
  mode,
  thread,
}: {
  machine: MachineState | undefined;
  canFolders: boolean;
  contents: StripContents;
  mode: PermissionMode;
  /** The started thread; `null`: the next new thread. */
  thread: ThreadMeta | null;
}) {
  return (
    <div className="strip" role="group" aria-label={thread === null ? "Where it will run" : "Permissions"}>
      {contents.choices && (
        <>
          <RunContext />
          {machine === undefined ? (
            <ProjectPicker look="strip" />
          ) : canFolders ? (
            <RemoteProjectPicker machine={machine} look="strip" />
          ) : null}
        </>
      )}
      {contents.permission !== null && <PermissionControl mode={mode} permission={contents.permission} compact={contents.compact} />}
    </div>
  );
}
