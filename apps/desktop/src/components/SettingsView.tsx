// Settings: the switches, the accounts, usage, Model Profiles, skills and rules, tool servers, agents, Connect and updates.

import { useEffect, useId, useMemo, useState, type FormEvent } from "react";

import {
  apiGroups,
  keyFormProblem,
  keyFormValues,
  subscriptionGroups,
  UNTRIED_ABOUT,
  UNTRIED_BADGE,
  UNTRIED_TAG,
  type SubscriptionEntry,
} from "../lib/accounts";
import { alertPrefsOf, alertPresetOf, applyAlertPreset } from "../lib/alertcontrols";
import { LONGEST_CHOICES, LONGEST_TITLE, longestOf, WAIT_TITLE, waitOn } from "../lib/carryon";
import { HERE_LEAD } from "../lib/elsewhere";
import { isImeEvent } from "../lib/ime";
import { accountsFoot } from "../lib/signin";
import { GUARD_TITLE, guardOn } from "../lib/guard";
import { WRITTEN_TITLE, writtenOn } from "../lib/written";
import { KEEPS_TITLE, keepsMemoryOn } from "../lib/keepsmemory";
import { CODEX_SHARED_TITLE, codexSharedOn, sharingText } from "../lib/codexshared";
import {
  AUTO_UPDATE_PROVIDERS_TITLE,
  autoUpdateProvidersOn,
  PROVIDER_UPDATES,
  PROVIDER_UPDATES_TITLE,
  providerUpdatesOn,
  RESTED_FIRST,
} from "../lib/providerupdates";
import {
  FLEET_PROVIDERS_ABOUT,
  FLEET_PROVIDERS_TITLE,
  fleetBusyNote,
  fleetConfirmTitle,
  fleetProvidersSummary,
  type FleetProviderItem,
  type FleetUpdateTarget,
} from "../lib/fleetproviders";
import {
  AUTO_UPDATE_TITLE,
  autoUpdateOn,
  localUpdateSummary,
  machineUpdateView,
  newestKnownVersion,
  PHONE_UPDATES_NOTE,
  SELF_UPDATE,
} from "../lib/selfupdate";
import {
  folderName,
  isExhausted,
  joinPath,
  modelChoiceName,
  profileRowLabel,
  providerName,
} from "../lib/format";
import {
  ALL_LISTED,
  effortChoices,
  nextRow,
  REPEATED,
  repeatedRows,
  REPEATS_REFUSED,
  shownEffort,
} from "../lib/profilerows";
import {
  addApiAccount,
  can,
  changeSettings,
  changeStayConnected,
  checkAllFleetProviders,
  checkAllOtherOctetUpdates,
  checkForUpdate,
  chooseEnterSteers,
  chooseFinishSound,
  getState,
  installUpdate,
  loadAgents,
  loadCommands,
  loadHouseRules,
  loadProviderVersions,
  loadSelfUpdate,
  loadSkills,
  loadStayConnected,
  NOTIFICATIONS_REFUSED,
  pauseAccount,
  removeAccount,
  removeProfile,
  projectKey,
  renameAccount,
  saveHouseRules,
  saveProfile,
  hereName,
  noneOn,
  runOn,
  signIn,
  standInOf,
  uninstallOctet,
  updateAllFleetProviders,
  updateAllOtherMachines,
  updateMachineOctet,
  useSay,
  useStore,
  type SettingsTab,
} from "../lib/store";
import { ENTER_STEERS_TITLE } from "../lib/queue";
import { playFinishSound, useFinishSound } from "../lib/sound";
import { API_KEYS_ON_A_COMPUTER, atTheComputer, NONE_ON, onIos, STAY_CONNECTED, STAY_CONNECTED_COST, UPDATES_ON_IOS, UPDATES_THROUGH_CONNECT } from "../lib/phone";
import { ACCOUNTS, AGENTS, AUTO_COMPACT_TEXTS, GENERAL, sectionLabel, SECTIONS, SKILLS, thingTarget, UPDATES } from "../lib/settingstexts";
import {
  AUTO_COMPACT_PERCENTS,
  globalAutoCompactValue,
  providerAutoCompactValue,
  withGlobalAutoCompact,
  withProviderAutoCompact,
} from "../lib/autocompact";
import {
  agentPaths,
  CHANGED_TAG,
  choiceWords,
  FILE_PATTERNS_LABEL,
  formatAgentPaths,
  listChoiceAfter,
  modelInForce,
  PROJECT_CARRIES,
  rowOffers,
  sourceTag,
} from "../lib/libraryedit";
import { BringBack, LibraryButtons, LibraryEditor, ModelOptions, NewButton, useLibraryEdits } from "./LibraryEditor";
import { sayHere } from "../lib/words";
import { useNarrow } from "../lib/narrow";
import { dragRegion, useWindowFrame } from "../lib/windowframe";
import { BackButton } from "./Back";
import { MarkedBox, Row, SubHead, useShown, useText } from "./SettingRow";
import { projectOnScreen, SectionTitle, SettingsList, tabOffered, useMarked } from "./SettingsSearch";
import { StandInBar } from "./PhoneParts";
import type {
  Account,
  AgentInfo,
  ApiProviderInfo,
  LongestWait,
  Profile,
  ProviderCatalog,
  ProviderVersion,
  Settings,
  SkillInfo,
  Target,
} from "../lib/types";
import { TOO_BIG_ABOUT, TOO_BIG_TAG } from "../lib/shared";
import { ComputerSettings } from "./ComputerSettings";
import { ConnectSettings } from "./ConnectSettings";
import { MissingList } from "./Elsewhere";
import { LimitMeters } from "./Limits";
import { canAsk } from "../lib/usagecard";
import { CheckFailedNotice, CheckNow, SignedOutNotice, UsageAge, useUsageCheck } from "./UsageCard";
import { InstallButton, NotInstalled, RunPanel, useInstallRow, VersionAndUpdate } from "./ProgramInstall";
// (The update question's words live with the install question's; kept reachable here.)
export { UpdateAsk } from "./ProgramInstall";
import { PROVIDER_INSTALL } from "../lib/providerinstall";
import { ToolServers } from "./ToolServers";
import { SecretsSettings } from "./SecretsSettings";
import { ShortcutsSettings } from "./ShortcutsSettings";
import { GithubAccounts } from "./GithubAccounts";
import { ProviderIcon } from "./ProviderIcon";
import { Button, Dialog, Icon, IconButton, Spinner, Switch } from "./ui";
import { UsagePage } from "./UsagePage";
import { VoiceSettings } from "./VoiceSettings";

/** The sections of Settings, in their order (the command palette lists them too). */
export const TABS = SECTIONS;
export { tabOffered };

/**
 * A section of Settings. With the whole window (not the phone layout) this is
 * the column at the right; the sections and the search are in `SettingsNav`,
 * in the place of the thread list. In the phone layout: first the list of
 * sections (with the search), then one section over it.
 */
export function SettingsView() {
  const wanted = useStore((state) => state.settingsTab);
  const canVoice = useStore((state) => tabOffered(state, "voice"));
  const canSecrets = useStore((state) => tabOffered(state, "secrets"));
  const canComputer = useStore((state) => tabOffered(state, "computer"));
  const offered = (id: SettingsTab) =>
    id === "voice"
      ? canVoice
      : id === "secrets"
        ? canSecrets
        : id === "computer"
          ? canComputer
          : tabOffered(getState(), id);
  const tab = offered(wanted) ? wanted : "general";
  // On a phone with none of the computers on, only what Connect itself holds can be shown.
  const nothingHere = useStore(noneOn) && tab !== "connect" && tab !== "usage";
  const narrow = useNarrow();
  const ownFrame = useWindowFrame().own;
  const pageOpen = useStore((state) => state.settingsPage);
  const listed = narrow && !pageOpen;
  const title = narrow && pageOpen ? sectionLabel(tab) : "Settings";
  const page = (
    <div className="settings-page" hidden={listed} data-settings-scroll>
      <div className="settings-column">
        {/* On a phone: whose settings these are, and the choice of another computer. */}
        <StandInBar />
        {nothingHere ? (
          <p className="settings-note">{NONE_ON}</p>
        ) : (
          <>
            {tab === "general" && <General />}
            {tab === "shortcuts" && <ShortcutsSettings />}
            {tab === "voice" && <VoiceSettings />}
            {tab === "accounts" && <Accounts />}
            {tab === "usage" && <UsagePage />}
            {tab === "profiles" && <Profiles />}
            {tab === "skills" && <SkillsAndRules />}
            {tab === "tools" && <ToolServers />}
            {tab === "secrets" && <SecretsSettings />}
            {tab === "computer" && <ComputerSettings />}
            {tab === "agents" && <Agents />}
            {tab === "connect" && <ConnectSettings />}
            {tab === "updates" && <Updates />}
          </>
        )}
        {tab === "general" && !atTheComputer() && <PhoneNotifications />}
        {tab === "general" && !atTheComputer() && <PhoneAbout />}
      </div>
    </div>
  );
  if (!narrow) {
    return (
      <div className="settings settings-whole">
        {/* Where the window has no title bar of Windows' own: the column's top bar, empty, over which the window's buttons stand. */}
        {ownFrame && <div className="settings-strip" {...dragRegion(true)} />}
        {page}
      </div>
    );
  }
  return (
    <div className={`settings ${listed ? "settings-listed" : "settings-one"}`}>
      <header className="settings-head" {...dragRegion(ownFrame)}>
        <BackButton label={listed ? "Close settings" : "Back to the settings"} />
        <h1>{title}</h1>
      </header>
      <div className="settings-body">
        {listed && <SettingsList />}
        {page}
      </div>
    </div>
  );
}

// ───────────────────────── general ─────────────────────────

