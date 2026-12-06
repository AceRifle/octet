// The strip under the box of a new thread, as T3 Code's BranchToolbar has it
// (MIT, see THIRD-PARTY-NOTICES.md): at the left one control whose menu has
// "Run on" (this computer and each computer of the Connect) and "Workspace"
// (the project folder, its own copy, or decide), then the project folder, and
// at the right the folder's branch, then the permission mode (T3 Code's
// ComposerContextPermissions). A started thread has the strip too, with only
// its branch and the permission mode. No screen in here: runstrip.test.ts.

import { permissionChip, USUAL_PERMISSION } from "./composerbar";
import { PERMISSIONS } from "./format";
import type { Isolation, PermissionMode } from "./types";

/** Where a new thread makes its changes, in the order the menu lists them. */
export const ISOLATIONS: readonly { isolation: Isolation; label: string; about: string }[] = [
  { isolation: "folder", label: "The project folder", about: "Changes are made directly in your folder" },
  {
    isolation: "copy",
    label: "Its own copy",
    about: "A separate copy on its own branch; your folder is untouched until you merge",
  },
  { isolation: "auto", label: "Decide for me", about: "Its own copy when another thread is working in the same folder" },
];

export const RUN_ON = "Run on";
export const WORKSPACE = "Workspace";

/** A computer that can be chosen to run on. */
export interface RunPlace {
  id: string;
  name: string;
  /** Why it cannot be reached now; `null`: it can. */
  away: string | null;
}

export interface StripInput {
  /** What this computer is called here ("This PC", or the stand-in's name on a phone). */
  here: string;
  /** The other computers a thread can be started on. */
  machines: readonly RunPlace[];
  /** The computer chosen; `null`: this one. */
  runsOn: string | null;
  /** A thread can be started on another computer from here. */
  offersRunsOn: boolean;
  isolation: Isolation;
  /** The next thread has no project folder: it has no workspace to choose. */
  noProject: boolean;
  /** Said in the tooltip of another computer that can be chosen. */
  keepsWorking: string;
}

export interface StripItem {
  key: string;
  label: string;
  /** Said on the row that is hovered (or chosen), as T3 Code's descriptions. */
  about: string | null;
  icon: "computer" | "folder" | "folder-git-2" | "scale";
  selected: boolean;
  disabled: boolean;
}

export interface StripGroup {
  label: string;
  kind: "run_on" | "workspace";
  items: StripItem[];
}

export interface StripMenu {
  /** The control's words. */
  label: string;
  icon: StripItem["icon"];
  title: string;
  groups: StripGroup[];
  /** The control is warned about (the computer chosen is away). */
  warn: boolean;
}

const WORKSPACE_ICON: Record<Isolation, StripItem["icon"]> = { folder: "folder", copy: "folder-git-2", auto: "scale" };

/** The strip's control and its menu; `null` when there is nothing to choose. */
export function stripMenu(input: StripInput): StripMenu | null {
  const groups: StripGroup[] = [];
  const chosen = input.runsOn !== null ? input.machines.find((machine) => machine.id === input.runsOn) : undefined;
  const offersRunOn = input.offersRunsOn || input.runsOn !== null;
  if (offersRunOn) {
    groups.push({
      label: RUN_ON,
      kind: "run_on",
      items: [
        { key: "here", label: input.here, about: null, icon: "computer", selected: chosen === undefined, disabled: false },
        ...input.machines.map((machine) => ({
          key: machine.id,
          label: machine.name,
          about: machine.away ?? input.keepsWorking,
          icon: "computer" as const,
          selected: machine.id === chosen?.id,
          disabled: machine.away !== null && machine.id !== chosen?.id,
        })),
      ],
    });
  }
  if (!input.noProject) {
    groups.push({
      label: WORKSPACE,
      kind: "workspace",
      items: ISOLATIONS.map((entry) => ({
        key: entry.isolation,
        label: entry.label,
        about: entry.about,
        icon: WORKSPACE_ICON[entry.isolation],
        selected: entry.isolation === input.isolation,
        disabled: false,
      })),
    });
  }
  if (groups.length === 0) return null;
  const workspace = ISOLATIONS.find((entry) => entry.isolation === input.isolation) ?? ISOLATIONS[0]!;
  const place = chosen?.name ?? input.here;
  const label = !offersRunOn ? workspace.label : input.noProject ? place : `${place} · ${workspace.label}`;
  return {
    label,
    icon: offersRunOn && (chosen !== undefined || input.noProject) ? "computer" : WORKSPACE_ICON[workspace.isolation],
    title: [offersRunOn ? `Runs on ${place}` : null, input.noProject ? null : `Works in: ${workspace.label.toLowerCase()}`]
      .filter(Boolean)
      .join(" · "),
    groups,
    warn: chosen !== undefined && chosen.away !== null,
  };
}

