// The model control in the message box's footer and its popover, as T3 Code's
// ProviderModelPicker and ModelPickerContent have them (MIT, see
// THIRD-PARTY-NOTICES.md): a column of providers on the left (Model Profiles
// first), the list with "Search models..." over it, the effort column beside
// it, notices under the list, and a footer with the permission modes and
// "Manage accounts…". lib/picker.ts says what is listed; this draws it.
// (The automation editor keeps the plain pickers of Pickers.tsx.)

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";

import { UNTRIED_ABOUT, UNTRIED_TAG } from "../lib/accounts";
import { permissionChip } from "../lib/composerbar";
import { asListed, PERMISSIONS, profileRowLabel } from "../lib/format";
import { isImeEvent } from "../lib/ime";
import {
  API_MARK,
  effortColumn,
  emptyWords,
  listHeader,
  nextEntry,
  pickerColumn,
  pickerMove,
  pickerNotices,
  pickerRows,
  PROFILE_ABOUT,
  PROFILES_KEY,
  SEARCH_PLACEHOLDER,
  searchRows,
  selectedEntry,
  triggerWords,
  withModel,
  type ColumnEntry,
  type PickerFocus,
  type PickerInput,
  type PickerNotice,
  type PickerRow,
} from "../lib/picker";
import {
  accountsOf,
  askInstall,
  catalogOf,
  changeSettings,
  checkCatalog,
  chooseAccount,
  choosePermission,
  chooseProfile,
  chooseTarget,
  installsOn,
  loadProgramsThere,
  openSettings,
  profilesOf,
  refreshCatalog,
  showProviderInstall,
  signIn,
  useStore,
} from "../lib/store";
import { offeredFor, readsCopy } from "../lib/machines";
import type { PermissionMode, Profile, ProviderVersion, Target } from "../lib/types";
import { notInstalledIds } from "../lib/providerinstall";
import { ProviderIcon } from "./ProviderIcon";
import { Icon, Popover, Switch, type IconName } from "./ui";

/** Each permission mode's mark, as T3 Code's segmented control shows them. */
export const PERMISSION_ICON: Record<PermissionMode, IconName> = {
  ask: "lock",
  accept_edits: "pen-line",
  plan: "list-checks",
  full_auto: "shield-off",
};

/** A provider's mark with an account's initials on its corner. */
function MarkWithBadge({ provider, name, badge, size = 16 }: { provider: string; name?: string | null; badge: string | null; size?: number }) {
  return (
    <span className="mark-badged" aria-hidden="true">
      <ProviderIcon provider={provider} name={name} size={size} />
      {badge !== null && <span className="mark-badge">{badge}</span>}
    </span>
  );
}

// ───────────────────────── permissions ─────────────────────────

/** T3 Code's ComposerPermissionsSection: a segmented row of the modes, the one hovered (or chosen) said under it. */
export function PermissionsSection({
  mode,
  readOnly,
  onChoose,
}: {
  mode: PermissionMode;
  readOnly: boolean;
  onChoose: (mode: PermissionMode) => void;
}) {
  const [hovered, setHovered] = useState<PermissionMode | null>(null);
  const shown = PERMISSIONS.find((entry) => entry.mode === (hovered ?? mode)) ?? PERMISSIONS[0]!;
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    row.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
  }, []);
  const onKey = (event: ReactKeyboardEvent) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    const at = PERMISSIONS.findIndex((entry) => entry.mode === mode);
    const next = PERMISSIONS[(at + (event.key === "ArrowRight" ? 1 : -1) + PERMISSIONS.length) % PERMISSIONS.length]!;
    onChoose(next.mode);
    requestAnimationFrame(() => row.current?.querySelector<HTMLButtonElement>(`[data-mode="${next.mode}"]`)?.focus());
  };
  return (
    <div className="perm">
      <p className="perm-title">Permissions</p>
      <div className="perm-row" role="radiogroup" aria-label="Permissions" ref={row} onKeyDown={onKey} onMouseLeave={() => setHovered(null)}>
        {PERMISSIONS.map((entry) => (
          <button
            key={entry.mode}
            type="button"
            role="radio"
            data-mode={entry.mode}
            aria-checked={entry.mode === mode}
            aria-label={entry.label}
            tabIndex={entry.mode === mode ? 0 : -1}
            className={`perm-seg ${entry.mode === mode ? "perm-seg-on" : ""}`}
            onMouseEnter={() => setHovered(entry.mode)}
            onFocus={() => setHovered(entry.mode)}
            onBlur={() => setHovered(null)}
            onClick={() => onChoose(entry.mode)}
          >
            <Icon name={PERMISSION_ICON[entry.mode]} size={14} />
          </button>
        ))}
      </div>
      <p className="perm-label">{shown.label}</p>
      <p className="perm-about">{shown.about}</p>
      {readOnly && <p className="perm-about perm-readonly">Read-only: this agent can only read; it cannot change files.</p>}
    </div>
  );
}