function General() {
  const settings = useStore((state) => state.settings);
  const finishSound = useFinishSound();
  const enterSteers = useStore((state) => state.enterSteers);
  // Only an engine that knows the switch is offered it (the table says which).
  const canStayOn = useShown(GENERAL.stayOn);
  const canGuard = useShown(GENERAL.guard);
  const canCarryOn = useShown(GENERAL.wait);
  const canWrite = useShown(GENERAL.written);
  const canAutoCompactSetting = useShown(GENERAL.autoCompact);
  const canAlertControlsSetting = useShown(GENERAL.alertQuietAtDesktop);
  const canKeepMemory = useShown(GENERAL.keepsMemory);
  const canShareCodex = useShown(GENERAL.codexShared);
  // The programs' versions are this computer's own: not offered on a phone.
  const canLookForVersions = useShown(GENERAL.programUpdates);
  // (On a phone these are the switches of the computer that stands in, named.)
  const awake = useText(GENERAL.awake).title;
  const awakeOnAcOnly = useText(GENERAL.awakeOnAcOnly).title;
  const quietAtDesktopLabel = useText(GENERAL.alertQuietAtDesktop).title;
  if (settings === null) {
    return <Loading />;
  }
  return (
    <section>
      <SectionTitle tab="general" />
      <div className="card">
        <Row text={GENERAL.failover}>
          <Switch
            label={GENERAL.failover.title}
            checked={settings.failover}
            onChange={(failover) => changeSettings({ failover })}
          />
        </Row>
        <Row text={GENERAL.failoverReturn}>
          <Switch
            label={GENERAL.failoverReturn.title}
            checked={settings.failover_return_to_primary === true}
            onChange={(failover_return_to_primary) => changeSettings({ failover_return_to_primary })}
          />
        </Row>
        {canCarryOn && (
          <>
            <Row text={GENERAL.wait}>
              <Switch
                label={WAIT_TITLE}
                checked={waitOn(settings)}
                onChange={(wait_for_reset) => changeSettings({ wait_for_reset })}
              />
            </Row>
            <Row text={GENERAL.longest}>
              <select
                className="select"
                aria-label={LONGEST_TITLE}
                value={longestOf(settings)}
                disabled={!waitOn(settings)}
                onChange={(event) => changeSettings({ longest_wait: event.target.value as LongestWait })}
              >
                {LONGEST_CHOICES.map((choice) => (
                  <option key={choice.value} value={choice.value}>
                    {choice.label}
                  </option>
                ))}
              </select>
            </Row>
          </>
        )}
        <Row text={GENERAL.notifications}>
          <Switch
            label={GENERAL.notifications.title}
            checked={settings.notifications}
            onChange={(notifications) => changeSettings({ notifications })}
          />
        </Row>
        {canAlertControlsSetting && (() => {
          const prefs = alertPrefsOf(settings);
          const activePreset = alertPresetOf(settings.notifications, prefs);
          const setPref = (patch: Partial<typeof prefs>) =>
            changeSettings({ alert_prefs: { ...prefs, ...patch } });
          return (
            <>
              <Row text={GENERAL.alertPreset}>
                <div className="setting-inline" role="group" aria-label={GENERAL.alertPreset.title}>
                  {(
                    [
                      ["all", "All alerts"],
                      ["needs_you", "Only when a thread needs you"],
                      ["off", "Off"],
                    ] as const
                  ).map(([presetId, label]) => (
                    <Button
                      key={presetId}
                      size="small"
                      kind={activePreset === presetId ? "primary" : "quiet"}
                      aria-pressed={activePreset === presetId}
                      onClick={() => {
                        const patch = applyAlertPreset(presetId);
                        changeSettings(
                          patch.alert_prefs !== undefined
                            ? {
                                notifications: patch.notifications,
                                alert_prefs: { ...prefs, ...patch.alert_prefs },
                              }
                            : { notifications: patch.notifications },
                        );
                      }}
                    >
                      {label}
                    </Button>
                  ))}
                </div>
              </Row>
              <Row text={GENERAL.alertQuietAtDesktop}>
                <Switch
                  label={quietAtDesktopLabel}
                  checked={prefs.quiet_at_desktop}
                  disabled={!settings.notifications}
                  onChange={(quiet_at_desktop) => setPref({ quiet_at_desktop })}
                />
              </Row>
              <Row text={GENERAL.alertFinished}>
                <Switch
                  label={GENERAL.alertFinished.title}
                  checked={prefs.finished}
                  disabled={!settings.notifications}
                  onChange={(finished) => setPref({ finished })}
                />
              </Row>
              <Row text={GENERAL.alertApproval}>
                <Switch
                  label={GENERAL.alertApproval.title}
                  checked={prefs.approval}
                  disabled={!settings.notifications}
                  onChange={(approval) => setPref({ approval })}
                />
              </Row>
              <Row text={GENERAL.alertFailed}>
                <Switch
                  label={GENERAL.alertFailed.title}
                  checked={prefs.failed}
                  disabled={!settings.notifications}
                  onChange={(failed) => setPref({ failed })}
                />
              </Row>
              <Row text={GENERAL.alertOutOfUsage}>
                <Switch
                  label={GENERAL.alertOutOfUsage.title}
                  checked={prefs.out_of_usage}
                  disabled={!settings.notifications}
                  onChange={(out_of_usage) => setPref({ out_of_usage })}
                />
              </Row>
            </>
          );
        })()}
        <Row text={GENERAL.finish_sound}>
          <div className="setting-inline">
            <Button size="small" kind="quiet" onClick={() => playFinishSound()}>
              Test
            </Button>
            <Switch
              label={GENERAL.finish_sound.title}
              checked={finishSound}
              onChange={(on) => chooseFinishSound(on)}
            />
          </div>
        </Row>
        <Row text={GENERAL.awake}>
          <Switch
            label={awake}
            checked={settings.keep_awake}
            onChange={(keep_awake) => changeSettings({ keep_awake })}
          />
        </Row>
        {settings.keep_awake && (
          <Row text={GENERAL.awakeOnAcOnly}>
            <Switch
              label={awakeOnAcOnly}
              checked={settings.keep_awake_on_ac_only === true}
              onChange={(keep_awake_on_ac_only) => changeSettings({ keep_awake_on_ac_only })}
            />
          </Row>
        )}
        <Row text={GENERAL.subAgents}>
          <Switch
            label={GENERAL.subAgents.title}
            checked={settings.sub_agents}
            onChange={(sub_agents) => changeSettings({ sub_agents })}
          />
        </Row>
        {canWrite && (
          <Row text={GENERAL.written}>
            <Switch
              label={WRITTEN_TITLE}
              checked={writtenOn(settings)}
              onChange={(written_names) => changeSettings({ written_names })}
            />
          </Row>
        )}
        {canAutoCompactSetting && <AutoCompactRows settings={settings} />}
        {canKeepMemory && (
          <Row text={GENERAL.keepsMemory}>
            <Switch
              label={KEEPS_TITLE}
              checked={keepsMemoryOn(settings)}
              onChange={(claude_keeps_memory) => changeSettings({ claude_keeps_memory })}
            />
          </Row>
        )}
        {canShareCodex && (
          <Row text={GENERAL.codexShared}>
            <Switch
              label={CODEX_SHARED_TITLE}
              checked={codexSharedOn(settings)}
              onChange={(codex_shared) => changeSettings({ codex_shared })}
            />
          </Row>
        )}
        {canLookForVersions && (
          <Row text={GENERAL.programUpdates}>
            <Switch
              label={PROVIDER_UPDATES_TITLE}
              checked={providerUpdatesOn(settings)}
              onChange={(provider_updates) => changeSettings({ provider_updates })}
            />
          </Row>
        )}
        {canLookForVersions && providerUpdatesOn(settings) && (
          <Row text={GENERAL.autoProgramUpdates}>
            <Switch
              label={AUTO_UPDATE_PROVIDERS_TITLE}
              checked={autoUpdateProvidersOn(settings)}
              onChange={(auto_update_providers) => changeSettings({ auto_update_providers })}
            />
          </Row>
        )}
        {canGuard && (
          <Row text={GENERAL.guard}>
            <Switch label={GUARD_TITLE} checked={guardOn(settings)} onChange={(guard) => changeSettings({ guard })} />
          </Row>
        )}
        {canStayOn && (
          <Row text={GENERAL.stayOn}>
            <Switch
              label={GENERAL.stayOn.title}
              checked={settings.stay_on === true}
              onChange={(stay_on) => changeSettings({ stay_on })}
            />
          </Row>
        )}
        <Row text={GENERAL.enterSteers}>
          <Switch label={ENTER_STEERS_TITLE} checked={enterSteers} onChange={chooseEnterSteers} />
        </Row>
        <Row text={GENERAL.fastSteer}>
          <Switch
            label={GENERAL.fastSteer.title}
            checked={settings.fast_steer === true}
            onChange={(fast_steer) => changeSettings({ fast_steer })}
          />
        </Row>
        <SideQuestionModelRow settings={settings} />
        <Row text={GENERAL.resizeImages}>
          <Switch
            label={GENERAL.resizeImages.title}
            checked={settings.resize_images === true}
            onChange={(resize_images) => changeSettings({ resize_images })}
          />
        </Row>
      </div>
      <p className="settings-foot">
        Threads keep working when this window is closed. Open Octet again to see how they are doing.
      </p>
    </section>
  );
}

function SideQuestionModelRow({ settings }: { settings: Settings }) {
  const catalog = useStore((state) => state.catalog);
  const canSide = useStore((state) => can(state, "side_question"));
  if (!canSide) return null;
  const current = settings.side_question_target ?? null;
  const value = current ? `${current.provider}::${current.model}` : "";
  const matchedProvider = current ? catalog.find((entry) => entry.provider === current.provider) : undefined;
  const matchedModel = current ? matchedProvider?.models.find((m) => m.id === current.model) : undefined;
  const hasCurrentInCatalog = matchedModel !== undefined;
  const efforts = matchedModel && current && matchedModel.efforts.length > 0 ? effortChoices(matchedModel, current) : [];
  const effortValue = matchedModel && current ? shownEffort(matchedModel, current) : "";
  return (
    <Row text={GENERAL.sideQuestionModel}>
      <div className="side-question-setting-controls" style={{ display: "flex", gap: "8px", alignItems: "center" }}>
        <select
          className="select"
          aria-label={GENERAL.sideQuestionModel.title}
          value={value}
          onChange={(event) => {
            const raw = event.target.value;
            if (raw === "") {
              void changeSettings({ side_question_target: null });
              return;
            }
            const sep = raw.indexOf("::");
            if (sep <= 0) return;
            const nextProvider = raw.slice(0, sep);
            const nextModelId = raw.slice(sep + 2);
            const nextModel = catalog
              .find((entry) => entry.provider === nextProvider)
              ?.models.find((m) => m.id === nextModelId);
            const prevEffort = current?.effort;
            const keepEffort =
              prevEffort != null && nextModel !== undefined && nextModel.efforts.includes(prevEffort)
                ? prevEffort
                : undefined;
            void changeSettings({
              side_question_target: {
                provider: nextProvider,
                model: nextModelId,
                ...(keepEffort !== undefined ? { effort: keepEffort } : {}),
              },
            });
          }}
        >
          <option value="">Follow thread</option>
          {current !== null && !hasCurrentInCatalog && (
            <option value={value}>
              {current.provider} / {current.model}
            </option>
          )}
          {catalog
            .filter((entry) => entry.models.length > 0)
            .map((entry) => (
              <optgroup key={entry.provider} label={entry.name || entry.provider}>
                {entry.models.map((m) => (
                  <option key={`${entry.provider}::${m.id}`} value={`${entry.provider}::${m.id}`}>
                    {m.name?.trim() || m.id}
                  </option>
                ))}
              </optgroup>
            ))}
        </select>
        {current !== null && efforts.length > 0 && (
          <select
            className="select"
            aria-label="Default effort for side questions"
            value={effortValue}
            onChange={(event) => {
              const nextEffort = event.target.value || undefined;
              void changeSettings({
                side_question_target: {
                  ...current,
                  ...(nextEffort !== undefined ? { effort: nextEffort } : { effort: undefined }),
                },
              });
            }}
          >
            {efforts.map(([val, label]) => (
              <option key={val} value={val}>
                {label}
              </option>
            ))}
          </select>
        )}
      </div>
    </Row>
  );
}