// ───────────────────────── what the strip holds ─────────────────────────

export interface StripPlace {
  /** A thread that exists; `false`: the next new thread. */
  started: boolean;
  /** No account anywhere to send with: the box says so, and has no strip (as before). */
  noAccount: boolean;
  /** Connect's copy of the thread's computer is read: nothing in it can be changed from here. */
  reading: boolean;
  /** The thread's agent can only read. */
  readOnly: boolean;
  /** The phone layout (lib/narrow.ts). */
  narrow: boolean;
}

/** The strip's permission control: the mode to choose, or "Read-only" said as plain text. */
export type StripPermission = "choose" | "read-only";

export interface StripContents {
  /** The strip is under the box. */
  shown: boolean;
  /** "Run on"/"Workspace" and the project folder: what can still be chosen before the thread starts. */
  choices: boolean;
  /** The branch, at the right, when the folder is in git. */
  branch: boolean;
  /** At the right end; `null`: not in the strip (the footer's chip has it, as before). */
  permission: StripPermission | null;
  /** The permission control shows its mark alone (its name is said to a screen reader). */
  compact: boolean;
}

const NO_STRIP: StripContents = { shown: false, choices: false, branch: false, permission: null, compact: false };

/**
 * What the strip under the box holds. A new thread: as before, with the
 * permission mode at the right end. A started thread: T3 Code shows no strip
 * there (`shouldShowComposerContextStrip` is true only for a new thread unless
 * a setting keeps it), so it holds the branch and the permission mode alone.
 * Where nothing in the thread can be changed from here it has no strip.
 */
export function stripContents(place: StripPlace): StripContents {
  if (place.noAccount) return NO_STRIP;
  if (place.started && place.reading) return NO_STRIP;
  const permission: StripPermission | null = place.reading ? null : place.readOnly ? "read-only" : "choose";
  return {
    shown: true,
    choices: !place.started,
    branch: false,
    permission,
    // In the phone layout a new thread's strip is full (T3 Code's compact strip drops its labels).
    compact: place.narrow && !place.started && permission === "choose",
  };
}

/** Where a started thread's branch is read: its own copy's, the project folder's, or none (no project). */
export type ThreadBranch = { copy: string } | "folder" | null;

export function threadBranch(meta: { workspace?: { branch: string } | null; no_project?: boolean }): ThreadBranch {
  if (meta.workspace) return { copy: meta.workspace.branch };
  return meta.no_project === true ? null : "folder";
}

/** The branch's tooltip. */
export function branchTitle(branch: string, ownCopy: boolean): string {
  return ownCopy ? `It works in its own copy, on the branch ${branch}` : `The project folder is on the branch ${branch}`;
}

export const PERMISSIONS_LABEL = "Permissions";

export interface PermissionControl {
  label: string;
  /** The tooltip (T3 Code's "Permissions"). */
  title: string;
  /** Said by a screen reader (T3 Code's "Permissions: {label}"). */
  ariaLabel: string;
  /** Not the usual mode: drawn in the text's colour, not the strip's muted one (T3 Code's emphasized chip). */
  set: boolean;
  /** "Full auto": in the warning colour, as the footer's chip was. */
  warn: boolean;
}

/** The control at the strip's right end. */
export function permissionControl(mode: PermissionMode, permission: StripPermission): PermissionControl {
  if (permission === "read-only") {
    // Plain text, with the title the footer's chip had.
    const chip = permissionChip(mode, true);
    return { label: chip.label, title: chip.title, ariaLabel: chip.title, set: false, warn: false };
  }
  const label = permissionChip(mode, false).label;
  return {
    label,
    title: PERMISSIONS_LABEL,
    ariaLabel: `${PERMISSIONS_LABEL}: ${label}`,
    set: mode !== USUAL_PERMISSION,
    warn: mode === "full_auto",
  };
}

export interface PermissionRow {
  mode: PermissionMode;
  label: string;
  /** Said on the row that is hovered or focused. */
  about: string;
  selected: boolean;
}

/** The control's menu: one row per mode, the same modes, words and order as the model control's. */
export function permissionRows(mode: PermissionMode): PermissionRow[] {
  return PERMISSIONS.map((entry) => ({ mode: entry.mode, label: entry.label, about: entry.about, selected: entry.mode === mode }));
}