/** The chip in the footer (only for a mode that is not the usual one): opens the modes. */
export function PermissionChip({ mode, readOnly }: { mode: PermissionMode; readOnly: boolean }) {
  const chip = permissionChip(mode, readOnly);
  return (
    <Popover
      width={288}
      align="end"
      side="top"
      sheet
      label="Permissions"
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`cc cc-sm cc-chip ${open ? "cc-open" : ""} ${mode === "full_auto" && !readOnly ? "cc-warn" : ""}`}
          title={chip.title}
          aria-label={chip.title}
          aria-expanded={open}
          onClick={toggle}
        >
          <Icon name={readOnly ? "eye" : PERMISSION_ICON[mode]} size={16} />
          <span className="cc-text">{chip.label}</span>
        </button>
      )}
    >
      {(close) => (
        <PermissionsSection
          mode={mode}
          readOnly={readOnly}
          onChoose={(next) => {
            choosePermission(next);
            close();
          }}
        />
      )}
    </Popover>
  );
}

/** In the picker's footer (T3 Code's PermissionsMenu): the mode, opening the segmented control above. */
function PermissionsMenu({ mode, readOnly }: { mode: PermissionMode; readOnly: boolean }) {
  const chip = permissionChip(mode, readOnly);
  return (
    <Popover
      width={288}
      align="end"
      side="top"
      label="Permissions"
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`mp-perm ${open ? "mp-perm-open" : ""}`}
          title={chip.title}
          aria-expanded={open}
          onClick={toggle}
        >
          <Icon name={readOnly ? "eye" : PERMISSION_ICON[mode]} size={14} />
          <span>{chip.label}</span>
          <Icon name="up" size={12} />
        </button>
      )}
    >
      {(close) => (
        <PermissionsSection
          mode={mode}
          readOnly={readOnly}
          onChoose={(next) => {
            choosePermission(next);
            close();
          }}
        />
      )}
    </Popover>
  );
}

// ───────────────────────── the trigger ─────────────────────────

const NO_VERSIONS: Readonly<Record<string, ProviderVersion>> = {};
const NO_FAVORITES: readonly string[] = [];