function AutoCompactRows({ settings }: { settings: Settings }) {
  const accounts = useStore((state) => state.accounts);
  const catalog = useStore((state) => state.catalog);
  const providerVersions = useStore((state) => state.providerVersions);

  // Connected or installed providers (plus any that already have an override).
  const providers: string[] = [];
  const add = (id: string) => {
    if (id !== "" && !providers.includes(id)) providers.push(id);
  };
  for (const account of accounts) add(account.provider);
  for (const [id, info] of Object.entries(providerVersions)) {
    if (info.installed !== null) add(id);
  }
  for (const id of Object.keys(settings.auto_compact_by_provider ?? {})) add(id);

  const globalVal = globalAutoCompactValue(settings);
  const globalChoices = AUTO_COMPACT_PERCENTS.includes(Number(globalVal) as (typeof AUTO_COMPACT_PERCENTS)[number])
    ? [...AUTO_COMPACT_PERCENTS]
    : globalVal !== "off" && Number.isFinite(Number(globalVal))
      ? [...AUTO_COMPACT_PERCENTS, Number(globalVal)].sort((a, b) => a - b)
      : [...AUTO_COMPACT_PERCENTS];

  return (
    <>
      <Row text={GENERAL.autoCompact}>
        <select
          className="select"
          aria-label={GENERAL.autoCompact.title}
          value={globalVal}
          onChange={(event) => changeSettings(withGlobalAutoCompact(event.target.value))}
        >
          <option value="off">{AUTO_COMPACT_TEXTS.off}</option>
          {globalChoices.map((percent) => (
            <option key={percent} value={String(percent)}>
              {AUTO_COMPACT_TEXTS.percent(percent)}
            </option>
          ))}
        </select>
      </Row>
      {providers.length > 0 && (
        <div className="setting-row">
          <div className="setting-copy">
            <div className="setting-title">{AUTO_COMPACT_TEXTS.byProgramHeading}</div>
          </div>
          <div className="setting-inline" style={{ flexWrap: "wrap", gap: "0.5rem" }}>
            {providers.map((provider) => {
              const label = providerName(catalog, provider);
              const val = providerAutoCompactValue(settings, provider);
              const choices =
                val !== "default" &&
                val !== "off" &&
                Number.isFinite(Number(val)) &&
                !AUTO_COMPACT_PERCENTS.includes(Number(val) as (typeof AUTO_COMPACT_PERCENTS)[number])
                  ? [...AUTO_COMPACT_PERCENTS, Number(val)].sort((a, b) => a - b)
                  : [...AUTO_COMPACT_PERCENTS];
              return (
                <label key={provider} className="setting-inline" style={{ gap: "0.35rem" }}>
                  <span className="setting-about">{label}</span>
                  <select
                    className="select"
                    aria-label={`${GENERAL.autoCompact.title} — ${label}`}
                    value={val}
                    onChange={(event) =>
                      changeSettings(withProviderAutoCompact(settings, provider, event.target.value))
                    }
                  >
                    <option value="default">{AUTO_COMPACT_TEXTS.followDefault}</option>
                    <option value="off">{AUTO_COMPACT_TEXTS.off}</option>
                    {choices.map((percent) => (
                      <option key={percent} value={String(percent)}>
                        {AUTO_COMPACT_TEXTS.percent(percent)}
                      </option>
                    ))}
                  </select>
                </label>
              );
            })}
          </div>
        </div>
      )}
    </>
  );
}

function Loading() {
  return (
    <p className="starting">
      <Spinner /> Loading…
    </p>
  );
}

// ───────────────────────── accounts ─────────────────────────

function AccountCard({ account }: { account: Account }) {
  const say = useSay();
  const catalog = useStore((state) => state.catalog);
  const [renaming, setRenaming] = useState(false);
  const [removing, setRemoving] = useState(false);
  const checks = useUsageCheck();
  const out = isExhausted(account);
  const isKey = account.kind === "api_key";
  const address = isKey ? (account.base_url ?? null) : null;
  const target = thingTarget("account", account.id);
  const { marked, ref } = useMarked<HTMLDivElement>(target);
  return (
    <div className={`account${marked ? " setting-marked" : ""}`} id={target} ref={ref}>
      <div className="account-main">
        {renaming ? (
          <input
            className="text-input"
            defaultValue={account.label}
            autoFocus
            aria-label="Account name"
            onBlur={(event) => {
              if (event.target.value.trim() !== account.label) renameAccount(account.id, event.target.value);
              setRenaming(false);
            }}
            onKeyDown={(event) => {
              if (isImeEvent(event)) return;
              if (event.key === "Enter") event.currentTarget.blur();
              if (event.key === "Escape") setRenaming(false);
            }}
          />
        ) : (
          <p className="account-name">
            {account.label}
            {account.paused && <span className="tag">set aside</span>}
            {account.signed_out === true && !account.paused && <span className="tag tag-warn">signed out</span>}
            {out && !account.paused && account.signed_out !== true && <span className="tag tag-warn">limit reached</span>}
          </p>
        )}
        {isKey ? (
          <p className="account-who">
            API key
            {address !== null && address !== "" && (
              <>
                {" · "}
                <span className="account-address" title={address}>
                  {address}
                </span>
              </>
            )}
          </p>
        ) : (
          <p className="account-who">{account.identity ?? "Signed in"}</p>
        )}
        {sharingText(account) !== null && <p className="account-who">{sharingText(account)}</p>}
        <SignedOutNotice account={account} />
        <CheckFailedNotice account={account} program={providerName(catalog, account.provider)} />
        <LimitMeters account={account} />
        {checks && (account.usage_check === true || account.usage_checked_at !== undefined) && (
          <p className="account-checked">
            <UsageAge accounts={[account]} />
            {canAsk(account) && <CheckNow account={account.id} />}
          </p>
        )}
      </div>
      <div className="account-actions">
        <IconButton icon="pencil" label="Rename" onClick={() => setRenaming(true)} />
        <IconButton
          icon={account.paused ? "play" : "pause"}
          label={account.paused ? "Use this account again" : "Set aside (do not use for now)"}
          onClick={() => pauseAccount(account.id, !account.paused)}
        />
        <IconButton icon="trash" label="Remove" onClick={() => setRemoving(true)} />
      </div>
      {removing && (
        <Dialog
          title={`Remove “${account.label}”?`}
          onClose={() => setRemoving(false)}
          actions={
            <>
              <Button onClick={() => setRemoving(false)}>Keep</Button>
              <Button
                kind="danger"
                onClick={() => {
                  removeAccount(account.id);
                  setRemoving(false);
                }}
              >
                Remove
              </Button>
            </>
          }
        >
          {isKey
            ? say("Octet forgets this key and takes it out of this computer's password store. Your chats stay. You can add the key again at any time.")
            : "Octet forgets this account and its sign-in. Your chats stay. You can add the account again at any time."}
        </Dialog>
      )}
    </div>
  );
}

function UntriedTag() {
  return (
    <span className="tag tag-quiet" role="note" tabIndex={0} title={`${UNTRIED_TAG}. ${UNTRIED_ABOUT}`} aria-label={`${UNTRIED_TAG}. ${UNTRIED_ABOUT}`}>
      {UNTRIED_BADGE}
    </span>
  );
}

/** A program's version as it is shown, at the computer itself, with an engine that knows the versions. */
function useProgramVersion(provider: string): ProviderVersion | undefined {
  return useStore((state) => (atTheComputer() ? state.providerVersions[provider] : undefined));
}

/** A program's version beside its name, and its Update (at the computer itself). */
function ProgramVersion({ provider, name }: { provider: string; name: string }) {
  const version = useProgramVersion(provider);
  return <VersionAndUpdate provider={provider} name={name} machine={null} computer={null} version={version} />;
}

/** A program's name as the head of its part: its icon, its name, and what is worth knowing beside it. */
function ProviderName({ id, name, untried }: { id: string; name: string; untried?: boolean }) {
  return (
    <h4 className="provider-name">
      <ProviderIcon provider={id} name={name} size={16} />
      <span>{name}</span>
      {untried === true && <UntriedTag />}
    </h4>
  );
}