export function ComposerModelPicker({
  target,
  profile,
  account,
  permission,
  readOnly,
  machine,
}: {
  target: Target | null;
  profile: string | null;
  account: string | null;
  permission: PermissionMode;
  readOnly: boolean;
  /** The other computer whose models are offered; `null`: this one's. */
  machine: string | null;
}) {
  const catalog = useStore((state) => catalogOf(state, machine));
  const accounts = useStore((state) => accountsOf(state, machine));
  const profiles = useStore((state) => profilesOf(state, machine));
  const programs = useStore((state) => state.info?.providers);
  const machineName = useStore((state) => (machine === null ? null : (state.machines[machine]?.name ?? null)));
  // The programs not installed on the selected computer (local or remote).
  const versions = useStore((state) =>
    machine === null ? state.providerVersions : (state.programsThere[machine]?.versions ?? NO_VERSIONS),
  );
  const installs = useStore((state) => installsOn(state, machine));
  const canSignIn = useStore((state) =>
    machine === null
      ? true
      : offeredFor(state.machines[machine], state.connect?.rights ?? null).change && !readsCopy(state.machines[machine]),
  );
  const notInstalled = useMemo(() => (installs ? notInstalledIds(versions) : []), [installs, versions]);
  const input: PickerInput = {
    catalog,
    accounts,
    profiles,
    programs,
    machine,
    machineName,
    notInstalled,
    canInstall: installs,
    canSignIn,
    target,
    profile,
    account,
  };
  const words = triggerWords(input);
  return (
    <Popover
      width={552}
      align="end"
      side="top"
      sheet
      className="mp-popover"
      label="Model"
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`cc cc-sm mp-trigger ${open ? "cc-open" : ""}`}
          title={words.title}
          aria-label={words.label}
          aria-expanded={open}
          onClick={toggle}
        >
          {profile !== null && (
            <span className="mp-trigger-profile">
              <Icon name="layers" size={14} />
              <span className="cc-text">{profile}</span>
            </span>
          )}
          {words.provider !== null && <MarkWithBadge provider={words.provider} name={words.providerName} badge={words.badge} />}
          {words.model !== "" && <span className="cc-text mp-trigger-name">{words.model}</span>}
          {words.effort !== null && <span className="mp-trigger-effort">{words.effort}</span>}
          {words.fast && <Icon name="bolt" size={12} className="mp-trigger-fast" />}
          {words.api && <span className="mp-trigger-effort">{API_MARK}</span>}
        </button>
      )}
    >
      {(close) => <PickerContent input={input} permission={permission} readOnly={readOnly} onClose={close} />}
    </Popover>
  );
}

// ───────────────────────── the popover ─────────────────────────

function PickerContent({
  input,
  permission,
  readOnly,
  onClose,
}: {
  input: PickerInput;
  permission: PermissionMode;
  readOnly: boolean;
  onClose: () => void;
}) {
  const column = useMemo(
    () => pickerColumn(input),
    [input.catalog, input.accounts, input.profiles, input.programs, input.machine, input.machineName, input.notInstalled],
  );
  // Ask the remote computer which programs are installed there when the picker opens,
  // and let the engine check whether its cached model list is stale or a CLI binary changed.
  useEffect(() => {
    if (input.machine !== null && input.canInstall === true) void loadProgramsThere(input.machine);
    if (!readOnly) void checkCatalog(input.machine);
  }, [input.machine, input.canInstall, readOnly]);
  const [open, setOpen] = useState(() => selectedEntry(column, input));
  const [query, setQuery] = useState("");
  const [onlyFavorites, setOnlyFavorites] = useState(false);
  const favoriteModels = useStore((state) => state.settings?.favorite_models ?? NO_FAVORITES);
  const favoriteSet = useMemo(() => new Set(favoriteModels), [favoriteModels]);
  const searching = query.trim() !== "";
  const toggleFavorite = (provider: string, modelId: string) => {
    const key = `${provider}/${modelId}`;
    const next = favoriteSet.has(key)
      ? favoriteModels.filter((item) => item !== key)
      : [key, ...favoriteModels].slice(0, 32);
    void changeSettings({ favorite_models: next });
  };
  const rows = useMemo(() => {
    if (onlyFavorites) {
      const all = searchRows(input, column, query, open).filter(
        (row) => row.kind === "model" && favoriteSet.has(`${row.provider}/${row.model.id}`),
      );
      return all;
    }
    const base = searching ? searchRows(input, column, query, open) : pickerRows(input, column, open);
    if (favoriteSet.size === 0) return base;
    const starred: PickerRow[] = [];
    const rest: PickerRow[] = [];
    for (const row of base) {
      if (row.kind === "model" && favoriteSet.has(`${row.provider}/${row.model.id}`)) starred.push(row);
      else rest.push(row);
    }
    return [...starred, ...rest];
  }, [input, column, query, open, searching, onlyFavorites, favoriteSet]);
  const [highlighted, setHighlighted] = useState(() => rows.findIndex((row) => row.selected));
  const search = useRef<HTMLInputElement>(null);
  const side = useRef<HTMLDivElement>(null);
  const effort = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const notices = searching ? [] : pickerNotices(input, column, open);
  const header = listHeader(input, column, open, searching);
  const local = input.machine === null;
  const [refreshing, setRefreshing] = useState(false);
  const mounted = useRef(true);
  useEffect(
    () => () => {
      mounted.current = false;
    },
    [],
  );

  // Another entry, or another search: the list starts at its chosen row (or the first).
  useLayoutEffect(() => {
    const at = rows.findIndex((row) => row.selected);
    setHighlighted(at >= 0 ? at : rows.length > 0 ? 0 : -1);
  }, [open, query]);
  useEffect(() => {
    if (highlighted >= 0) list.current?.querySelector(`[data-index="${highlighted}"]`)?.scrollIntoView({ block: "nearest" });
  }, [highlighted]);
  useEffect(() => {
    search.current?.focus();
  }, []);

  const pick = (row: PickerRow) => {
    if (row.kind === "profile") {
      chooseProfile(row.alias);
      return;
    }
    chooseTarget(withModel(row.provider, row.model, input.target));
    // An account chosen among several goes with the model ("Automatic": Octet picks).
    if (row.badge !== null && row.account !== input.account) chooseAccount(row.account);
  };

  const onRefresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    const started = Date.now();
    try {
      await refreshCatalog(input.machine);
    } finally {
      const elapsed = Date.now() - started;
      if (elapsed < 600) await new Promise((resolve) => setTimeout(resolve, 600 - elapsed));
      if (mounted.current) setRefreshing(false);
    }
  };

  const focusTo = (to: PickerFocus) => {
    if (to === "search") search.current?.focus();
    else if (to === "sidebar")
      (side.current?.querySelector<HTMLButtonElement>('button[aria-pressed="true"]') ?? side.current?.querySelector("button"))?.focus();
    else if (to === "effort")
      (effort.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]') ?? effort.current?.querySelector<HTMLButtonElement>("button"))?.focus();
  };

  const move = (focus: PickerFocus, event: KeyboardEvent | ReactKeyboardEvent<HTMLElement>) => {
    const field = search.current;
    const done = pickerMove(
      focus,
      {
        key: event.key,
        shift: event.shiftKey,
        ctrl: event.ctrlKey || event.metaKey,
        empty: query === "",
        atEnd: field !== null && field.selectionStart === field.value.length,
      },
      highlighted,
      rows.length,
    );
    if (done === null) return false;
    event.preventDefault();
    event.stopPropagation();
    if ("to" in done) {
      // Into the effort column the highlighted model is picked first, as T3 Code does.
      const row = rows[highlighted];
      if (done.to === "effort" && row?.kind === "model" && !row.selected) pick(row);
      focusTo(done.to);
    } else if ("pick" in done) {
      const row = rows[highlighted];
      if (row !== undefined) pick(row);
    } else if ("highlight" in done) setHighlighted(done.highlight);
    else if ("entry" in done) {
      setQuery("");
      setOpen(nextEntry(column, open, done.entry));
      // In the column the keyboard goes along with the entry that opens.
      if (focus === "sidebar") requestAnimationFrame(() => focusTo("sidebar"));
    } else if ("jump" in done) {
      const row = rows[done.jump];
      if (row !== undefined) pick(row);
    }
    return true;
  };

  // Ctrl+Shift+Up/Down and Ctrl+1…9 wherever the keyboard is in the picker.
  const moveRef = useRef(move);
  moveRef.current = move;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      const inside = side.current?.closest(".mp")?.contains(document.activeElement);
      if (inside) moveRef.current("search", event);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  const profileNow = input.profile !== null ? input.profiles.find((entry) => entry.alias === input.profile) : undefined;

  return (
    <div className="mp">
      <div className="mp-body">
        <div className="mp-picker">
          <div className="mp-side" role="toolbar" aria-orientation="vertical" aria-label="Providers" ref={side} onKeyDown={(event) => move("sidebar", event)}>
            {column.map((entry, index) => (
              <SideButton
                key={entry.key}
                entry={entry}
                pressed={!searching && entry.key === open}
                divider={index === 0}
                onClick={() => {
                  setQuery("");
                  setOpen(entry.key);
                }}
              />
            ))}
          </div>
          <div className="mp-main">
            <label className="mp-search">
              <span className="mp-search-box">
                <Icon name="search" size={16} className="mp-search-icon" />
                <input
                  ref={search}
                  type="text"
                  value={query}
                  placeholder={SEARCH_PLACEHOLDER}
                  aria-label="Search models"
                  spellCheck={false}
                  autoComplete="off"
                  role="combobox"
                  aria-expanded="true"
                  aria-controls="mp-list"
                  aria-activedescendant={highlighted >= 0 ? `mp-row-${highlighted}` : undefined}
                  onChange={(event) => setQuery(event.target.value)}
                  onKeyDown={(event) => {
                    if (isImeEvent(event)) return;
                    move("search", event);
                  }}
                />
                <button
                  type="button"
                  className={`mp-fav-filter ${onlyFavorites ? "mp-fav-filter-on" : ""}`}
                  aria-pressed={onlyFavorites}
                  title={onlyFavorites ? "Show all models" : "Show favorite models (★)"}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => setOnlyFavorites((prev) => !prev)}
                >
                  ★
                </button>
              </span>
            </label>
            {header !== null && (
              <div className="mp-effort-head mp-list-head">
                <span className="mp-effort-title">{header.title}</span>
                {header.detail !== null && <span className="mp-effort-model">{header.detail}</span>}
              </div>
            )}
            {rows.length > 0 ? (
              <ul className="mp-list" id="mp-list" role="listbox" aria-label={searching ? "Models found" : "Models"} ref={list}>
                {rows.map((row, index) => (
                  <Row
                    key={row.key}
                    row={row}
                    index={index}
                    highlighted={index === highlighted}
                    searching={searching || onlyFavorites}
                    starred={row.kind === "model" && favoriteSet.has(`${row.provider}/${row.model.id}`)}
                    onToggleStar={
                      row.kind === "model" ? () => toggleFavorite(row.provider, row.model.id) : undefined
                    }
                    onHover={() => setHighlighted(index)}
                    onPick={() => pick(row)}
                  />
                ))}
              </ul>
            ) : (
              <p className="mp-empty">
                {onlyFavorites
                  ? "No favorite models yet. Click ☆ next to any model to star it."
                  : emptyWords(
                      open,
                      searching,
                      input.machine,
                      column.some((entry) => entry.kind === "provider" && entry.key === open && entry.signedOut),
                    )}
              </p>
            )}
            {!searching && open === PROFILES_KEY && local && (
              <div className="mp-list-foot">
                <button type="button" className="mp-inline" title={PROFILE_ABOUT} onClick={() => { onClose(); openSettings("profiles"); }}>
                  New profile…
                </button>
                {input.profiles.length > 0 && (
                  <button type="button" className="mp-inline" onClick={() => { onClose(); openSettings("profiles"); }}>
                    Edit profiles…
                  </button>
                )}
              </div>
            )}
            {notices.length > 0 && <Notices notices={notices} onClose={onClose} machine={input.machine} />}
          </div>
        </div>
        <div className="mp-effort" ref={effort} onKeyDown={(event) => {
          if ((event.key === "ArrowLeft" || (event.key === "Tab" && event.shiftKey)) && !event.ctrlKey && !event.metaKey && !event.altKey) {
            event.preventDefault();
            event.stopPropagation();
            focusTo("search");
          }
        }}>
          {profileNow !== undefined ? (
            <ProfileColumn profile={profileNow} input={input} />
          ) : (
            <EffortColumnView target={input.target} input={input} />
          )}
        </div>
      </div>
      <div className="mp-foot">
        {local && (
          <button type="button" className="mp-inline" onClick={() => { onClose(); openSettings("accounts"); }}>
            Manage accounts…
          </button>
        )}
        {!readOnly && (
          <button
            type="button"
            className="mp-inline mp-refresh"
            disabled={refreshing}
            onClick={() => void onRefresh()}
          >
            {refreshing ? "Refreshing…" : "Refresh models"}
          </button>
        )}
        <PermissionsMenu mode={permission} readOnly={readOnly} />
      </div>
    </div>
  );
}