function Subscription({ entry }: { entry: SubscriptionEntry }) {
  const { provider, accounts: mine, full } = entry;
  // The notice of a new version opened Accounts at this program.
  const at = useStore((state) => (state.accountsAt?.provider === provider.id ? state.accountsAt.n : null));
  // Not installed on the computer the page shows (capability `provider_install`).
  const install = useInstallRow(provider.id, null);
  const target = thingTarget("program", provider.id);
  useEffect(() => {
    if (at !== null) document.getElementById(target)?.scrollIntoView?.({ block: "center" });
  }, [at, target]);
  return (
    <MarkedBox target={target} className="provider">
      <div className="provider-head">
        <div className="provider-title">
          <ProviderName id={provider.id} name={provider.name} untried={provider.untried} />
          {install.kind === "none" ? <ProgramVersion provider={provider.id} name={provider.name} /> : <NotInstalled row={install} />}
        </div>
        {install.kind === "install" ? (
          // Signing in needs the program: Install takes its place.
          <InstallButton provider={provider.id} name={provider.name} machine={null} row={install} />
        ) : (
          /* One sign-in for the whole computer: it can be signed in again when it has run out, never twice. */
          <Button
            size="small"
            icon={full ? undefined : "plus"}
            title={full ? `${provider.name} has one sign-in for the whole computer. Sign in again when it has run out.` : undefined}
            onClick={() => void (full ? signIn(provider.id, false, mine.length === 1 ? { again: mine[0]!.id } : {}) : signIn(provider.id))}
          >
            {full ? "Sign in again" : mine.length === 0 ? "Sign in" : "Add another"}
          </Button>
        )}
      </div>
      <RunPanel provider={provider.id} name={provider.name} machine={null} />
      {mine.length === 0 ? (
        <p className="provider-empty">Not connected.</p>
      ) : (
        <div className="card">
          {mine.map((account) => (
            <AccountCard key={account.id} account={account} />
          ))}
        </div>
      )}
    </MarkedBox>
  );
}

/** The form for one service's key. The key lives in this form only, and only while it is open. */
function AddKeyDialog({ provider, onClose }: { provider: ApiProviderInfo; onClose: () => void }) {
  const [label, setLabel] = useState(provider.name);
  const [key, setKey] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [shown, setShown] = useState(false);
  const [checking, setChecking] = useState(false);
  /** Why the last try did not work. */
  const [problem, setProblem] = useState<string | null>(null);
  /** Whether "Add" was pressed: what is missing is only said from then on. */
  const [tried, setTried] = useState(false);
  const id = useId();

  const form = { label, key, baseUrl };
  const missing = keyFormProblem(form, provider.needs_base_url);
  const said = problem ?? (tried ? missing : null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (checking) return;
    setTried(true);
    setProblem(null);
    if (missing !== null) return;
    const values = keyFormValues(form, provider.needs_base_url);
    setChecking(true);
    const failure = await addApiAccount(provider.id, values.label, values.key, values.baseUrl);
    setChecking(false);
    if (failure !== null) {
      // What was typed stays, so it can be put right.
      setProblem(failure);
      return;
    }
    setKey("");
    onClose();
  };

  return (
    <Dialog
      title={`Add a key for ${provider.name}`}
      // Not while the key is being checked: the answer has to land somewhere.
      onClose={() => !checking && onClose()}
      actions={
        <>
          {checking && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> Checking the key…
            </span>
          )}
          <Button disabled={checking} onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" form={id} disabled={checking}>
            Add
          </Button>
        </>
      }
    >
      <form id={id} className="key-form" onSubmit={(event) => void submit(event)} noValidate>
        <label className="field">
          <span className="field-label">Name for this key</span>
          <input
            className="text-input"
            value={label}
            readOnly={checking}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setLabel(event.target.value)}
          />
        </label>
        <div className="field">
          <label className="field-label" htmlFor={`${id}-key`}>
            The key
          </label>
          <div className="key-row">
            <input
              id={`${id}-key`}
              className="text-input"
              type={shown ? "text" : "password"}
              value={key}
              readOnly={checking}
              autoFocus
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              spellCheck={false}
              placeholder="Paste the key"
              onChange={(event) => {
                setKey(event.target.value);
                setProblem(null);
              }}
            />
            <Button size="small" aria-pressed={shown} onClick={() => setShown(!shown)}>
              {shown ? "Hide" : "Show"}
            </Button>
          </div>
        </div>
        {provider.needs_base_url && (
          <label className="field">
            <span className="field-label">The service's address</span>
            <input
              className="text-input"
              type="url"
              value={baseUrl}
              readOnly={checking}
              required
              autoComplete="off"
              spellCheck={false}
              placeholder="https://…/v1"
              onChange={(event) => {
                setBaseUrl(event.target.value);
                setProblem(null);
              }}
            />
          </label>
        )}
        {said !== null && (
          <p className="dialog-problem" role="alert">
            {said}
          </p>
        )}
        <p className="key-note">
          The key is kept in this computer's password store (Windows Credential Manager). It is sent only to{" "}
          {provider.needs_base_url ? "the service at the address you enter" : provider.name}.
        </p>
      </form>
    </Dialog>
  );
}

function Accounts() {
  const accounts = useStore((state) => state.accounts);
  // What this computer lacks of the subscriptions on the user's other computers.
  const elsewhere = useStore((state) => state.elsewhere);
  const catalog = useStore((state) => state.catalog);
  const info = useStore((state) => state.info);
  /** `null`: as it starts out, shown only when one of the untried programs is in use. */
  const [moreOpen, setMoreOpen] = useState<boolean | null>(null);
  /** The service a key is being added for. */
  const [adding, setAdding] = useState<ApiProviderInfo | null>(null);

  const subscriptions = subscriptionGroups(info?.providers ?? [], accounts);
  const services = apiGroups(info?.api_providers ?? [], accounts, catalog);
  const showMore = moreOpen ?? subscriptions.moreInUse;
  // A program from before API keys says nothing about them.
  const tooOld = info !== null && info.api_providers === undefined;
  const say = useSay();
  // On a phone the programs come from the computer that stands in; one with an older Octet does not say them.
  const unsaid = useStore((state) => standInOf(state) !== null && !can(state, "services"));
  const name = useStore(hereName);
  // This computer's engine: whether a program's own sign-in is shown inside the dialog.
  const capabilities = useStore((state) => state.capabilities);
  // Opening Accounts asks the programs' versions afresh (the engine may look for newer ones sooner).
  // (On a phone only for the programs that are not installed on the computer that stands in.)
  const versionsKnown = useStore((state) => (atTheComputer() && can(state, "provider_updates")) || can(state, PROVIDER_INSTALL));
  useEffect(() => {
    if (versionsKnown) void loadProviderVersions(true);
  }, [versionsKnown]);

  return (
    <section>
      <SectionTitle tab="accounts" />
      {unsaid && <p className="settings-note">{`Update Octet on ${name} to see its accounts here.`}</p>}
      <p className="settings-lead">
        Connect the AI subscriptions you have, and add keys for the AI services you pay for by use. You can have
        several accounts of the same provider and switch between them in any thread.
      </p>

      <SubHead text={ACCOUNTS.subscriptions} className="settings-group settings-group-first" />
      {subscriptions.main.map((entry) => (
        <Subscription key={entry.provider.id} entry={entry} />
      ))}
      {subscriptions.more.length > 0 && (
        <>
          <button
            type="button"
            className="more-toggle"
            aria-expanded={showMore}
            onClick={() => setMoreOpen(!showMore)}
          >
            <Icon name={showMore ? "down" : "right"} size={14} />
            More programs ({subscriptions.more.length})
          </button>
          {showMore && subscriptions.more.map((entry) => <Subscription key={entry.provider.id} entry={entry} />)}
        </>
      )}
      {elsewhere !== null && elsewhere.length > 0 && (
        <div className="provider elsewhere-here">
          <div className="provider-head">
            <h4>{atTheComputer() ? HERE_LEAD : `On your other computers, and not on ${name}:`}</h4>
          </div>
          <div className="card">
            <MissingList list={elsewhere} machine={null} buttons />
          </div>
          <p className="settings-note">
            Signing in here is done on the service's own page, as for any subscription. Nothing of the sign-in on your
            other computers is copied.
          </p>
        </div>
      )}
      <p className="settings-foot">
        {atTheComputer()
          ? accountsFoot(capabilities)
          : say("Signing in is done by the provider's own sign-in program on this computer; its page opens in this phone's browser. Octet never sees your password.")}
      </p>

      <SubHead text={ACCOUNTS.apiKeys} className="settings-group" />
      {/* A key is never typed on a phone. */}
      {!atTheComputer() && <p className="settings-note">{API_KEYS_ON_A_COMPUTER}</p>}
      {services.map(({ provider, accounts: mine, canAdd }) => (
        <div className="provider" key={provider.id}>
          <div className="provider-head">
            <ProviderName id={provider.id} name={provider.name} />
            {canAdd && atTheComputer() && (
              <Button size="small" icon="plus" onClick={() => setAdding(provider)}>
                {mine.length === 0 ? "Add a key" : "Add another key"}
              </Button>
            )}
          </div>
          {mine.length === 0 ? (
            <p className="provider-empty">No key yet.</p>
          ) : (
            <div className="card">
              {mine.map((account) => (
                <AccountCard key={account.id} account={account} />
              ))}
            </div>
          )}
        </div>
      ))}
      {tooOld && <p className="settings-note">Adding API keys needs a newer version of Octet. It appears here once Octet has updated itself.</p>}
      {adding !== null && <AddKeyDialog provider={adding} onClose={() => setAdding(null)} />}

      <GithubAccounts />
    </section>
  );
}

// ───────────────────────── model profiles ─────────────────────────

function RowEditor({
  row,
  catalog,
  onChange,
}: {
  row: Target;
  catalog: readonly ProviderCatalog[];
  onChange: (row: Target) => void;
}) {
  const provider = catalog.find((entry) => entry.provider === row.provider);
  const model = provider?.models.find((entry) => entry.id === row.model);
  const value = `${row.provider}\n${row.model}`;
  const known = provider !== undefined && model !== undefined;
  return (
    <div className="row-editor">
      <select
        className="select"
        value={value}
        aria-label="Model"
        onChange={(event) => {
          const [nextProvider, nextModel] = event.target.value.split("\n") as [string, string];
          const info = catalog
            .find((entry) => entry.provider === nextProvider)
            ?.models.find((entry) => entry.id === nextModel);
          onChange({ provider: nextProvider, model: nextModel, effort: info?.default_effort ?? null, options: {} });
        }}
      >
        {!known && <option value={value}>{row.model} (not connected)</option>}
        {catalog.map((entry) => (
          <optgroup key={entry.provider} label={entry.name}>
            {entry.models.map((info) => (
              <option key={info.id} value={`${entry.provider}\n${info.id}`}>
                {modelChoiceName(entry, info)}
              </option>
            ))}
          </optgroup>
        ))}
      </select>
      {model && model.efforts.length > 0 && (
        <select
          className="select select-small"
          value={shownEffort(model, row)}
          aria-label="Effort"
          onChange={(event) => onChange({ ...row, effort: event.target.value || null })}
        >
          {effortChoices(model, row).map(([value, words]) => (
            <option key={value} value={value}>
              {words}
            </option>
          ))}
        </select>
      )}
      {model?.options.map((option) => {
        const on = row.options?.[option.key] === true;
        return (
          <label className="check" key={option.key} title={option.description}>
            <input
              type="checkbox"
              checked={on}
              onChange={(event) => {
                const options = { ...(row.options ?? {}) };
                if (event.target.checked) options[option.key] = true;
                else delete options[option.key];
                onChange({ ...row, options });
              }}
            />
            {option.label}
          </label>
        );
      })}
    </div>
  );
}