function SideButton({ entry, pressed, divider, onClick }: { entry: ColumnEntry; pressed: boolean; divider: boolean; onClick: () => void }) {
  return (
    <>
      <button
        type="button"
        className={`mp-side-button ${pressed ? "mp-side-on" : ""} ${entry.kind === "provider" && entry.dimmed ? "mp-side-dim" : ""}`}
        aria-pressed={pressed}
        title={entry.label}
        aria-label={entry.label}
        onClick={onClick}
      >
        {entry.kind === "profiles" ? (
          <Icon name="layers" size={20} />
        ) : (
          <MarkWithBadge provider={entry.provider} name={entry.name} badge={entry.badge} size={20} />
        )}
      </button>
      {divider && <span className="mp-side-divider" aria-hidden="true" />}
    </>
  );
}

function Row({
  row,
  index,
  highlighted,
  searching,
  starred,
  onToggleStar,
  onHover,
  onPick,
}: {
  row: PickerRow;
  index: number;
  highlighted: boolean;
  searching: boolean;
  starred?: boolean;
  onToggleStar?: () => void;
  onHover: () => void;
  onPick: () => void;
}) {
  return (
    <li
      id={`mp-row-${index}`}
      data-index={index}
      role="option"
      aria-selected={row.selected}
      className={`mp-row ${highlighted ? "mp-row-hi" : ""}`}
      // The search field keeps the keyboard.
      onMouseDown={(event) => event.preventDefault()}
      onMouseMove={() => !highlighted && onHover()}
      onClick={() => onPick()}
    >
      {row.kind === "profile" ? (
        <>
          <Icon name="layers" size={16} className="mp-row-icon" />
          <span className="mp-row-text">
            <span className="mp-row-line">
              <span className="mp-row-name">{row.alias}</span>
              {row.selected && <Icon name="check" size={14} className="mp-row-check" />}
            </span>
            <span className="mp-row-detail">{row.detail}</span>
          </span>
        </>
      ) : (
        <>
          {searching && <MarkWithBadge provider={row.provider} name={row.providerName} badge={row.badge} />}
          <span className="mp-row-text">
            <span className="mp-row-line">
              <span className="mp-row-name">{row.name}</span>
              {row.selected && <Icon name="check" size={14} className="mp-row-check" />}
              {row.detail !== null && <span className="mp-row-sub">{row.detail}</span>}
              {row.tag !== null && (
                <span className="mp-badge" title={`${UNTRIED_TAG}. ${UNTRIED_ABOUT}`}>
                  {row.tag}
                </span>
              )}
            </span>
          </span>
          {onToggleStar && (
            <button
              type="button"
              className={`model-star-btn ${starred ? "model-star-on" : ""}`}
              aria-label={starred ? `Remove ${row.name} from favorites` : `Add ${row.name} to favorites`}
              aria-pressed={starred === true}
              title={starred ? "Remove from favorites" : "Add to favorites"}
              onMouseDown={(event) => event.preventDefault()}
              onClick={(event) => {
                event.stopPropagation();
                onToggleStar();
              }}
            >
              {starred ? "★" : "☆"}
            </button>
          )}
        </>
      )}
    </li>
  );
}