function ProfileEditor({ original, onDone }: { original: Profile | null; onDone: () => void }) {
  const catalog = useStore((state) => state.catalog);
  const accounts = useStore((state) => state.accounts);
  const profiles = useStore((state) => state.profiles);
  const [alias, setAlias] = useState(original?.alias ?? "");
  const [rows, setRows] = useState<Target[]>(() => {
    if (original) return original.rows;
    const first = nextRow(catalog, []);
    return first ? [first] : [];
  });
  const [allowed, setAllowed] = useState<string[] | null>(original?.accounts ?? null);
  const [saving, setSaving] = useState(false);

  const name = alias.trim();
  const taken = profiles.some((entry) => entry.alias === name && entry.alias !== original?.alias);
  const repeated = repeatedRows(catalog, rows);
  const adding = nextRow(catalog, rows);
  const problem =
    name === ""
      ? "Give the profile a name."
      : /\s|\//.test(name)
        ? "The name cannot contain spaces or slashes."
        : taken
          ? "Another profile already has this name."
          : rows.length === 0
            ? "Add at least one model."
            : repeated.size > 0
              ? REPEATS_REFUSED
              : null;

  const move = (index: number, by: number) => {
    const next = rows.slice();
    const [row] = next.splice(index, 1);
    if (row) next.splice(index + by, 0, row);
    setRows(next);
  };
  const providersUsed = new Set(rows.map((row) => row.provider));
  const relevant = accounts.filter((account) => providersUsed.has(account.provider));

  const save = async () => {
    if (problem !== null) return;
    setSaving(true);
    const saved = await saveProfile({ alias: name, rows, accounts: allowed }, original?.alias ?? null);
    setSaving(false);
    if (saved) onDone();
  };

  return (
    <div className="card profile-editor">
      <label className="field">
        <span className="field-label">Name</span>
        <input
          className="text-input"
          value={alias}
          placeholder="coder"
          autoFocus={original === null}
          onChange={(event) => setAlias(event.target.value)}
        />
      </label>

      <div className="field">
        <span className="field-label">Models, in order of preference</span>
        <ol className="profile-rows">
          {rows.map((row, index) => (
            <li key={index}>
              <span className="row-number">{index + 1}</span>
              <RowEditor
                row={row}
                catalog={catalog}
                onChange={(next) => setRows(rows.map((entry, at) => (at === index ? next : entry)))}
              />
              {repeated.has(index) && <span className="row-repeated">{REPEATED}</span>}
              <span className="row-actions">
                <IconButton icon="up" label="Move up" disabled={index === 0} onClick={() => move(index, -1)} />
                <IconButton
                  icon="down"
                  label="Move down"
                  disabled={index === rows.length - 1}
                  onClick={() => move(index, 1)}
                />
                <IconButton
                  icon="x"
                  label="Remove this model"
                  onClick={() => setRows(rows.filter((_, at) => at !== index))}
                />
              </span>
            </li>
          ))}
        </ol>
        <Button
          size="small"
          icon="plus"
          disabled={adding === null}
          title={adding === null && catalog.length > 0 ? ALL_LISTED : undefined}
          onClick={() => {
            if (adding !== null) setRows([...rows, adding]);
          }}
        >
          Add a model
        </Button>
      </div>

      <div className="field">
        <span className="field-label">Accounts it may use</span>
        <label className="check">
          <input type="radio" checked={allowed === null} onChange={() => setAllowed(null)} />
          All my accounts
        </label>
        <label className="check">
          <input
            type="radio"
            checked={allowed !== null}
            onChange={() => setAllowed(relevant.map((account) => account.id))}
          />
          Only these
        </label>
        {allowed !== null && (
          <div className="account-checks">
            {relevant.map((account) => (
              <label className="check" key={account.id}>
                <input
                  type="checkbox"
                  checked={allowed.includes(account.id)}
                  onChange={(event) =>
                    setAllowed(
                      event.target.checked ? [...allowed, account.id] : allowed.filter((id) => id !== account.id),
                    )
                  }
                />
                {account.label}
                <span className="check-detail">{providerName(catalog, account.provider)}</span>
              </label>
            ))}
            {relevant.length === 0 && <p className="usage-none">No accounts are connected for these models.</p>}
          </div>
        )}
      </div>

      <div className="editor-actions">
        {problem !== null && <span className="editor-problem">{problem}</span>}
        <Button onClick={onDone}>Cancel</Button>
        <Button kind="primary" disabled={problem !== null || saving} onClick={() => void save()}>
          Save profile
        </Button>
      </div>
    </div>
  );
}

function Profiles() {
  const profiles = useStore((state) => state.profiles);
  const catalog = useStore((state) => state.catalog);
  const accounts = useStore((state) => state.accounts);
  /** The alias being edited; "" for a new profile; `null` for none. */
  const [editing, setEditing] = useState<string | null>(null);

  return (
    <section>
      <SectionTitle tab="profiles" />
      <p className="settings-lead">
        A profile is a priority list of models with a name. A thread on a profile starts with the first model and, when
        an account or model runs out of usage — also in the middle of a task — carries on with the next one by itself.
      </p>
      {profiles.map((profile) =>
        editing === profile.alias ? (
          <ProfileEditor key={profile.alias} original={profile} onDone={() => setEditing(null)} />
        ) : (
          <MarkedBox key={profile.alias} target={thingTarget("profile", profile.alias)} className="card profile">
            <div className="profile-text">
              <p className="profile-name">{profile.alias}</p>
              <ol className="profile-list">
                {profile.rows.map((row, index) => (
                  <li key={index}>
                    {profileRowLabel(catalog, row)}
                    <span className="check-detail">{providerName(catalog, row.provider)}</span>
                  </li>
                ))}
              </ol>
              <p className="profile-accounts">
                {profile.accounts === null
                  ? "Uses all accounts"
                  : `Uses ${profile.accounts
                      .map((id) => accounts.find((account) => account.id === id)?.label ?? "a removed account")
                      .join(", ")}`}
              </p>
            </div>
            <div className="account-actions">
              <IconButton icon="pencil" label="Edit" onClick={() => setEditing(profile.alias)} />
              <IconButton icon="trash" label="Delete" onClick={() => removeProfile(profile.alias)} />
            </div>
          </MarkedBox>
        ),
      )}
      {editing === "" ? (
        <ProfileEditor original={null} onDone={() => setEditing(null)} />
      ) : (
        <Button icon="plus" disabled={catalog.length === 0} onClick={() => setEditing("")}>
          New profile
        </Button>
      )}
      {catalog.length === 0 && <p className="settings-foot">Connect an account first: profiles are built from its models.</p>}
      {profiles.length > 0 && (
        <p className="settings-foot">Pick a profile in the model menu of any thread, under “Profiles”.</p>
      )}
    </section>
  );
}

// ───────────────────────── skills and rules ─────────────────────────

/** Said where an engine from before skills cannot answer. */
const NEEDS_NEWER = "This needs a newer version of Octet. It appears here once Octet has updated itself.";

/** The folder the thread on screen works for, else the next new thread's. */
function useProject(): string | null {
  return useStore(projectOnScreen);
}

function SkillsAndRules() {
  const settings = useStore((state) => state.settings);
  if (settings === null) return <Loading />;
  return (
    <section>
      <SectionTitle tab="skills" />
      <Skills />
      <WorkingRules />
      <OwnCommands />
    </section>
  );
}

function Skills() {
  const settings = useStore((state) => state.settings);
  const project = useProject();
  /** `null`: not arrived yet. `"none"`: the engine cannot say. */
  const [skills, setSkills] = useState<SkillInfo[] | "none" | null>(null);
  const edits = useLibraryEdits();
  const libraryRev = useStore((state) => state.libraryRev);
  /** The skill in the editor; "" for a new one; `null` for none. */
  const [editing, setEditing] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    void loadSkills(project).then((list) => current && setSkills(list ?? "none"));
    return () => {
      current = false;
    };
  }, [project, libraryRev]);

  const off = settings?.disabled_skills ?? [];
  const isOff = (name: string) => off.some((entry) => entry.toLowerCase() === name.toLowerCase());
  const setOn = (name: string, on: boolean) => {
    // From the list as it is this instant: two quick clicks must not undo each other.
    const now = getState().settings?.disabled_skills ?? [];
    const rest = now.filter((entry) => entry.toLowerCase() !== name.toLowerCase());
    changeSettings({ disabled_skills: on ? rest : [...rest, name].sort() });
  };

  return (
    <>
      <p className="settings-lead">
        A skill is a short set of instructions for one kind of work, such as planning, finding a bug or reviewing a
        change. The AI picks one up by itself when the work calls for it, or when you start a message with{" "}
        <code>/name</code>.
      </p>
      {skills === null ? (
        <Loading />
      ) : skills === "none" ? (
        <p className="settings-note">{NEEDS_NEWER}</p>
      ) : (
        <div className="card">
          {skills.map((skill) => {
            const on = !isOff(skill.name);
            if (edits && editing === skill.name) {
              return (
                <LibraryEditor
                  key={skill.name}
                  kind="skill"
                  name={skill.name}
                  project={project}
                  taken={skills.map((entry) => entry.name)}
                  onDone={() => setEditing(null)}
                />
              );
            }
            return (
              <MarkedBox
                className={`setting ${on ? "" : "setting-off"}`}
                key={skill.name}
                target={thingTarget("skill", skill.name)}
                title={edits ? (rowOffers(skill.source).tooltip ?? undefined) : undefined}
              >
                <div className="setting-text">
                  <p className="setting-title">
                    {skill.name}
                    <span className="tag">{sourceTag(skill.source, skill.builtin === true)}</span>
                    {skill.changed === true && <span className="tag tag-quiet">{CHANGED_TAG}</span>}
                    {skill.too_big_to_share === true && (
                      <span className="tag tag-quiet" title={sayHere(TOO_BIG_ABOUT)}>
                        {TOO_BIG_TAG}
                      </span>
                    )}
                  </p>
                  <p className="setting-about">{skill.description}</p>
                </div>
                <div className="setting-control">
                  <Switch label={`Use the skill ${skill.name}`} checked={on} onChange={(next) => setOn(skill.name, next)} />
                  {edits && (
                    <LibraryButtons
                      kind="skill"
                      name={skill.name}
                      source={skill.source}
                      builtin={skill.builtin === true}
                      project={project}
                      onEdit={() => setEditing(skill.name)}
                    />
                  )}
                </div>
              </MarkedBox>
            );
          })}
          {skills.length === 0 && <p className="provider-empty">No skills were found.</p>}
        </div>
      )}
      {edits && skills !== null && skills !== "none" && (
        <>
          {editing === "" ? (
            <LibraryEditor
              kind="skill"
              name={null}
              project={project}
              taken={skills.map((entry) => entry.name)}
              onDone={() => setEditing(null)}
            />
          ) : (
            <NewButton text={SKILLS.newSkill} onClick={() => setEditing("")} />
          )}
          <BringBack kind="skill" />
        </>
      )}
      {skills !== null && skills !== "none" && (
        <p className="settings-foot">
          {project !== null
            ? `Shown for the project “${folderName(project)}”. A skill that is switched off is not offered to any AI.`
            : "A skill that is switched off is not offered to any AI."}
          {edits && ` ${PROJECT_CARRIES.skill}`}
        </p>
      )}
    </>
  );
}

function WorkingRules() {
  const settings = useStore((state) => state.settings);
  /** The rules as the engine has them; `null` until they arrive. */
  const [saved, setSaved] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [resetting, setResetting] = useState(false);

  const fetchRules = async () => {
    try {
      const rules = await loadHouseRules();
      setSaved(rules);
      setText(rules);
      setProblem(null);
    } catch {
      setProblem(NEEDS_NEWER);
    }
  };

  useEffect(() => {
    void fetchRules();
  }, []);

  const store = async (next: string | null) => {
    setBusy(true);
    // What is in force afterwards is whatever the engine says it is.
    if (await saveHouseRules(next)) await fetchRules();
    setBusy(false);
  };

  const on = settings?.house_rules ?? true;
  const changed = saved !== null && text !== saved;

  return (
    <>
      <SubHead text={SKILLS.workingRules} />
      <div className="card">
        <Row text={SKILLS.rulesOn}>
          <Switch
            label={SKILLS.rulesOn.title}
            checked={on}
            onChange={(house_rules) => changeSettings({ house_rules })}
          />
        </Row>
        <div className="rules-editor">
          {problem !== null ? (
            <p className="settings-note">{problem}</p>
          ) : saved === null ? (
            <Loading />
          ) : (
            <>
              <textarea
                className="text-area"
                rows={14}
                value={text}
                spellCheck={false}
                aria-label="The working rules"
                onChange={(event) => setText(event.target.value)}
                // Escape closes settings; not while there is something unsaved to lose.
                onKeyDown={(event) => !isImeEvent(event) && event.key === "Escape" && changed && event.preventDefault()}
              />
              <div className="rules-actions">
                {changed && <span className="editor-problem">Not saved yet.</span>}
                <Button disabled={busy} onClick={() => setResetting(true)}>
                  Back to Octet's own rules
                </Button>
                <Button kind="primary" disabled={!changed || busy} onClick={() => void store(text)}>
                  Save
                </Button>
              </div>
            </>
          )}
        </div>
      </div>
      {resetting && (
        <Dialog
          title="Go back to Octet's own rules?"
          onClose={() => setResetting(false)}
          actions={
            <>
              <Button onClick={() => setResetting(false)}>Keep mine</Button>
              <Button
                kind="danger"
                onClick={() => {
                  setResetting(false);
                  void store(null);
                }}
              >
                Use Octet's rules
              </Button>
            </>
          }
        >
          Anything you changed in the rules is discarded, including what is in the box now. This cannot be undone.
        </Dialog>
      )}
    </>
  );
}

function OwnCommands() {
  const project = useProject();
  const home = useStore((state) => state.info?.home ?? null);
  /** Where Octet keeps its own files, when the program says so. */
  const octetHome = useStore((state) => state.info?.octet_home ?? null);
  const listed = useStore((state) => state.commands[projectKey(project)]);
  const edits = useLibraryEdits();
  /** The command in the editor; "" for a new one; `null` for none. */
  const [editing, setEditing] = useState<string | null>(null);

  useEffect(() => {
    void loadCommands(project);
  }, [project]);

  const commands = (listed ?? []).filter((command) => command.kind === "command");
  // (A command and a skill are both typed as /name: a new command takes neither's name.)
  const slashNames = (listed ?? []).map((command) => command.name);
  const folder =
    octetHome !== null && octetHome !== ""
      ? joinPath(octetHome, "commands")
      : home !== null
        ? joinPath(home, ".octet/commands")
        : null;

  return (
    <>
      <SubHead text={SKILLS.ownCommands} note={false} />
      <p className="settings-note">
        A command is a request you saved, so that typing <code>/name</code> in the message box writes it out for the
        AI.
      </p>
      {listed === undefined ? (
        <Loading />
      ) : (
        <div className="card">
          {commands.map((command) =>
            edits && editing === command.name ? (
              <LibraryEditor
                key={command.name}
                kind="command"
                name={command.name}
                project={project}
                taken={slashNames}
                onDone={() => setEditing(null)}
              />
            ) : (
              <MarkedBox
                className="setting"
                key={command.name}
                target={thingTarget("command", command.name)}
                title={edits ? (rowOffers(command.source).tooltip ?? undefined) : undefined}
              >
                <div className="setting-text">
                  <p className="setting-title">
                    <span className="mono">/{command.name}</span>
                    {sourceTag(command.source, command.builtin === true) !== null && (
                      <span className="tag">{sourceTag(command.source, command.builtin === true)}</span>
                    )}
                    {command.changed === true && <span className="tag tag-quiet">{CHANGED_TAG}</span>}
                  </p>
                  <p className="setting-about">{command.description}</p>
                </div>
                {edits && (
                  <div className="setting-control">
                    <LibraryButtons
                      kind="command"
                      name={command.name}
                      source={command.source}
                      builtin={command.builtin === true}
                      project={project}
                      onEdit={() => setEditing(command.name)}
                    />
                  </div>
                )}
              </MarkedBox>
            ),
          )}
          {edits
            ? commands.length === 0 && <p className="provider-empty">There are no commands yet.</p>
            : !commands.some((command) => command.source !== "built-in") && (
                <p className="provider-empty">You have no commands of your own yet.</p>
              )}
        </div>
      )}
      {edits ? (
        <>
          {listed !== undefined &&
            (editing === "" ? (
              <LibraryEditor
                kind="command"
                name={null}
                project={project}
                taken={slashNames}
                onDone={() => setEditing(null)}
              />
            ) : (
              <NewButton text={SKILLS.newCommand} onClick={() => setEditing("")} />
            ))}
          <BringBack kind="command" />
          <p className="settings-foot">{PROJECT_CARRIES.command}</p>
        </>
      ) : (
        <p className="settings-foot">
          To add one, put a text file called <code>name.md</code> in{" "}
          {folder !== null ? <code>{folder}</code> : "the commands folder of Octet's home"}, or in a project's{" "}
          <code>.octet/commands</code> folder. What the file says is what the AI is asked.
        </p>
      )}
    </>
  );
}

// ───────────────────────── agents ─────────────────────────