function Notices({ notices, onClose, machine }: { notices: PickerNotice[]; onClose: () => void; machine: string | null }) {
  return (
    <div className="mp-notices">
      {notices.map((notice) => (
        <div key={notice.text} className="mp-notice">
          <p>{notice.text}</p>
          {notice.action !== null && (
            <button
              type="button"
              className="mp-inline mp-notice-button"
              onClick={() => {
                onClose();
                if (notice.action?.kind === "sign_in") void signIn(notice.action.provider, machine !== null, { machine });
                else if (notice.action?.kind === "install") {
                  if (machine === null) showProviderInstall(notice.action.provider);
                  else askInstall(notice.action.provider, machine);
                } else openSettings("accounts");
              }}
            >
              {notice.action.label}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

/** Move along the column's rows with Up and Down, as T3 Code's effort column does. */
function onColumnKey(event: ReactKeyboardEvent<HTMLDivElement>) {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
  const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
  if (buttons.length === 0) return;
  event.preventDefault();
  const next = buttons[(at + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length];
  next?.focus();
}

function ColumnHead({ title, model }: { title: string; model: ReactNode }) {
  return (
    <div className="mp-effort-head">
      <span className="mp-effort-title">{title}</span>
      {model !== null && <span className="mp-effort-model">{model}</span>}
    </div>
  );
}

function EffortColumnView({ target, input }: { target: Target | null; input: PickerInput }) {
  const listed = target !== null ? asListed(input.catalog, target) : null;
  const view = effortColumn(input.catalog, listed);
  return (
    <>
      <ColumnHead title={view.title} model={view.model} />
      <div className="mp-effort-rows" role="radiogroup" aria-label={view.title} onKeyDown={onColumnKey}>
        {view.efforts.map((entry) => (
          <button
            key={entry.effort}
            type="button"
            role="radio"
            aria-checked={entry.selected}
            tabIndex={entry.selected ? 0 : -1}
            className="mp-effort-row"
            onClick={() => listed !== null && chooseTarget({ ...listed, effort: entry.effort })}
          >
            <span className="mp-effort-word">{entry.label}</span>
            {entry.isDefault && <span className="mp-effort-default">Default</span>}
            {entry.selected && <Icon name="check" size={14} className="mp-effort-check" />}
          </button>
        ))}
        {view.options.length > 0 && view.efforts.length > 0 && <span className="mp-effort-divider" aria-hidden="true" />}
        {view.options.map((option) => (
          <div key={option.key} className="mp-option" title={option.description}>
            <span className="mp-option-text">
              <span className="mp-option-label">{option.label}</span>
              <span className="mp-option-value">{option.on ? "On" : "Off"}</span>
            </span>
            <Switch
              label={option.label}
              checked={option.on}
              onChange={(checked) => {
                if (listed === null) return;
                const options = { ...(listed.options ?? {}) };
                if (checked) options[option.key] = true;
                else delete options[option.key];
                chooseTarget({ ...listed, options });
              }}
            />
          </div>
        ))}
        {view.empty !== null && <p className="mp-effort-empty">{view.empty}</p>}
      </div>
    </>
  );
}

/** A thread on a profile: the profile's models in order, and that it moves between them by itself. */
function ProfileColumn({ profile, input }: { profile: Profile; input: PickerInput }) {
  return (
    <>
      <ColumnHead title="Profile" model={profile.alias} />
      <div className="mp-effort-rows">
        <ol className="mp-profile-rows">
          {profile.rows.map((row, index) => (
            <li key={index} className={input.target?.provider === row.provider && input.target.model === row.model ? "mp-profile-now" : ""}>
              {profileRowLabel(input.catalog, row)}
            </li>
          ))}
        </ol>
      </div>
    </>
  );
}