function Agents() {
  const settings = useStore((state) => state.settings);
  const catalog = useStore((state) => state.catalog);
  const project = useStore(projectOnScreen);
  const edits = useLibraryEdits();
  const libraryRev = useStore((state) => state.libraryRev);
  const [agents, setAgents] = useState<AgentInfo[] | null>(null);
  /** The agent in the editor; "" for a new one; `null` for none. */
  const [editing, setEditing] = useState<string | null>(null);
  const [newTierName, setNewTierName] = useState("");
  const [newTierTarget, setNewTierTarget] = useState("");

  useEffect(() => {
    let current = true;
    loadAgents(project).then(
      (list) => current && setAgents(list),
      () => current && setAgents([]),
    );
    return () => {
      current = false;
    };
  }, [project, settings, libraryRev]);

  if (settings === null || agents === null) return <Loading />;

  const setModel = (agent: string, value: string) => {
    const agent_models = { ...settings.agent_models };
    if (value === "") delete agent_models[agent];
    else agent_models[agent] = value;
    changeSettings({ agent_models });
  };
  const names = agents.map((agent) => agent.name);
  const tiers = Object.entries(settings.router_tiers ?? {}).sort(([a], [b]) => a.localeCompare(b));
  const cleanNewTier = newTierName.trim().replace(/^tier\//i, "").trim();
  const canAddTier = cleanNewTier !== "" && newTierTarget.trim() !== "" && tiers.length < 32;
  const setTier = (name: string, target: string) => {
    const router_tiers = { ...(settings.router_tiers ?? {}) };
    if (target.trim() === "") delete router_tiers[name];
    else router_tiers[name] = target.trim();
    changeSettings({ router_tiers });
  };
  const addTier = () => {
    if (!canAddTier) return;
    setTier(cleanNewTier, newTierTarget);
    setNewTierName("");
    setNewTierTarget("");
  };

  return (
    <section>
      <SectionTitle tab="agents" />
      <p className="settings-lead">
        Agents are helpers a thread can hand a job to, for example “have the code-reviewer look at this”. Here you choose
        which model each one runs on.
      </p>
      <div className="card">
        {agents.map((agent) => {
          if (edits && editing === agent.name) {
            return (
              <LibraryEditor
                key={agent.name}
                kind="agent"
                name={agent.name}
                project={project}
                taken={names}
                chosenInList={settings.agent_models[agent.name] ?? null}
                paths={agent.paths}
                onDone={() => setEditing(null)}
              />
            );
          }
          // With edits there is one model on screen, the one in force (also in the editor); else the list's choice beside its own.
          const chosen = edits
            ? (modelInForce(settings.agent_models[agent.name], agent.model) ?? "")
            : (settings.agent_models[agent.name] ?? "");
          const from = edits ? sourceTag(agent.source, agent.builtin === true) : agent.source !== "built-in" ? agent.source : null;
          const paths = agentPaths(agent.paths);
          return (
            <MarkedBox
              className="setting"
              key={agent.name}
              target={thingTarget("agent", agent.name)}
              title={edits ? (rowOffers(agent.source).tooltip ?? undefined) : undefined}
            >
              <div className="setting-text">
                <p className="setting-title">
                  {agent.name}
                  <span className="tag">{agent.read_only ? "read-only" : "can edit"}</span>
                  {from !== null && from !== "" && <span className="tag">{from}</span>}
                  {agent.changed === true && <span className="tag tag-quiet">{CHANGED_TAG}</span>}
                </p>
                <p className="setting-about">{agent.description}</p>
                {paths.length > 0 && (
                  <p className="agent-paths" aria-label={`${FILE_PATTERNS_LABEL}: ${formatAgentPaths(paths)}`}>
                    <span className="agent-paths-label">{FILE_PATTERNS_LABEL}:</span>
                    {paths.map((pattern) => (
                      <code key={pattern} className="agent-path-chip">
                        {pattern}
                      </code>
                    ))}
                  </p>
                )}
              </div>
              <div className="setting-control">
                <select
                  className="select"
                  value={chosen}
                  aria-label={`Model for ${agent.name}`}
                  onChange={(event) =>
                    setModel(agent.name, edits ? (listChoiceAfter(agent.model, event.target.value) ?? "") : event.target.value)
                  }
                >
                  {edits ? (
                    // Its own model is among the models (choosing it lets go of the list's choice).
                    !agent.model && <option value="">Same as the thread</option>
                  ) : (
                    <option value="">
                      {agent.model ? `Its own choice (${choiceWords(catalog, agent.model)})` : "Same as the thread"}
                    </option>
                  )}
                  <ModelOptions chosen={chosen} />
                </select>
                {edits && (
                  <LibraryButtons
                    kind="agent"
                    name={agent.name}
                    source={agent.source}
                    builtin={agent.builtin === true}
                    project={project}
                    onEdit={() => setEditing(agent.name)}
                  />
                )}
              </div>
            </MarkedBox>
          );
        })}
        {agents.length === 0 && <p className="provider-empty">No agents were found.</p>}
      </div>
      <div className="card" style={{ marginTop: "16px" }}>
        <Row text={AGENTS.routerTiers}>{tiers.length > 0 ? <span className="tag">{tiers.length}</span> : null}</Row>
        {tiers.map(([name, target]) => (
          <div className="setting" key={name}>
            <div className="setting-text">
              <p className="setting-title">
                <code>tier/{name}</code>
              </p>
            </div>
            <div className="setting-control">
              <select
                className="select"
                value={target}
                aria-label={`Model for tier ${name}`}
                onChange={(event) => setTier(name, event.target.value)}
              >
                <ModelOptions chosen={target} />
              </select>
              <IconButton icon="x" size={14} label={`Remove tier ${name}`} onClick={() => setTier(name, "")} />
            </div>
          </div>
        ))}
        <div className="setting">
          <div className="setting-text">
            <input
              type="text"
              className="text-input"
              placeholder="Tier name (e.g. fast)"
              aria-label="New tier name"
              value={newTierName}
              onChange={(event) => setNewTierName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && canAddTier) {
                  event.preventDefault();
                  addTier();
                }
              }}
            />
          </div>
          <div className="setting-control">
            <select
              className="select"
              value={newTierTarget}
              aria-label="Target model or profile for new tier"
              onChange={(event) => setNewTierTarget(event.target.value)}
            >
              <option value="">Choose model or profile…</option>
              <ModelOptions chosen={newTierTarget} />
            </select>
            <Button size="small" disabled={!canAddTier} onClick={addTier}>
              Add
            </Button>
          </div>
        </div>
      </div>
      {edits ? (
        <>
          {editing === "" ? (
            <LibraryEditor kind="agent" name={null} project={project} taken={names} onDone={() => setEditing(null)} />
          ) : (
            <NewButton text={AGENTS.newAgent} onClick={() => setEditing("")} />
          )}
          <BringBack kind="agent" />
          <p className="settings-foot">{PROJECT_CARRIES.agent}</p>
        </>
      ) : (
        <p className="settings-foot">
          Your own agents are files in a project's <code>.octet/agents</code> or <code>.claude/agents</code> folder.
        </p>
      )}
    </section>
  );
}

// ───────────────────────── updates ─────────────────────────

/**
 * On a phone that joined a Connect: its own switch for notifications while
 * Octet is not on the screen (kept on the phone, not one of the computer's
 * settings). Not shown by a phone app from before it.
 */
function PhoneNotifications() {
  const ios = onIos();
  const joined = useStore((state) => state.connect?.joined != null);
  // (Asked afresh whenever Settings opens; the phone turns it off when notifications are not allowed.)
  const stay = useStore((state) => state.stay);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  useEffect(() => {
    if (!ios && joined) void loadStayConnected();
  }, [ios, joined]);
  if (ios || !joined || stay === null) return null;
  const problem = failed ?? (stay.refused ? NOTIFICATIONS_REFUSED : null);
  const change = async (wanted: boolean) => {
    setBusy(true);
    setFailed(null);
    try {
      await changeStayConnected(wanted);
    } catch (err) {
      setFailed(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section>
      <SubHead text={GENERAL.thisPhone} />
      <div className="card">
        <Row text={GENERAL.stayConnected}>
          <Switch label={STAY_CONNECTED} checked={stay.on} disabled={busy} onChange={(wanted) => void change(wanted)} />
        </Row>
      </div>
      <p className="settings-note">{STAY_CONNECTED_COST}</p>
      {problem !== null && (
        <p className="settings-note" role="alert">
          {problem}
        </p>
      )}
    </section>
  );
}

/** On a phone: which Octet this is, and where its updates come from. */
function PhoneAbout() {
  const version = useStore((state) => state.info?.version ?? "");
  return (
    <p className="settings-foot">
      Octet {version}. {onIos() ? UPDATES_ON_IOS : UPDATES_THROUGH_CONNECT}
    </p>
  );
}

function Updates() {
  const update = useStore((state) => state.update);
  const version = useStore((state) => state.info?.version ?? "");
  const settings = useStore((state) => state.settings);
  const canSelfUpdate = useStore((state) => can(state, SELF_UPDATE));
  const selfUpdates = useStore((state) => state.selfUpdates);
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const localStatus = selfUpdates[""];

  useEffect(() => {
    void loadSelfUpdate(null, false);
    void checkAllOtherOctetUpdates(false);
  }, []);

  const local = localUpdateSummary(localStatus, update, UPDATES.version.about);
  const otherMachines = (connect?.machines ?? []).filter((m) => !m.here);
  const newest = newestKnownVersion(version, local.available, selfUpdates, connect?.machines ?? []);
  const otherViews = otherMachines.map((machine) => ({
    machine,
    view: machineUpdateView(machine, machines[machine.id], selfUpdates[machine.id], connect?.rights ?? null, newest),
  }));
  const anyCheckable = otherViews.some(({ view }) => view.canCheck && view.phase === "idle");
  const anyChecking = otherViews.some(({ view }) => view.phase === "checking");
  const updatableCount = otherViews.filter(({ view }) => view.action === "update" || view.action === "restart").length;

  return (
    <section>
      <SectionTitle tab="updates" />
      <div className="card">
        <Row text={UPDATES.version} title={`${UPDATES.version.title} ${version}`} about={local.summary}>
          {local.available !== null ? (
            <Button kind="primary" disabled={local.busy} onClick={() => void installUpdate()}>
              {local.busy && <Spinner size={12} />}
              {local.buttonLabel}
            </Button>
          ) : (
            <Button icon={local.busy ? undefined : "refresh"} disabled={local.busy} onClick={() => void checkForUpdate(true)}>
              {local.busy && <Spinner size={12} />}
              {local.buttonLabel}
            </Button>
          )}
        </Row>
        {canSelfUpdate && settings !== null && (
          <Row text={UPDATES.autoUpdate}>
            <Switch
              checked={autoUpdateOn(settings)}
              onChange={(on) => void changeSettings({ auto_update: on })}
              label={AUTO_UPDATE_TITLE}
            />
          </Row>
        )}
      </div>

      {otherMachines.length > 0 && (
        <>
          <div className="updates-others-head">
            <SubHead text={UPDATES.otherComputers} className="" level={2} />
            <div className="updates-others-actions">
              {anyCheckable && (
                <Button size="small" icon={anyChecking ? undefined : "refresh"} disabled={anyChecking} onClick={() => void checkAllOtherOctetUpdates(true)}>
                  {anyChecking ? "Checking…" : "Check all"}
                </Button>
              )}
              {updatableCount > 0 && (
                <Button kind="primary" size="small" onClick={() => void updateAllOtherMachines()}>
                  {updatableCount > 1 ? `Update all (${updatableCount})` : "Update"}
                </Button>
              )}
            </div>
          </div>
          <div className="card">
            {otherViews.map(({ machine, view }) => (
              <div className="setting-row" key={machine.id}>
                <div className="setting-text">
                  <div className="setting-title">
                    {view.name}
                    {view.version !== "" && <code className="provider-version">{view.version}</code>}
                  </div>
                  <div className="setting-about">{view.summary}</div>
                </div>
                <div className="setting-control">
                  {(view.action === "update" || view.action === "restart") && view.buttonLabel !== null && (
                    <Button kind="primary" size="small" onClick={() => void updateMachineOctet(machine.id)}>
                      {view.buttonLabel}
                    </Button>
                  )}
                  {view.action === "check" && (
                    <Button size="small" icon="refresh" onClick={() => void loadSelfUpdate(machine.id, true)}>
                      Check
                    </Button>
                  )}
                  {view.action === "busy" && view.buttonLabel !== null && (
                    <Button size="small" disabled>
                      <Spinner size={12} />
                      {view.buttonLabel}
                    </Button>
                  )}
                </div>
              </div>
            ))}
          </div>
          <p className="settings-note">{PHONE_UPDATES_NOTE}</p>
        </>
      )}

      <FleetProviders />

      <RemoveOctet />
    </section>
  );
}

// ───────────────────────── fleet AI program updates ─────────────────────────

function FleetProviderRow({
  machineId,
  machineName,
  item,
  onAskUpdate,
}: {
  machineId: string | null;
  machineName: string;
  item: FleetProviderItem;
  onAskUpdate: (target: FleetUpdateTarget) => void;
}) {
  const run = useStore((state) => runOn(state, machineId, item.provider));
  const showPanel = run !== undefined && run.kind !== "install";
  const showUpdatableVersion = item.updatable && item.newest !== null;

  return (
    <li className="fleet-provider-item">
      <div className="fleet-provider-head">
        <span className="fleet-provider-name">{item.label}</span>
        {showUpdatableVersion ? (
          <code className="provider-version fleet-version-chip fleet-version-behind">
            {item.installed} → {item.newest}
          </code>
        ) : (
          <code className="provider-version fleet-version-chip">{item.installed}</code>
        )}
        <span className="fleet-provider-status">
          {item.running ? (
            <span className="fleet-status-running" role="status">
              <Spinner size={12} /> Updating…
            </span>
          ) : item.updatable && item.inUse !== null ? (
            <span className="fleet-status-busy" title={item.inUse}>
              In use
            </span>
          ) : item.updatable && item.canAct && item.command !== null && item.newest !== null ? (
            <Button
              size="small"
              className="button-xs"
              icon="download"
              aria-label={`Update ${item.label} on ${machineName}`}
              onClick={() =>
                onAskUpdate({
                  machineId,
                  machineName,
                  provider: item.provider,
                  label: item.label,
                  installed: item.installed,
                  newest: item.newest!,
                  command: item.command!,
                  idleThreads: item.idleThreads,
                })
              }
            >
              Update
            </Button>
          ) : item.updatable && !item.canAct ? (
            <span className="fleet-status-muted">Update available</span>
          ) : !showPanel && item.runEnd !== null ? (
            <span className={item.runEnd.ok ? "fleet-status-ok" : "fleet-status-failed"} role="status">
              {item.runEnd.text}
            </span>
          ) : (
            <span className="fleet-status-muted">Up to date</span>
          )}
        </span>
      </div>
      {item.updatable && item.inUse !== null && <p className="setting-about fleet-busy-note">{item.inUse}</p>}
      {showPanel && <RunPanel provider={item.provider} name={item.label} machine={machineId} />}
    </li>
  );
}

function FleetProviders() {
  const here = useStore(hereName);
  const canLookForVersions = useStore((state) => can(state, PROVIDER_UPDATES));
  const localVersions = useStore((state) => state.providerVersions);
  const localRuns = useStore((state) => state.providerUpdates);
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const programsThere = useStore((state) => state.programsThere);
  const providers = useStore((state) => state.info?.providers);

  const [checking, setChecking] = useState(false);
  const [confirmTargets, setConfirmTargets] = useState<FleetUpdateTarget[] | null>(null);

  const atComp = atTheComputer();
  const localDisplayName = connect?.machines.find((m) => m.here)?.name ?? here;
  const remoteReachKey = (connect?.machines ?? [])
    .filter((m) => !m.here)
    .map((m) => `${m.id}:${m.online}:${m.reach}`)
    .join(",");

  useEffect(() => {
    void checkAllFleetProviders(false);
  }, [remoteReachKey]);

  const summary = useMemo(
    () =>
      fleetProvidersSummary({
        hereName: localDisplayName,
        atComputer: atComp,
        canLookForVersions,
        localVersions,
        localRuns,
        connectMachines: connect?.machines,
        machines,
        programsThere,
        rights: connect?.rights ?? null,
        providers: providers ?? [],
      }),
    [
      localDisplayName,
      atComp,
      canLookForVersions,
      localVersions,
      localRuns,
      connect?.machines,
      connect?.rights,
      machines,
      programsThere,
      providers,
    ],
  );

  if (summary.machines.length === 0) return null;

  const checkAll = async () => {
    if (checking) return;
    setChecking(true);
    try {
      await checkAllFleetProviders(true);
    } finally {
      setChecking(false);
    }
  };

  const busyNote = fleetBusyNote(summary.busyCount);
  const hasRemote = summary.machines.some((m) => !m.here);
  const confirmHasIdle = confirmTargets !== null && confirmTargets.some((target) => target.idleThreads > 0);

  return (
    <>
      <div className="updates-others-head">
        <div>
          <h2>{FLEET_PROVIDERS_TITLE}</h2>
          <p className="settings-note">{FLEET_PROVIDERS_ABOUT}</p>
        </div>
        <div className="updates-others-actions">
          <Button size="small" icon={checking ? undefined : "refresh"} disabled={checking} onClick={() => void checkAll()}>
            {checking && <Spinner size={12} />}
            {checking ? "Checking…" : "Check all"}
          </Button>
          {summary.updatableTargets.length > 0 && (
            <Button
              kind="primary"
              size="small"
              disabled={summary.anyRunning}
              onClick={() => setConfirmTargets(summary.updatableTargets)}
            >
              {summary.anyRunning && <Spinner size={12} />}
              {`Update all (${summary.updatableTargets.length})`}
            </Button>
          )}
        </div>
      </div>

      <div className="card">
        {summary.machines.map((machine) => (
          <div className="setting fleet-machine-row" key={machine.id ?? "__here__"}>
            <div className="fleet-machine-body">
              <p className="setting-title fleet-machine-title">
                {machine.name}
                {machine.here && machine.name !== "This PC" && <span className="tag">This PC</span>}
              </p>
              {machine.items.length === 0 ? (
                <p className="setting-about">
                  {checking ? (
                    <>
                      <Spinner size={12} /> Checking installed programs…
                    </>
                  ) : machine.loaded ? (
                    "No supported AI programs found."
                  ) : (
                    "Loading installed programs…"
                  )}
                </p>
              ) : (
                <ul className="fleet-providers-list" aria-label={`AI programs on ${machine.name}`}>
                  {machine.items.map((item) => (
                    <FleetProviderRow
                      key={item.provider}
                      machineId={machine.id}
                      machineName={machine.name}
                      item={item}
                      onAskUpdate={(target) => setConfirmTargets([target])}
                    />
                  ))}
                </ul>
              )}
            </div>
          </div>
        ))}
      </div>

      {busyNote !== null && <p className="settings-note">{busyNote}</p>}
      {hasRemote && connect?.rights === "look" && (
        <p className="settings-note">
          This device may only look at your other computers: AI program updates there must be started from a device that may change things.
        </p>
      )}

      {confirmTargets !== null && (
        <Dialog
          title={fleetConfirmTitle(confirmTargets)}
          onClose={() => setConfirmTargets(null)}
          actions={
            <>
              <Button onClick={() => setConfirmTargets(null)}>Cancel</Button>
              <Button
                kind="primary"
                onClick={() => {
                  const targets = confirmTargets;
                  setConfirmTargets(null);
                  void updateAllFleetProviders(targets);
                }}
              >
                {confirmTargets.length === 1 ? "Update" : `Update all (${confirmTargets.length})`}
              </Button>
            </>
          }
        >
          {confirmTargets.length === 1 ? (
            <>
              <p>
                This runs on <strong>{confirmTargets[0]!.machineName}</strong> ({confirmTargets[0]!.installed} →{" "}
                {confirmTargets[0]!.newest}):
              </p>
              <code className="update-command">{confirmTargets[0]!.command}</code>
            </>
          ) : (
            <>
              <p>This runs each vendor's update command on its computer:</p>
              <ul className="fleet-confirm-list">
                {confirmTargets.map((target) => (
                  <li key={`${target.machineId ?? "__here__"}:${target.provider}`} className="fleet-confirm-item">
                    <div className="fleet-confirm-label">
                      <strong>{target.machineName}</strong> — {target.label}{" "}
                      <span className="fleet-confirm-versions">
                        ({target.installed} → {target.newest})
                      </span>
                    </div>
                    <code className="update-command">{target.command}</code>
                  </li>
                ))}
              </ul>
            </>
          )}
          {confirmHasIdle && <p className="update-rest">{RESTED_FIRST}</p>}
          {confirmTargets.length > 1 && busyNote !== null && <p className="setting-about">{busyNote}</p>}
        </Dialog>
      )}
    </>
  );
}

// ───────────────────────── removing Octet ─────────────────────────

function RemoveOctet() {
  const home = useStore((state) => state.info?.octet_home ?? "");
  const [asking, setAsking] = useState(false);
  const [everything, setEverything] = useState(false);
  const [removing, setRemoving] = useState(false);
  const close = () => {
    if (!removing) setAsking(false);
  };
  return (
    <>
      <SubHead text={UPDATES.removeOctet} className="" level={2} />
      <div className="card">
        <Row text={UPDATES.remove}>
          <Button kind="danger" onClick={() => setAsking(true)}>
            Remove…
          </Button>
        </Row>
      </div>
      {asking && (
        <Dialog
          title="Remove Octet from this computer?"
          onClose={close}
          actions={
            <>
              <Button kind="quiet" disabled={removing} onClick={close}>
                Cancel
              </Button>
              <Button
                kind="danger"
                disabled={removing}
                onClick={() => {
                  setRemoving(true);
                  void uninstallOctet(everything).then((started) => {
                    if (!started) setRemoving(false);
                  });
                }}
              >
                {removing ? "Removing…" : "Remove Octet"}
              </Button>
            </>
          }
        >
          {removing ? (
            <p>Octet is being removed. This window closes by itself in a moment.</p>
          ) : (
            <>
              <p>Threads that are working are stopped, open terminals are closed, and this window closes.</p>
              <label className="check remove-choice">
                <input type="checkbox" checked={everything} onChange={(event) => setEverything(event.target.checked)} />
                Also delete my chats, accounts, stored keys and settings
              </label>
              <p className="setting-about">
                {everything
                  ? "The threads' own copies of your projects are deleted too (what was committed there stays in the project, on its branch; what was not is lost), and so are the sign-ins the browser kept for projects and the files pages downloaded."
                  : `They are kept in ${home} for when you install Octet again, and so are the sign-ins the browser kept for projects and the files pages downloaded.`}
              </p>
              <p className="setting-about">The browser Octet downloaded is removed either way. Browsers installed on this computer are not touched.</p>
            </>
          )}
        </Dialog>
      )}
    </>
  );
}
