// Everything the screens show, in one place, and everything they can do.
//
// The engine is the source of truth: this store holds a copy of what the
// engine said and asks the engine for every change. Nothing here is saved by
// the app itself except small conveniences (the last project folder used).

import { useSyncExternalStore } from "react";

import { isUnknownCommand } from "./accounts";
import { clearSendId, sendIdFor } from "./sendid";
import { carriedOf, type Carried } from "./adopt";
import {
  addPending,
  ATTACH_NEEDS_NEWER,
  attachmentKind,
  attachmentsProblem,
  base64Of,
  carriedPath,
  fileName,
  imageMime,
  MAX_ATTACHMENTS,
  pastedName,
  pendingOf,
  savableProblem,
  TOO_MANY,
  uploadsProblem,
  type Pending,
  type Upload,
} from "./attachments";
import { automationsOf } from "./automations";
import { CARRY_ON, WAIT_AUTO_CONTINUE, waitingOf } from "./carryon";
import { installEnded, loadLine, NO_BROWSER_SAID, NO_SETUP, withInstall, withStatus, type BrowserSetup } from "./browser";
import { backend, type Backend } from "./bridge";
import { exportFileName } from "./library";
import { dataOf, pageCopiesPictures, pngBlob, pngOf, saveName } from "./pictures";
import { fileNameOf, shotName, SHOT_FAILED, SHOT_SAVED, type PageFound } from "./browsermore";
import { copyText } from "./clipboard";
import {
  addExtraDirList,
  EXTRA_DIRS_CAPABILITY,
  projectExtraDirsFor,
  removeExtraDirList,
} from "./extradirs";
import { PROJECT_RELOCATE, relocateQuestion } from "./projectrelocate";
import {
  ALL,
  HERE,
  awayInThread,
  awayKind,
  filterNow,
  lineUp,
  machineFor,
  machinesFrom,
  mergeDraftWithDefaults,
  mergeHits,
  noAttaching,
  notSearched,
  parseRememberedIsolation,
  parseRememberedPermission,
  parseRememberedTarget,
  readsCopy,
  runChoices,
  searchedBy,
  shownAsRead,
  THIS_PC,
  withLocalThreads,
  withMachineTerminals,
  withMachineThreads,
  without,
  withoutMachine,
  type Draft,
  type Found,
  type FoundHit,
  type MachineState,
  type RememberedDraft,
} from "./machines";
import { answersItself, signedInAgain, signedInNow, signInLineLost, signInNeedsNewer } from "./elsewhere";
import { ALLOW_FIRST, ANDROID_ASKS, atTheComputer, NONE_ON, onPhone, PHONE_TRYING, phoneLayer, phoneUpdateReady } from "./phone";
import type { OnScreen, Step } from "./back";
import { isNarrow } from "./narrow";
import { askKey, askNotice, asideStill, asksOf, newAsks } from "./letin";
import { hereLabel, NONE_NAME, sayAbout, standsInNow } from "./words";
import { WRITTEN_TEXTS, writtenOn } from "./written";
import { mergeUsage, type MergedUsage, type NotCounted, type UsageFrom } from "./library";
import { serversOf, type ServerInput } from "./mcp";
import { localServersWith, pushOverridePatch, SHARED_SETTINGS } from "./shared";
import { folderName } from "./format";
import {
  alreadyThereWords,
  besideProblem,
  isThere,
  normalizeLocalPath,
  resolveRemoteMatch,
  SEND_STOPPED,
  sendQueue,
  skippedLine,
  takeId,
  trustedWith,
  withSaid,
  type CloneFlow,
  type RemoteProjectLinks,
} from "./projects";
import { type SignInFlow, showsSignInScreen, signsInHere } from "./signin";
import { applyEvents, EMPTY, nextSeq, openQuestion, type OpenQuestion, type Transcript } from "./transcript";
import {
  ADVANCE_MS,
  allAnswers,
  answerRequest,
  dismissRequest,
  freshDraft,
  optionForKey,
  progressOf,
  settledDrafts,
  toggled,
  typed as typedAnswer,
  type KeyPress,
  type QuestionDraft,
} from "./questions";
import { hasSomething, type Aside } from "./aside";
import { deleteQuestion, KIND_WORD, listChoicesDropped, restoreQuestion, type SaveRequest } from "./libraryedit";
import { Questions, type Answer, type Asked, type Question } from "./confirm";
import { opensAsking, USAGE_CHECK } from "./usagecard";
import { OPENED_KEY, openedNow } from "./palette";
import { pruneVisits, recordVisit } from "./recentthreads";
import { lineCount, pastedFileName } from "./paste";
import { draftFolder, NO_PROJECT_CAPABILITY, NO_PROJECT_KEY, type DraftFolder } from "./noproject";
import {
  cloneRequest,
  createQuestion,
  createRequest,
  ghLoginRequest,
  GITHUB_ACCOUNTS,
  removeGithubQuestion,
  repositorySetRequest,
  TOKEN_NEEDS_NEWER,
} from "./github";
import {
  FILES_KEPT,
  folderKey,
  githubFieldsOf,
  joinProjects,
  nameIn,
  pinKey,
  PROJECT_FILES,
  PROJECT_PAGES,
  projectIn,
  projectName,
  removeQuestion,
  sameFolder,
  threadsIn,
  type Project,
} from "./projectpages";
import {
  branchOf,
  broughtIn,
  isClashRefusal,
  mergeAllQuestion,
  mergeAllSaid,
  mergeAllThreads,
  PROJECT_MERGE,
  saidOnce,
  sortOutText,
  undoQuestion,
  type Said,
  type SaidLine,
} from "./projectwork";
import {
  forgetIdentityQuestion,
  NEEDS_NEWER as SERVER_NEEDS_NEWER,
  PROJECT_SERVERS,
  removeServerQuestion,
  type ServerAddInput,
  type ServerChange,
} from "./servers";
import {
  askRoad,
  NEEDS_NEWER as SECRETS_NEED_NEWER,
  removePassphraseQuestion,
  secretChangeOf,
  removeSecretQuestion,
  SECRETS,
  secretsChoices,
  secretsShown,
  type SecretAddInput,
  type SecretsChoice,
} from "./secrets";
import { addToUnsent, applyRemoteDraft, deleteUnsent, moveUnsent } from "./unsent";
import { applySyncedShortcuts, getShortcutOverrides, setShortcutsChangeHook } from "./shortcuts";
import { FINISH_SOUND_KEY, finishSoundEnabled, playFinishSound, setFinishSoundEnabled } from "./sound";
import { arrangeKept, keepArrange, listArrange, type Arrange } from "./threadlist";
import { ENTER_STEERS_KEY, QUEUE_HELD, type QueueRefusal } from "./queue";
import { STEP_CHANGES } from "./steps";
import { COMPUTER_CAP } from "./computer";
import type { GitAction } from "./gitactions";
import {
  dropRecent,
  evictableTranscripts,
  MAX_CACHED_DESKTOP,
  MAX_CACHED_PHONE,
  touchRecent,
} from "./transcriptcache";
import type {
  Account,
  AccountElsewhere,
  AgentInfo,
  AppInfo,
  ApprovalDecision,
  AttachSource,
  Automation,
  BrowserGo,
  BrowserInput,
  BrowserState,
  BrowserTab,
  CommandInfo,
  ComputerAlert,
  ComputerControlAction,
  ComputerInput,
  ComputerSandboxAction,
  ComputerState,
  ComputerStatus,
  ComputerWindow,
  ConnectAsking,
  ConnectDevice,
  ConnectGate,
  ConnectPairing,
  ConnectInfo,
  Defaults,
  MachineInfo,
  NotificationTap,
  StayConnected,
  DiffView,
  FolderList,
  GithubAccount,
  GithubLogin,
  GithubRepo,
  SecretInfo,
  SecretList,
  SecretLock,
  ServerInfo,
  ServerRule,
  ImportableChat,
  Isolation,
  LibraryItem,
  LibraryKind,
  LocalServer,
  BrowserStatus,
  McpServerInfo,
  Notification,
  OctetEvent,
  OctetUpdateStatus,
  Origin,
  PermissionMode,
  Profile,
  ProjectInfo,
  ProjectSent,
  ProjectWork,
  Proposal,
  ProviderCatalog,
  ProviderVersion,
  PullRequestDetails,
  Request,
  Response,
  SearchHit,
  Settings,
  SharedOverview,
  SkillInfo,
  SpeechModel,
  Target,
  TerminalInfo,
  ThreadGit,
  ThreadMeta,
  ThreadSnapshot,
  UsageHistory,
  VoiceDownload,
  Waiting,
} from "./types";
import { askAgainNow, lots, PULL_REQUESTS, threadsOn, withThreadGit } from "./pullrequests";
import { machineAnswering, machineUpdateView, newestKnownVersion, SELF_UPDATE } from "./selfupdate";
import {
  inOrder,
  noticeDue,
  NOTICED_KEY,
  noticeKey,
  noticeText,
  PROVIDER_UPDATES,
  updatable,
  UPDATE_STARTED,
  withProgress,
  type UpdateRun,
} from "./providerupdates";
import type { FleetUpdateTarget } from "./fleetproviders";
import { INSTALL_STARTED, missingForSignIn, PROVIDER_INSTALL } from "./providerinstall";
import { thingTarget } from "./settingstexts";
import {
  IDLE,
  LANGUAGES_KEY,
  languagesFrom,
  preferredLanguages,
  WHERE_KEY,
  whereFrom,
  type Dictation,
  type Where,
} from "./voice";

export type SettingsTab =
  | "general"
  | "shortcuts"
  | "voice"
  | "accounts"
  | "usage"
  | "profiles"
  | "skills"
  | "tools"
  | "secrets"
  | "computer"
  | "agents"
  | "connect"
  | "updates";

export type { Draft, MachineState } from "./machines";

/** A thread's Computer Use state and visible windows, as its engine last said. */
export interface ComputerOf {
  /** `null` until the engine has answered or sent a state update. */
  state: ComputerState | null;
  /** Desktop windows visible to Computer Use when last listed for this thread. */
  windows: readonly ComputerWindow[];
  /** Connection generation (`connection`, or its computer's) when last loaded; 0 for never loaded. */
  heard: number;
  /** Plain-language refusal from the last Computer Use action on this thread, if any. */
  problem: string | null;
}

/** High-visibility banner state while Computer Use is actively controlling a desktop window. */
export interface ComputerAlertState extends ComputerAlert {
  /** Which Connect computer emitted the alert (`null`: this computer / phone stand-in). */
  machine: string | null;
}

/** Stable empty window list for React `useStore` selectors (`Object.is`-safe). */
export const EMPTY_COMPUTER_WINDOWS: readonly ComputerWindow[] = [];

/** Stable empty per-thread Computer Use record for React `useStore` selectors (`Object.is`-safe). */
export const NO_COMPUTER: ComputerOf = {
  state: null,
  windows: EMPTY_COMPUTER_WINDOWS,
  heard: 0,
  problem: null,
};

/** A thread's browser, as its engine last said it. */
export interface BrowserOf {
  /** Its tabs, oldest first. */
  tabs: readonly BrowserTab[];
  /** The tab the AI works in. */
  current: string | null;
  /** `null` until the engine has said. */
  state: BrowserState | null;
  /** The connection (`connection`, or its computer's) its tabs were last asked on: 0 for only heard of. */
  heard: number;
}

/** How the review pane lays out changes. */
export type DiffLayout = "inline" | "split";

export interface Toast {
  id: number;
  kind: "error" | "info";
  title?: string;
  text: string;
  thread?: string | null;
  /** A file the message is about, shown after the text and opened with a click. */
  path?: string;
  /** The AI program a new version is out of: its "Update" opens Settings → Accounts at it, and it stays until dismissed. */
  provider?: string;
  /** A screenshot of the browser pane's page that was saved: "Copy image", "Copy path", "Show in folder" (T3 Code's notice). */
  shot?: { path: string; png: string };
}

export interface UpdateState {
  /** A newer version that can be installed. */
  available: string | null;
  /** Desktop: a newer version already installed on disk, waiting for Restart. */
  installed?: string | null;
  /**
   * On a phone also: `fetching` (it comes from Connect, `progress` says how
   * far), `asked` (handed to Android's installer, which asks the person) and
   * `allow` (handed over while Android first asks whether Octet may install
   * updates: the person comes back and taps Install again).
   */
  phase: "idle" | "checking" | "installing" | "fetching" | "asked" | "allow";
  /** On a phone, while it is fetched: how many bytes of how many have come. */
  progress: { done: number; size: number } | null;
  /** What the last check or install said, when it did not work. */
  problem: string | null;
  /** The user said "later" to this version in this session. */
  dismissed: string | null;
  checkedNow: boolean;
}

/** Dictation, as the screen shows it. What happens is in `dictation.ts`. */
export interface VoiceState {
  dictation: Dictation;
  /** How loud the microphone hears it right now, 0 to 1. */
  level: number;
  /** The speech models; `null` until they were asked for. */
  models: SpeechModel[] | null;
  /** The speech model that is being downloaded, and how far it has come. */
  download: VoiceDownload | null;
  /** Where speech is turned into text; off until the person chooses. Kept by this window. */
  where: Where;
  /** The languages the person speaks, never none; the computer's until they say. Kept by this window. */
  spoken: string[];
  /** The dialog for getting a speech model is on screen. */
  settingUp: boolean;
  /**
   * What "Try it" in Settings → Voice heard last (empty: no words); `null`
   * when nothing was tried. Shown there and kept nowhere else.
   */
  tried: string | null;
  /** Last failed transcription that can still be retried from memory. */
  failedDictation: { key: string; message: string } | null;
  /** Most recent grammar/spelling cleanup undo info for the composer chip (in memory only). */
  lastCleanup: { key: string; raw: string; cleaned: string } | null;
}

export interface State {
  phase: "starting" | "ready" | "reconnecting";
  engineError: string | null;
  info: AppInfo | null;
  threads: Readonly<Record<string, ThreadSnapshot>>;
  accounts: readonly Account[];
  catalog: readonly ProviderCatalog[];
  profiles: readonly Profile[];
  settings: Settings | null;
  draft: Draft;
  /** The thread on screen; `null` is the "new thread" screen. */
  selected: string | null;
  view: View;
  /** In the Projects view: the project whose page is open (`machine`: its computer, `null` this one); `null` for the list. */
  projectPage: ProjectPage | null;
  /** The thread currently open in the "Move to project…" modal, if any. */
  movingThread: string | null;
  /**
   * The projects each computer's engine keeps (capability `project_pages`),
   * as it last listed them, by computer (`""`: this one; on a phone the
   * machine that stands in). One that has not answered is missing.
   */
  projectLists: Readonly<Record<string, readonly ProjectInfo[]>>;
  /** The archived threads of each computer, asked for by the Projects page (`""`: this one). */
  archivedThreads: Readonly<Record<string, readonly ThreadSnapshot[]>>;
  /** The projects being removed right now from this window (`projectRef`): out of every list until their engine has said. */
  removingProjects: Readonly<Record<string, true>>;
  /**
   * A project's branch and its threads together (capability `project_merge`),
   * as its engine last said, by `pinKey(machine, dir)`. One not asked about is missing.
   */
  projectWork: Readonly<Record<string, ProjectWork>>;
  /** What runs now from this window for a project's work (Merge all, a thread's merge…), by `pinKey`. */
  projectRuns: Readonly<Record<string, ProjectRun>>;
  /** What came of the last of those, said in the project's "Work to merge" section, by `pinKey`. */
  projectSaid: Readonly<Record<string, Said>>;
  /**
   * Each computer's GitHub accounts (capability `github_accounts`), as its
   * engine last said, by computer (`""`: this one; on a phone the machine
   * that stands in). One not asked yet is missing.
   */
  githubAccounts: Readonly<Record<string, readonly GithubAccount[]>>;
  /**
   * A project's servers (capability `project_servers`), as its engine last
   * said, by `pinKey(machine, dir)`; one not asked about is missing. Never a
   * key or a passphrase: the engine never says one, and the page keeps none.
   */
  projectServers: Readonly<Record<string, readonly ServerInfo[]>>;
  /**
   * A computer's secrets and their lock (capability `secrets`), as its engine
   * last said, by `listKey(machine)`; one not asked is missing. Never a value
   * or a passphrase: the engine never says one, and the page keeps none.
   */
  secrets: Readonly<Record<string, SecretList>>;
  /** The computer chosen at the top of Settings → Secrets (`null`: this one; on a phone, the one standing in). */
  secretsMachine: string | null;
  settingsTab: SettingsTab;
  /** In the phone layout (`narrow.ts`): the thread (or the start of a new one) is on screen over the list. */
  threadOpen: boolean;
  /** In the phone layout: a page of Settings is on screen over the list of its pages. */
  settingsPage: boolean;
  /** The row of Settings a search chose: scrolled to and marked for a moment (`n` tells one choice from the next). */
  settingsMark: { target: string; n: number } | null;
  /** Counted up when an agent, skill or command was changed, removed or added: Settings' lists are fetched again. */
  libraryRev: number;
  /** The usage checks under way: an account's id, or `ALL_ACCOUNTS` for every account that can be asked. */
  usageChecks: readonly string[];
  /** What the thread on screen changed is open (beside it, or in the phone layout over it). */
  reviewing: boolean;
  /** Whether the read-only side question drawer is open beside the active thread. */
  sideQuestionOpen: boolean;
  /** Whether the live Helpers / swarm overview pane is open beside the active thread. */
  helpersPaneOpen: boolean;
  /** Whether the live Computer Use pane is open beside the active thread. */
  computerOpen: boolean;
  /** Each thread's Computer Use state and window list, keyed by thread id. */
  computers: Readonly<Record<string, ComputerOf>>;
  /** Computer Use readiness and active status by computer (`""`: this computer, or Connect machine id). */
  computerStatuses: Readonly<Record<string, ComputerStatus>>;
  /** Active high-visibility Computer Use alert banner, or `null` when idle. */
  computerAlert: ComputerAlertState | null;
  /** Active side-question thread id per parent thread id. */
  sideThreadByParent: Record<string, string>;
  /** Unsent side-question draft text per parent thread id. */
  sideDraftByParent: Record<string, string>;
  /**
   * An action of the Changes pane asked for from elsewhere (the details
   * card's menu): the pane opens at it. `n` tells two asks for the same apart.
   */
  reviewAt: { thread: string; action: GitAction; n: number } | null;
  /** The computers whose lists are being asked for right now (they are catching up); `""`: this computer's own (on a phone: the stand-in's). */
  catchingUp: Readonly<Record<string, true>>;
  /** The work Octet starts by itself; `null` until the engine has said (or when it cannot). */
  automations: readonly Automation[] | null;
  /** Why the automations could not be fetched, as a sentence. */
  automationsProblem: string | null;
  transcripts: Readonly<Record<string, Transcript>>;
  /** Threads whose history has arrived. */
  loaded: Readonly<Record<string, true>>;
  /**
   * Threads this window noticed something in that was not looked at yet. The
   * engine keeps its own mark (`meta.unread`); a thread is "to look at" when
   * either says so.
   */
  unread: Readonly<Record<string, true>>;
  update: UpdateState;
  toasts: readonly Toast[];
  recentProjects: readonly string[];
  /** Threads whose first message is waiting for their own copy to be made. */
  preparing: Readonly<Record<string, true>>;
  diffLayout: DiffLayout;
  /** Whether archived threads are shown in the sidebar (synced across Connect). */
  showArchived: boolean;
  /** Whether thread search includes archived threads (synced across Connect). */
  searchArchived: boolean;
  /**
   * What can be typed as `/name`, per project folder (see `projectKey`). A
   * folder is missing until the engine has answered for it.
   */
  commands: Readonly<Record<string, readonly CommandInfo[]>>;
  /** A message the conversation on screen should scroll to and point out (a search result was opened). */
  focus: { thread: string; seq: number } | null;
  /** Recently visited thread IDs (newest first) for Ctrl+Tab switching. */
  recentThreads: readonly string[];
  /** Incremented when the "Jump back to my last message" shortcut fires. */
  jumpUserMessageTick: number;
  /**
   * The files waiting to go with the next message, per thread (see
   * `NEW_THREAD` for a thread that does not exist yet). Kept until sent.
   */
  attached: Readonly<Record<string, readonly Pending[]>>;
  /** The terminals each thread has open; a thread without any is missing. */
  terminals: Readonly<Record<string, readonly TerminalInfo[]>>;
  /** Threads whose terminals are on screen. */
  terminalsShown: Readonly<Record<string, true>>;
  /** Threads a terminal is being opened for right now. */
  terminalsOpening: Readonly<Record<string, true>>;
  /** The terminal in front, per thread. */
  terminalInFront: Readonly<Record<string, string>>;
  /** Each thread's browser as its engine last said it; one never heard of is missing. */
  browsers: Readonly<Record<string, BrowserOf>>;
  /**
   * The browser pane is open (beside the thread in the place of the changes,
   * or in the phone layout over it). Like the changes it follows the thread
   * on screen.
   */
  browsing: boolean;
  /** The tab the person chose to see, per thread (else the AI's is shown). */
  browserTab: Readonly<Record<string, string>>;
  /** Threads a page is being opened for from this window right now. */
  browserOpening: Readonly<Record<string, true>>;
  /** The sentence the engine last refused something of a thread's browser with, here (shown in the pane). */
  browserProblem: Readonly<Record<string, string>>;
  /** The servers each thread's own programs ran when the pane last asked (only while a pane shows them). */
  browserServers: Readonly<Record<string, readonly LocalServer[]>>;
  /** Which browser each computer's threads use, and its download, by computer (`""`: this one). */
  browserSetup: Readonly<Record<string, BrowserSetup>>;
  /** Counts how often the engine was reached: what was followed before has to be followed again. */
  connection: number;
  /**
   * What the engine that is running can do, by name; `null` until it has
   * said. The app offers only what is listed (see `can`).
   */
  capabilities: readonly string[] | null;
  /** The sign-in to a subscription that is under way in this window. */
  signIn: SignInFlow | null;
  voice: VoiceState;
  /**
   * What the app knows about Octet Connect; `null` until it has said (and
   * with a program from before Connect). Everything above stays this
   * computer's: `threads` alone also holds the other computers' threads.
   */
  connect: ConnectInfo | null;
  /** The other computers of the Connect, by id, each with what belongs to its engine. */
  machines: Readonly<Record<string, MachineState>>;
  /** Which computer a thread lives on; a thread of this computer is not in it. */
  home: Readonly<Record<string, string>>;
  /** Whose threads the list shows: all, this computer's (`here`), or one other computer's (its id). */
  machineFilter: string;
  /** The computer the next new thread is started on; `null`: this one. */
  runsOn: string | null;
  /**
   * The subscriptions the user has on their other computers and not on this
   * one; `null` while the engine was not asked (or cannot say).
   */
  elsewhere: readonly AccountElsewhere[] | null;
  /** The other computers whose "Set up … like your other computers" card was closed in this window. Kept by the window. */
  setUpClosed: readonly string[];
  /** The clone on another computer that is under way (or just ended) in this window. */
  clone: CloneFlow | null;
  /**
   * The requests to come into Connect whose dialog was closed with Escape
   * (`askKey`): they stay in Settings → Connect, and the dialog shows the
   * next one. Only while they ask.
   */
  askAside: readonly string[];
  /** *Add a device* is open: a request that arrives is shown inside it, not in a dialog of its own. */
  pairingOpen: boolean;
  /**
   * On a phone: *Stay connected for notifications*, as the phone said last
   * (`refused`: Android does not let Octet show notifications, so it is off);
   * `null` until asked, and elsewhere.
   */
  stay: StayConnected | null;
  /**
   * *Continue now* or *Cancel* of a thread's wait to carry on by itself, per
   * thread, while it is on its way (`busy`) or after the engine refused it
   * (`problem`, the engine's sentence, for the wait that began at `since`).
   */
  waitAsks: Readonly<Record<string, WaitAsk>>;
  /** The step of a thread the Changes pane shows instead of the whole thread (capability `step_changes`), per thread. */
  stepShown: Readonly<Record<string, StepShown>>;
  /** The engine's refusal of the last change to a queued message, per thread: shown at that message. */
  queueRefusals: Readonly<Record<string, QueueRefusal>>;
  /**
   * The answers being made to the AI's open question, per thread (the panel
   * above the message box): which question is shown, what was chosen and
   * typed, whether they are on their way, and the engine's refusal.
   */
  questionDrafts: Readonly<Record<string, QuestionDraft>>;
  /** "Enter steers" (Settings → General): while the AI works, Enter steers and Ctrl+Enter queues. Kept by this window. */
  enterSteers: boolean;
  /** The message put aside in each message box (`NEW_THREAD` for the next thread's), with its files. Never sent by itself. */
  asides: Readonly<Record<string, Aside>>;
  /** The large paste attached as a file last, per message box, while it can still be undone. */
  pasted: Readonly<Record<string, PastedText>>;
  /** The command palette (Ctrl+K) is open. */
  palette: boolean;
  /** Octet's own yes/no question on screen (`lib/confirm.ts`); others wait behind it. */
  asking: Asked | null;
  /** Threads going back, by the message (`seq`) they go back to, until their engine says how it went. */
  rewinding: Readonly<Record<string, number>>;
  /** The threads opened in this window last, newest first (the palette lists them first). Kept by the window. */
  opened: readonly string[];
  /** The thread whose "New conversation here" is being asked about (the question is on screen). */
  clearing: string | null;
  /** What a thread's page is to do once it is on screen, asked from the list's menu (see `askOnPage`). */
  pageAsk: PageAsk | null;
  /** The threads whose conversation is being saved as a file right now. */
  saving: Readonly<Record<string, true>>;
  /**
   * What the engine of each thread's computer knows of the branch it works
   * on and that branch's pull request (capability `pull_requests`). A thread
   * not in here: nothing is known (an engine that cannot tell, or not asked yet).
   */
  threadGit: Readonly<Record<string, ThreadGit>>;
  /**
   * The AI programs' versions as this computer's engine last said them
   * (capability `provider_updates`), per provider. Empty on a phone and with
   * an engine from before.
   */
  providerVersions: Readonly<Record<string, ProviderVersion>>;
  /** The updates (and installs) this window started, per provider: what they printed and how they ended. */
  providerUpdates: Readonly<Record<string, UpdateRun>>;
  /**
   * Another computer's programs as its engine last said them, and the
   * installs this window started there, per computer (capability
   * `provider_install` there): for Settings → Connect.
   */
  programsThere: Readonly<Record<string, ProgramsThere>>;
  /**
   * The one question before installing a program, while it is on screen: on
   * which computer (`machine`: another of Connect; `null`: the one the page
   * shows first), and whether a sign-in brought it (the program was missing).
   */
  installAsk: InstallAsk | null;
  /** Settings → Accounts is to show this program (the notice's "Update" was pressed); `n` tells two asks apart. */
  accountsAt: { provider: string; n: number } | null;
  /** Remembered local-to-remote project folder links, keyed by remote machine id (`normalizeLocalPath(localDir) -> remoteDir`). */
  remoteProjectLinks: Readonly<Record<string, RemoteProjectLinks>>;
  /**
   * Octet's own self-update status per computer (capability `self_update`),
   * keyed by `""` (this computer / stand-in) or Connect machine id.
   */
  selfUpdates: Readonly<Record<string, OctetUpdateStatus>>;
}

/** What the main part of the window shows. */
export type View = "chat" | "settings" | "automations" | "projects";

/** A project's page in the Projects view. */
export interface ProjectPage {
  dir: string;
  /** Its computer; `null`: this one. */
  machine: string | null;
}

/** The install question on screen (`State.installAsk`). */
export interface InstallAsk {
  provider: string;
  machine: string | null;
  /** A sign-in was asked for, and the program is not installed there: the question says so first. */
  signIn: boolean;
}

/** Something done on a thread's page itself (a field or a dialog of it), asked for from elsewhere. */
export interface PageAsk {
  thread: string;
  ask: "rename" | "remember" | "continue";
}

/** A step shown in the Changes pane, and what it changed once the engine has said. */
export interface StepShown {
  /** The `seq` of the step's message. */
  seq: number;
  /** `null` until it has arrived (or when it could not be had: `error`). */
  diff: DiffView | null;
  error: string | null;
}

/** A large paste that went with the message as a file, which Undo puts into the box instead. */
export interface PastedText {
  /** The file's name (`pasted-<n>.txt`), as its chip shows it. */
  name: string;
  text: string;
  bytes: number;
}

/** What a window asked of a thread's wait (see `State.waitAsks`). */
export interface WaitAsk {
  busy: boolean;
  problem: string | null;
  /** The wait it was about (`Waiting.since`): a refusal is not shown on a later wait. */
  since: string;
}

let state: State = {
  phase: "starting",
  engineError: null,
  info: null,
  threads: {},
  accounts: [],
  catalog: [],
  profiles: [],
  settings: null,
  draft: mergeDraftWithDefaults(
    null,
    {
      // "No project folder", when that was the last choice; else the folder of last time.
      ...(remembered(NO_PROJECT_KEY) === "1" ? { project: null, noProject: true } : { project: remembered("octet.project") }),
      isolation: "auto",
    },
    rememberedDraft(null),
  ),
  selected: null,
  view: "chat",
  projectPage: null,
  movingThread: null,
  projectLists: {},
  archivedThreads: {},
  removingProjects: {},
  projectWork: {},
  projectRuns: {},
  projectSaid: {},
  githubAccounts: {},
  projectServers: {},
  secrets: {},
  secretsMachine: null,
  settingsTab: "general",
  threadOpen: false,
  settingsPage: false,
  settingsMark: null,
  libraryRev: 0,
  usageChecks: [],
  reviewing: false,
  sideQuestionOpen: false,
  helpersPaneOpen: false,
  computerOpen: false,
  computers: {},
  computerStatuses: {},
  computerAlert: null,
  sideThreadByParent: {},
  sideDraftByParent: {},
  reviewAt: null,
  catchingUp: {},
  automations: null,
  automationsProblem: null,
  transcripts: {},
  loaded: {},
  unread: {},
  update: {
    available: null,
    installed: null,
    phase: "idle",
    progress: null,
    problem: null,
    dismissed: null,
    checkedNow: false,
  },
  toasts: [],
  recentProjects: rememberedList("octet.projects"),
  preparing: {},
  diffLayout: remembered("octet.diffLayout") === "split" ? "split" : "inline",
  showArchived: remembered("octet.showArchived") === "1",
  searchArchived: remembered("octet.searchArchived") === "1",
  commands: {},
  focus: null,
  recentThreads: [],
  jumpUserMessageTick: 0,
  attached: {},
  terminals: {},
  terminalsShown: {},
  terminalsOpening: {},
  terminalInFront: {},
  browsers: {},
  browsing: false,
  browserTab: {},
  browserOpening: {},
  browserProblem: {},
  browserServers: {},
  browserSetup: {},
  connection: 0,
  capabilities: null,
  signIn: null,
  voice: {
    dictation: IDLE,
    level: 0,
    models: null,
    download: null,
    where: whereFrom(remembered(WHERE_KEY)),
    spoken: languagesFrom(remembered(LANGUAGES_KEY), computerLanguages()),
    settingUp: false,
    tried: null,
    failedDictation: null,
    lastCleanup: null,
  },
  connect: null,
  machines: {},
  home: {},
  machineFilter: remembered("octet.machineFilter") ?? ALL,
  runsOn: remembered("octet.runsOn") || null,
  elsewhere: null,
  setUpClosed: rememberedList("octet.setUpClosed"),
  clone: null,
  askAside: [],
  pairingOpen: false,
  stay: null,
  waitAsks: {},
  stepShown: {},
  queueRefusals: {},
  questionDrafts: {},
  enterSteers: remembered(ENTER_STEERS_KEY) === "1",
  asides: {},
  pasted: {},
  palette: false,
  asking: null,
  rewinding: {},
  opened: rememberedList(OPENED_KEY),
  clearing: null,
  pageAsk: null,
  saving: {},
  threadGit: {},
  providerVersions: {},
  providerUpdates: {},
  programsThere: {},
  installAsk: null,
  accountsAt: null,
  remoteProjectLinks: {},
  selfUpdates: {},
};

const listeners = new Set<() => void>();

function set(patch: Partial<State>): void {
  state = { ...state, ...patch };
  if (state.secretsMachine !== null && ("machines" in patch || "capabilities" in patch || "connect" in patch)) secretsMachineLeft();
  keepWhereItWas();
  for (const listener of listeners) listener();
}

/** What was written down last of whether a thread is open on screen (phone layout). */
let keptOpen: boolean | null = null;

/**
 * In the phone layout: write down whether a thread is open on screen (not the
 * list, Settings or Automations), so that opening the app after Android
 * stopped it comes back to it (`reopen`). Not while the thread of last time
 * is still being brought back: what is on screen then is not the person's
 * doing.
 */
function keepWhereItWas(): void {
  if (!reopened || reopening !== null || !isNarrow()) return;
  const open = state.view === "chat" && state.threadOpen && state.selected !== null;
  if (open === keptOpen) return;
  keptOpen = open;
  remember(THREAD_OPEN_KEY, open ? "1" : "");
}

export function getState(): State {
  return state;
}

/** Change what the screen shows of dictation (only `dictation.ts` does). */
export function setVoiceState(patch: Partial<VoiceState>): void {
  set({ voice: { ...state.voice, ...patch } });
}

/** Be told of every change of the state (the screens use `useStore`; tests listen here). */
export function subscribeStore(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Read a part of the state. The part must be something the state holds as is. */
export function useStore<T>(select: (state: State) => T): T {
  // (The same on a server, where the tests draw the screens into text.)
  return useSyncExternalStore(subscribeStore, () => select(state), () => select(state));
}

// ───────────────────────── the phone: one machine stands in ─────────────────────────

/**
 * In the phone app, the machine that stands in for "this computer's engine"
 * (`phone.ts`): everything the page keeps as this computer's is that
 * machine's. `null` on a computer, and on a phone while none is on.
 */
export function standInOf(from: State): MachineInfo | null {
  if (!onPhone()) return null;
  return from.connect?.machines.find((machine) => machine.here) ?? null;
}

/** The name of the machine that stands in: `undefined` on a computer, `null` on a phone while none does. */
export function standInName(from: State): string | null | undefined {
  if (!onPhone()) return undefined;
  return standInOf(from)?.name ?? null;
}

/** In the phone app: it has joined, is connected to Connect, and none of the person's computers is on to stand in. */
export function noneOn(from: State): boolean {
  return onPhone() && from.connect?.joined != null && from.connect.state === "up" && standInOf(from) === null;
}

/** In the phone app: it has joined, and its own connection to Connect is not up (the computers may all be on). */
export function phoneTrying(from: State): boolean {
  const connect = from.connect;
  return onPhone() && connect?.joined != null && (connect.state === "connecting" || connect.state === "down");
}

/**
 * In the phone app: why nothing can go to the machine that stands in right
 * now (the phone is not connected; or none is on), `null` when something can.
 */
export function nobodyHere(from: State): string | null {
  if (phoneTrying(from)) return PHONE_TRYING;
  return noneOn(from) ? NONE_ON : null;
}

/** What the page calls the computer whose engine it shows first: "This PC", or on a phone the machine that stands in. */
export function hereName(from: State): string {
  if (!onPhone()) return hereLabel("");
  return standInOf(from)?.name ?? NONE_NAME;
}

/** A sentence as the page says it about the computer whose engine it shows first (see `words.ts`). */
export function say(from: State, text: string): string {
  return sayAbout(hereName(from), text);
}

/** `say`, for a screen. */
export function useSay(): (text: string) => string {
  const name = useStore(hereName);
  return (text) => sayAbout(name, text);
}

/** On a phone, choose the machine that stands in (one that is on). The same choice decides where a new thread runs. */
export function chooseStandIn(machine: string): void {
  const layer = phoneLayer();
  if (layer === null) return;
  movedByHand = true;
  if (!layer.choose(machine)) {
    movedByHand = false;
    toast("info", `${state.machines[machine]?.name ?? "That computer"} cannot be reached right now.`);
  }
}

/** The next move of the stand-in was the person's own choice: it is not announced. */
let movedByHand = false;
/** Counts the stand-in's moves: an answer of the one before is not taken as the new one's. */
let standInMoves = 0;

// ───────────────────────── small conveniences kept by the app ─────────────────────────

/** The languages of the computer, as speech models name them. */
function computerLanguages(): string[] {
  if (typeof navigator === "undefined") return [];
  return preferredLanguages(navigator.languages?.length ? navigator.languages : [navigator.language ?? ""]);
}

export function remembered(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function rememberedList(key: string): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];
  } catch {
    return [];
  }
}

export function remember(key: string, value: string | string[]): void {
  try {
    localStorage.setItem(key, typeof value === "string" ? value : JSON.stringify(value));
  } catch {
    // Not being able to remember a convenience is not worth a message.
  }
}

function draftKey(field: string, machine: string | null): string {
  return machine === null ? `octet.draft.${field}` : `octet.draft.${field}.${machine}`;
}

function rememberedDraft(machine: string | null): RememberedDraft {
  const permission = parseRememberedPermission(remembered(draftKey("permission", machine)));
  const isolation = parseRememberedIsolation(remembered(draftKey("isolation", machine)));
  const target = parseRememberedTarget(remembered(draftKey("target", machine)));
  const rawProfile = remembered(draftKey("profile", machine));
  const profile = rawProfile === null ? undefined : rawProfile === "" ? null : rawProfile;
  const rawAccount = remembered(draftKey("account", machine));
  const account = rawAccount === null ? undefined : rawAccount === "" ? null : rawAccount;
  return { permission, isolation, target, profile, account };
}

function writeDraftKeys(draft: Draft, machine: string | null): void {
  remember(draftKey("permission", machine), draft.permission);
  remember(draftKey("isolation", machine), draft.isolation);
  remember(draftKey("target", machine), draft.target !== null ? JSON.stringify(draft.target) : "");
  remember(draftKey("profile", machine), draft.profile ?? "");
  remember(draftKey("account", machine), draft.account ?? "");
}

function writeDraftPatchKeys(patch: Partial<Draft>, machine: string | null): void {
  if ("permission" in patch && patch.permission !== undefined) {
    remember(draftKey("permission", machine), patch.permission);
  }
  if ("isolation" in patch && patch.isolation !== undefined) {
    remember(draftKey("isolation", machine), patch.isolation);
  }
  if ("target" in patch && patch.target !== undefined) {
    remember(draftKey("target", machine), patch.target !== null ? JSON.stringify(patch.target) : "");
  }
  if ("profile" in patch && patch.profile !== undefined) {
    remember(draftKey("profile", machine), patch.profile ?? "");
  }
  if ("account" in patch && patch.account !== undefined) {
    remember(draftKey("account", machine), patch.account ?? "");
  }
}

function rememberDraftPatch(patch: Partial<Draft>, machine: string | null): void {
  writeDraftPatchKeys(patch, machine);
  if (machine === null) {
    const standIn = standInOf(state);
    if (standIn !== null) writeDraftPatchKeys(patch, standIn.id);
  }
}

function reconcileRememberedDraft(
  kept: RememberedDraft,
  profiles: readonly Profile[],
  catalog: readonly ProviderCatalog[],
  accounts: readonly Account[],
): RememberedDraft {
  let { profile, target, account } = kept;
  if (profile !== undefined && profile !== null && profiles.length > 0 && !profiles.some((p) => p.alias === profile)) {
    profile = undefined;
  }
  if (target !== undefined && target !== null && catalog.length > 0 && !catalog.some((c) => c.provider === target!.provider)) {
    target = undefined;
  }
  if (account !== undefined && account !== null && accounts.length > 0 && !accounts.some((a) => a.id === account)) {
    account = undefined;
  }
  return { ...kept, profile, target, account };
}

// ───────────────────────── talking to the engine ─────────────────────────

let api: Backend | null = null;
/** Whether the user chose something for the next thread themselves. */
let draftTouched = false;
/** Threads this window follows live. */
const following = new Set<string>();
/** Most-recently-viewed threads (newest first), used to release old idle transcripts from memory. */
let recentTranscripts: string[] = [];
let nextToast = 1;

/**
 * Ask an engine something. `machine`: the computer whose engine is asked.
 * Left out, the request finds its own way: to the computer its thread (or
 * its terminal's thread) lives on, else to this one (`machineFor`).
 */
async function ask(req: Request, machine?: string | null, requestId?: string | null): Promise<Response> {
  api ??= await backend();
  return api.request(req, machineFor(req, state, machine), requestId);
}

function has<K extends string>(response: Response, key: K): response is Extract<Response, Record<K, unknown>> {
  return typeof response === "object" && response !== null && key in response;
}

/** Run something the user asked for; tell them when it did not work. */
function run(work: Promise<unknown>): void {
  work.catch((err: unknown) => toast("error", messageOf(err)));
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** Show a notice; its number, to take it away before its time. */
export function toast(kind: Toast["kind"], text: string, more: Partial<Toast> = {}): number {
  const id = nextToast++;
  set({ toasts: [...state.toasts.slice(-3), { id, kind, text, ...more }] });
  // The notice of a new version of a program stays until it is dismissed (or its "Update" pressed).
  if (more.provider !== undefined) return id;
  // A message with an address to click stays long enough to click it.
  const stays = kind === "error" ? 9000 : text.includes("https://") || more.path !== undefined || more.shot !== undefined ? 20_000 : 6000;
  setTimeout(() => dismissToast(id), stays);
  return id;
}

export function dismissToast(id: number): void {
  if (state.toasts.some((entry) => entry.id === id)) set({ toasts: state.toasts.filter((entry) => entry.id !== id) });
}

/** Called once when the page opens. */
export async function start(): Promise<void> {
  api = await backend();
  await api.listen({
    connected: () => void refresh(),
    disconnected: () => set({ phase: state.phase === "starting" ? "starting" : "reconnecting" }),
    notify: (batch) => receive(null, batch),
    engineError: (message) => set({ engineError: message }),
    connect: (info) => adoptConnect(info),
    remoteConnected: (machine, version, copy) => {
      // One this window has not heard of yet: who it is is read first, and it is asked from there.
      if (!(machine in state.machines)) return void readConnect(false);
      // Connect's copy of it answers: the machine itself is still off (or closed), as Connect says.
      if (copy) changeMachine(machine, { reading: "copy", why: null });
      else changeMachine(machine, { reach: "up", online: true, why: null, reading: "machine", ...(version !== "" ? { version } : {}) });
      void machineUp(machine);
    },
    // Its threads stay where they are; Octet keeps trying, and says so.
    remoteDisconnected: (machine, why) => {
      const known = state.machines[machine];
      if (known === undefined || !lineUp(known)) return;
      changeMachine(machine, { reach: known.reach === "up" ? "down" : known.reach, why, reading: null });
      // What was under way there is not heard of any more: said, not waited for.
      lineLost(machine, known.name);
    },
    remoteNotify: receive,
    uploadProgress: (id, sent, size) => uploadMoved(id, { sent, size }),
    appUpdateProgress: (done, size) => {
      if (state.update.phase === "fetching") setUpdate({ progress: { done, size } });
    },
  });
  api.appInfo().then((info) => set({ info }), () => undefined);
  // A tap on one of the phone's notifications may have started the app: taken first, so that
  // the thread of last time is not brought back over it.
  if (onPhone()) run(openTapped());
  // The engine may have been connected before this page was listening.
  await refresh();
  // Every listed thread's branch and pull request, asked again now and then while the window can be seen.
  setInterval(askPullRequestsIfDue, 60_000);
  if (typeof document.addEventListener === "function") document.addEventListener("visibilitychange", askPullRequestsIfDue);
  // The projects (a folder may have been deleted meanwhile), asked again when the window comes to the front.
  if (typeof document.addEventListener === "function") {
    document.addEventListener("visibilitychange", () => !document.hidden && askProjectsEverywhere());
  }
  if (typeof window !== "undefined" && typeof window.addEventListener === "function") window.addEventListener("focus", askProjectsEverywhere);
  // A phone's Octet comes through Connect: asked now, when the app comes to the front, when the
  // phone's connection to Connect is up again (`adoptConnect`), and every few hours.
  if (onPhone()) {
    run(checkForUpdate(false));
    setInterval(() => run(checkForUpdate(false)), PHONE_UPDATE_EVERY_MS);
    // Notifications may have been switched off in Android's settings while the app was closed.
    void loadStayConnected();
    return;
  }
  run(checkForUpdate(false));
  setInterval(() => run(checkForUpdate(false)), 60 * 60 * 1000);
}

let refreshing: Promise<void> | null = null;
/** Whether the thread that was open last time has been brought back. */
let reopened = false;
/** The thread that was open last time, until it is on screen again or the user went elsewhere. */
let reopening: string | null = null;

/** Show the thread that was open last time, once the list it is in has arrived. */
function reopen(): void {
  if (reopening === null || !(reopening in state.threads)) return;
  const last = reopening;
  reopening = null;
  // In the phone layout it is open again when it was open on screen last time (the list
  // under it); when the person was on the list, the list stays in front with it marked.
  // (The thread itself: not its changes or terminal.)
  const open = isNarrow() && remembered(THREAD_OPEN_KEY) === "1";
  if (state.selected === null && state.view === "chat") selectThread(last, open);
}

/** In the phone layout: "1" while a thread was open on screen (see `keepWhereItWas`). */
const THREAD_OPEN_KEY = "octet.threadOpen";

/** Load everything afresh from the engine (at start and after reconnecting). */
function refresh(): Promise<void> {
  refreshing ??= (async () => {
    asking.add(OWN_LISTS);
    askingSaid();
    // Another engine may be answering now: ask again what it can do.
    attachable = null;
    // On a phone, which machine stands in is known first: it is the one asked.
    if (onPhone()) await readConnect(false);
    const moves = standInMoves;
    // (A program from before the list cannot say: nothing is listed then.)
    const capabilities = await backend().then((program) => program.capabilities()).catch(() => []);
    try {
      if (onPhone()) {
        // What the programs of that machine's Octet are (it may be another machine than before).
        void backend()
          .then((program) => program.appInfo())
          .then((info) => moves === standInMoves && set({ info }), () => undefined);
        if (standInOf(state) === null) {
          set(nothingStandsIn());
          return;
        }
      }
      const [threads, accounts, catalog, defaults, profiles, settings] = await Promise.all([
        ask({ thread_list: { include_archived: false } }),
        ask("account_list"),
        ask({ catalog: { refresh: false } }),
        ask("defaults"),
        ask("profile_list"),
        ask("settings"),
      ]);
      // The stand-in moved while it answered: these are not the new one's.
      if (moves !== standInMoves) {
        again = true;
        return;
      }
      const patch: Partial<State> = {
        phase: "ready",
        engineError: null,
        connection: state.connection + 1,
        capabilities,
      };
      // A sign-in does not outlive the engine it was started with (one on another computer goes on).
      if (
        state.signIn !== null &&
        state.signIn.problem === null &&
        (state.signIn.screen?.ended ?? null) === null &&
        state.connection > 0 &&
        (state.signIn.machine ?? null) === null
      ) {
        patch.signIn = { ...state.signIn, sending: false, problem: "Octet was restarted before the sign-in was finished." };
      }
      // (The other computers' threads stay as they are: only this one was asked.)
      // (Not one being deleted right now: it is out of the list until its engine says how that went.)
      if (has(threads, "threads")) {
        const visible = threads.threads.filter((one) => !deleting.has(one.meta.id));
        patch.threads = withLocalThreads(state.threads, state.home, visible);
        for (const one of visible) {
          if (one.draft !== undefined && one.draft !== null) applyRemoteDraft(one.meta.id, one.draft);
        }
      }
      if (has(accounts, "accounts")) patch.accounts = accounts.accounts;
      if (has(catalog, "catalog")) patch.catalog = catalog.catalog;
      if (has(profiles, "profiles")) patch.profiles = profiles.profiles;
      if (has(settings, "settings")) patch.settings = settings.settings;
      set(patch);
      if (has(settings, "settings")) syncWindowSettings(settings.settings, capabilities, true);
      if (has(defaults, "defaults")) adoptDefaults(defaults.defaults);
      if (state.selected !== null && !(state.selected in state.threads)) set({ selected: null });
      // Opening the app (also after an update) shows the thread it was on.
      if (!reopened) {
        reopened = true;
        const last = remembered("octet.thread");
        // It may live on another computer, whose list has not arrived yet.
        if (last !== null && last !== "") reopening = last;
        reopen();
      }
      // Not part of the above: an engine from before automations must not stop the rest.
      askedAllAt = Date.now();
      void askPullRequests(null, threadsOn(state.threads, state.home, null), false);
      void loadAutomations();
      void loadTerminals();
      void loadElsewhere(null);
      void loadProviderVersions(false);
      void loadSelfUpdate(null, false);
      // The projects it keeps: asking is also what has the engine tell this window of their changes.
      void loadProjects(null);
      // Catch up on what the followed threads did meanwhile.
      await Promise.all([...following].filter((thread) => !(thread in state.home)).map((thread) => follow(thread)));
    } catch (err) {
      // (On a phone, the machine that stood in went away meanwhile: the next one is asked.)
      if (moves !== standInMoves) again = true;
      else set({ engineError: messageOf(err) });
    } finally {
      refreshing = null;
      asking.delete(OWN_LISTS);
      askingSaid();
      // The program only tells what changes about Connect: what is true
      // already is read, and every computer that is reached is asked afresh.
      void readConnect(true);
      if (again) {
        again = false;
        void refresh();
      }
    }
  })();
  return refreshing;
}

/** A refresh found the stand-in moved meanwhile: it is done again for the new one. */
let again = false;

/**
 * On a phone with none of the computers on: nothing stands in for this
 * computer's engine. The list holds every machine's threads as Connect's
 * copy has them; nothing is this computer's.
 */
function nothingStandsIn(): Partial<State> {
  return {
    phase: "ready",
    engineError: null,
    connection: state.connection + 1,
    capabilities: [],
    threads: withLocalThreads(state.threads, state.home, []),
    accounts: [],
    catalog: [],
    profiles: [],
    settings: null,
    automations: null,
    automationsProblem: null,
    elsewhere: null,
    projectLists: without(state.projectLists, [""]),
    archivedThreads: without(state.archivedThreads, [""]),
    githubAccounts: without(state.githubAccounts, [""]),
  };
}

function adoptDefaults(defaults: Defaults): void {
  if (draftTouched) return;
  const kept = reconcileRememberedDraft(rememberedDraft(null), state.profiles, state.catalog, state.accounts);
  set({
    draft: mergeDraftWithDefaults(defaults, state.draft, kept),
  });
}

function keepTranscriptInMemory(thread: string): boolean {
  if (thread === state.selected || thread === state.clearing) return true;
  if (thread in state.rewinding || state.preparing[thread] === true) return true;
  const status = state.threads[thread]?.meta.status;
  if (status === "running" || status === "waiting_approval") return true;
  const kept = state.transcripts[thread];
  if (kept !== undefined && (kept.asking.length > 0 || kept.pending.length > 0)) return true;
  return false;
}

/** Release old idle transcripts past the window's cache limit and unsubscribe quietly. */
function trimTranscripts(): void {
  const cached = Object.keys(state.transcripts);
  const limit = onPhone() ? MAX_CACHED_PHONE : MAX_CACHED_DESKTOP;
  const evicted = evictableTranscripts({
    cached,
    recent: recentTranscripts,
    limit,
    keep: keepTranscriptInMemory,
  });
  if (evicted.length === 0) return;
  for (const id of evicted) {
    following.delete(id);
    const machine = state.home[id];
    const there = machine === undefined ? undefined : state.machines[machine];
    if (machine === undefined || (there !== undefined && lineUp(there))) {
      ask({ thread_unsubscribe: { thread: id } }, machine).catch(() => undefined);
    }
  }
  recentTranscripts = dropRecent(recentTranscripts, evicted);
  set({
    transcripts: without(state.transcripts, evicted),
    loaded: without(state.loaded, evicted),
  });
}

async function follow(thread: string): Promise<void> {
  following.add(thread);
  recentTranscripts = touchRecent(recentTranscripts, thread);
  const machine = state.home[thread];
  // A computer that is not reached is not asked: the thread is followed as soon as it is back.
  // (Connect's copy of it is asked while it is off or closed.)
  const there = machine === undefined ? undefined : state.machines[machine];
  if (machine !== undefined && (there === undefined || !lineUp(there))) return;
  const from = nextSeq(state.transcripts[thread] ?? EMPTY);
  const response = await ask({ thread_subscribe: { thread, from_seq: from } }, machine);
  if (!has(response, "subscribed")) return;
  // Its computer left the Connect while the answer was on its way.
  if (machine !== undefined && state.home[thread] !== machine) return;
  let snapshot = shownAsRead(response.subscribed.thread, machine === undefined ? undefined : state.machines[machine]);
  // Opening a thread is looking at it: the engine clears its mark as it subscribes.
  if (snapshot.meta.unread === true && state.selected === thread && state.view === "chat") {
    snapshot = { ...snapshot, meta: { ...snapshot.meta, unread: false } };
  }
  if (snapshot.draft !== undefined && snapshot.draft !== null) {
    applyRemoteDraft(thread, snapshot.draft);
  }
  set({
    threads: { ...state.threads, [thread]: snapshot },
    transcripts: {
      ...state.transcripts,
      [thread]: applyEvents(state.transcripts[thread] ?? EMPTY, response.subscribed.events),
    },
    questionDrafts: settledDrafts(state.questionDrafts, thread, response.subscribed.events),
    loaded: { ...state.loaded, [thread]: true },
  });
  trimTranscripts();
}

// What the engine says without being asked arrives in bursts while an answer
// is being written; it is taken in once per frame so the screen is redrawn
// once per frame at most.
let waiting: { machine: string | null; note: Notification }[] = [];
let scheduled = false;

/** `machine`: the computer whose engine said it; `null` for this one. */
function receive(machine: string | null, batch: Notification[]): void {
  for (const note of batch) {
    // A picture of a browser's tab goes straight to the pane that follows it (and into nothing else).
    if ("browser_frame" in note) {
      if ((state.home[note.browser_frame.thread] ?? null) === machine) for (const listener of frameListeners) listener(note.browser_frame);
      continue;
    }
    // A live Computer Use preview frame goes straight to active frame subscribers (zero store state churn).
    if ("computer_frame" in note) {
      if ((state.home[note.computer_frame.thread] ?? null) === machine) {
        for (const listener of computerFrameListeners) listener(note.computer_frame);
      }
      continue;
    }
    waiting.push({ machine, note });
  }
  if (waiting.length === 0) return;
  if (scheduled) return;
  scheduled = true;
  // A hidden window gets no frames, but must still keep up.
  if (document.hidden) setTimeout(takeIn, 50);
  else requestAnimationFrame(takeIn);
}

function takeIn(): void {
  scheduled = false;
  const batch = waiting;
  waiting = [];
  let threads = state.threads;
  let transcripts = state.transcripts;
  let unread = state.unread;
  let home = state.home;
  let machines = state.machines;
  let browsers = state.browsers;
  let browserSetup = state.browserSetup;
  let computers = state.computers;
  let computerAlert = state.computerAlert;
  let threadGit = state.threadGit;
  let providerVersions = state.providerVersions;
  let providerUpdates = state.providerUpdates;
  let programsThere = state.programsThere;
  let selfUpdates = state.selfUpdates;
  let projectLists = state.projectLists;
  let projectWork = state.projectWork;
  /**
   * The computers whose list of projects may have changed by their threads
   * alone (a thread in a new folder, a folder's last thread deleted): the
   * engine does not tell of those, so its list is asked for again.
   */
  const projectsStale = new Set<string>();
  /** The computers whose download of a browser ended: asked again which browser they use. */
  const installed = new Set<string>();
  const patch: Partial<State> = {};
  const events = new Map<string, OctetEvent[]>();
  /** The threads that were deleted. */
  const deleted = new Set<string>();
  let incomingSettings: Settings | null = null;
  let defaultsMayHaveChanged = false;
  /** The other computers whose accounts or models changed. */
  const defaultsOf = new Set<string>();

  for (const { machine, note } of batch) {
    // Something a computer said just before it left the Connect.
    if (machine !== null && !(machine in machines)) continue;
    if ("event" in note) {
      // Only of a thread that is (still) that computer's.
      if ((home[note.event.thread] ?? null) !== machine) continue;
      const list = events.get(note.event.thread) ?? [];
      list.push(note.event.event);
      events.set(note.event.thread, list);
    } else if ("thread_draft" in note) {
      const id = note.thread_draft.thread;
      if ((home[id] ?? null) !== machine) continue;
      const incoming = note.thread_draft.draft ?? null;
      const existing = threads[id];
      if (existing !== undefined) {
        threads = { ...threads, [id]: { ...existing, draft: incoming } };
      }
      applyRemoteDraft(id, incoming ?? { text: "", updated_at: new Date().toISOString() });
    } else if ("thread_deleted" in note) {
      // Deleted here, from another window or from another device: of a thread that is that computer's.
      const id = note.thread_deleted.thread;
      if ((home[id] ?? null) !== machine) continue;
      deleted.add(id);
      threads = without(threads, [id]);
      home = without(home, [id]);
      if (projectLists[machine ?? ""] !== undefined) projectsStale.add(machine ?? "");
    } else if ("projects" in note) {
      // A computer's projects changed (a name, a pin, one removed): its whole list, as it is now.
      projectLists = { ...projectLists, [machine ?? ""]: Array.isArray(note.projects) ? note.projects : [] };
    } else if ("project_files_kept" in note) {
      // A project's threads went but its folder could not be deleted whole: the engine's sentence says why (its list follows).
      toast("error", note.project_files_kept.error, { title: FILES_KEPT });
    } else if ("project_work" in note) {
      // A project's work changed (a merge, a commit, the end of a turn): as it is now.
      const key = pinKey(machine, note.project_work.dir);
      workRounds.set(key, (workRounds.get(key) ?? 0) + 1);
      projectWork = { ...projectWork, [key]: note.project_work.work };
    } else if ("github_accounts" in note) {
      // A computer's GitHub accounts changed (one added, removed, or arrived through Connect): all of them, as they are now.
      patch.githubAccounts = {
        ...(patch.githubAccounts ?? state.githubAccounts),
        [listKey(machine)]: Array.isArray(note.github_accounts) ? note.github_accounts : [],
      };
    } else if ("servers" in note) {
      // A project's servers changed (added, changed, unlocked, used…): all of them, as they are now.
      const key = pinKey(machine, note.servers.project);
      serverRounds.set(key, (serverRounds.get(key) ?? 0) + 1);
      patch.projectServers = {
        ...(patch.projectServers ?? state.projectServers),
        [key]: Array.isArray(note.servers.servers) ? note.servers.servers : [],
      };
    } else if ("secrets" in note) {
      // A computer's secrets or their lock changed (added, replaced, changed, removed, locked, unlocked…): all of it, as it is now.
      if (isSecretList(note.secrets)) {
        const key = listKey(machine);
        secretRounds.set(key, (secretRounds.get(key) ?? 0) + 1);
        patch.secrets = { ...(patch.secrets ?? state.secrets), [key]: note.secrets };
      }
    } else if ("thread" in note) {
      const now = machine === null ? note.thread : shownAsRead(note.thread, machines[machine]);
      const id = now.meta.id;
      // Out of the list already, while its engine deletes it (it comes back, as it is now, only if that fails).
      if (deleting.has(id)) {
        deleting.set(id, now);
        continue;
      }
      const before = threads[id];
      // A computer's threads come into the list all at once, with its first full answer.
      if (machine !== null && before === undefined && machines[machine]?.ready !== true) continue;
      if (now.meta.archived) {
        const { [id]: _gone, ...rest } = threads;
        threads = rest;
        home = without(home, [id]);
        const key = listKey(machine);
        const kept = (patch.archivedThreads ?? state.archivedThreads)[key];
        if (kept !== undefined) {
          patch.archivedThreads = {
            ...(patch.archivedThreads ?? state.archivedThreads),
            [key]: [now, ...kept.filter((entry) => entry.meta.id !== id)],
          };
        }
        continue;
      }
      const archKey = listKey(machine);
      const archKept = (patch.archivedThreads ?? state.archivedThreads)[archKey];
      if (archKept !== undefined && archKept.some((entry) => entry.meta.id === id)) {
        patch.archivedThreads = {
          ...(patch.archivedThreads ?? state.archivedThreads),
          [archKey]: archKept.filter((entry) => entry.meta.id !== id),
        };
      }
      threads = { ...threads, [id]: now };
      if (machine !== null && home[id] !== machine) home = { ...home, [id]: machine };
      if (before === undefined && inNewFolder(projectLists[machine ?? ""], now)) projectsStale.add(machine ?? "");
      const looking = state.selected === id && state.view === "chat" && !document.hidden;
      // A sub-agent reports to the thread that started it, not to the sidebar's "to look at" count.
      if (shouldMarkUnreadOnThreadUpdate(before, now, looking)) unread = { ...unread, [id]: true };
      if (shouldPlayFinishSound(before, now) && finishSoundEnabled()) playFinishSound();
    } else if (machine !== null && ("accounts" in note || "catalog" in note || "profiles" in note)) {
      // What belongs to another computer's engine is kept with that computer.
      const known = machines[machine]!;
      if ("accounts" in note) machines = { ...machines, [machine]: { ...known, accounts: note.accounts } };
      else if ("catalog" in note) machines = { ...machines, [machine]: { ...known, catalog: note.catalog } };
      else machines = { ...machines, [machine]: { ...known, profiles: note.profiles } };
      if (!("profiles" in note)) defaultsOf.add(machine);
    } else if ("accounts_elsewhere" in note) {
      const list = Array.isArray(note.accounts_elsewhere) ? note.accounts_elsewhere : [];
      if (machine === null) patch.elsewhere = list;
      else machines = { ...machines, [machine]: { ...machines[machine]!, elsewhere: list } };
    } else if ("sign_in_said" in note || "sign_in_done" in note || "sign_in_changed" in note) {
      // Only of the sign-in under way in this window, as the computer it runs on says it.
      const flow = state.signIn;
      if (flow === null || (flow.machine ?? null) !== machine) continue;
      if ("sign_in_done" in note) signInEnded(note.sign_in_done);
      else if ("sign_in_changed" in note) {
        // A sign-in without a code that turned into the code way: what to show now.
        if (flow.step?.id === note.sign_in_changed.id) set({ signIn: { ...flow, step: note.sign_in_changed } });
      } else if (flow.step?.id === note.sign_in_said.id) set({ signIn: { ...flow, said: note.sign_in_said.text, sending: false } });
    } else if ("project_clone_said" in note || "project_clone_done" in note) {
      cloneHeard(machine, note);
    } else if ("project_pack_said" in note || "project_pack_done" in note) {
      if (machine === null) packHeard(note);
    } else if (machine !== null && ("settings" in note || "automations" in note)) {
      // Another computer's settings and automations have no screen here yet.
    } else if ("accounts" in note) {
      patch.accounts = note.accounts;
      defaultsMayHaveChanged = true;
    } else if ("catalog" in note) {
      patch.catalog = note.catalog;
      defaultsMayHaveChanged = true;
    } else if ("profiles" in note) {
      patch.profiles = note.profiles;
    } else if ("settings" in note) {
      patch.settings = note.settings;
      incomingSettings = note.settings;
    } else if ("automations" in note) {
      patch.automations = automationsOf(note.automations);
      patch.automationsProblem = null;
    } else if ("terminal_output" in note) {
      for (const listener of terminalListeners) listener(note.terminal_output);
    } else if ("terminal_ended" in note) {
      // Only ever this window's sign-in screen, and only this computer's engine has those.
      if (machine === null) screenEnded(note.terminal_ended.id, note.terminal_ended.code ?? null);
    } else if ("terminals" in note) {
      terminalsChanged(note.terminals.thread, note.terminals.terminals);
    } else if ("browser_tabs" in note || "browser_state" in note) {
      // Only of a thread that is that computer's.
      const thread = "browser_tabs" in note ? note.browser_tabs.thread : note.browser_state.thread;
      if ((home[thread] ?? null) !== machine) continue;
      const before = browsers[thread] ?? { tabs: [], current: null, state: null, heard: 0 };
      browsers = {
        ...browsers,
        [thread]:
          "browser_tabs" in note
            ? { ...before, tabs: note.browser_tabs.tabs ?? [], current: note.browser_tabs.current ?? null }
            : { ...before, state: note.browser_state },
      };
    } else if ("browser_install" in note) {
      const key = machine ?? "";
      browserSetup = { ...browserSetup, [key]: withInstall(browserSetup[key], note.browser_install) };
      if (installEnded(note.browser_install)) installed.add(key);
    } else if ("computer_state" in note) {
      const thread = note.computer_state.thread;
      if ((home[thread] ?? null) !== machine) continue;
      const before = computers[thread] ?? NO_COMPUTER;
      computers = {
        ...computers,
        [thread]: { ...before, state: note.computer_state.state, problem: null },
      };
    } else if ("computer_alert" in note) {
      const alert = note.computer_alert;
      if (alert.active) {
        computerAlert = {
          active: true,
          thread: alert.thread ?? null,
          app: alert.app ?? null,
          message: alert.message ?? null,
          machine,
        };
      } else if (
        computerAlert !== null &&
        computerAlert.machine === machine &&
        (alert.thread == null || computerAlert.thread === null || computerAlert.thread === alert.thread)
      ) {
        computerAlert = null;
      }
    } else if ("thread_git" in note) {
      // Only of a thread that is that computer's.
      if ((home[note.thread_git.thread] ?? null) !== machine) continue;
      threadGit = withThreadGit(threadGit, [note.thread_git]);
    } else if ("provider_version" in note) {
      if (machine !== null) {
        // Another computer's: kept with it once this window has asked for its programs.
        const there = programsThere[machine];
        if (there === undefined) continue;
        const version = note.provider_version;
        programsThere = { ...programsThere, [machine]: { ...there, versions: { ...there.versions, [version.provider]: version } } };
        continue;
      }
      // This computer's own programs (on a phone the stand-in's, only for installing them).
      if (onPhone() && !can(state, PROVIDER_INSTALL)) continue;
      providerVersions = { ...providerVersions, [note.provider_version.provider]: note.provider_version };
    } else if ("provider_update" in note) {
      const provider = note.provider_update.provider;
      if (machine !== null) {
        const there = programsThere[machine];
        if (there === undefined) continue;
        const runs = { ...there.runs, [provider]: withProgress(there.runs[provider], note.provider_update) };
        programsThere = { ...programsThere, [machine]: { ...there, runs } };
        continue;
      }
      if (onPhone() && !can(state, PROVIDER_INSTALL)) continue;
      providerUpdates = { ...providerUpdates, [provider]: withProgress(providerUpdates[provider], note.provider_update) };
    } else if ("octet_update" in note) {
      const key = machine ?? "";
      selfUpdates = { ...selfUpdates, [key]: note.octet_update };
      if (machine === null && !onPhone()) {
        patch.update = syncLocalUpdate(patch.update ?? state.update, note.octet_update, false);
      }
    } else if ("alert" in note) {
      const looking = note.alert.thread !== null && note.alert.thread === state.selected && !document.hidden;
      // One from another computer says which.
      const title = machine === null ? note.alert.title : `${machines[machine]!.name}: ${note.alert.title}`;
      if (!looking) toast("info", note.alert.text, { title, thread: note.alert.thread });
    }
    // `stopping`: the connection ends next, which is handled where it ends.
  }

  let questionDrafts = state.questionDrafts;
  for (const [thread, list] of events) {
    transcripts = { ...transcripts, [thread]: applyEvents(transcripts[thread] ?? EMPTY, list) };
    questionDrafts = settledDrafts(questionDrafts, thread, list);
  }
  const versionsHeard = providerVersions !== state.providerVersions;
  set({
    ...patch,
    threads,
    transcripts,
    questionDrafts,
    unread,
    home,
    machines,
    browsers,
    browserSetup,
    computers,
    computerAlert,
    threadGit,
    providerVersions,
    providerUpdates,
    programsThere,
    selfUpdates,
    projectLists,
    projectWork,
  });
  if (deleted.size > 0) forgetThreads([...deleted]);
  if (incomingSettings !== null) syncWindowSettings(incomingSettings, state.capabilities, false);
  for (const key of projectsStale) void loadProjects(key === "" ? null : key);
  if (versionsHeard) noticeUpdateIfDue();
  for (const key of installed) browserInstallEnded(key === "" ? null : key);
  for (const [thread, list] of events) settleGoingBack(thread, list);
  if (state.selected !== null && !(state.selected in state.threads)) set({ selected: null });
  if (defaultsMayHaveChanged && !draftTouched) {
    run(ask("defaults").then((response) => has(response, "defaults") && adoptDefaults(response.defaults)));
  }
  for (const machine of defaultsOf) {
    if (draftsTouched.has(machine)) continue;
    ask("defaults", machine).then(
      (response) => has(response, "defaults") && adoptMachineDefaults(machine, response.defaults),
      () => undefined,
    );
  }
}

// ───────────────────────── moving around ─────────────────────────

/**
 * Put a thread on screen (`null`: the start of a new one). `open`: in the
 * phone layout it comes over the list, the thread itself and not its changes
 * or terminal, wherever it was opened from (the list, a search, a toast).
 */
export function selectThread(thread: string | null, open = true): void {
  // Going somewhere is not waiting for the thread of last time any more.
  reopening = null;
  const unread = { ...state.unread };
  if (thread !== null) delete unread[thread];
  const patch: Partial<State> = { selected: thread, view: "chat", unread };
  if (open) patch.threadOpen = true;
  if (open && isNarrow()) {
    patch.reviewing = false;
    patch.browsing = false;
    patch.sideQuestionOpen = false;
    patch.helpersPaneOpen = false;
    patch.computerOpen = false;
    if (thread !== null && state.terminalsShown[thread] === true) {
      const { [thread]: _shown, ...others } = state.terminalsShown;
      patch.terminalsShown = others;
    }
  } else if (state.helpersPaneOpen && thread !== state.selected) {
    const hasHelpers =
      thread !== null &&
      Object.values(state.threads).some(
        (entry) => !entry.meta.archived && entry.meta.parent === thread && (entry.meta.side_of ?? null) === null,
      );
    if (!hasHelpers) patch.helpersPaneOpen = false;
  }
  const now = thread !== null ? state.threads[thread] : undefined;
  if (thread !== null && now?.meta.unread === true) {
    // Shown as looked at right away, so the dot does not flicker until the engine says so.
    patch.threads = { ...state.threads, [thread]: { ...now, meta: { ...now.meta, unread: false } } };
    // The engine clears its mark when a thread is opened; one this window
    // follows already is not opened again, so it is told.
    if (following.has(thread)) ask({ mark_read: { thread, unread: false } }).catch(() => undefined);
  }
  // The palette lists the threads opened last first.
  if (thread !== null && state.opened[0] !== thread) {
    patch.opened = openedNow(state.opened, thread);
    remember(OPENED_KEY, patch.opened as string[]);
  }
  if (thread !== null) {
    const activeIds = new Set(
      Object.values(state.threads)
        .filter((entry) => !entry.meta.archived && (entry.meta.parent ?? null) === null && (entry.meta.side_of ?? null) === null)
        .map((entry) => entry.meta.id),
    );
    activeIds.add(thread);
    patch.recentThreads = pruneVisits(recordVisit(state.recentThreads, thread), activeIds);
  }
  set(patch);
  remember("octet.thread", thread ?? "");
  if (thread !== null) recentTranscripts = touchRecent(recentTranscripts, thread);
  if (thread !== null && !following.has(thread)) run(follow(thread));
  else trimTranscripts();
  // The opened thread's branch and pull request, as they are now.
  if (thread !== null && thread in state.threads) void askPullRequestsAbout(thread);
}

/** Whether a thread has something in it nobody has looked at yet. */
export function isUnread(from: State, thread: string): boolean {
  const snapshot = from.threads[thread];
  if (snapshot !== undefined && (snapshot.meta.parent !== null || (snapshot.meta.side_of ?? null) !== null)) return false;
  return from.unread[thread] === true || snapshot?.meta.unread === true;
}

/**
 * Mark a thread as not looked at, so it stays in the "to look at" list. An
 * engine from before this cannot keep the mark: then it lasts as long as this
 * window does.
 */
export async function markNotLookedAt(thread: string): Promise<void> {
  const snapshot = state.threads[thread];
  if (snapshot === undefined || snapshot.meta.parent !== null || (snapshot.meta.side_of ?? null) !== null) return;
  set({ unread: { ...state.unread, [thread]: true } });
  try {
    await ask({ mark_read: { thread, unread: true } });
  } catch (err) {
    if (!isTooOld(err)) toast("error", messageOf(err));
  }
}

/**
 * Start a new thread, in the given project folder when there is one.
 * `machine`: the computer that folder is on; `null` (or left out) is this one.
 */
export function newThread(project?: string, machine: string | null = null): void {
  if (project !== undefined) {
    chooseRunsOn(machine);
    chooseProject(project, machine);
  }
  selectThread(null);
}

/**
 * Open Settings at a page (`tab`), or where it was last. In the phone layout
 * Settings without a page named opens at the list of its pages.
 */
export function openSettings(tab?: SettingsTab): void {
  set({ view: "settings", settingsTab: tab ?? state.settingsTab, settingsPage: tab !== undefined });
}

/** How long a row chosen in the search of Settings stays marked (T3 Code's pulse: twice 650ms). */
export const SETTINGS_MARK_MS = 1300;

/** Open Settings at the section of something the search found, scroll to it and mark it for a moment. */
export function revealSetting(tab: SettingsTab, target: string): void {
  const n = (state.settingsMark?.n ?? 0) + 1;
  set({ view: "settings", settingsTab: tab, settingsPage: true, settingsMark: { target, n } });
  setTimeout(() => {
    if (state.settingsMark?.n === n) set({ settingsMark: null });
  }, SETTINGS_MARK_MS);
}

/** In the phone layout: from a page of Settings back to the list of its pages. */
export function settingsPages(): void {
  set({ settingsPage: false });
}

/** In the phone layout: from the thread back to the list. */
export function backToList(): void {
  set({ threadOpen: false });
}

/** Open or close what the thread on screen changed. */
export function setReviewing(open: boolean): void {
  // One side pane at a time: the changes take the place of the browser / side question / helpers / computer use.
  if (state.reviewing !== open || (open && (state.browsing || state.sideQuestionOpen || state.helpersPaneOpen || state.computerOpen))) {
    set({
      reviewing: open,
      ...(open ? { browsing: false, sideQuestionOpen: false, helpersPaneOpen: false, computerOpen: false } : {}),
    });
  }
}

/**
 * Open the Changes pane of the thread on screen at one of its actions (from
 * the details card): its form opens, or its button takes the keyboard. In
 * the phone layout the changes take the place of the terminal.
 */
export function openChangesAt(thread: string, action: GitAction): void {
  const patch: Partial<State> = {
    reviewing: true,
    browsing: false,
    sideQuestionOpen: false,
    helpersPaneOpen: false,
    computerOpen: false,
    reviewAt: { thread, action, n: (state.reviewAt?.n ?? 0) + 1 },
  };
  if (isNarrow() && state.terminalsShown[thread] === true) {
    const { [thread]: _shown, ...others } = state.terminalsShown;
    patch.terminalsShown = others;
  }
  set(patch);
}

/** The Changes pane has done what `openChangesAt` asked. */
export function reviewAtDone(): void {
  if (state.reviewAt !== null) set({ reviewAt: null });
}

/**
 * Open or close the browser pane. It takes the place of the changes (one
 * side pane at a time); in the phone layout one full screen at a time, so it
 * also takes the place of the terminal of the thread on screen.
 */
export function showBrowser(open: boolean): void {
  if (!open) {
    if (state.browsing) set({ browsing: false });
    return;
  }
  const patch: Partial<State> = {
    browsing: true,
    reviewing: false,
    sideQuestionOpen: false,
    helpersPaneOpen: false,
    computerOpen: false,
  };
  const thread = state.selected;
  if (isNarrow() && thread !== null && state.terminalsShown[thread] === true) {
    const { [thread]: _shown, ...others } = state.terminalsShown;
    patch.terminalsShown = others;
  }
  set(patch);
}

/** Whether a read-only side question can be opened beside `thread`. */
export function canSideQuestion(from: State, thread: ThreadSnapshot | string | null | undefined): boolean {
  if (thread === null || thread === undefined) return false;
  const snapshot = typeof thread === "string" ? from.threads[thread] : thread;
  if (snapshot === undefined) return false;
  if (snapshot.meta.archived || (snapshot.meta.side_of ?? null) !== null) return false;
  return can(from, "side_question", from.home[snapshot.meta.id] ?? null);
}

/** Open or close the read-only side question drawer beside the active thread. */
export function showSideQuestion(open: boolean): void {
  if (!open) {
    if (state.sideQuestionOpen) set({ sideQuestionOpen: false });
    return;
  }
  const patch: Partial<State> = {
    sideQuestionOpen: true,
    browsing: false,
    reviewing: false,
    helpersPaneOpen: false,
    computerOpen: false,
  };
  const thread = state.selected;
  if (isNarrow() && thread !== null && state.terminalsShown[thread] === true) {
    const { [thread]: _shown, ...others } = state.terminalsShown;
    patch.terminalsShown = others;
  }
  set(patch);
}

/** Open, close, or toggle the live Helpers / swarm overview pane beside the active thread. */
export function showHelpersPane(open?: boolean): void {
  const next = open ?? !state.helpersPaneOpen;
  if (!next) {
    if (state.helpersPaneOpen) set({ helpersPaneOpen: false });
    return;
  }
  const patch: Partial<State> = {
    helpersPaneOpen: true,
    browsing: false,
    reviewing: false,
    sideQuestionOpen: false,
    computerOpen: false,
  };
  const thread = state.selected;
  if (isNarrow() && thread !== null && state.terminalsShown[thread] === true) {
    const { [thread]: _shown, ...others } = state.terminalsShown;
    patch.terminalsShown = others;
  }
  set(patch);
}

/** Open, close, or toggle the live Computer Use pane beside the active thread. */
export function showComputer(open?: boolean): void {
  const next = open ?? !state.computerOpen;
  if (!next) {
    if (state.computerOpen) set({ computerOpen: false });
    return;
  }
  const patch: Partial<State> = {
    computerOpen: true,
    browsing: false,
    reviewing: false,
    sideQuestionOpen: false,
    helpersPaneOpen: false,
  };
  const thread = state.selected;
  if (isNarrow() && thread !== null && state.terminalsShown[thread] === true) {
    const { [thread]: _shown, ...others } = state.terminalsShown;
    patch.terminalsShown = others;
  }
  set(patch);
}

/** Quietly subscribe to an active helper thread's transcript for live activity snippets in the Helpers pane. */
export function watchHelperTranscript(thread: string): void {
  if (!(thread in state.threads)) return;
  if (following.has(thread)) return;
  void follow(thread).catch(() => {
    following.delete(thread);
  });
}

/** Update the unsent draft text in the side question composer for `parentThread`. */
export function setSideDraft(parentThread: string, text: string): void {
  if (state.sideDraftByParent[parentThread] === text) return;
  set({ sideDraftByParent: { ...state.sideDraftByParent, [parentThread]: text } });
}

/** Open the side question drawer pre-filled with a formatted quote from the transcript. */
export function openSideQuestionWithQuote(parentThread: string, formattedQuote: string): void {
  if (formattedQuote !== "") {
    const current = state.sideDraftByParent[parentThread] ?? "";
    const next = current.trim() === "" ? formattedQuote : `${current.trimEnd()}\n\n${formattedQuote}`;
    set({ sideDraftByParent: { ...state.sideDraftByParent, [parentThread]: next } });
  }
  showSideQuestion(true);
}

/** Clear the active side-question thread for `parentThread` so the next question snapshots fresh history. */
export function resetSideQuestion(parentThread: string): void {
  if (!(parentThread in state.sideThreadByParent)) return;
  const { [parentThread]: _removed, ...rest } = state.sideThreadByParent;
  set({ sideThreadByParent: rest });
}

/** Create a read-only side question thread beside `parentThread`, subscribe to it, and record it as active. */
export async function createSideThread(
  parentThread: string,
  options?: { target?: Target | null; account?: string | null; profile?: string | null },
): Promise<ThreadSnapshot | null> {
  try {
    const machine = state.home[parentThread] ?? null;
    const response = await ask({
      thread_side_create: {
        thread: parentThread,
        target: options?.target ?? null,
        account: options?.account ?? null,
        profile: options?.profile ?? null,
      },
    });
    if (!has(response, "thread")) throw new Error("The engine did not start the side question.");
    const side = response.thread;
    set({
      threads: { ...state.threads, [side.meta.id]: side },
      home: machine === null ? state.home : { ...state.home, [side.meta.id]: machine },
      sideThreadByParent: { ...state.sideThreadByParent, [parentThread]: side.meta.id },
    });
    if (!following.has(side.meta.id)) await follow(side.meta.id);
    return side;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Change the model/provider of a specific thread (used by SideQuestionPane so it never touches the main thread). */
export async function setThreadModel(thread: string, target: Target): Promise<boolean> {
  try {
    await ask({ set_target: { thread, target } });
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** Ensure a side question thread exists for `parentThread`, open the drawer, and send `text` there. */
export async function sendSideQuestion(
  parentThread: string,
  text: string,
  options?: { target?: Target | null; account?: string | null; profile?: string | null },
): Promise<boolean> {
  const trimmed = text.trim();
  showSideQuestion(true);
  if (trimmed === "") return true;
  let sideId = state.sideThreadByParent[parentThread];
  if (sideId === undefined || !(sideId in state.threads)) {
    const created = await createSideThread(parentThread, options);
    if (created === null) return false;
    sideId = created.meta.id;
  } else if (!following.has(sideId)) {
    await follow(sideId);
  }
  try {
    await ask({ send: { thread: sideId, text: trimmed, attachments: [] } });
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** What the page has open, for `back.ts`. */
export function onScreen(from: State, narrow: boolean): OnScreen {
  const thread = from.selected !== null ? from.threads[from.selected] : undefined;
  return {
    narrow,
    view: from.view,
    threadOpen: from.threadOpen,
    reviewing: from.reviewing && thread !== undefined,
    browser: from.browsing && thread !== undefined && !thread.meta.archived,
    terminal: thread !== undefined && !thread.meta.archived && from.terminalsShown[thread.meta.id] === true,
    settingsPage: from.settingsPage,
    projectPage: from.projectPage !== null,
  };
}

/** Do what Back does (`back.ts` says which). */
export function takeStep(step: Step): void {
  switch (step) {
    case "close":
      // (The dialog or menu closed itself.)
      return;
    case "close-terminal":
      if (state.selected !== null) showTerminals(state.selected, false);
      return;
    case "close-changes":
      setReviewing(false);
      return;
    case "close-browser":
      showBrowser(false);
      return;
    case "settings-pages":
      settingsPages();
      return;
    case "close-settings":
      closeSettings();
      return;
    case "close-automations":
      closeAutomations();
      return;
    case "projects-list":
      projectsList();
      return;
    case "close-projects":
      closeProjects();
      return;
    case "list":
      backToList();
      return;
    case "leave":
      leaveApp();
      return;
  }
}

/** On a phone: the app goes to the background and stays as it is. Nothing happens on a computer. */
export function leaveApp(): void {
  if (!onPhone()) return;
  void (async () => {
    try {
      api ??= await backend();
      await api.leaveApp();
    } catch {
      // Staying in the app is not worth a message.
    }
  })();
}

export function closeSettings(): void {
  set({ view: "chat" });
}

export function openAutomations(): void {
  set({ view: "automations" });
  void loadAutomations();
}

export function closeAutomations(): void {
  set({ view: "chat" });
}

// ───────────────────────── the next thread's settings ─────────────────────────

/** Change what the next new thread starts with, on the computer it will run on. */
function changeDraft(patch: Partial<Draft>, machine: string | null = runsOnNow(state)): void {
  const there = machine === null ? undefined : state.machines[machine];
  if (there === undefined) set({ draft: { ...state.draft, ...patch } });
  else changeMachine(there.id, { draft: { ...there.draft, ...patch } });
}

function draftFor(machine: string | null): Draft {
  const there = machine === null ? undefined : state.machines[machine];
  return there === undefined ? state.draft : there.draft;
}

function touchDraft(patch: Partial<Draft>, machine: string | null = runsOnNow(state)): void {
  if (machine === null) draftTouched = true;
  else draftsTouched.add(machine);
  changeDraft(patch, machine);
  rememberDraftPatch(patch, machine);
}

/** `machine`: the computer the folder is on; left out, the one the next thread runs on. */
export function chooseProject(project: string, machine: string | null = runsOnNow(state)): void {
  const there = machine === null ? undefined : state.machines[machine];
  if (there !== undefined) {
    // The last folder, and the folders used lately, are remembered per computer.
    const recent = [project, ...there.recent.filter((entry) => entry !== project)].slice(0, 12);
    remember(`octet.project.${there.id}`, project);
    remember(`octet.projects.${there.id}`, recent);
    remember(`${NO_PROJECT_KEY}.${there.id}`, "");
    changeMachine(there.id, { draft: { ...there.draft, project, noProject: false }, recent });
    return;
  }
  const recent = [project, ...state.recentProjects.filter((entry) => entry !== project)].slice(0, 12);
  remember("octet.project", project);
  remember("octet.projects", recent);
  remember(NO_PROJECT_KEY, "");
  // On a phone these are the folders of the machine that stands in: kept under its id too, for when another one does.
  const standIn = standInOf(state);
  if (standIn !== null) {
    remember(`octet.project.${standIn.id}`, project);
    remember(`octet.projects.${standIn.id}`, recent);
    remember(`${NO_PROJECT_KEY}.${standIn.id}`, "");
  }
  set({ draft: { ...state.draft, project, noProject: false }, recentProjects: recent });
}

/**
 * The next thread is just a conversation, with no project folder (its engine
 * gives it an empty folder of its own). Remembered like a folder is; the
 * folder of last time stays remembered for when one is chosen again.
 */
export function chooseNoProject(machine: string | null = runsOnNow(state)): void {
  const there = machine === null ? undefined : state.machines[machine];
  if (there !== undefined) {
    remember(`${NO_PROJECT_KEY}.${there.id}`, "1");
    changeMachine(there.id, { draft: { ...there.draft, project: null, noProject: true } });
    return;
  }
  remember(NO_PROJECT_KEY, "1");
  const standIn = standInOf(state);
  if (standIn !== null) remember(`${NO_PROJECT_KEY}.${standIn.id}`, "1");
  set({ draft: { ...state.draft, project: null, noProject: true } });
}

/** Where the next new thread will work on `machine` (`null`: this computer), as far as the user has said. */
export function draftFolderOn(from: State, machine: string | null): DraftFolder {
  const there = machine === null ? undefined : from.machines[machine];
  const draft = there?.draft ?? from.draft;
  let threads = 0;
  for (const id in from.threads) if ((from.home[id] ?? null) === (there?.id ?? null)) threads += 1;
  return draftFolder(draft, {
    recent: there?.recent ?? from.recentProjects,
    threads,
    can: can(from, NO_PROJECT_CAPABILITY, there?.id ?? null),
  });
}

/** Where the next new thread will work, on the computer it will run on. */
export function draftFolderOf(from: State): DraftFolder {
  return draftFolderOn(from, runsOnNow(from));
}

/** Start a new thread that is just a conversation, on `machine` (`null`: this computer). */
export function newConversation(machine: string | null = null): void {
  chooseRunsOn(machine);
  chooseNoProject(machine);
  selectThread(null);
}

export async function pickProject(): Promise<void> {
  api ??= await backend();
  try {
    const folder = await api.pickFolder();
    if (folder !== null) chooseProject(folder);
  } catch (err) {
    toast("error", messageOf(err));
  }
}

// ───────────────────────── working in a thread ─────────────────────────

/**
 * Send a message, with the files attached to it; the first one in a new
 * thread creates the thread.
 */
export async function send(
  text: string,
  attachments: readonly Pending[] = [],
  waitForHelpers = false,
): Promise<boolean> {
  try {
    let thread = state.selected;
    /** The computer the thread is on, or the new one will be on; `null`: this one. */
    const machine = thread === null ? runsOnNow(state) : (state.home[thread] ?? null);
    if (!mayTalkTo(machine)) return false;
    if (!(await canGoWith(attachments, machine))) return false;
    if (thread === null) {
      const draft = draftOf(state);
      const folder = draftFolderOn(state, machine);
      if (folder.kind === "unchosen") {
        toast("info", "Choose the project folder this thread should work in first.");
        return false;
      }
      const response = await ask(
        {
          thread_create: {
            // An empty folder: just a conversation (capability `no_project`).
            project_dir: folder.kind === "folder" ? folder.path : "",
            target: draft.profile === null ? draft.target : null,
            account: draft.profile === null ? draft.account : null,
            permission: draft.permission,
            profile: draft.profile,
            // (A thread without a project always works in its own folder itself.)
            isolation: folder.kind === "none" ? "folder" : draft.isolation,
          },
        },
        machine,
      );
      if (!has(response, "thread")) throw new Error("The engine did not create the thread.");
      const created = response.thread;
      thread = created.meta.id;
      moveUnsent(NEW_THREAD, thread);
      set({
        threads: { ...state.threads, [thread]: created },
        // Known before anything is asked about it: that is how requests find their way.
        home: machine === null ? state.home : { ...state.home, [thread]: machine },
        selected: thread,
        view: "chat",
      });
      // It is the thread on screen now: the one to come back to when the app is opened again
      // (and the thread of last time is not waited for any more).
      reopening = null;
      remember("octet.thread", thread);
      // A thread in a folder that was no project yet: the engine lists it now, without saying so.
      if (inNewFolder(state.projectLists[machine ?? ""], created)) void loadProjects(machine);
      // "No project" that was there from the start is the choice of last time from now on.
      if (folder.kind === "none" && draft.noProject !== true) chooseNoProject(machine);
      await follow(thread);
    }
    await sendWaitingForCopy(thread, text, attachments, waitForHelpers);
    deleteUnsent(thread);
    return true;
  } catch (err) {
    toast("error", attachments.length > 0 && isTooOld(err) ? ATTACH_NEEDS_NEWER : messageOf(err));
    return false;
  }
}

/** Whether the engine in use knows about attachments; `null` until it was asked. */
let attachable: boolean | null = null;

/**
 * An engine from before attachments would take the message and silently
 * leave the files out. It is told apart by a request that arrived together
 * with attachments: an older engine does not know it.
 */
async function engineTakesAttachments(): Promise<boolean> {
  if (attachable !== null) return attachable;
  try {
    await ask({ mcp_servers: { project_dir: null } });
    attachable = true;
  } catch (err) {
    // Anything but "I do not know that" says nothing about attachments.
    if (!isTooOld(err)) return true;
    attachable = false;
  }
  return attachable;
}

/**
 * Check what is attached before anything is sent; says what is wrong when
 * something is. `machine`: the computer the message goes to (`null`: this one).
 */
async function canGoWith(attachments: readonly Pending[], machine: string | null): Promise<boolean> {
  if (attachments.length === 0) return true;
  // The files of a message to another computer are sent there first: all of them, or no message.
  // (On a phone that is also the machine that stands in.)
  if (machine !== null || onPhone()) {
    const name = machine === null ? hereName(state) : (state.machines[machine]?.name ?? "that computer");
    const problem = uploadsProblem(attachments, name) ?? attachmentsProblem(attachments);
    if (problem === null) return true;
    toast("info", problem);
    return false;
  }
  const problem = attachmentsProblem(attachments);
  if (problem !== null) {
    toast("info", problem);
    return false;
  }
  if (await engineTakesAttachments()) return true;
  toast("error", ATTACH_NEEDS_NEWER);
  return false;
}

/**
 * Whether a message can go to that computer (`null`: this one) right now.
 * Connect's copy of a computer that is off or closed only reads: that is
 * said, and nothing is sent.
 */
function mayTalkTo(machine: string | null): boolean {
  // On a phone with none of the computers on (or the phone not connected), there is nothing to start or continue a thread on.
  const nobody = machine === null ? nobodyHere(state) : null;
  if (nobody !== null) {
    toast("info", nobody);
    return false;
  }
  const there = machine === null ? undefined : state.machines[machine];
  if (there === undefined || !readsCopy(there)) return true;
  toast("info", awayInThread(there) ?? `${there.name} cannot be reached right now.`);
  return false;
}

/** The paths as a request carries them (on the computer the thread is on): the field is left out when there are none. */
function carried(attachments: readonly Pending[]): { attachments?: string[] } {
  return attachments.length > 0 ? { attachments: attachments.map(carriedPath) } : {};
}

/**
 * Before the first message of a thread that gets its own copy is taken, the
 * copy is made, which can take seconds on a big project. Say so meanwhile.
 */
async function sendWaitingForCopy(
  thread: string,
  text: string,
  attachments: readonly Pending[],
  waitForHelpers = false,
): Promise<void> {
  const request: Request = {
    send: {
      thread,
      text,
      ...carried(attachments),
      ...(waitForHelpers ? { wait_for_helpers: true } : {}),
    },
  };
  const requestId = sendIdFor(thread, "send", text, attachments.map(carriedPath));
  const meta = state.threads[thread]?.meta;
  const first = (state.transcripts[thread] ?? EMPTY).items.length === 0;
  const mayCopy = meta !== undefined && (meta.isolation ?? "auto") !== "folder" && !meta.workspace && first;
  if (!mayCopy) {
    await ask(request, undefined, requestId);
    clearSendId(thread, "send");
    return;
  }
  // Only when it takes noticeably long: most first messages need no copy.
  const timer = setTimeout(() => set({ preparing: { ...state.preparing, [thread]: true } }), 400);
  try {
    await ask(request, undefined, requestId);
    clearSendId(thread, "send");
  } finally {
    clearTimeout(timer);
    if (thread in state.preparing) {
      const { [thread]: _done, ...rest } = state.preparing;
      set({ preparing: rest });
    }
  }
}

/** Push a message into the running work now: new text, or one that is queued. */
export async function steer(
  thread: string,
  what: { text: string; attachments?: readonly Pending[] } | { queueId: number },
): Promise<boolean> {
  const attachments = "text" in what ? (what.attachments ?? []) : [];
  try {
    if (!mayTalkTo(state.home[thread] ?? null)) return false;
    if (!(await canGoWith(attachments, state.home[thread] ?? null))) return false;
    const requestId =
      "text" in what ? sendIdFor(thread, "steer", what.text, attachments.map(carriedPath)) : undefined;
    await ask(
      {
        steer: {
          thread,
          text: "text" in what ? what.text : null,
          queue_id: "queueId" in what ? what.queueId : null,
          ...carried(attachments),
        },
      },
      undefined,
      requestId,
    );
    if ("text" in what) clearSendId(thread, "steer");
    return true;
  } catch (err) {
    toast("error", attachments.length > 0 && isTooOld(err) ? ATTACH_NEEDS_NEWER : messageOf(err));
    return false;
  }
}

// ───────────────────────── attaching files to a message ─────────────────────────

/** Where the files for a thread that does not exist yet are kept. */
export const NEW_THREAD = "new";

/** Where the files for the message box on screen are kept. */
export function attachKey(): string {
  return state.selected ?? NEW_THREAD;
}

function setAttached(key: string, list: readonly Pending[]): void {
  clearSendId(key);
  const { [key]: _before, ...rest } = state.attached;
  set({ attached: list.length === 0 ? rest : { ...rest, [key]: list } });
}

/** The other computer the message box `key` belongs to; `null` when it is this computer's. */
function machineOfBox(key: string): string | null {
  return key === NEW_THREAD ? runsOnNow(state) : (state.home[key] ?? null);
}

/**
 * Where files attached in that message box go: `null` is this computer,
 * else the id of the other computer they are sent to. `false`: none can be
 * attached there right now, and that has been said (once per try, however
 * many files).
 */
function attachTarget(key: string): string | null | false {
  const machine = machineOfBox(key);
  if (machine === null && onPhone()) {
    // A phone has no files of its own to hand over: they are sent to the machine that stands in.
    const here = standInOf(state);
    const nobody = nobodyHere(state);
    if (here === null || nobody !== null) {
      toast("info", nobody ?? NONE_ON);
      return false;
    }
    if (!can(state, "attachments")) {
      toast("info", noAttaching(here.name));
      return false;
    }
    return here.id;
  }
  if (machine === null) return null;
  const there = state.machines[machine];
  if (there === undefined) return false;
  const away = awayInThread(there);
  if (away !== null) {
    toast("info", away);
    return false;
  }
  if (!can(state, "attachments", machine)) {
    toast("info", noAttaching(there.name));
    return false;
  }
  return machine;
}

/** Whether files can be attached in message box `key` right now: nothing invites them where they cannot. */
export function takesFilesIn(from: State, key: string): boolean {
  const machine = key === NEW_THREAD ? runsOnNow(from) : (from.home[key] ?? null);
  if (machine === null) return !onPhone() || (standInOf(from) !== null && can(from, "attachments"));
  const there = from.machines[machine];
  return there !== undefined && lineUp(there) && !readsCopy(there) && can(from, "attachments", machine);
}

function attach(key: string, adding: readonly Pending[]): void {
  const { list, left } = addPending(state.attached[key] ?? [], adding);
  setAttached(key, list);
  if (left > 0) toast("info", TOO_MANY);
}

/** Attach files that are somewhere on this computer: they are used where they are, or sent to the thread's computer. */
export function attachPaths(key: string, paths: readonly string[]): void {
  if (paths.length === 0) return;
  const target = attachTarget(key);
  if (target === false) return;
  if (target === null) attach(key, paths.map((path) => pendingOf(path)));
  else for (const path of paths) void sendFile(key, target, { path, name: fileName(path), source: { path } });
}

/** Let the user choose files to attach. */
export async function pickAttachments(key: string): Promise<void> {
  if (attachTarget(key) === false) return;
  try {
    api ??= await backend();
    attachPaths(key, await api.pickFiles());
  } catch (err) {
    toast("error", isUnknownCommand(err) ? ATTACH_NEEDS_NEWER : messageOf(err));
  }
}

function readAsDataUrl(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () => reject(new Error("The file could not be read."));
    reader.readAsDataURL(file);
  });
}

const MAX_IMAGE_EDGE = 2048;

/**
 * When `Settings.resize_images` is enabled, downscale raster images larger than
 * `2048px` on the longest edge via an offscreen canvas before base64-encoding.
 * Falls back to the original file if decoding or canvas encoding is unavailable.
 */
async function maybeResizeImage(file: File, name: string): Promise<{ blob: Blob; size: number }> {
  if (state.settings?.resize_images !== true) return { blob: file, size: file.size };
  if (attachmentKind(name) !== "image") return { blob: file, size: file.size };
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  if (ext === "gif" || ext === "svg") return { blob: file, size: file.size };
  if (typeof document === "undefined" || typeof createImageBitmap !== "function") {
    return { blob: file, size: file.size };
  }
  try {
    const bitmap = await createImageBitmap(file);
    try {
      const longest = Math.max(bitmap.width, bitmap.height);
      if (longest <= MAX_IMAGE_EDGE) return { blob: file, size: file.size };
      const scale = MAX_IMAGE_EDGE / longest;
      const width = Math.max(1, Math.round(bitmap.width * scale));
      const height = Math.max(1, Math.round(bitmap.height * scale));
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const ctx = canvas.getContext("2d");
      if (!ctx) return { blob: file, size: file.size };
      ctx.drawImage(bitmap, 0, 0, width, height);
      const mime = file.type === "image/jpeg" || file.type === "image/webp" ? file.type : "image/png";
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, mime, 0.9));
      if (!blob || blob.size === 0) return { blob: file, size: file.size };
      return { blob, size: blob.size };
    } finally {
      bitmap.close();
    }
  } catch {
    return { blob: file, size: file.size };
  }
}

/**
 * Attach data that has no file of its own (a picture pasted from the
 * clipboard, a file dropped without its path): the program saves it first,
 * or, for a thread on another computer, sends it there.
 */
export async function attachData(key: string, files: readonly File[]): Promise<void> {
  if (files.length === 0) return;
  const target = attachTarget(key);
  if (target === false) return;
  for (const file of files) {
    if ((state.attached[key] ?? []).length >= MAX_ATTACHMENTS) {
      toast("info", TOO_MANY);
      return;
    }
    const name = pastedName(file.name, file.type);
    const problem = savableProblem(name, file.size);
    if (problem !== null) {
      toast("info", problem);
      continue;
    }
    try {
      api ??= await backend();
      const prepared = await maybeResizeImage(file, name);
      const data = base64Of(await readAsDataUrl(prepared.blob));
      if (data === null) throw new Error(`${name} could not be read.`);
      if (target !== null) {
        void attachDataTo(key, target, name, data, prepared.size);
        continue;
      }
      const path = await api.saveAttachment(name, data);
      // It is on screen at once, without asking the program for it again.
      if (attachmentKind(path) === "image") keepImage(path, `data:${imageMime(path)};base64,${data}`);
      attach(key, [{ ...pendingOf(path, prepared.size), name }]);
    } catch (err) {
      toast("error", isUnknownCommand(err) ? ATTACH_NEEDS_NEWER : messageOf(err));
      if (isUnknownCommand(err)) return;
    }
  }
}

/** Counts the files this window sent to other computers, for their names. */
let uploads = 0;

/**
 * Send data that has no file of its own (base64) to another computer, to go
 * with the message in box `key`. Resolves once it has arrived or was refused.
 */
export function attachDataTo(key: string, machine: string, name: string, data: string, size: number): Promise<void> {
  // It has no path here: a name of its own stands in for one.
  const path = `pasted:${++uploads}/${name}`;
  if (attachmentKind(name) === "image") keepImage(path, `data:${imageMime(name)};base64,${data}`);
  return sendFile(key, machine, { path, name, size, source: { name, data } });
}

/**
 * Send one file to the computer the message goes to. Its chip is in the
 * message box at once and shows how far it is; once all of it is there the
 * message carries its path there. A file that is refused says why on its
 * chip, and can only be removed.
 */
async function sendFile(
  key: string,
  machine: string,
  file: { path: string; name: string; size?: number; source: AttachSource },
): Promise<void> {
  const id = `upload-${++uploads}`;
  const upload: Upload = { id, sent: 0, size: file.size ?? null, there: null, why: null };
  const entry: Pending = { path: file.path, name: file.name, kind: attachmentKind(file.name), upload };
  if (file.size !== undefined) entry.size = file.size;
  const before = state.attached[key] ?? [];
  const { list, left } = addPending(before, [entry]);
  if (left > 0) toast("info", TOO_MANY);
  // (Attached already, or there is no room left.)
  if (list.length === before.length) return;
  setAttached(key, list);
  try {
    api ??= await backend();
    const [there] = await api.attachTo(machine, [{ ...file.source, id }]);
    if (typeof there !== "string" || there === "") throw new Error(`${file.name} did not arrive.`);
    changeUpload(id, { there, sent: upload.size ?? 0 });
  } catch (err) {
    changeUpload(id, { why: isUnknownCommand(err) ? ATTACH_NEEDS_NEWER : messageOf(err) });
  }
}

/** Change what is known of a file on its way, wherever its chip is (a chip that was removed meanwhile stays gone). */
function changeUpload(id: string, patch: Partial<Upload>): void {
  // (A file of a message put aside goes on arriving there, too.)
  for (const [key, aside] of Object.entries(state.asides)) {
    const at = aside.attachments.findIndex((entry) => entry.upload?.id === id);
    if (at === -1) continue;
    const entry = aside.attachments[at]!;
    const now: Pending = { ...entry, upload: { ...entry.upload!, ...patch } };
    set({ asides: { ...state.asides, [key]: { ...aside, attachments: aside.attachments.map((other, index) => (index === at ? now : other)) } } });
    return;
  }
  for (const [key, list] of Object.entries(state.attached)) {
    const at = list.findIndex((entry) => entry.upload?.id === id);
    if (at === -1) continue;
    const entry = list[at]!;
    const now: Pending = { ...entry, upload: { ...entry.upload!, ...patch } };
    setAttached(
      key,
      list.map((other, index) => (index === at ? now : other)),
    );
    return;
  }
}

/** The program says how far a file on its way is. */
function uploadMoved(id: string, moved: { sent: number; size: number }): void {
  const flow = state.clone;
  if (
    flow !== null &&
    flow.send != null &&
    flow.send.phase === "sending" &&
    flow.id === id &&
    flow.done === null &&
    flow.problem === null
  ) {
    set({ clone: { ...flow, send: { ...flow.send, sent: moved.sent, size: moved.size } } });
    return;
  }
  for (const list of [...Object.values(state.attached), ...Object.values(state.asides).map((aside) => aside.attachments)]) {
    const upload = list.find((entry) => entry.upload?.id === id)?.upload;
    // (Once it has arrived or was refused, what is said late changes nothing.)
    if (upload !== undefined && upload.there === null && upload.why === null) {
      changeUpload(id, { sent: moved.sent, size: moved.size });
      return;
    }
  }
}

export function removeAttachment(key: string, path: string): void {
  setAttached(key, (state.attached[key] ?? []).filter((entry) => entry.path !== path));
}

export function clearAttachments(key: string): void {
  if (key in state.attached) setAttached(key, []);
}

// Pictures that were read, by path, so that a thumbnail is fetched once. They
// are whole pictures: only so many characters of them are kept.
const images = new Map<string, string>();
const IMAGES_KEPT = 48 * 1024 * 1024;

function keepImage(path: string, url: string): void {
  images.delete(path);
  images.set(path, url);
  let size = 0;
  for (const kept of images.values()) size += kept.length;
  for (const [oldest, kept] of images) {
    if (size <= IMAGES_KEPT || oldest === path) break;
    images.delete(oldest);
    size -= kept.length;
  }
}

/**
 * A picture attached to a message, as an address an `<img>` can show.
 * `thread`: the thread of the message; `null` for one not sent yet. Resolves
 * with `null` when it cannot be shown (the file is gone, or the program is
 * from before attachments): its name is shown instead.
 */
export async function loadImage(thread: string | null, path: string): Promise<string | null> {
  // A picture of a thread on another computer is a file there: it is fetched
  // from there, and not while Connect's copy is read (the copy keeps no files).
  const machine = thread === null ? null : (state.home[thread] ?? null);
  const there = machine === null ? undefined : state.machines[machine];
  if (machine !== null && (there === undefined || readsCopy(there))) return null;
  const key = machine === null ? path : `${machine}\n${path}`;
  const kept = images.get(key);
  if (kept !== undefined) return kept;
  try {
    api ??= await backend();
    const url = await api.readImage(thread, path, machine);
    if (typeof url !== "string" || !url.startsWith("data:image/")) return null;
    keepImage(key, url);
    return url;
  } catch {
    return null;
  }
}

export function dequeue(thread: string, queueId: number): void {
  run(ask({ dequeue: { thread, queue_id: queueId } }));
}

export function interrupt(thread: string): void {
  run(ask({ interrupt: { thread } }));
}

export const FORCE_STOP_CAPABILITY = "force_stop";

/** Whether the engine of `thread`'s computer supports `thread_force_stop`. */
export function canForceStop(from: State, thread: string): boolean {
  return canIn(from, thread, FORCE_STOP_CAPABILITY);
}

/** Immediately force-stop a hung or silent turn without waiting for graceful shutdown. */
export function forceStopThread(thread: string): void {
  run(ask({ thread_force_stop: { thread } }));
}

/** Whether the engine of a thread's computer can do this (`can`, for that thread). */
export function canIn(from: State, thread: string, capability: string): boolean {
  return can(from, capability, from.home[thread] ?? null);
}

// ───────────────────────── synced unsent drafts (`draft_sync`) ─────────────────────────

export const DRAFT_SYNC = "draft_sync";
const DRAFT_SYNC_DEBOUNCE_MS = 500;
const draftSyncTimers = new Map<string, ReturnType<typeof setTimeout>>();

/** Whether this device may sync unsent drafts for `thread` to its engine. */
export function canSyncDraft(from: State, thread: string): boolean {
  if (thread === NEW_THREAD || !(thread in from.threads)) return false;
  if (!canIn(from, thread, DRAFT_SYNC)) return false;
  const machine = from.home[thread] ?? null;
  if (machine === null) return true;
  const there = from.machines[machine];
  if (there === undefined || !lineUp(there) || readsCopy(there)) return false;
  if (from.connect?.rights === "look") return false;
  return true;
}

/** Cancel any pending debounced draft sync for `thread` (e.g. right before/on send). */
export function cancelDraftSync(thread: string): void {
  const timer = draftSyncTimers.get(thread);
  if (timer !== undefined) {
    clearTimeout(timer);
    draftSyncTimers.delete(thread);
  }
}

/**
 * Debounced push of a thread's unsent draft to its engine (~500 ms).
 * Failures are swallowed silently so transient disconnects never interrupt typing.
 */
export function syncThreadDraft(thread: string, text: string, updatedAt = Date.now()): void {
  if (!canSyncDraft(state, thread)) return;
  cancelDraftSync(thread);
  const timer = setTimeout(() => {
    draftSyncTimers.delete(thread);
    if (!canSyncDraft(state, thread)) return;
    const machine = state.home[thread] ?? null;
    void ask(
      { thread_draft_set: { thread, text, updated_at: new Date(updatedAt).toISOString() } },
      machine,
    ).catch(() => {});
  }, DRAFT_SYNC_DEBOUNCE_MS);
  draftSyncTimers.set(thread, timer);
}

// ───────────────────────── the queue: held, and changed before it goes ─────────────────────────

/** Whether the queue is shown as held: the engine says so (capability `queue_held`), and there is something in it. */
export function queueHeld(from: State, thread: string): boolean {
  const snapshot = from.threads[thread];
  return snapshot?.queue_held === true && snapshot.queue.length > 0 && canIn(from, thread, QUEUE_HELD);
}

/** Let a held queue go on: the queued messages are sent in order. */
export function resumeQueue(thread: string): void {
  run(ask({ resume_queue: { thread } }));
}

/**
 * Change the text of a message that is still queued (its files stay).
 * Resolves with `null` when the engine took it, else with its sentence,
 * which is also kept to be shown at that message; the text stays as it was.
 */
export async function editQueued(thread: string, queueId: number, text: string): Promise<string | null> {
  const { [thread]: _before, ...others } = state.queueRefusals;
  if (thread in state.queueRefusals) set({ queueRefusals: others });
  try {
    await ask({ edit_queued: { thread, queue_id: queueId, text } });
    return null;
  } catch (err) {
    const why = messageOf(err);
    set({ queueRefusals: { ...state.queueRefusals, [thread]: { id: queueId, text: why } } });
    return why;
  }
}

/** The refusal shown in a thread's queue is put away. */
export function dismissQueueRefusal(thread: string): void {
  if (!(thread in state.queueRefusals)) return;
  const { [thread]: _gone, ...others } = state.queueRefusals;
  set({ queueRefusals: others });
}

/** "Enter steers" on or off (synced across Connect devices). */
export function chooseEnterSteers(on: boolean): void {
  remember(ENTER_STEERS_KEY, on ? "1" : "");
  set({ enterSteers: on });
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ enter_steers: on });
}

/** Finish chime on or off (synced across Connect devices). */
export function chooseFinishSound(on: boolean): void {
  setFinishSoundEnabled(on);
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ finish_sound: on });
}

/** Sidebar thread list ordering (synced across Connect devices). */
export function chooseListArrange(arrange: Arrange): void {
  keepArrange(arrange);
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ list_arrange: arrange });
}

/** Whether archived threads are shown in the sidebar (synced across Connect devices). */
export function chooseShowArchived(on: boolean): void {
  remember("octet.showArchived", on ? "1" : "");
  set({ showArchived: on });
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ show_archived: on });
}

/** Whether thread search includes archived threads (synced across Connect devices). */
export function chooseSearchArchived(on: boolean): void {
  remember("octet.searchArchived", on ? "1" : "");
  set({ searchArchived: on });
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ search_archived: on });
}

/** Sync spoken dictation languages to engine settings when supported. */
export function chooseVoiceLanguages(spoken: readonly string[]): void {
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ voice_languages: [...spoken] });
}

// ───────────────────────── a message put aside ─────────────────────────

/**
 * Put the message being typed in box `key` aside, with its files: the box
 * empties (the caller empties its text). `false` when there is nothing to put
 * aside, or a message is aside already (one per box: bring that back first).
 */
export function putAside(key: string, text: string): boolean {
  const attachments = state.attached[key] ?? [];
  if (!hasSomething(text, attachments) || key in state.asides) return false;
  const { [key]: _files, ...attached } = state.attached;
  const { [key]: _paste, ...pasted } = state.pasted;
  set({ asides: { ...state.asides, [key]: { text, attachments } }, attached, pasted });
  return true;
}

/**
 * Bring back the message put aside in box `key`: its files are attached
 * again, and its text is returned for the box. What the box has now (`text`
 * and its files) is put aside in its place, so nothing is lost (the page asks
 * first). `null` when nothing is aside.
 */
export function bringBack(key: string, text: string): Aside | null {
  const aside = state.asides[key];
  if (aside === undefined) return null;
  const now = state.attached[key] ?? [];
  const { [key]: _gone, ...asides } = state.asides;
  const { [key]: _paste, ...pasted } = state.pasted;
  const { [key]: _files, ...others } = state.attached;
  const attached = aside.attachments.length > 0 ? { ...others, [key]: aside.attachments } : others;
  set({
    asides: hasSomething(text, now) ? { ...asides, [key]: { text, attachments: now } } : asides,
    attached,
    pasted,
  });
  return aside;
}

// ───────────────────────── a large paste goes as a file ─────────────────────────

/** Counts the texts attached this way in this window, for their names. */
let pastes = 0;

/**
 * Attach pasted text as a text file (`pasted-<n>.txt`), the way a dropped
 * file is attached, so every limit and message of attachments applies.
 * Resolves with whether it is attached now; Undo (`undoPaste`) can then put
 * the text into the box instead.
 */
export async function attachPastedText(key: string, text: string, bytes: number): Promise<boolean> {
  const name = pastedFileName(++pastes);
  const lines = lineCount(text);
  await attachData(key, [new File([text], name, { type: "text/plain" })]);
  const list = state.attached[key] ?? [];
  if (!list.some((entry) => entry.name === name)) return false;
  setAttached(
    key,
    list.map((entry) => (entry.name === name ? { ...entry, lines } : entry)),
  );
  set({ pasted: { ...state.pasted, [key]: { name, text, bytes } } });
  return true;
}

/** The large paste of box `key` that can still be undone: its file is still attached. */
export function pastedNow(from: State, key: string): PastedText | null {
  const pasted = from.pasted[key];
  if (pasted === undefined) return null;
  return (from.attached[key] ?? []).some((entry) => entry.name === pasted.name) ? pasted : null;
}

/** Undo a large paste: its file goes, and its text is returned for the box. `null`: there is none to undo. */
export function undoPaste(key: string): string | null {
  const pasted = pastedNow(state, key);
  const { [key]: _gone, ...rest } = state.pasted;
  if (key in state.pasted) set({ pasted: rest });
  if (pasted === null) return null;
  const kept = (state.attached[key] ?? []).filter((entry) => entry.name !== pasted.name);
  setAttached(key, kept);
  return pasted.text;
}

/** The line about a large paste goes (the message was sent, or the line closed). */
export function forgetPaste(key: string): void {
  if (!(key in state.pasted)) return;
  const { [key]: _gone, ...rest } = state.pasted;
  set({ pasted: rest });
}

// ───────────────────────── carrying on by itself ─────────────────────────

/** Whether the engine of a thread's computer can carry on by itself (else nothing of it is shown). */
export function canCarryOn(from: State, thread: string): boolean {
  return can(from, CARRY_ON, from.home[thread] ?? null);
}

/** Whether the engine of a thread's computer supports toggling automatic continuation on a waiting thread. */
export function canWaitAutoContinue(from: State, thread: string): boolean {
  return can(from, WAIT_AUTO_CONTINUE, from.home[thread] ?? null);
}

/** A thread's wait to carry on by itself, as it is shown; `null`: there is none (or its engine cannot say). */
export function waitingShown(from: State, thread: string): Waiting | null {
  const snapshot = from.threads[thread];
  return snapshot === undefined ? null : waitingOf(snapshot.meta, canCarryOn(from, thread));
}

/** What this window asked of the wait on screen: kept only while it is about that wait. */
export function waitAskOf(from: State, thread: string): WaitAsk | null {
  const asked = from.waitAsks[thread];
  const waiting = waitingShown(from, thread);
  return asked !== undefined && waiting !== null && asked.since === waiting.since ? asked : null;
}

/**
 * Carry on now (`continue_now`), or do not carry on (`cancel_wait`). The
 * engine's refusal ("Octet cannot carry on yet: …") is kept for the card, and
 * the wait stays; `null` when it went.
 */
async function askOfWait(thread: string, req: Request): Promise<string | null> {
  const waiting = waitingShown(state, thread);
  if (waiting === null) return null;
  if (state.waitAsks[thread]?.busy === true && state.waitAsks[thread]?.since === waiting.since) return null;
  const mark = (ask: WaitAsk | null) =>
    set({ waitAsks: ask === null ? without(state.waitAsks, [thread]) : { ...state.waitAsks, [thread]: ask } });
  mark({ busy: true, problem: null, since: waiting.since });
  try {
    await ask(req);
    mark(null);
    return null;
  } catch (err) {
    const problem = messageOf(err);
    mark({ busy: false, problem, since: waiting.since });
    return problem;
  }
}

export function continueNow(thread: string): Promise<string | null> {
  return askOfWait(thread, { continue_now: { thread } });
}

export function cancelWait(thread: string): Promise<string | null> {
  return askOfWait(thread, { cancel_wait: { thread } });
}

export function setWaitAutoContinue(thread: string, autoContinue: boolean): Promise<string | null> {
  return askOfWait(thread, { set_wait_auto_continue: { thread, auto_continue: autoContinue } });
}

export function approve(thread: string, approvalId: string, decision: ApprovalDecision): void {
  run(ask({ approve: { thread, approval_id: approvalId, decision } }));
}

// ───────────────────────── the AI's questions with choices ─────────────────────────
// (Capability `questions`. The panel above the message box: QuestionPanel.tsx;
// the words and the rules: lib/questions.ts.)

/** The question the panel above a thread's message box shows: the oldest that waits; `null` when none does. */
export function questionOf(from: State, thread: string): OpenQuestion | null {
  return openQuestion(from.transcripts[thread]);
}

/**
 * The thread waits for an answer to the AI's question (its status is
 * `waiting_approval` as for an OK; this tells them apart). The thread's meta
 * says so first (`asks_question`, in the list without the thread's history);
 * a thread whose history is here also counts its open `question_request`.
 * Either one is enough: the two arrive separately (a notice and an event, a
 * moment apart), and an engine from before the field only has the event.
 * `meta`: the thread's, when the caller has it (a sub-agent's row).
 */
export function asksQuestion(from: State, thread: string, meta: Pick<ThreadMeta, "asks_question"> | undefined = from.threads[thread]?.meta): boolean {
  return meta?.asks_question === true || questionOf(from, thread) !== null;
}

/** The answers being made to the thread's open question; `undefined` before anything was chosen (or for an older request). */
export function questionDraftOf(from: State, thread: string): QuestionDraft | undefined {
  const open = questionOf(from, thread);
  const kept = from.questionDrafts[thread];
  return open !== null && kept?.request === open.id ? kept : undefined;
}

/** Change the answers being made to the thread's open question (nothing when none is open). */
function changeQuestionDraft(thread: string, change: (draft: QuestionDraft, open: OpenQuestion) => QuestionDraft): void {
  const open = questionOf(state, thread);
  if (open === null) return;
  const now = questionDraftOf(state, thread) ?? freshDraft(open.id);
  const next = change(now, open);
  if (next !== now) set({ questionDrafts: { ...state.questionDrafts, [thread]: next } });
}

/** The single choice that moves the panel on after a moment, per thread: a newer choice takes its place. */
const movingOn = new Map<string, ReturnType<typeof setTimeout>>();

/**
 * Choose an option of the question shown, or un-choose one (`multiple`). A
 * single choice moves on by itself after 200 ms, as T3 Code's panel does: to
 * the next question, or, on the last, the answers are sent. It does not when
 * the question shown, the choice or the request changed meanwhile.
 */
export function chooseOption(thread: string, label: string): void {
  let moves: { request: string; index: number; question: string } | null = null;
  changeQuestionDraft(thread, (draft, open) => {
    const progress = progressOf(open.questions, draft);
    if (draft.sending || progress === null) return draft;
    const { question } = progress;
    if (!question.options.some((option) => option.label === label)) return draft;
    if (!question.multiple) moves = { request: open.id, index: progress.index, question: question.id };
    return {
      ...draft,
      index: progress.index,
      answers: { ...draft.answers, [question.id]: toggled(question, draft.answers[question.id], label) },
      refusal: null,
    };
  });
  const chosen = moves as { request: string; index: number; question: string } | null;
  if (chosen === null) return;
  clearTimeout(movingOn.get(thread));
  movingOn.set(
    thread,
    setTimeout(() => {
      movingOn.delete(thread);
      const draft = questionDraftOf(state, thread);
      if (draft === undefined || draft.request !== chosen.request || draft.index !== chosen.index || draft.sending) return;
      // (Typing meanwhile un-chose it: then the person goes on themselves.)
      if (!(draft.answers[chosen.question]?.labels.includes(label) ?? false)) return;
      if ((draft.answers[chosen.question]?.text.trim() ?? "") !== "") return;
      void advanceQuestion(thread);
    }, ADVANCE_MS),
  );
}

/** Typing in the message box while a question is open: the typed answer to the question shown (a single choice is un-chosen). */
export function typeAnswer(thread: string, value: string): void {
  changeQuestionDraft(thread, (draft, open) => {
    const progress = progressOf(open.questions, draft);
    if (draft.sending || progress === null || !progress.question.other) return draft;
    const { question } = progress;
    return { ...draft, index: progress.index, answers: { ...draft.answers, [question.id]: typedAnswer(question, draft.answers[question.id], value) } };
  });
}

/**
 * The send button, and Enter in the message box: the next question once this
 * one has an answer; on the last, every answer goes to the engine (the
 * `answer` request). Resolves to the engine's refusal, else `null`.
 */
export async function advanceQuestion(thread: string): Promise<string | null> {
  const open = questionOf(state, thread);
  if (open === null) return null;
  const draft = questionDraftOf(state, thread) ?? freshDraft(open.id);
  const progress = progressOf(open.questions, draft);
  if (progress === null || draft.sending) return null;
  if (!progress.isLast) {
    if (progress.canAdvance) changeQuestionDraft(thread, (now) => ({ ...now, index: progress.index + 1, refusal: null }));
    return null;
  }
  const answers = allAnswers(open.questions, draft.answers);
  if (answers === null) return null;
  return sendQuestionAnswer(thread, open.id, answerRequest(thread, open.id, answers));
}

/** Back to the question before (from the second on). */
export function previousQuestion(thread: string): void {
  changeQuestionDraft(thread, (draft, open) => {
    const progress = progressOf(open.questions, draft);
    if (draft.sending || progress === null || progress.index === 0) return draft;
    return { ...draft, index: progress.index - 1, refusal: null };
  });
}

/** The ×: the question is closed without an answer (the AI goes on by its own judgement). Resolves to the engine's refusal, else `null`. */
export async function dismissQuestion(thread: string): Promise<string | null> {
  const open = questionOf(state, thread);
  if (open === null || questionDraftOf(state, thread)?.sending === true) return null;
  return sendQuestionAnswer(thread, open.id, dismissRequest(thread, open.id));
}

/** Fold the question shown away, or unfold it (its header row). */
export function foldQuestion(thread: string): void {
  changeQuestionDraft(thread, (draft, open) => {
    const progress = progressOf(open.questions, draft);
    if (progress === null) return draft;
    return { ...draft, collapsed: draft.collapsed === progress.question.id ? null : progress.question.id };
  });
}

/**
 * A key pressed while the panel can be answered: a digit chooses that option
 * of the question shown (not while it is folded away). `true`: the key was taken.
 */
export function pressQuestionKey(thread: string, press: KeyPress): boolean {
  const open = questionOf(state, thread);
  if (open === null) return false;
  const draft = questionDraftOf(state, thread);
  const progress = progressOf(open.questions, draft);
  if (progress === null || draft?.sending === true || draft?.collapsed === progress.question.id) return false;
  const index = optionForKey(press, progress.question);
  if (index === null) return false;
  chooseOption(thread, progress.question.options[index]!.label);
  return true;
}

/**
 * Hand the answers (or the ×) to the engine. While they are on their way the
 * panel says "Submitting..." and takes nothing; it goes when the engine's
 * `question_resolved` comes. A refusal is kept, to be shown in the panel in
 * the engine's own words.
 */
async function sendQuestionAnswer(thread: string, request: string, req: Request): Promise<string | null> {
  clearTimeout(movingOn.get(thread));
  movingOn.delete(thread);
  changeQuestionDraft(thread, (draft) => ({ ...draft, sending: true, refusal: null }));
  try {
    await ask(req);
    return null;
  } catch (err) {
    const why = messageOf(err);
    changeQuestionDraft(thread, (draft) => (draft.request === request ? { ...draft, sending: false, refusal: why } : draft));
    return why;
  }
}

/** Choose a model, for the thread on screen or for the next new one. */
export function chooseTarget(target: Target): void {
  const thread = state.selected;
  const machine = thread !== null ? (state.home[thread] ?? null) : runsOnNow(state);
  if (thread !== null) {
    run(ask({ set_target: { thread, target } }));
  }
  // Another provider means another set of accounts: let the engine pick.
  const draft = draftFor(machine);
  const sameProvider = draft.target?.provider === target.provider && draft.profile === null;
  touchDraft({ target, profile: null, account: sameProvider ? draft.account : null }, machine);
}

export function chooseProfile(alias: string): void {
  const thread = state.selected;
  const machine = thread !== null ? (state.home[thread] ?? null) : runsOnNow(state);
  if (thread !== null) run(ask({ set_profile: { thread, profile: alias } }));
  touchDraft({ profile: alias, account: null }, machine);
}

export function chooseAccount(account: string | null): void {
  const thread = state.selected;
  const machine = thread !== null ? (state.home[thread] ?? null) : runsOnNow(state);
  if (thread !== null) run(ask({ set_account: { thread, account } }));
  touchDraft({ account }, machine);
}

export function choosePermission(mode: PermissionMode): void {
  const thread = state.selected;
  const machine = thread !== null ? (state.home[thread] ?? null) : runsOnNow(state);
  if (thread !== null) run(ask({ set_permission: { thread, mode } }));
  touchDraft({ permission: mode }, machine);
}

/** Where the next new thread works. */
export function chooseIsolation(isolation: Isolation): void {
  touchDraft({ isolation });
}

export function renameThread(thread: string, title: string): void {
  if (title.trim() !== "") run(ask({ rename: { thread, title: title.trim() } }));
}

/** Whether the engine for `thread` (or this computer when omitted) supports extra context folders. */
export function canExtraDirs(from: State, thread?: string | null): boolean {
  const machine = thread !== undefined && thread !== null ? (from.home[thread] ?? null) : null;
  return can(from, EXTRA_DIRS_CAPABILITY, machine);
}

/** Whether the engine supports automatic compaction at chosen context fullness. */
export function canAutoCompact(from: State): boolean {
  return can(from, "auto_compact");
}

/** Let the user pick an extra context folder on this computer. */
export async function pickExtraFolder(): Promise<string | null> {
  if (api === null) return null;
  try {
    return await api.pickFolder();
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Replace the extra context folders linked to a thread. */
export async function setThreadExtraDirs(thread: string, dirs: string[]): Promise<ThreadSnapshot | null> {
  try {
    const answer = await ask({ thread_extra_dirs_set: { thread, dirs } });
    if (typeof answer === "object" && answer !== null && "thread" in answer) {
      const updated = answer.thread;
      set({ threads: { ...state.threads, [updated.meta.id]: updated } });
      return updated;
    }
    return null;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Add one or more extra context folders to a thread, returning the folders actually added. */
export async function addThreadExtraDirs(thread: string, incoming: string[]): Promise<string[]> {
  const current = state.threads[thread];
  if (current === undefined) return [];
  const { next, added } = addExtraDirList(current.meta.extra_dirs ?? [], incoming, current.meta.project_dir);
  if (added.length === 0) return [];
  const updated = await setThreadExtraDirs(thread, next);
  return updated !== null ? added : [];
}

/** Remove one extra context folder from a thread. */
export async function removeThreadExtraDir(thread: string, dir: string): Promise<void> {
  const current = state.threads[thread];
  if (current === undefined) return;
  const next = removeExtraDirList(current.meta.extra_dirs ?? [], dir);
  await setThreadExtraDirs(thread, next);
}

/** Replace the extra context folders linked to a project. */
export async function setProjectExtraDirs(
  projectDir: string,
  dirs: string[],
  machine?: string | null,
): Promise<Settings | null> {
  try {
    const answer = await ask({ project_extra_dirs_set: { project_dir: projectDir, dirs } }, machine ?? null);
    if (typeof answer === "object" && answer !== null && "settings" in answer) {
      if ((machine ?? null) === null) {
        set({ settings: answer.settings });
      }
      return answer.settings;
    }
    return null;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Add one extra context folder to a project. */
export async function addProjectExtraDir(
  projectDir: string,
  dir: string,
  machine?: string | null,
): Promise<boolean> {
  const existing = projectExtraDirsFor(projectDir, state.settings?.project_extra_dirs);
  const { next, added } = addExtraDirList(existing, [dir], projectDir);
  if (added.length === 0) return false;
  const updated = await setProjectExtraDirs(projectDir, next, machine);
  return updated !== null;
}

/** Remove one extra context folder from a project. */
export async function removeProjectExtraDir(
  projectDir: string,
  dir: string,
  machine?: string | null,
): Promise<void> {
  const existing = projectExtraDirsFor(projectDir, state.settings?.project_extra_dirs);
  const next = removeExtraDirList(existing, dir);
  await setProjectExtraDirs(projectDir, next, machine);
}

/**
 * Whether the engine owning `threadOrMachine` (a thread id, a machine id, or
 * `null`/omitted for this computer) supports moving threads and relocating
 * moved project folders (`project_relocate`).
 */
export function canProjectRelocate(from: State, threadOrMachine?: string | null): boolean {
  if (threadOrMachine === undefined || threadOrMachine === null) {
    return can(from, PROJECT_RELOCATE, null);
  }
  if (threadOrMachine in from.threads || threadOrMachine in from.home) {
    return can(from, PROJECT_RELOCATE, from.home[threadOrMachine] ?? null);
  }
  const archived = archivedEntryOf(from, threadOrMachine);
  if (archived !== null) {
    return can(from, PROJECT_RELOCATE, archived.machine);
  }
  return can(from, PROJECT_RELOCATE, threadOrMachine);
}

/**
 * Whether the engine owning `threadOrMachine` supports moving an idle
 * folder-mode thread into its own git worktree copy (`promote_worktree`).
 */
export function canPromoteWorktree(from: State, threadOrMachine?: string | null): boolean {
  if (threadOrMachine === undefined || threadOrMachine === null) {
    return can(from, "promote_worktree", null);
  }
  if (threadOrMachine in from.threads || threadOrMachine in from.home) {
    return can(from, "promote_worktree", from.home[threadOrMachine] ?? null);
  }
  const archived = archivedEntryOf(from, threadOrMachine);
  if (archived !== null) {
    return can(from, "promote_worktree", archived.machine);
  }
  return can(from, "promote_worktree", threadOrMachine);
}

/** Open the "Move to project…" modal for a thread. */
export function openMoveThread(thread: string): void {
  set({ movingThread: thread });
}

/** Close the "Move to project…" modal. */
export function closeMoveThread(): void {
  if (state.movingThread !== null) set({ movingThread: null });
}

/**
 * Ask the user to pick the moved folder for a project and confirm before
 * re-pointing all matching threads and settings (`project_relocate`).
 */
export async function askToRelocateProject(from: string, machine?: string | null): Promise<boolean> {
  const targetMachine = machine ?? null;
  if (targetMachine !== null || !atTheComputer()) return false;
  const picked = await (await backend()).pickFolder();
  if (picked === null || picked.trim() === "") return false;
  if (sameFolder(from, picked)) {
    toast("error", "Choose a different folder to point this project to.");
    return false;
  }
  const liveCount = Object.values(state.threads).filter(
    (t) => (state.home[t.meta.id] ?? null) === targetMachine && t.meta.no_project !== true && sameFolder(t.meta.project_dir, from),
  ).length;
  const archivedList = state.archivedThreads[listKey(targetMachine)] ?? [];
  const archivedCount = archivedList.filter(
    (t) => t.meta.no_project !== true && sameFolder(t.meta.project_dir, from),
  ).length;
  const totalThreads = liveCount + archivedCount;
  const asked = askQuestion(relocateQuestion(from, picked, totalThreads));
  const answer = await asked.answer;
  if (!answer.yes) return false;
  const moved = await relocateProject(from, picked, targetMachine);
  return moved !== null;
}

/** Move an idle folder-mode thread into its own git worktree copy. */
export async function promoteWorktree(thread: string): Promise<ThreadSnapshot | null> {
  const machine = state.home[thread] ?? null;
  try {
    const answer = await ask({ thread_promote_worktree: { thread } }, machine);
    if (typeof answer === "object" && answer !== null && "thread" in answer) {
      const updated = answer.thread;
      set({ threads: { ...state.threads, [thread]: updated } });
      toast("info", "Moved thread to its own copy.");
      return updated;
    }
    return null;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Move an idle thread (without a git worktree copy) to another project folder. */
export async function moveThreadProject(thread: string, projectDir: string): Promise<ThreadSnapshot | null> {
  const machine = state.home[thread] ?? null;
  try {
    const answer = await ask({ thread_move_project: { thread, project_dir: projectDir } }, machine);
    if (typeof answer === "object" && answer !== null && "thread" in answer) {
      const updated = answer.thread;
      set({ threads: { ...state.threads, [thread]: updated } });
      toast("info", "Thread moved to another project.");
      return updated;
    }
    return null;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Re-point a project whose folder moved on disk from `from` to `to`. */
export async function relocateProject(
  from: string,
  to: string,
  machine?: string | null,
): Promise<number | null> {
  const targetMachine = machine ?? null;
  try {
    const answer = await ask({ project_relocate: { from, to } }, targetMachine);
    if (typeof answer === "object" && answer !== null && "project_relocated" in answer) {
      const moved = answer.project_relocated.moved;
      if (
        state.projectPage !== null &&
        state.projectPage.machine === targetMachine &&
        sameFolder(state.projectPage.dir, from)
      ) {
        set({ projectPage: { dir: to, machine: targetMachine } });
      }
      const there = targetMachine !== null ? state.machines[targetMachine] : undefined;
      const draft = there?.draft ?? state.draft;
      if (draft.project !== null && sameFolder(draft.project, from)) {
        if (there !== undefined) remember(`octet.project.${there.id}`, to);
        else remember("octet.project", to);
        changeDraft({ project: to }, targetMachine);
      }
      void loadProjects(targetMachine);
      const countText = moved === 1 ? "1 thread" : `${moved} threads`;
      toast("info", moved > 0 ? `Project pointed to new folder (${countText} updated).` : "Project pointed to new folder.");
      return moved;
    }
    return null;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

/** Find a thread in either the live list or the loaded archived lists, along with its computer (`null`: this one). */
export function archivedEntryOf(
  from: State,
  thread: string,
): { snapshot: ThreadSnapshot; machine: string | null } | null {
  for (const [key, list] of Object.entries(from.archivedThreads)) {
    const found = list.find((entry) => entry.meta.id === thread);
    if (found !== undefined) return { snapshot: found, machine: key === "" ? null : key };
  }
  return null;
}

export function archiveThread(thread: string): void {
  const before = state.threads[thread];
  const machine = state.home[thread] ?? null;
  run(
    ask({ archive: { thread, archived: true } }, machine).then((response) => {
      const { [thread]: _gone, ...rest } = state.threads;
      const key = listKey(machine);
      const kept = state.archivedThreads[key];
      const archivedSnap = has(response, "thread")
        ? response.thread
        : before !== undefined
          ? { ...before, meta: { ...before.meta, archived: true } }
          : null;
      set({
        threads: rest,
        home: without(state.home, [thread]),
        selected: state.selected === thread ? null : state.selected,
        ...(kept !== undefined && archivedSnap !== null
          ? {
              archivedThreads: {
                ...state.archivedThreads,
                [key]: [archivedSnap, ...kept.filter((entry) => entry.meta.id !== thread)],
              },
            }
          : {}),
      });
    }),
  );
}

export function unarchiveThread(thread: string): void {
  const fromLive = state.threads[thread];
  const fromArchived = fromLive === undefined ? archivedEntryOf(state, thread) : null;
  const machine = fromLive !== undefined ? (state.home[thread] ?? null) : (fromArchived?.machine ?? null);
  const before = fromLive ?? fromArchived?.snapshot;
  run(
    ask({ archive: { thread, archived: false } }, machine).then((response) => {
      const key = listKey(machine);
      const kept = state.archivedThreads[key];
      const next = has(response, "thread")
        ? response.thread
        : before !== undefined
          ? { ...before, meta: { ...before.meta, archived: false } }
          : null;
      set({
        ...(next !== null ? { threads: { ...state.threads, [thread]: next } } : {}),
        ...(next !== null && machine !== null ? { home: { ...state.home, [thread]: machine } } : {}),
        ...(kept !== undefined
          ? {
              archivedThreads: {
                ...state.archivedThreads,
                [key]: kept.filter((entry) => entry.meta.id !== thread),
              },
            }
          : {}),
      });
    }),
  );
}

// ───────────────────────── deleting a thread (capability `thread_delete`) ─────────────────────────

export const THREAD_DELETE = "thread_delete";
/** Said over the engine's sentence when a thread could not be deleted. */
export const NOT_DELETED = "Could not delete the thread.";

/** What deleting a thread would take with it, as its engine says; `null` when it could not say. */
export async function lookBeforeDelete(thread: string): Promise<{ files: number; worktreeAlone: boolean } | null> {
  try {
    const response = await ask({ thread_delete_look: { thread } });
    if (!has(response, "thread_delete_look")) return null;
    const look = response.thread_delete_look;
    return { files: typeof look.files === "number" ? look.files : 0, worktreeAlone: look.worktree_alone === true };
  } catch {
    return null;
  }
}

/** Where the keyboard was when the first question came up (it goes back there after the last). */
let askedFrom: HTMLElement | null = null;

const questions = new Questions((asked) => set({ asking: asked }), {
  save: () => {
    const at = typeof document === "undefined" ? null : document.activeElement;
    askedFrom = typeof HTMLElement !== "undefined" && at instanceof HTMLElement ? at : null;
  },
  restore: () => {
    const back = askedFrom;
    askedFrom = null;
    // Once the dialog has left the page, and only if nothing else took the keyboard.
    if (back === null) return;
    setTimeout(() => {
      const nowhere = document.activeElement === null || document.activeElement === document.body;
      if (back.isConnected && nowhere) back.focus();
    }, 0);
  },
});

/** Ask a question in Octet's own dialog; the answer says whether its checkbox was ticked too. */
export function askQuestion(question: Question): { id: number; answer: Promise<Answer> } {
  return questions.ask(question);
}

/** Ask a yes/no question in Octet's own dialog: resolves with whether the answer was yes. */
export async function confirmAsk(question: Question): Promise<boolean> {
  return (await questions.ask(question).answer).yes;
}

/** Fill in more of a question that was asked (shown or waiting). */
export function updateQuestion(id: number, change: Partial<Question>): void {
  questions.update(id, change);
}

/** The person answered the question on screen. */
export function answerQuestion(id: number, answer: Answer): void {
  questions.answer(id, answer);
}

/** The threads out of the list while their engine deletes them: what to put back if it cannot. */
const deleting = new Map<string, ThreadSnapshot>();

/**
 * Delete a thread for good (`worktree`: its own copy of the project too).
 * It leaves the list at once, with its sub-agents' threads, and one on
 * screen gives way as when it is gone; the engine is asked behind that and
 * tells every window as well (`thread_deleted`). When the engine refuses,
 * the threads come back where they were and a notice gives its sentence.
 * Resolves with whether it was deleted.
 */
export async function deleteThread(thread: string, worktree: boolean): Promise<boolean> {
  const gone = [thread, ...subAgentsOf(state.threads, thread)];
  for (const id of gone) {
    const snapshot = state.threads[id];
    if (snapshot !== undefined) deleting.set(id, snapshot);
  }
  const onScreen = state.selected !== null && gone.includes(state.selected);
  set({
    threads: without(state.threads, gone),
    ...(onScreen ? { selected: null, reviewing: false, browsing: false, computerOpen: false } : {}),
  });
  if (onScreen) remember("octet.thread", "");
  try {
    await ask({ thread_delete: { thread, worktree } });
  } catch (err) {
    const back: Record<string, ThreadSnapshot> = {};
    for (const id of gone) {
      const kept = deleting.get(id);
      deleting.delete(id);
      // (Unless the list has it again meanwhile, say from a full reload.)
      if (kept !== undefined && state.threads[id] === undefined) back[id] = kept;
    }
    set({ threads: { ...state.threads, ...back } });
    toast("error", messageOf(err), { title: NOT_DELETED });
    return false;
  }
  for (const id of gone) deleting.delete(id);
  forgetThreads(gone);
  return true;
}

/** The threads a thread's sub-agents work in, and theirs, as far as this window knows them. */
function subAgentsOf(threads: State["threads"], thread: string): string[] {
  const found: string[] = [];
  const parents = [thread];
  for (let at = 0; at < parents.length; at++) {
    for (const [id, snapshot] of Object.entries(threads)) {
      if (snapshot.meta.parent === parents[at] && !parents.includes(id)) {
        parents.push(id);
        found.push(id);
      }
    }
  }
  return found;
}

/** What else keeps something of a thread outside the state (the message box's unsent text). */
const forgetters = new Set<(threads: readonly string[]) => void>();

/** Be told when threads were deleted, to let go of what is kept of them. */
export function whenForgotten(forget: (threads: readonly string[]) => void): void {
  forgetters.add(forget);
}

/**
 * Threads that were deleted leave everything this window keeps of them: the
 * list, the conversation, the unread marks, the message box (its text, files
 * and the message put aside), the terminals, the browser pane, the pull
 * request, and what was asked of them. One on screen gives way to the start
 * of a new thread.
 */
export function forgetThreads(known: readonly string[]): void {
  if (known.length === 0) return;
  for (const thread of known) {
    following.delete(thread);
    inputs.delete(thread);
    sending.delete(thread);
  }
  recentTranscripts = dropRecent(recentTranscripts, known);
  const onScreen = state.selected !== null && known.includes(state.selected);
  const opened = state.opened.filter((thread) => !known.includes(thread));
  if (opened.length !== state.opened.length) remember(OPENED_KEY, opened);
  set({
    threads: without(state.threads, known),
    transcripts: without(state.transcripts, known),
    loaded: without(state.loaded, known),
    unread: without(state.unread, known),
    preparing: without(state.preparing, known),
    attached: without(state.attached, known),
    terminals: without(state.terminals, known),
    terminalsShown: without(state.terminalsShown, known),
    terminalsOpening: without(state.terminalsOpening, known),
    terminalInFront: without(state.terminalInFront, known),
    browsers: without(state.browsers, known),
    browserTab: without(state.browserTab, known),
    browserOpening: without(state.browserOpening, known),
    browserProblem: without(state.browserProblem, known),
    browserServers: without(state.browserServers, known),
    computers: without(state.computers, known),
    computerAlert:
      state.computerAlert !== null &&
      state.computerAlert.thread != null &&
      known.includes(state.computerAlert.thread)
        ? null
        : state.computerAlert,
    home: without(state.home, known),
    waitAsks: without(state.waitAsks, known),
    stepShown: without(state.stepShown, known),
    queueRefusals: without(state.queueRefusals, known),
    questionDrafts: without(state.questionDrafts, known),
    asides: without(state.asides, known),
    pasted: without(state.pasted, known),
    saving: without(state.saving, known),
    threadGit: without(state.threadGit, known),
    rewinding: without(state.rewinding, known),
    opened,
    focus: state.focus !== null && known.includes(state.focus.thread) ? null : state.focus,
    reviewAt: state.reviewAt !== null && known.includes(state.reviewAt.thread) ? null : state.reviewAt,
    clearing: state.clearing !== null && known.includes(state.clearing) ? null : state.clearing,
    pageAsk: state.pageAsk !== null && known.includes(state.pageAsk.thread) ? null : state.pageAsk,
    ...(onScreen ? { selected: null, reviewing: false, browsing: false, computerOpen: false } : {}),
  });
  if (onScreen) remember("octet.thread", "");
  for (const forget of forgetters) forget(known);
}

export async function openFolder(path: string): Promise<void> {
  api ??= await backend();
  run(api.openFolder(path));
}

/** Open a file or folder with the computer's default program. */
export async function openPath(path: string): Promise<void> {
  try {
    api ??= await backend();
    await api.openPath(path);
  } catch (err) {
    toast("error", isUnknownCommand(err) ? "Opening a file from here needs a newer version of Octet." : messageOf(err));
  }
}

export async function openLink(url: string): Promise<void> {
  api ??= await backend();
  run(api.openExternal(url));
}

/** The text on the clipboard, for the right-click menu's "Paste"; `null` when there is none, or it cannot be read. */
export async function clipboardText(): Promise<string | null> {
  try {
    api ??= await backend();
    return await api.clipboardText();
  } catch {
    return null;
  }
}

// ───────────────────────── finding, pinning and saving threads ─────────────────────────

/**
 * Whether a failure means the engine (or the program around the page) is
 * older than this page and does not know the request at all.
 */
export function isTooOld(err: unknown): boolean {
  const text = messageOf(err);
  // The engine's own words, and the program's when it cannot read the request.
  return /older than this window/i.test(text) || /unknown variant/i.test(text) || isUnknownCommand(err);
}

function needsNewer(what: string): string {
  return `${what} needs a newer version of Octet. It works once Octet has updated itself.`;
}

/** Where the words occur in the threads, newest thread first. Rejects with a sentence. */
export async function searchThreads(query: string, includeArchived: boolean): Promise<SearchHit[]> {
  let response: Response;
  try {
    response = await ask({ search: { query, include_archived: includeArchived } });
  } catch (err) {
    throw new Error(isTooOld(err) ? needsNewer("Searching") : messageOf(err));
  }
  if (!has(response, "search_hits") || !Array.isArray(response.search_hits)) throw new Error(needsNewer("Searching"));
  return response.search_hits;
}

/**
 * Search every computer the list's choice names: this one, each other one
 * that is on (its engine), and each that is off or closed (Connect's copy).
 * `heard` is told what has been found each time a computer answers, so a
 * slow one holds nobody up; resolves with all of it. A computer that could
 * not be asked is named in `failed`. Rejects with a sentence only when this
 * computer alone was asked, and it could not search.
 */
export async function searchEverywhere(
  query: string,
  includeArchived: boolean,
  heard: (found: Found) => void = () => undefined,
): Promise<Found> {
  const chosen = searchedBy(machineFilterNow(state), state.machines);
  const { others } = chosen;
  // (On a phone with none of the computers on, only what Connect kept is searched.)
  const here = chosen.here && nobodyHere(state) === null;
  if (here && others.length === 0) {
    const hits = (await searchThreads(query, includeArchived)).map((hit): FoundHit => ({ ...hit, machine: null }));
    const found = { hits, failed: [], waiting: 0 };
    heard(found);
    return found;
  }
  const parts: FoundHit[][] = [];
  const failed: string[] = [];
  const asked: { machine: MachineState | null; at: number }[] = [];
  if (here) asked.push({ machine: null, at: 0 });
  for (const machine of others) {
    if (lineUp(machine)) asked.push({ machine, at: asked.length });
    else failed.push(notSearched(machine));
  }
  let waiting = asked.length;
  const now = (): Found => ({ hits: mergeHits(parts), failed: [...failed], waiting });
  heard(now());
  await Promise.all(
    asked.map(async ({ machine }) => {
      try {
        const id = machine?.id ?? null;
        const hits =
          id === null
            ? await searchThreads(query, includeArchived)
            : await ask({ search: { query, include_archived: includeArchived } }, id).then((response) => {
                if (!has(response, "search_hits") || !Array.isArray(response.search_hits)) throw new Error(needsNewer("Searching"));
                return response.search_hits;
              });
        parts.push(hits.map((hit): FoundHit => ({ ...hit, machine: id })));
      } catch (err) {
        const name = machine?.name ?? hereName(state);
        failed.push(notSearched({ name, reach: "up", online: true, why: null }, isTooOld(err) ? needsNewer("Searching") : messageOf(err)));
      }
      waiting -= 1;
      heard(now());
    }),
  );
  return now();
}

/** Open the thread a search result is in and, when it is a message, point that message out. */
export function openHit(hit: Pick<SearchHit, "thread" | "seq"> & { machine?: string | null }): void {
  // One that is not listed (an archived thread of another computer) is asked for where it lives.
  const machine = hit.machine ?? null;
  if (machine !== null && machine in state.machines && !(hit.thread in state.home)) {
    set({ home: { ...state.home, [hit.thread]: machine } });
  }
  selectThread(hit.thread);
  set({ focus: typeof hit.seq === "number" ? { thread: hit.thread, seq: hit.seq } : null });
}

/** The conversation has shown (or could not find) the message it was asked to point out. */
export function clearFocus(): void {
  if (state.focus !== null) set({ focus: null });
}

/** Signal the active thread transcript to jump back to the user's last message. */
export function jumpToLastUserMessage(): void {
  if (state.view !== "chat" || state.selected === null) return;
  set({ jumpUserMessageTick: state.jumpUserMessageTick + 1 });
}

/** Keep a thread at the top of the list, or let it go again. */
export async function pinThread(thread: string, pinned: boolean): Promise<void> {
  try {
    await ask({ pin: { thread, pinned } });
    // The engine tells every window too; until it does, show what was asked for.
    const now = state.threads[thread];
    if (now !== undefined && (now.meta.pinned ?? false) !== pinned) {
      set({ threads: { ...state.threads, [thread]: { ...now, meta: { ...now.meta, pinned } } } });
    }
  } catch (err) {
    toast("error", isTooOld(err) ? needsNewer("Pinning a thread") : messageOf(err));
  }
}

/** Whether this engine (or the thread's engine) supports alert controls (`alert_controls`). */
export function canAlertControls(from: State, thread?: string | null): boolean {
  const machine = thread !== undefined && thread !== null ? (from.home[thread] ?? null) : null;
  return can(from, "alert_controls", machine);
}

/** Whether this engine supports extra automation options (`automation_extras`: once, reuse thread, effort). */
export function canAutomationExtras(from: State): boolean {
  return can(from, "automation_extras", null);
}

/** Mute or unmute alerts for a single thread. */
export async function setThreadMuted(thread: string, muted: boolean): Promise<void> {
  try {
    const response = await ask({ thread_mute: { thread, muted } });
    if (has(response, "thread")) {
      const updated = response.thread;
      set({ threads: { ...state.threads, [thread]: updated } });
      return;
    }
    const now = state.threads[thread];
    if (now !== undefined && (now.meta.muted ?? false) !== muted) {
      set({ threads: { ...state.threads, [thread]: { ...now, meta: { ...now.meta, muted } } } });
    }
  } catch (err) {
    toast("error", isTooOld(err) ? needsNewer("Muting alerts for a thread") : messageOf(err));
  }
}

/** Tell the local engine that the user is actively using Octet at this computer. */
export function notifyDesktopActive(): void {
  if (!atTheComputer() || !canAlertControls(state)) return;
  void ask({ desktop_active: {} }, null).catch(() => undefined);
}

/** Save a thread's conversation as a Markdown file the user chooses the place of (once at a time). */
export async function saveConversation(thread: string): Promise<void> {
  if (state.saving[thread] === true) return;
  set({ saving: { ...state.saving, [thread]: true } });
  try {
    await saveConversationNow(thread);
  } finally {
    set({ saving: without(state.saving, [thread]) });
  }
}

async function saveConversationNow(thread: string): Promise<void> {
  const title = state.threads[thread]?.meta.title ?? "";
  let text: string;
  try {
    const response = await ask({ export: { thread } });
    if (!has(response, "text")) throw new Error(needsNewer("Saving a conversation as a file"));
    text = response.text.text;
  } catch (err) {
    toast("error", isTooOld(err) ? needsNewer("Saving a conversation as a file") : messageOf(err));
    return;
  }
  try {
    api ??= await backend();
    const path = await api.saveTextFile(exportFileName(title), text);
    // `null`: the user closed the "Save as" window without saving.
    if (path !== null) toast("info", "Saved to", { path });
  } catch (err) {
    if (!isUnknownCommand(err)) {
      toast("error", messageOf(err));
      return;
    }
    // A program from before this cannot write the file: hand the text over another way.
    try {
      await navigator.clipboard.writeText(text);
      toast("info", "Saving a file needs a newer version of Octet, so the conversation was copied to the clipboard instead.");
    } catch {
      toast("error", needsNewer("Saving a conversation as a file"));
    }
  }
}

// ───────────────────────── a picture: saved, copied, opened ─────────────────────────

/** "Save image…": the picture's own name in the system's "Save as" window (on the development page, a download). */
export async function savePicture(thread: string | null, path: string, name: string): Promise<void> {
  const url = await loadImage(thread, path);
  const data = url === null ? null : dataOf(url);
  if (data === null) {
    toast("error", "Could not save image: it can no longer be read.");
    return;
  }
  try {
    api ??= await backend();
    const saved = await api.saveImage(saveName(name, data.type), data.base64);
    // `null`: the user closed the "Save as" window without saving.
    if (saved !== null) toast("info", "Saved to", { path: saved });
  } catch (err) {
    toast("error", `Could not save image: ${messageOf(err)}`);
  }
}

/**
 * "Copy image": the picture itself on the clipboard, so that it pastes into
 * another program as a picture. The program puts it there (on Windows); where
 * it does not, the page asks its web view.
 */
export async function copyPicture(thread: string | null, path: string): Promise<void> {
  const url = await loadImage(thread, path);
  if (url === null) {
    toast("error", "Could not copy image: it can no longer be read.");
    return;
  }
  const png = pngOf(url);
  try {
    api ??= await backend();
    try {
      await api.copyImage(await png);
      return;
    } catch (err) {
      // The program leaves it to the page (another system, or the development page).
      if (!isUnknownCommand(err) && !/left to the page/i.test(messageOf(err))) throw err;
    }
    if (!pageCopiesPictures()) throw new Error("this window cannot put a picture on the clipboard. Save it instead.");
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png.then(pngBlob) })]);
  } catch (err) {
    toast("error", `Could not copy image: ${messageOf(err)}`);
  }
}

/** Open a file that went with a message with this computer's program for it; with `reveal`, show it in its folder. */
export async function openAttached(thread: string | null, path: string, reveal: boolean): Promise<void> {
  try {
    api ??= await backend();
    await api.openAttached(thread, path, reveal);
  } catch (err) {
    toast("error", isUnknownCommand(err) ? "Opening a file from here needs a newer version of Octet." : messageOf(err));
  }
}

// ───────────────────────── usage history ─────────────────────────

/** What was used in the last `days` days. Rejects with a sentence. */
export async function loadUsage(days: number): Promise<UsageHistory> {
  let response: Response;
  try {
    response = await ask({ usage_history: { days } });
  } catch (err) {
    throw new Error(isTooOld(err) ? needsNewer("The usage history") : messageOf(err));
  }
  if (!has(response, "usage_history")) throw new Error(needsNewer("The usage history"));
  const history = response.usage_history;
  return {
    days: Array.isArray(history.days) ? history.days : [],
    totals: Array.isArray(history.totals) ? history.totals : [],
  };
}

// ───────────────────────── bringing in chats from other programs ─────────────────────────

/** The chats of Claude Code and Codex on this computer. Rejects with a sentence. */
export async function loadImportable(): Promise<ImportableChat[]> {
  let response: Response;
  try {
    response = await ask({ importable: { source: null } });
  } catch (err) {
    throw new Error(isTooOld(err) ? needsNewer("Bringing in chats") : messageOf(err));
  }
  if (!has(response, "importable") || !Array.isArray(response.importable)) {
    throw new Error(needsNewer("Bringing in chats"));
  }
  return response.importable;
}

/**
 * Copy a chat into a new thread and open it. Resolves with `null` when that
 * worked, else with the sentence saying why not.
 */
export async function importChat(chat: Pick<ImportableChat, "source" | "id" | "title">): Promise<string | null> {
  try {
    const response = await ask({ import: { source: chat.source, id: chat.id } });
    if (!has(response, "thread")) return needsNewer("Bringing in chats");
    const thread = response.thread;
    set({ threads: { ...state.threads, [thread.meta.id]: thread } });
    selectThread(thread.meta.id);
    toast("info", `Brought in ${thread.meta.title || chat.title}`);
    return null;
  } catch (err) {
    return isTooOld(err) ? needsNewer("Bringing in chats") : messageOf(err);
  }
}

// ───────────────────────── going back, and starting again from a point ─────────────────────────

/** Said over the engine's sentence when a thread could not go back. */
export const NOT_BACK = "Could not go back.";

/** Threads this window asked to go back, until the engine says what came of it. */
const goingBack = new Map<string, { seq: number; done: (went: boolean) => void }>();

/** Going back has an answer: the thread shows its whole conversation again (or what is left of it). */
function wentBack(thread: string): void {
  goingBack.delete(thread);
  if (thread in state.rewinding) set({ rewinding: without(state.rewinding, [thread]) });
}

/** The engine says how going back went as events: `rewound`, or an error (said in a notice too). */
function settleGoingBack(thread: string, events: readonly OctetEvent[]): void {
  const asked = goingBack.get(thread);
  if (asked === undefined) return;
  for (const { kind } of events) {
    const went = kind.type === "rewound" && kind.to_seq === asked.seq;
    if (went || kind.type === "error") {
      wentBack(thread);
      if (kind.type === "error") toast("error", kind.message, { title: NOT_BACK });
      asked.done(went);
      return;
    }
  }
}

/**
 * Take a thread back to just before the message stored at `seq`, with the
 * files when `files` is set. The window shows it at once (`rewinding`: the
 * messages from that point on are dimmed and cannot be clicked) and waits
 * for nothing; they go when the engine says the thread went back. Resolves
 * then (`true`), or when the engine said it could not (`false`: the
 * conversation is as it was, and a notice said why).
 */
export async function goBack(thread: string, seq: number, files: boolean): Promise<boolean> {
  goingBack.get(thread)?.done(false);
  const outcome = new Promise<boolean>((done) => goingBack.set(thread, { seq, done }));
  set({ rewinding: { ...state.rewinding, [thread]: seq } });
  try {
    await ask({ rewind: { thread, seq, files } });
  } catch (err) {
    // (Unless the answer came first, or this was asked again meanwhile.)
    if (goingBack.get(thread)?.seq === seq) {
      const asked = goingBack.get(thread)!;
      wentBack(thread);
      toast("error", messageOf(err), { title: NOT_BACK });
      asked.done(false);
    }
  }
  return outcome;
}

/**
 * Start a new thread from this one: with everything before the message
 * stored at `seq`, or everything so far. The new thread is opened.
 */
export async function forkThread(thread: string, seq: number | null): Promise<boolean> {
  // Making the copy takes the engine a moment (a second and more): said at once, from wherever it was asked.
  const making = toast("info", FORKING);
  try {
    const machine = state.home[thread];
    const response = await ask({ fork: { thread, seq } });
    if (!has(response, "thread")) throw new Error("The engine did not start the new thread.");
    const fork = response.thread;
    set({
      threads: { ...state.threads, [fork.meta.id]: fork },
      // The new thread is on the computer the one it came from is on.
      home: machine === undefined ? state.home : { ...state.home, [fork.meta.id]: machine },
    });
    selectThread(fork.meta.id);
    dismissToast(making);
    toast("info", "Started a new thread from this point.");
    return true;
  } catch (err) {
    dismissToast(making);
    toast("error", messageOf(err));
    return false;
  }
}

/** Said the moment a fork is asked for, until the new thread is there. */
export const FORKING = "Starting a new thread from this point…";

// ───────────────────────── reviewing what a thread changed ─────────────────────────

/** What the thread changed; with `step`, only in that step (by its message's `seq`). Rejects with the engine's sentence. */
export async function loadDiff(thread: string, step?: number): Promise<DiffView> {
  const response = await ask({ diff: step === undefined ? { thread } : { thread, from: step, to: step } });
  if (!has(response, "diff")) throw new Error("The engine did not say what changed.");
  return response.diff;
}

/** Whether the Changes pane offers the thread's steps one by one: its engine can say what changed in each. */
export function canSteps(from: State, thread: string): boolean {
  return canIn(from, thread, STEP_CHANGES);
}

/**
 * Show what one step of a thread changed in the Changes pane (`seq`: its
 * message), or the whole thread again (`null`). The step's changes are asked
 * for at once; asked again for the step that is shown, they are fetched anew.
 */
export async function chooseStep(thread: string, seq: number | null): Promise<void> {
  const { [thread]: _before, ...others } = state.stepShown;
  if (seq === null) {
    if (thread in state.stepShown) set({ stepShown: others });
    return;
  }
  const before = state.stepShown[thread];
  // The same step again keeps what it showed while the new answer is on its way.
  const kept = before?.seq === seq ? before : { seq, diff: null, error: null };
  set({ stepShown: { ...state.stepShown, [thread]: kept } });
  const mine = kept;
  try {
    const diff = await loadDiff(thread, seq);
    if (state.stepShown[thread] === mine) set({ stepShown: { ...state.stepShown, [thread]: { seq, diff, error: null } } });
  } catch (err) {
    if (state.stepShown[thread] === mine) set({ stepShown: { ...state.stepShown, [thread]: { seq, diff: null, error: messageOf(err) } } });
  }
}

export type ReviewAction =
  | { commit: { thread: string; message: string } }
  | { push: { thread: string } }
  | { pull_request: { thread: string; title: string } }
  | { merge: { thread: string } };

/** Commit, push, open a pull request or merge. Tells the user what came of it. */
export async function review(action: ReviewAction): Promise<boolean> {
  const answer = await reviewAnswer(action);
  toast(answer.ok ? "info" : "error", answer.text);
  return answer.ok;
}

/**
 * Commit, push, open a pull request or merge, and say what came of it: the
 * engine's sentence, or its refusal (said by the caller). `machine`: the
 * thread's computer, when the caller knows it.
 */
export async function reviewAnswer(action: ReviewAction, machine?: string | null): Promise<{ ok: boolean; text: string }> {
  try {
    const response = await ask(action, machine);
    // What a commit, a push or a new pull request changed of the branch's pull request.
    const moved =
      "commit" in action ? action.commit.thread : "push" in action ? action.push.thread : "pull_request" in action ? action.pull_request.thread : null;
    if (moved !== null) void askPullRequestsAbout(moved);
    return { ok: true, text: has(response, "done") ? response.done.text : "Done." };
  } catch (err) {
    return { ok: false, text: messageOf(err) };
  }
}

/**
 * A suggestion for a commit message or a pull request's title, written by a
 * small model of the thread's account from what it changed (capability
 * `written_texts`). `null` when there is none this time, for whatever reason:
 * the person then writes it, as before.
 */
export async function propose(thread: string, what: Proposal): Promise<{ title: string; body: string } | null> {
  try {
    const response = await ask({ propose: { thread, what } });
    if (!has(response, "proposed") || response.proposed.title.trim() === "") return null;
    return { title: response.proposed.title, body: response.proposed.body ?? "" };
  } catch {
    return null;
  }
}

/**
 * Ask the engine (or stand-in computer on a phone) to tidy dictated grammar,
 * punctuation and technical terms with a small model (`voice_cleanup`).
 * Always falls back to the original `text` on any error or unsupported engine.
 */
export async function cleanupDictation(
  text: string,
  thread: string | null,
  words: readonly string[],
): Promise<string> {
  const targetMachine = thread !== null ? (state.home[thread] ?? null) : null;
  const targetSupports = can(state, "voice_cleanup", targetMachine);
  if (!targetSupports && !(targetMachine !== null && can(state, "voice_cleanup", null))) {
    return text;
  }
  try {
    const req: Request = {
      dictation_cleanup: {
        text,
        ...(targetSupports && thread !== null ? { thread } : {}),
        ...(words.length > 0 ? { words: [...words] } : {}),
      },
    };
    const response = await ask(req, targetSupports ? targetMachine : null);
    if (has(response, "text")) {
      const cleaned = response.text.text.trim();
      if (cleaned !== "") return cleaned;
    }
    return text;
  } catch {
    return text;
  }
}

/** Whether a Suggest button is offered for this thread: its computer's engine writes suggestions, and the switch is on. */
export function suggests(from: State, thread: string): boolean {
  return can(from, WRITTEN_TEXTS, from.home[thread] ?? null) && writtenOn(from.settings);
}

export function chooseDiffLayout(layout: DiffLayout): void {
  remember("octet.diffLayout", layout);
  set({ diffLayout: layout });
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ diff_layout: layout });
}

// ───────────────────────── settings ─────────────────────────

const SYNCED_APP_SETTINGS = "synced_app_settings";
const SETTINGS_MIGRATED_KEY = "octet.settingsMigrated.v1";

setShortcutsChangeHook((next) => {
  if (can(state, SYNCED_APP_SETTINGS)) changeSettings({ shortcuts: { ...next } });
});

function syncWindowSettings(settings: Settings, capabilities: readonly string[] | null, mayMigrate: boolean): void {
  if (capabilities === null || !capabilities.includes(SYNCED_APP_SETTINGS)) return;
  let effective = settings;
  if (mayMigrate && remembered(SETTINGS_MIGRATED_KEY) !== "1" && !onPhone() && state.connect?.rights !== "look") {
    const migrate: Partial<Settings> = {};
    if (settings.finish_sound !== false && remembered(FINISH_SOUND_KEY) === "off") migrate.finish_sound = false;
    if (settings.enter_steers !== true && remembered(ENTER_STEERS_KEY) === "1") migrate.enter_steers = true;
    const localShortcuts = getShortcutOverrides();
    if (Object.keys(settings.shortcuts ?? {}).length === 0 && Object.keys(localShortcuts).length > 0) {
      migrate.shortcuts = { ...localShortcuts };
    }
    if ((settings.diff_layout ?? "inline") === "inline" && remembered("octet.diffLayout") === "split") {
      migrate.diff_layout = "split";
    }
    if ((settings.list_arrange ?? "latest") === "latest" && arrangeKept() === "project") {
      migrate.list_arrange = "project";
    }
    if (settings.show_archived !== true && remembered("octet.showArchived") === "1") migrate.show_archived = true;
    if (settings.search_archived !== true && remembered("octet.searchArchived") === "1") migrate.search_archived = true;
    if ((settings.voice_languages?.length ?? 0) === 0 && remembered(LANGUAGES_KEY) !== null) {
      const localLangs = languagesFrom(remembered(LANGUAGES_KEY), []);
      if (localLangs.length > 0) migrate.voice_languages = localLangs;
    }
    remember(SETTINGS_MIGRATED_KEY, "1");
    if (Object.keys(migrate).length > 0) {
      effective = { ...settings, ...migrate };
      changeSettings(migrate);
    }
  }
  const finishSound = effective.finish_sound !== false;
  if (finishSoundEnabled() !== finishSound) setFinishSoundEnabled(finishSound);
  const arrange: Arrange = effective.list_arrange === "project" ? "project" : "latest";
  if (listArrange.get() !== arrange) keepArrange(arrange);
  applySyncedShortcuts(effective.shortcuts);

  const patch: Partial<State> = {};
  const enterSteers = effective.enter_steers === true;
  remember(ENTER_STEERS_KEY, enterSteers ? "1" : "");
  if (state.enterSteers !== enterSteers) patch.enterSteers = enterSteers;

  const diffLayout: DiffLayout = effective.diff_layout === "split" ? "split" : "inline";
  remember("octet.diffLayout", diffLayout);
  if (state.diffLayout !== diffLayout) patch.diffLayout = diffLayout;

  const showArchived = effective.show_archived === true;
  remember("octet.showArchived", showArchived ? "1" : "");
  if (state.showArchived !== showArchived) patch.showArchived = showArchived;

  const searchArchived = effective.search_archived === true;
  remember("octet.searchArchived", searchArchived ? "1" : "");
  if (state.searchArchived !== searchArchived) patch.searchArchived = searchArchived;

  if (Array.isArray(effective.voice_languages) && effective.voice_languages.length > 0) {
    const langs = effective.voice_languages;
    remember(LANGUAGES_KEY, langs);
    if (langs.length !== state.voice.spoken.length || langs.some((code, i) => code !== state.voice.spoken[i])) {
      patch.voice = { ...state.voice, spoken: langs };
    }
  }
  if (Object.keys(patch).length > 0) set(patch);
}

export function changeSettings(patch: Partial<Settings>): void {
  if (state.settings === null) return;
  const settings = { ...state.settings, ...patch };
  set({ settings });
  run(ask({ set_settings: { settings } }));
}

/**
 * Keep one of the user's own tool servers on this computer only (`local`),
 * or let it be the same on all their computers again. Only that server's
 * entry changes.
 */
export function setToolServerLocal(name: string, local: boolean): void {
  changeSettings({ local_mcp_servers: localServersWith(state.settings?.local_mcp_servers, name, local) });
}

/**
 * Push a locally overridden setting's current value on this computer into the
 * shared Connect set and remove its local override in one atomic `SetSettings`
 * request so the engine saves both before notifying Connect (`SharedChanged`).
 */
export async function pushLocalOverrideToShared(name: string): Promise<boolean> {
  if (state.settings === null) return false;
  if (state.connect?.rights === "look") return false;
  const before = state.settings;
  const settings: Settings = { ...before, ...pushOverridePatch(before, name) };
  set({ settings });
  try {
    const response = await ask({ set_settings: { settings } });
    if (has(response, "settings")) set({ settings: response.settings });
    const label = SHARED_SETTINGS.find((entry) => entry.name === name)?.label ?? name;
    toast("info", `Pushed ${label} to all computers.`);
    return true;
  } catch (err) {
    set({ settings: before });
    toast("error", messageOf(err), { title: "Setting was not pushed" });
    return false;
  }
}

/**
 * Clear every local setting override on this computer so all settings follow
 * the shared Connect set again.
 */
export async function resetAllLocalOverrides(): Promise<boolean> {
  if (state.settings === null) return false;
  if (!atTheComputer() && state.connect?.rights === "look") return false;
  const before = state.settings;
  if ((before.local_setting_overrides ?? []).length === 0) return true;
  const settings: Settings = { ...before, local_setting_overrides: [] };
  set({ settings });
  try {
    const response = await ask({ set_settings: { settings } });
    if (has(response, "settings")) set({ settings: response.settings });
    toast("info", "All settings now follow your shared Connect settings.");
    return true;
  } catch (err) {
    set({ settings: before });
    toast("error", messageOf(err), { title: "Settings were not reset" });
    return false;
  }
}

/**
 * Whether the engine that is running can do this (`terminals`, `sign_in`,
 * `stay_on`, …). `machine`: another computer's engine; left out or `null`,
 * this computer's.
 */
export function can(from: State, capability: string, machine?: string | null): boolean {
  if (machine !== undefined && machine !== null) return from.machines[machine]?.capabilities.includes(capability) === true;
  return from.capabilities !== null && from.capabilities.includes(capability);
}

// ───────────────────────── the AI programs' versions ─────────────────────────

/** When this page opened: the notice of a new version comes only soon after. */
const pageOpenedAt = Date.now();
/** How long after the window opens a new version is still told by a notice (the engine may take a moment to look). */
const NOTICE_WITHIN_MS = 3 * 60 * 1000;
/** Whether this window has shown its one notice. */
let noticedNow = false;

/** Whether this window shows the programs' versions: at the computer itself, with an engine that knows them. */
function showsVersions(): boolean {
  return !onPhone() && can(state, PROVIDER_UPDATES);
}

/** Whether this window asks for the programs at all: for their versions, or (also on a phone) for the ones not installed. */
function asksPrograms(): boolean {
  return showsVersions() || (onPhone() && can(state, PROVIDER_INSTALL));
}

/**
 * Ask this computer's engine for its programs' versions. `fresh`: Settings →
 * Accounts was opened, and the engine may look again sooner. What it reads
 * or finds afterwards comes as notifications.
 */
export async function loadProviderVersions(fresh: boolean): Promise<void> {
  if (!asksPrograms()) return;
  try {
    const response = await ask({ provider_versions: fresh ? { fresh: true } : {} }, null);
    if (!has(response, "provider_versions")) return;
    let versions = state.providerVersions;
    for (const version of response.provider_versions.found ?? []) versions = { ...versions, [version.provider]: version };
    set({ providerVersions: versions });
    noticeUpdateIfDue();
  } catch {
    // Nothing is said: the versions are a nicety, asked again when Accounts opens.
  }
}

/**
 * The one quiet notice when the window opens and a new version of a program
 * is known: once per version, ever (remembered by this window's browser), and
 * only while the switch is on.
 */
function noticeUpdateIfDue(): void {
  if (noticedNow || !showsVersions() || Date.now() - pageOpenedAt > NOTICE_WITHIN_MS) return;
  const order = (state.info?.providers ?? []).map((provider) => provider.id);
  const due = noticeDue(inOrder(state.providerVersions, order), rememberedList(NOTICED_KEY), state.settings);
  if (due === null) return;
  noticedNow = true;
  remember(NOTICED_KEY, [...rememberedList(NOTICED_KEY), noticeKey(due)].slice(-50));
  const name =
    state.info?.providers.find((provider) => provider.id === due.provider)?.name ??
    state.catalog.find((entry) => entry.provider === due.provider)?.name ??
    due.provider;
  const { title, text } = noticeText(name, due);
  toast("info", text, { title, provider: due.provider });
}

/** The notice's "Update": Settings → Accounts, at that program. */
export function showProviderUpdate(provider: string): void {
  openSettings("accounts");
  set({ accountsAt: { provider, n: (state.accountsAt?.n ?? 0) + 1 } });
}

/**
 * Whether this window updates a computer's programs: at the computer itself
 * (`null`), as before; another computer of Connect when its engine installs
 * programs too (`provider_install`, whose engines take `provider_update` from
 * a device that may act) and this device may act there.
 */
export function updatesOn(from: State, machine: string | null): boolean {
  if (machine === null) return !onPhone() && can(from, PROVIDER_UPDATES);
  return installsOn(from, machine) && can(from, PROVIDER_UPDATES, machine);
}

/**
 * Update a program the way it is installed on a computer (`machine`: another
 * of Connect; `null`: this one); what it prints comes as notifications.
 */
export async function updateProvider(provider: string, machine: string | null = null): Promise<void> {
  if (!updatesOn(state, machine)) return;
  setRun(machine, provider, UPDATE_STARTED);
  try {
    await ask({ provider_update: { provider } }, machine);
  } catch (err) {
    // Refused (the program is in use, or Octet knows no way): said in the panel.
    setRun(machine, provider, { ...(runOn(state, machine, provider) ?? UPDATE_STARTED), end: { ok: false, text: messageOf(err) } });
  }
}

/** Close an update's panel once it has ended. */
export function closeProviderUpdate(provider: string): void {
  const run = state.providerUpdates[provider];
  if (run === undefined || run.end === null) return;
  set({ providerUpdates: without(state.providerUpdates, [provider]) });
}

// ───────────────────────── installing a program ─────────────────────────

/** Another computer's programs, as far as this window has asked (`programsThere`). */
export interface ProgramsThere {
  versions: Readonly<Record<string, ProviderVersion>>;
  runs: Readonly<Record<string, UpdateRun>>;
}

const NOTHING_THERE: ProgramsThere = { versions: {}, runs: {} };

/** A program's version on a computer: the one the page shows first (`null`; on a phone the stand-in) or another of Connect. */
export function programOn(from: State, machine: string | null, provider: string): ProviderVersion | undefined {
  return machine === null ? from.providerVersions[provider] : from.programsThere[machine]?.versions[provider];
}

/** The install (or update) this window started of a program on a computer, while its panel is shown. */
export function runOn(from: State, machine: string | null, provider: string): UpdateRun | undefined {
  return machine === null ? from.providerUpdates[provider] : from.programsThere[machine]?.runs[provider];
}

/**
 * Whether a computer's engine can install programs (`null`: the one the page
 * shows first), for this device: one that may only look installs nothing on
 * another computer (nor, on a phone, on the one that stands in).
 */
export function installsOn(from: State, machine: string | null): boolean {
  if (from.connect?.rights === "look" && (machine !== null || onPhone())) return false;
  return can(from, PROVIDER_INSTALL, machine);
}

/** Ask another computer of Connect for its programs; what changes comes as notifications. */
export async function loadProgramsThere(machine: string, fresh = false): Promise<void> {
  if (state.connect?.rights !== "everything") return;
  if (!can(state, PROVIDER_INSTALL, machine) && !can(state, PROVIDER_UPDATES, machine)) return;
  try {
    const response = await ask({ provider_versions: fresh ? { fresh: true } : {} }, machine);
    if (!has(response, "provider_versions")) return;
    const before = state.programsThere[machine] ?? NOTHING_THERE;
    let versions = before.versions;
    for (const version of response.provider_versions.found ?? []) versions = { ...versions, [version.provider]: version };
    set({ programsThere: { ...state.programsThere, [machine]: { ...before, versions } } });
  } catch {
    // Nothing is said: asked again when Connect or Updates opens.
  }
}

/**
 * Refresh AI program versions on this computer (when at the computer) and on
 * every reachable Connect computer in parallel.
 */
export async function checkAllFleetProviders(fresh = true): Promise<void> {
  const tasks: Promise<void>[] = [];
  if (!onPhone() && can(state, PROVIDER_UPDATES)) {
    tasks.push(loadProviderVersions(fresh));
  }
  if (state.connect?.rights === "everything") {
    for (const machine of state.connect.machines) {
      if (machine.here) continue;
      if (!machineAnswering(machine, state.machines[machine.id])) continue;
      if (can(state, PROVIDER_UPDATES, machine.id) || can(state, PROVIDER_INSTALL, machine.id)) {
        tasks.push(loadProgramsThere(machine.id, fresh));
      }
    }
  }
  await Promise.all(tasks);
}

/**
 * Start AI program updates across every eligible target in the fleet, skipping
 * programs that became busy or in use by a working thread. Each program's live
 * progress streams into its own `UpdateRun`.
 */
export async function updateAllFleetProviders(
  targets: readonly Pick<FleetUpdateTarget, "machineId" | "provider">[],
): Promise<void> {
  const eligible = targets.filter((target) => {
    if (!updatesOn(state, target.machineId)) return false;
    const version = programOn(state, target.machineId, target.provider);
    if (!updatable(version)) return false;
    if ((version?.in_use ?? "").trim() !== "") return false;
    if (version?.busy === true) return false;
    const run = runOn(state, target.machineId, target.provider);
    if (run !== undefined && run.end === null) return false;
    return true;
  });
  await Promise.all(eligible.map((target) => updateProvider(target.provider, target.machineId)));
}

function setRun(machine: string | null, provider: string, run: UpdateRun | null): void {
  if (machine === null) {
    set({ providerUpdates: run === null ? without(state.providerUpdates, [provider]) : { ...state.providerUpdates, [provider]: run } });
    return;
  }
  const there = state.programsThere[machine] ?? NOTHING_THERE;
  const runs = run === null ? without(there.runs, [provider]) : { ...there.runs, [provider]: run };
  set({ programsThere: { ...state.programsThere, [machine]: { ...there, runs } } });
}

/**
 * Install a program that is not installed, after the person said yes to the
 * question (`machine`: another computer of Connect; `null`: the one the page
 * shows first). The engine answers once it has fetched and checked the
 * maker's installer and started it (up to a minute); meanwhile the row says
 * it is under way. Its lines and its end come as notifications. Resolves with
 * `null` when it runs, else with the refusal's one sentence (nothing of it is
 * left in the row: the question says it).
 */
export async function installProvider(provider: string, machine: string | null = null): Promise<string | null> {
  if (!installsOn(state, machine)) return `Octet cannot install programs on ${computerName(state, machine) ?? "this computer"}.`;
  // One already under way here keeps its panel (the engine will say this one is refused).
  const before = runOn(state, machine, provider);
  const ours = before === undefined || before.end !== null;
  if (ours) setRun(machine, provider, INSTALL_STARTED);
  try {
    await ask({ provider_install: { provider } }, machine);
    return null;
  } catch (err) {
    const run = runOn(state, machine, provider);
    // (Nothing ran: no lines, no end. Should the engine have told some anyway, they stay.)
    if (ours && run !== undefined && run.lines.length === 0 && run.end === null) setRun(machine, provider, null);
    return messageOf(err);
  }
}

/** The name the questions give a computer: `null` for "this computer" (the one the person is at), else its name. */
export function computerName(from: State, machine: string | null): string | null {
  if (machine === null) return atTheComputer() ? null : hereName(from);
  return from.machines[machine]?.name ?? null;
}

/** Put the install question on screen (Install, Try again, or a sign-in for a program that is missing). */
export function askInstall(provider: string, machine: string | null = null, signIn = false): void {
  set({ installAsk: { provider, machine, signIn } });
}

/** Take the install question off the screen. */
export function closeInstallAsk(): void {
  set({ installAsk: null });
}

/** Stop an install that runs; its end comes as the notification that it ended. */
export async function stopProviderInstall(provider: string, machine: string | null = null): Promise<void> {
  try {
    await ask({ provider_install_cancel: { provider } }, machine);
  } catch (err) {
    toast("error", messageOf(err), { title: "The install was not stopped" });
  }
}

/** Close an install's (or update's) panel once it has ended. */
export function closeProviderRun(provider: string, machine: string | null = null): void {
  const run = runOn(state, machine, provider);
  if (run === undefined || run.end === null) return;
  setRun(machine, provider, null);
}

/** The picker's "Install…": Settings → Accounts at that program, marked as a result of the search is. */
export function showProviderInstall(provider: string): void {
  revealSetting("accounts", thingTarget("program", provider));
}

// ───────────────────────── branches and pull requests ─────────────────────────

/** When every listed thread was last asked about (see `askPullRequestsIfDue`). */
let askedAllAt = 0;

/**
 * Whether a computer's engine is asked about its threads' branches and pull
 * requests (`null`: this one): it can tell, and it is reached itself
 * (Connect's copy of a computer that is off has none of this).
 */
function tellsPullRequests(machine: string | null): boolean {
  if (machine === null) return can(state, PULL_REQUESTS);
  const there = state.machines[machine];
  return there !== undefined && lineUp(there) && !readsCopy(there) && can(state, PULL_REQUESTS, machine);
}

/**
 * Ask one computer's engine about some of its threads, in lots; what it says
 * is kept. `fresh`: it looks again for what it found more than half a minute ago.
 */
async function askPullRequests(machine: string | null, threads: readonly string[], fresh: boolean): Promise<void> {
  if (threads.length === 0 || !tellsPullRequests(machine)) return;
  await Promise.all(
    lots(threads).map(async (lot) => {
      try {
        const response = await ask({ pull_requests: { threads: lot, ...(fresh ? { fresh: true } : {}) } }, machine);
        if (!has(response, "pull_requests")) return;
        // (Only of threads that are still that computer's.)
        const found = (response.pull_requests.found ?? []).filter((entry) => (state.home[entry.thread] ?? null) === machine);
        set({ threadGit: withThreadGit(state.threadGit, found) });
      } catch {
        // Not known this time: the marks stay as they were.
      }
    }),
  );
}

/** One thread's branch and pull request, looked for afresh (opened, or after a commit, push or pull request). */
function askPullRequestsAbout(thread: string): Promise<void> {
  return askPullRequests(state.home[thread] ?? null, [thread], true);
}

/** Every listed thread of every computer, when the last time is long enough ago and the window can be seen. */
function askPullRequestsIfDue(): void {
  const now = Date.now();
  if (!askAgainNow(askedAllAt, now, document.hidden)) return;
  askedAllAt = now;
  void askPullRequests(null, threadsOn(state.threads, state.home, null), false);
  for (const machine of Object.keys(state.machines)) {
    void askPullRequests(machine, threadsOn(state.threads, state.home, machine), false);
  }
}

/** What is known of a thread's branch and pull request (`undefined`: nothing). */
export function threadGitOf(from: State, thread: string): ThreadGit | undefined {
  return from.threadGit[thread];
}

/** Whether the engine for `thread` (or this computer) supports PR checks & review comments (`pr_extras`). */
export function canPrExtras(from: State, thread?: string | null): boolean {
  const machine = thread !== undefined && thread !== null ? (from.home[thread] ?? null) : null;
  if (machine === null) return can(from, "pr_extras");
  const there = from.machines[machine];
  return there !== undefined && lineUp(there) && !readsCopy(there) && can(from, "pr_extras", machine);
}

/** Fetch checks and review comments for `thread`'s pull request. */
export async function loadPullRequestDetails(thread: string): Promise<PullRequestDetails> {
  const machine = state.home[thread] ?? null;
  const response = await ask({ pull_request_details: { thread } }, machine);
  if (!has(response, "pull_request_details")) {
    throw new Error("The engine returned an unexpected answer for pull request details.");
  }
  return response.pull_request_details;
}

/** Re-run failed GitHub Actions workflow runs for `thread`'s pull request. */
export async function rerunFailedChecks(thread: string, runIds: readonly string[]): Promise<number> {
  const machine = state.home[thread] ?? null;
  const response = await ask({ pull_request_rerun_failed: { thread, run_ids: [...runIds] } }, machine);
  if (!has(response, "pull_request_rerun")) {
    throw new Error("The engine returned an unexpected answer when re-running checks.");
  }
  return response.pull_request_rerun.count ?? 0;
}

/** Whether the engine for `thread` supports fetching bounded failing PR check logs (`pr_check_logs`). */
export function canPrCheckLogs(from: State, thread: string): boolean {
  return can(from, "pr_check_logs", from.home[thread] ?? null);
}

/** Fetch bounded failing CI check log output for GitHub Actions workflow `runId`. */
export async function loadPrCheckLog(
  thread: string,
  runId: number,
): Promise<{ log: string; truncated: boolean }> {
  const machine = state.home[thread] ?? null;
  const response = await ask({ pr_check_log: { thread, run_id: runId } }, machine);
  if (!has(response, "pr_check_log")) {
    throw new Error("The engine returned an unexpected answer for the check log.");
  }
  return {
    log: response.pr_check_log.log ?? "",
    truncated: response.pr_check_log.truncated === true,
  };
}

type SignInEnd = { id: string; account?: Account | null; error?: string | null; note?: string | null };
/** Sign-ins that ended before this window knew their id (the engine's answer was still on its way). */
const endedEarly = new Map<string, SignInEnd>();

function signInEnded(end: SignInEnd): void {
  const flow = state.signIn;
  if (flow === null) return;
  if (flow.step === null) {
    endedEarly.set(end.id, end);
    return;
  }
  if (flow.step.id !== end.id) return;
  const machine = flow.machine ?? null;
  if (end.account) {
    // The list of what that computer lacks is told again by its engine; until it is, the entry goes here.
    // (After the batch of notices this came in is taken in: that sets the computers as it found them.)
    const account = flow.account;
    if (account != null) queueMicrotask(() => dropElsewhere(machine, account, flow.provider));
    const note = (end.note ?? "").trim();
    // Not as asked (signed in as somebody else): the dialog stays to say how it was added.
    if (note !== "") {
      set({ signIn: { ...flow, sending: false, note } });
      return;
    }
    set({ signIn: null });
    toast(
      "info",
      flow.again !== null
        ? signedInAgain(flow.name, end.account.label, flow.where ?? null)
        : signedInNow(flow.name, end.account.label, flow.where ?? null),
    );
  } else {
    set({ signIn: { ...flow, sending: false, problem: end.error ?? `The sign-in to ${flow.name} did not go through.` } });
  }
}

/** An entry of a computer's "not signed in here" list is signed in now: it goes. */
function dropElsewhere(machine: string | null, account: string, provider: string): void {
  const gone = (list: readonly AccountElsewhere[] | null) =>
    list === null ? null : list.filter((entry) => !(entry.account === account && entry.provider === provider));
  if (machine === null) set({ elsewhere: gone(state.elsewhere) });
  else if (machine in state.machines) changeMachine(machine, { elsewhere: gone(state.machines[machine]!.elsewhere) });
}

/**
 * Whether the program a sign-in is for is missing on that computer, as its
 * engine says (`provider_install`); if so, the install question (or the
 * maker's page) is shown in the sign-in's place. Another computer's list is
 * asked for first when this window has not asked yet. Nothing known: `false`.
 */
async function missingThere(provider: string, machine: string | null): Promise<boolean> {
  if (machine !== null && state.programsThere[machine] === undefined) await loadProgramsThere(machine);
  if (missingForSignIn(programOn(state, machine, provider)) === null) return false;
  if (state.signIn !== null) cancelSignIn();
  askInstall(provider, machine, true);
  return true;
}

/** Where a sign-in is asked to start: this computer, or another computer of the Connect. */
export interface SignInWhere {
  /** The other computer to sign in (its id); left out or `null`: this one. */
  machine?: string | null;
  /** The id the subscription has on another computer (`AccountElsewhere.account`), for it to have here too. */
  account?: string | null;
  /** The account of that computer to sign in again in its own folder; nothing is added. */
  again?: string | null;
}

/**
 * Sign in to a subscription. Where the provider's sign-in can be followed
 * (and the engine can do it) a dialog in the app shows where to go; else the
 * provider's program talks in a small window of its own. `device`: the
 * person wants to sign in on another device, so nothing is opened here.
 *
 * `where.machine`: another computer is signed in instead. Its own copy of
 * the provider's program runs there and keeps the sign-in; the provider's
 * page opens on this device, and a code it shows is typed here and handed
 * on. Nothing of this computer's sign-ins goes there.
 */
export async function signIn(provider: string, device = false, where: SignInWhere = {}): Promise<void> {
  const machine = where.machine ?? null;
  const there = machine === null ? undefined : state.machines[machine];
  if (machine !== null && there === undefined) return;
  // A program that is not installed there cannot sign in: installing it is offered instead (or its maker's page).
  if (await missingThere(provider, machine)) return;
  const info = state.info?.providers.find((entry) => entry.id === provider);
  // On a phone, the machine that stands in is signed in the way another computer is: its page opens here.
  const standIn = there === undefined ? standInOf(state) : null;
  if (there === undefined && onPhone()) {
    const nobody = nobodyHere(state);
    if (standIn === null || nobody !== null) {
      toast("info", nobody ?? NONE_ON);
      return;
    }
    if (info === undefined || info.guided_sign_in !== true || !can(state, "sign_in")) {
      toast("info", signInNeedsNewer(standIn.name));
      return;
    }
  } else if (there !== undefined) {
    // Another computer is never signed in through a window of this one.
    if (info === undefined || info.guided_sign_in !== true || !can(state, "sign_in", machine)) {
      toast("info", signInNeedsNewer(there.name));
      return;
    }
  } else if (info === undefined || !signsInHere(info, state.capabilities)) {
    // The provider's own sign-in screen, inside the dialog; an engine from before that has only the window of its own.
    if (info !== undefined && showsSignInScreen(state.capabilities)) return signInScreen(provider);
    return signInInTerminal(provider);
  }
  // One at a time: a dialog that is open makes way.
  dropSignIn();
  const again = (where.again ?? null) !== null && can(state, "sign_in_again", machine) ? where.again! : null;
  const account = again !== null ? null : (where.account ?? null);
  const flow: SignInFlow = {
    provider,
    name: info.name,
    // The person is never at the other computer: its page is opened here.
    device: there !== undefined || standIn !== null ? true : device,
    step: null,
    said: null,
    sending: false,
    problem: null,
    machine,
    where: there?.name ?? standIn?.name ?? null,
    account,
    again,
    note: null,
  };
  endedEarly.clear();
  set({ signIn: flow });
  // At this computer a sign-in may go without a code (Antigravity in the
  // browser it opens itself); it turns into the code way when it cannot.
  const codeFree = machine === null && standIn === null && !flow.device;
  try {
    const response = await ask(
      {
        sign_in_start: {
          provider,
          label: null,
          device: flow.device,
          ...(again !== null ? { again } : account !== null ? { account } : {}),
          ...(codeFree ? { code_free: true } : {}),
        },
      },
      machine,
    );
    if (!has(response, "sign_in")) throw new Error(`Octet could not start the sign-in to ${info.name}.`);
    const step = response.sign_in;
    if (state.signIn !== flow) {
      // The dialog was closed (or another sign-in started) meanwhile.
      run(ask({ sign_in_cancel: { id: step.id } }, machine));
      return;
    }
    set({ signIn: { ...flow, step } });
    const ended = endedEarly.get(step.id);
    if (ended !== undefined) signInEnded(ended);
  } catch (err) {
    if (state.signIn === flow) set({ signIn: { ...flow, problem: messageOf(err) } });
  }
}

/** Pass on the code the provider's page showed. */
export async function sendSignInCode(code: string): Promise<void> {
  const flow = state.signIn;
  if (flow === null || flow.step === null || code.trim() === "") return;
  const id = flow.step.id;
  set({ signIn: { ...flow, said: null, sending: true } });
  try {
    // To the computer that is being signed in: its program waits for the code.
    await ask({ sign_in_code: { id, code: code.trim() } }, flow.machine ?? null);
  } catch (err) {
    const now = state.signIn;
    if (now?.step?.id === id) set({ signIn: { ...now, sending: false, problem: messageOf(err) } });
  }
}

/** Tell the engine to give the sign-in on screen up, if one is still going. */
function dropSignIn(): void {
  const flow = state.signIn;
  const screen = flow?.screen ?? null;
  if (screen !== null) {
    // Closing the dialog ends the provider's program (the engine kills it and all it started).
    // (It may have ended meanwhile: nobody needs to hear that.)
    if (screen.terminal !== null && screen.ended === null) ask({ terminal_close: { id: screen.terminal } }).catch(() => undefined);
    return;
  }
  if (flow?.step != null && flow.problem === null && (flow.note ?? null) === null) {
    // Nobody is waiting for the answer.
    ask({ sign_in_cancel: { id: flow.step.id } }, flow.machine ?? null).catch(() => undefined);
  }
}

/**
 * The line to another computer went down: a sign-in or a clone under way
 * there is not heard of any more. That is said, rather than waited for.
 */
function lineLost(machine: string, name: string): void {
  const flow = state.signIn;
  if (flow !== null && (flow.machine ?? null) === machine && flow.problem === null && (flow.note ?? null) === null) {
    set({ signIn: { ...flow, sending: false, problem: signInLineLost(name) } });
  }
  const clone = state.clone;
  if (clone !== null && clone.machine === machine && clone.done === null && clone.problem === null) {
    if (clone.send != null) {
      abandonSend(`The connection to ${name} was lost.`);
    }
    set({
      clone: {
        ...clone,
        stopping: false,
        problem: `The connection to ${name} was lost while it fetched the project. Once it is back, look in its projects folder: the project may be there.`,
      },
    });
  }
}

/** Close the sign-in dialog; a sign-in that is still going is given up. */
export function cancelSignIn(): void {
  dropSignIn();
  set({ signIn: null });
}

/** Sign-in screens that ended before this window knew their terminal (the engine's answer was still on its way). */
const screensEnded = new Map<string, number | null>();
/** How long "Signed in." stays before the dialog closes by itself. */
export const SIGNED_IN_SHOWN_MS = 1500;

/**
 * The provider's own sign-in screen (`octet account add <provider>
 * --terminal`, run by this computer's engine) in a terminal inside the
 * dialog. The engine starts the program; this only shows what it prints and
 * passes on what is typed, and keeps neither.
 */
export async function signInScreen(provider: string): Promise<void> {
  const info = state.info?.providers.find((entry) => entry.id === provider);
  if (info === undefined) return;
  dropSignIn();
  const flow: SignInFlow = {
    provider,
    name: info.name,
    device: false,
    step: null,
    said: null,
    sending: false,
    problem: null,
    machine: null,
    where: null,
    account: null,
    again: null,
    note: null,
    screen: { terminal: null, ended: null },
  };
  screensEnded.clear();
  set({ signIn: flow });
  try {
    // The size is set to what fits as soon as it is on screen.
    const response = await ask({ sign_in_terminal: { provider, cols: 80, rows: 20 } });
    if (!has(response, "terminal")) throw new Error(`Octet could not start ${info.name}'s sign-in.`);
    const id = response.terminal.id;
    if (state.signIn !== flow) {
      // The dialog was closed (or another sign-in started) meanwhile.
      if (!screensEnded.has(id)) ask({ terminal_close: { id } }).catch(() => undefined);
      return;
    }
    const opened: SignInFlow = { ...flow, screen: { terminal: id, ended: null } };
    set({ signIn: opened });
    if (screensEnded.has(id)) screenEnded(id, screensEnded.get(id) ?? null);
  } catch (err) {
    if (state.signIn === flow) set({ signIn: { ...flow, problem: messageOf(err) } });
  }
}

/** The program of a sign-in screen has ended: with 0 it signed in. */
function screenEnded(id: string, code: number | null): void {
  const flow = state.signIn;
  const screen = flow?.screen ?? null;
  if (flow === null || screen === null) return;
  if (screen.terminal === null) {
    screensEnded.set(id, code);
    return;
  }
  if (screen.terminal !== id || screen.ended !== null) return;
  const ok = code === 0;
  const ended: SignInFlow = { ...flow, screen: { ...screen, ended: { ok, code } } };
  set({ signIn: ended });
  if (!ok) return;
  run(
    ask("account_list").then((response) => {
      if (has(response, "accounts")) set({ accounts: response.accounts });
    }),
  );
  setTimeout(() => {
    if (state.signIn === ended) set({ signIn: null });
  }, SIGNED_IN_SHOWN_MS);
}

/** The provider's own sign-in program, in a small terminal window of its own (an engine without `sign_in_terminal`). */
export async function signInInTerminal(provider: string): Promise<void> {
  cancelSignIn();
  api ??= await backend();
  try {
    await api.signIn(provider);
    toast("info", "Finish signing in in the small window that opened. The account appears here when it is done.");
  } catch (err) {
    toast("error", messageOf(err));
  }
}

/**
 * Add an API key as an account. The key goes to the program around the page
 * and nowhere else: not into this store, not into a message, not to the
 * engine. Resolves with `null` when the key was added, else with the sentence
 * saying why not.
 */
export async function addApiAccount(
  provider: string,
  label: string,
  key: string,
  baseUrl: string | null,
): Promise<string | null> {
  let account: Account;
  try {
    api ??= await backend();
    account = await api.addApiAccount(provider, label, key, baseUrl);
  } catch (err) {
    return isUnknownCommand(err) ? "Adding an API key needs a newer version of Octet." : messageOf(err);
  }
  // The engine tells every window about the new account too; until it does,
  // show what the program answered.
  if (account && typeof account.id === "string" && !state.accounts.some((entry) => entry.id === account.id)) {
    set({ accounts: [...state.accounts, account] });
  }
  toast("info", `Added ${label}.`);
  // Its models belong in the model menu from now on.
  ask({ catalog: { refresh: false } }).then(
    (response) => has(response, "catalog") && set({ catalog: response.catalog }),
    () => undefined,
  );
  return null;
}

export function pauseAccount(account: string, paused: boolean): void {
  run(ask({ account_pause: { account, paused } }));
}

export function renameAccount(account: string, label: string): void {
  if (label.trim() !== "") run(ask({ account_rename: { account, label: label.trim() } }));
}

export function removeAccount(account: string): void {
  run(ask({ account_remove: { account } }));
}

export async function saveProfile(profile: Profile, replaces: string | null): Promise<boolean> {
  try {
    await ask({ profile_put: { profile } });
    // Saved under another name: the old name goes.
    if (replaces !== null && replaces !== profile.alias) await ask({ profile_remove: { alias: replaces } });
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

export function removeProfile(alias: string): void {
  run(ask({ profile_remove: { alias } }));
}

export async function loadAgents(project: string | null): Promise<AgentInfo[]> {
  const response = await ask({ agents: { project_dir: project } });
  return has(response, "agents") ? response.agents : [];
}

// ───────────────────────── skills, commands, rules and memory ─────────────────────────

/** Where the `/name` list of a project folder is kept; no folder has a list of its own. */
export function projectKey(project: string | null, machine: string | null = null): string {
  // (A folder of another computer is not the folder of that name here.)
  return machine === null ? (project ?? "") : `${machine}\n${project ?? ""}`;
}

/**
 * Fetch what can be typed as `/name` in a project folder and keep it. An
 * engine from before this has no such list: then there is simply no menu.
 */
export async function loadCommands(project: string | null, machine: string | null = null): Promise<void> {
  let commands: readonly CommandInfo[] = [];
  try {
    const response = await ask({ commands: { project_dir: project } }, machine);
    if (has(response, "commands") && Array.isArray(response.commands)) commands = response.commands;
  } catch {
    // Nothing to offer; the message box works as before.
  }
  set({ commands: { ...state.commands, [projectKey(project, machine)]: commands } });
}

/** The skills a thread in this project folder can use; `null` when the engine cannot say. */
export async function loadSkills(project: string | null): Promise<SkillInfo[] | null> {
  try {
    const response = await ask({ skills: { project_dir: project } });
    return has(response, "skills") && Array.isArray(response.skills) ? response.skills : null;
  } catch {
    return null;
  }
}

// ── changing, removing and adding agents, skills and commands (`library_edit`) ──

/** One agent, skill or command as its file has it. Rejects with a sentence. */
export async function readLibraryItem(kind: LibraryKind, name: string, project: string | null): Promise<LibraryItem> {
  const response = await ask({ library_read: { kind, name, project } });
  if (!has(response, "library_item")) throw new Error("This version of Octet's engine cannot do that yet.");
  return response.library_item;
}

/**
 * Save the editor as the person's own; what is listed is fetched again.
 * Resolves with the saved one, or with the engine's refusal as a sentence.
 */
export async function saveLibraryItem(save: SaveRequest): Promise<{ item: LibraryItem } | { problem: string }> {
  try {
    const response = await ask({ library_save: save });
    if (!has(response, "library_item")) return { problem: "This version of Octet's engine cannot do that yet." };
    await dropListChoices(listChoicesDropped(save));
    await libraryChanged();
    return { item: response.library_item };
  } catch (err) {
    return { problem: messageOf(err) };
  }
}

/**
 * An agent saved in its editor runs on the model written into it: the list's
 * choice for it (and for its name before a rename) goes. A failure is said in
 * a notice; the agent itself was saved.
 */
async function dropListChoices(names: readonly string[]): Promise<void> {
  if (state.settings === null || !names.some((name) => name in state.settings!.agent_models)) return;
  const agent_models = { ...state.settings.agent_models };
  for (const name of names) delete agent_models[name];
  const settings = { ...state.settings, agent_models };
  set({ settings });
  try {
    await ask({ set_settings: { settings } });
  } catch (err) {
    toast("error", messageOf(err), { title: "The model chosen in the list was not cleared" });
  }
}

// ───────────────────────── usage check ─────────────────────────

/** In `usageChecks`: the check of every account that can be asked. */
export const ALL_ACCOUNTS = "*";

/**
 * Ask the AI programs for the limits now (capability `usage_check`): one
 * account, or every one that can be asked. The readings on screen stay until
 * the answer; a failure of the whole request changes nothing and says nothing.
 * Resolves when it is over; a check of the same already under way is not
 * asked twice.
 */
export async function checkUsage(account?: string): Promise<void> {
  if (!can(state, USAGE_CHECK)) return;
  const key = account ?? ALL_ACCOUNTS;
  if (state.usageChecks.includes(key)) return;
  set({ usageChecks: [...state.usageChecks, key] });
  try {
    const response = await ask({ usage_check: account === undefined ? {} : { account } });
    if (has(response, "accounts")) set({ accounts: response.accounts });
  } catch {
    // The readings are as they were.
  } finally {
    set({ usageChecks: state.usageChecks.filter((entry) => entry !== key) });
  }
}

/** On opening the usage card: ask when a reading that can be renewed is old or missing. */
export function checkUsageIfOld(): void {
  if (can(state, USAGE_CHECK) && opensAsking(state.accounts)) void checkUsage();
}

/** Whether a check that covers this account (or, without one, every account) is under way. */
export function usageChecking(from: State, account?: string): boolean {
  return from.usageChecks.includes(ALL_ACCOUNTS) || (account !== undefined && from.usageChecks.includes(account));
}

/**
 * Remove one (one of Octet's own is recorded as removed). `project`: the
 * project on screen, sent so that the engine refuses a project's own item
 * itself. A refusal, whatever the engine's sentence, is said in a notice.
 */
export async function deleteLibraryItem(kind: LibraryKind, name: string, project: string | null = null): Promise<boolean> {
  try {
    await ask({ library_delete: project === null ? { kind, name } : { kind, name, project } });
  } catch (err) {
    toast("error", messageOf(err), { title: `The ${KIND_WORD[kind]} was not deleted` });
    return false;
  }
  await libraryChanged();
  return true;
}

/** Delete one after the person said yes to the question; resolves with whether it went. */
export async function deleteLibraryAsking(kind: LibraryKind, name: string, builtin: boolean, project: string | null = null): Promise<boolean> {
  return (await confirmAsk(deleteQuestion(kind, name, builtin))) && (await deleteLibraryItem(kind, name, project));
}

/** Put a changed one of Octet's own back as it came after the person said yes; resolves with whether it was. */
export async function restoreLibraryAsking(kind: LibraryKind, name: string): Promise<boolean> {
  return (await confirmAsk(restoreQuestion(kind, name))) && (await restoreLibrary(kind, name));
}

/** One of Octet's own back as it came (`name`), or every removed one of a kind. A refusal is said in a notice. */
export async function restoreLibrary(kind: LibraryKind, name?: string): Promise<boolean> {
  try {
    await ask({ library_restore: name === undefined ? { kind } : { kind, name } });
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  await libraryChanged();
  return true;
}

/**
 * After a change: the lists are fetched again (Settings' own, and every
 * project's `/name` list this window keeps), and the settings, which keep the
 * removed ones.
 */
async function libraryChanged(): Promise<void> {
  set({ libraryRev: state.libraryRev + 1 });
  const local = Object.keys(state.commands).filter((key) => !key.includes("\n"));
  await Promise.all([
    ...local.map((key) => loadCommands(key === "" ? null : key)),
    ask("settings").then(
      (response) => has(response, "settings") && set({ settings: response.settings }),
      () => undefined,
    ),
  ]);
}

function textOf(response: Response): string {
  if (!has(response, "text")) throw new Error("This version of Octet's engine cannot do that yet.");
  return response.text.text;
}

/** The working rules every AI is given. Rejects with a sentence. */
export async function loadHouseRules(): Promise<string> {
  return textOf(await ask("house_rules"));
}

/** Replace the working rules; `null` goes back to Octet's own. */
export async function saveHouseRules(text: string | null): Promise<boolean> {
  try {
    await ask({ set_house_rules: { text } });
    toast("info", text === null || text.trim() === "" ? "Octet's own rules are back." : "The working rules were saved.");
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** What Octet remembers for a project. Rejects with a sentence. */
export async function loadMemory(project: string, machine: string | null = null): Promise<string> {
  return textOf(await ask({ memory: { project_dir: project } }, machine));
}

export async function saveMemory(project: string, text: string, machine: string | null = null): Promise<boolean> {
  try {
    await ask({ set_memory: { project_dir: project, text } }, machine);
    toast("info", text.trim() === "" ? "Octet remembers nothing for this project now." : "Saved what Octet remembers for this project.");
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** Add one note to what Octet remembers for a project. */
export async function rememberFor(project: string, text: string, machine: string | null = null): Promise<boolean> {
  try {
    await ask({ remember: { project_dir: project, text } }, machine);
    toast("info", "Octet will remember that for this project.");
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/**
 * Free up the AI's memory: it carries on from the recent part of the
 * conversation. The engine refuses with a sentence while the thread works.
 */
export async function compactThread(thread: string): Promise<boolean> {
  try {
    await ask({ compact: { thread } });
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** The capability an engine lists when a thread can start a new conversation (`clear`). */
export const CLEAR = "clear";

/**
 * Start a new conversation in the thread: the AI starts again and is not
 * told what was said above; the messages and the changes stay. The engine
 * refuses with a sentence (while the thread works, or before anything was
 * said), which is shown as it comes.
 */
export async function clearConversation(thread: string): Promise<boolean> {
  if (state.clearing === thread) set({ clearing: null });
  try {
    await ask({ clear: { thread } });
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** Ask whether to start a new conversation in the thread (the question comes on screen), or put the question away (`null`). */
export function askToClear(thread: string | null): void {
  if (state.clearing !== thread) set({ clearing: thread });
}

/**
 * Open a thread and have its page do something of its own: put its title in
 * a field to rename it, show what Octet remembers, or ask where to continue.
 */
export function askOnPage(thread: string, ask: PageAsk["ask"]): void {
  if (!(thread in state.threads)) return;
  selectThread(thread);
  set({ pageAsk: { thread, ask } });
}

/** The page has done what it was asked. */
export function pageAskDone(): void {
  if (state.pageAsk !== null) set({ pageAsk: null });
}

/** Open or close the command palette (Ctrl+K). */
export function showPalette(open: boolean): void {
  if (state.palette !== open) set({ palette: open });
}

// ───────────────────────── tool servers ─────────────────────────

/**
 * The tool servers a thread in this project folder is offered; without a
 * folder, the user's own. `null` when the engine is from before tool servers.
 * Rejects with a sentence for any other failure.
 */
export async function loadToolServers(project: string | null): Promise<McpServerInfo[] | null> {
  let response: Response;
  try {
    response = await ask({ mcp_servers: { project_dir: project } });
  } catch (err) {
    if (isTooOld(err)) return null;
    throw new Error(messageOf(err));
  }
  return has(response, "mcp_servers") ? serversOf(response.mcp_servers) : null;
}

/** Start a tool server once and ask what it offers. The text is the engine's sentence either way. */
export async function testToolServer(name: string, project: string | null): Promise<{ ok: boolean; text: string }> {
  try {
    const response = await ask({ mcp_test: { name, project_dir: project } });
    return { ok: true, text: has(response, "done") ? response.done.text : "It works." };
  } catch (err) {
    return { ok: false, text: isTooOld(err) ? needsNewer("Testing a tool server") : messageOf(err) };
  }
}

/**
 * Write down one of the user's own tool servers. What is in `env` and
 * `headers` goes to the program around the page and nowhere else: not into
 * this store, not into a message, not to the engine. Resolves with `null`
 * when it was saved, else with the sentence saying why not.
 */
export async function saveToolServer(server: ServerInput): Promise<string | null> {
  try {
    api ??= await backend();
    await api.saveMcpServer(server);
    return null;
  } catch (err) {
    return isUnknownCommand(err) ? "Adding a tool server needs a newer version of Octet." : messageOf(err);
  }
}

/** Remove one of the user's own tool servers. Resolves like `saveToolServer`. */
export async function removeToolServer(name: string): Promise<string | null> {
  try {
    api ??= await backend();
    await api.removeMcpServer(name);
    return null;
  } catch (err) {
    return isUnknownCommand(err) ? "Removing a tool server needs a newer version of Octet." : messageOf(err);
  }
}

/** Switch a tool server on or off, for every thread. */
export function setToolServerEnabled(name: string, on: boolean): void {
  // From the list as it is this instant: two quick clicks must not undo each other.
  const rest = (state.settings?.disabled_mcp_servers ?? []).filter((entry) => entry !== name);
  changeSettings({ disabled_mcp_servers: on ? rest : [...rest, name].sort() });
}

/** Let a project's own tool servers be started. */
export function trustToolServers(project: string): void {
  const trusted = state.settings?.trusted_mcp_projects ?? [];
  if (!trusted.includes(project)) changeSettings({ trusted_mcp_projects: [...trusted, project] });
}

// ───────────────────────── automations ─────────────────────────

const AUTOMATIONS_NEED_NEWER = needsNewer("Starting work on a schedule");

/** Keep what the engine answered: the whole list. */
function adoptAutomations(response: Response): boolean {
  if (!has(response, "automations")) return false;
  set({ automations: automationsOf(response.automations), automationsProblem: null });
  return true;
}

/**
 * Fetch the automations. An engine from before them has none: the page then
 * says it needs a newer version, and nothing else is affected.
 */
export async function loadAutomations(): Promise<void> {
  try {
    if (!adoptAutomations(await ask("automations"))) {
      set({ automations: null, automationsProblem: AUTOMATIONS_NEED_NEWER });
    }
  } catch (err) {
    set({ automations: null, automationsProblem: isTooOld(err) ? AUTOMATIONS_NEED_NEWER : messageOf(err) });
  }
}

/**
 * Create an automation (an empty id) or replace the one with its id. Resolves
 * with `null` when it was saved, else with the sentence saying why not.
 */
export async function saveAutomation(automation: Automation): Promise<string | null> {
  try {
    if (!adoptAutomations(await ask({ automation_put: { automation } }))) void loadAutomations();
    return null;
  } catch (err) {
    return isTooOld(err) ? AUTOMATIONS_NEED_NEWER : messageOf(err);
  }
}

/** Switch an automation on or off. */
export function setAutomationEnabled(id: string, enabled: boolean): void {
  const before = state.automations ?? [];
  const now = before.find((entry) => entry.id === id);
  if (now === undefined || now.enabled === enabled) return;
  // Shown at once; the engine's answer (with the next run time) follows.
  set({ automations: before.map((entry) => (entry.id === id ? { ...entry, enabled } : entry)) });
  void saveAutomation({ ...now, enabled }).then((problem) => {
    if (problem === null) return;
    toast("error", problem);
    void loadAutomations();
  });
}

export async function removeAutomation(id: string): Promise<boolean> {
  try {
    const response = await ask({ automation_remove: { id } });
    if (!adoptAutomations(response)) {
      set({ automations: (state.automations ?? []).filter((entry) => entry.id !== id) });
    }
    return true;
  } catch (err) {
    toast("error", isTooOld(err) ? AUTOMATIONS_NEED_NEWER : messageOf(err));
    return false;
  }
}

/** Run an automation now, in a new thread. The thread is not opened: it is in the list to look at later. */
export async function runAutomation(id: string): Promise<boolean> {
  const name = state.automations?.find((entry) => entry.id === id)?.name ?? "";
  try {
    const response = await ask({ automation_run: { id } });
    if (!has(response, "thread")) throw new Error("The engine did not start the run.");
    const thread = response.thread;
    set({ threads: { ...state.threads, [thread.meta.id]: thread } });
    toast("info", "It is working in a new thread, which is marked in the list when it has finished.", {
      title: name === "" ? "Started" : `Started “${name}”`,
      thread: thread.meta.id,
    });
    return true;
  } catch (err) {
    toast("error", isTooOld(err) ? AUTOMATIONS_NEED_NEWER : messageOf(err));
    return false;
  }
}

/** Ask for a folder, for something other than the next thread. `null`: none was chosen. */
export async function askForFolder(): Promise<string | null> {
  try {
    api ??= await backend();
    return await api.pickFolder();
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

// ───────────────────────── projects (capability `project_pages`) ─────────────────────────

/** Said over the engine's sentence when a project could not be removed. */
export const NOT_REMOVED = "Could not remove the project.";

/** Where a computer's projects are kept in the state (`""`: this computer). */
function listKey(machine: string | null): string {
  return machine ?? "";
}

/** What marks a project while it is being removed. */
const removingKey = pinKey;

/**
 * The pinned projects of every computer, each as `pinKey` writes it, in one
 * string (it stays the same string while nothing changes: a selector).
 */
export function pinnedKeys(from: State): string {
  const keys: string[] = [];
  for (const machine of [null, ...Object.keys(from.machines)]) {
    for (const project of projectsOn(from, machine) ?? []) if (project.pinned) keys.push(pinKey(machine, project.dir));
  }
  return keys.join("\t");
}

/** Whether a computer's projects are shown (its engine keeps them); `null`: this computer. */
export function showsProjects(from: State, machine: string | null): boolean {
  return can(from, PROJECT_PAGES, machine);
}

/** Whether a computer is asked for its projects now: its engine keeps them and answers itself. */
function asksProjects(machine: string | null): boolean {
  if (!showsProjects(state, machine)) return false;
  if (machine === null) return true;
  const there = state.machines[machine];
  return there !== undefined && answersItself(there);
}

/** Whether projects of a computer may be renamed, pinned and removed from here (not by a device that may only look, nor through Connect's copy). */
export function changesProjects(from: State, machine: string | null): boolean {
  if (from.connect?.rights === "look") return false;
  return machine === null || !readsCopy(from.machines[machine]);
}

/** The folders a computer's own threads work for (each once), as this window has them. */
function folderList(from: State, machine: string | null): string[] {
  const seen = new Set<string>();
  const folders: string[] = [];
  for (const thread of Object.values(from.threads)) {
    const meta = thread.meta;
    if (meta.no_project === true || meta.parent !== null || (meta.side_of ?? null) !== null || (from.home[meta.id] ?? null) !== machine) continue;
    const key = folderKey(meta.project_dir);
    if (seen.has(key)) continue;
    seen.add(key);
    folders.push(meta.project_dir);
  }
  return folders;
}

/** The inputs a list was made from, and the list: made again only when one changed. */
const projectsMade = new Map<string, { inputs: readonly unknown[]; list: readonly Project[] }>();

/**
 * A computer's projects as the page shows them (`null`: this computer):
 * pinned first, then by name, without one being removed. `null` when its
 * engine keeps no projects: everything is then as before.
 */
export function projectsOn(from: State, machine: string | null): readonly Project[] | null {
  if (!showsProjects(from, machine)) return null;
  const key = listKey(machine);
  const listed = from.projectLists[key];
  const remembered = machine === null ? from.recentProjects : (from.machines[machine]?.recent ?? []);
  const inputs = [listed, remembered, from.threads, from.home, from.removingProjects];
  const made = projectsMade.get(key);
  if (made !== undefined && made.inputs.every((input, at) => input === inputs[at])) return made.list;
  const list = joinProjects(listed ?? [], remembered, folderList(from, machine)).filter(
    (project) => from.removingProjects[removingKey(machine, project.dir)] !== true,
  );
  projectsMade.set(key, { inputs, list });
  return list;
}

/** The name of a folder's project on a computer (`null`: this one): the person's name for it, else the folder's. */
export function projectNameOf(from: State, dir: string, machine: string | null = null): string {
  return nameIn(projectsOn(from, machine), dir);
}

/** Whether the engine says a project's folder is gone. */
export function projectGone(from: State, dir: string, machine: string | null = null): boolean {
  return projectIn(projectsOn(from, machine), dir)?.exists === false;
}

/** Whether a thread made just now works in a folder the engine did not list (it lists it now, without saying so). */
function inNewFolder(list: readonly ProjectInfo[] | undefined, thread: ThreadSnapshot): boolean {
  const meta = thread.meta;
  if (list === undefined || meta.parent !== null || (meta.side_of ?? null) !== null || meta.archived || meta.no_project === true) return false;
  return !list.some((project) => sameFolder(project.dir, meta.project_dir));
}

/** Only the newest answer of a computer's projects counts. */
const projectRounds = new Map<string, number>();

/**
 * Ask a computer (`null`: this one) for its projects. Asking is also what
 * has its engine tell this window of their changes from then on. One that
 * cannot answer keeps what was known.
 */
async function loadProjects(machine: string | null): Promise<void> {
  if (!asksProjects(machine)) return;
  const key = listKey(machine);
  const round = (projectRounds.get(key) ?? 0) + 1;
  projectRounds.set(key, round);
  try {
    const response = await ask({ project_list: {} }, machine);
    if (projectRounds.get(key) !== round || !has(response, "projects") || !Array.isArray(response.projects)) return;
    set({ projectLists: { ...state.projectLists, [key]: response.projects } });
  } catch {
    // Nothing is said about it: what was known stays.
  }
}

/** Ask a computer (`null`: this one) for its projects again: a picker opens. */
export function refreshProjects(machine: string | null): void {
  void loadProjects(machine);
}

/** Ask every computer reached for its projects (when the window comes to the front: a folder may be gone since). */
function askProjectsEverywhere(): void {
  void loadProjects(null);
  for (const machine of Object.keys(state.machines)) void loadProjects(machine);
}

/** A list the engine gave in answer to a change: it is the list now. */
function projectsAnswered(machine: string | null, response: Response): void {
  if (!has(response, "projects") || !Array.isArray(response.projects)) return;
  projectRounds.set(listKey(machine), (projectRounds.get(listKey(machine)) ?? 0) + 1);
  set({ projectLists: { ...state.projectLists, [listKey(machine)]: response.projects } });
}

/** A computer's archived threads, for the sidebar, a project's page, and the question before it is removed. */
export async function loadArchived(machine: string | null): Promise<void> {
  if (machine !== null && !lineUp(state.machines[machine] ?? { reach: "down", reading: "machine" })) return;
  try {
    const response = await ask({ thread_list: { include_archived: true } }, machine);
    if (!has(response, "threads")) return;
    const archived = response.threads.filter((thread) => thread.meta.archived);
    set({ archivedThreads: { ...state.archivedThreads, [listKey(machine)]: archived } });
  } catch {
    // The archived ones are not shown then.
  }
}

/** A project's threads on its computer: those in the list, and the archived ones known, newest first. */
export function projectThreads(from: State, dir: string, machine: string | null): { live: ThreadSnapshot[]; archived: ThreadSnapshot[] } {
  const all = threadsIn(from.threads, from.home, machine, dir);
  const live = all.filter((thread) => !thread.meta.archived);
  const shown = new Set(live.map((thread) => thread.meta.id));
  const kept = from.archivedThreads[listKey(machine)] ?? [];
  const archived = [
    ...all.filter((thread) => thread.meta.archived),
    ...threadsIn(kept, {}, null, dir).filter((thread) => !(thread.meta.id in from.threads)),
  ].filter((thread) => !shown.has(thread.meta.id) && !deleting.has(thread.meta.id));
  archived.sort((a, b) => Date.parse(b.meta.created_at) - Date.parse(a.meta.created_at));
  return { live, archived };
}

/** Open the Projects page (the list). */
export function openProjects(): void {
  set({ view: "projects", projectPage: null });
  askProjectsEverywhere();
}

/** Open a project's page (`machine`: the computer it is on; `null`: this one). */
export function openProject(dir: string, machine: string | null = null): void {
  set({ view: "projects", projectPage: { dir, machine } });
  void loadProjects(machine);
  void loadArchived(machine);
}

/** From a project's page back to the list of projects. */
export function projectsList(): void {
  if (state.projectPage !== null) set({ projectPage: null });
}

export function closeProjects(): void {
  set({ view: "chat", projectPage: null });
}

/**
 * Change a project's name or pin. It shows at once; the engine's answer is
 * the list from then on. When the engine refuses (say, while the project is
 * being removed), it comes back as it was and a notice gives its sentence.
 */
async function changeProject(
  dir: string,
  machine: string | null,
  change: { name?: string; pinned?: boolean; check?: string },
): Promise<boolean> {
  const key = listKey(machine);
  const before = state.projectLists[key];
  const known = projectIn(projectsOn(state, machine), dir);
  const check = change.check !== undefined ? (change.check === "" ? null : change.check) : (known?.check ?? null);
  const shown: ProjectInfo = {
    dir: known?.dir ?? dir,
    name: change.name !== undefined ? (change.name === "" ? null : change.name) : (known?.name ?? null),
    pinned: change.pinned ?? known?.pinned ?? false,
    exists: known?.exists ?? true,
    ...(check !== null ? { check } : {}),
    // (Its repository and account stay as they were.)
    ...githubFieldsOf(known),
  };
  const others = (before ?? []).filter((project) => !sameFolder(project.dir, dir));
  set({ projectLists: { ...state.projectLists, [key]: [...others, shown] } });
  try {
    projectsAnswered(machine, await ask({ project_set: { dir: shown.dir, ...change } }, machine));
    return true;
  } catch (err) {
    // (Unless the list was given anew meanwhile.)
    const now = state.projectLists[key];
    if (now !== undefined && now.some((project) => project === shown)) {
      set({ projectLists: before === undefined ? without(state.projectLists, [key]) : { ...state.projectLists, [key]: before } });
    }
    toast("error", messageOf(err));
    return false;
  }
}

/** Give a project the person's own name; an empty one (or only spaces) takes it away, and the folder's name shows again. */
export function renameProject(dir: string, machine: string | null, name: string): Promise<boolean> {
  return changeProject(dir, machine, { name: name.trim() });
}

/** Pin a project (it comes first in the lists and pickers) or let it go again. */
export function pinProject(dir: string, machine: string | null, pinned: boolean): Promise<boolean> {
  return changeProject(dir, machine, { pinned });
}

/** Add a project on this computer: its folder is chosen as for a new thread, and its engine records it. */
export async function addProject(): Promise<void> {
  const folder = await askForFolder();
  if (folder === null) return;
  try {
    projectsAnswered(null, await ask({ project_set: { dir: folder } }));
  } catch (err) {
    toast("error", messageOf(err));
  }
}

/** The threads that go with a project: its own (archived ones too) and their sub-agents'. */
function threadsGoingWith(dir: string, machine: string | null): string[] {
  const { live, archived } = projectThreads(state, dir, machine);
  const ids = [...live, ...archived].map((thread) => thread.meta.id);
  const all = [...ids];
  for (const id of ids) for (const below of subAgentsOf(state.threads, id)) if (!all.includes(below)) all.push(below);
  return all;
}

/**
 * Ask before a project is removed, in Octet's own dialog, then remove it.
 * The archived threads are asked for first, so the count says them too.
 * Resolves with whether it was removed.
 */
/**
 * Whether a project's folder and files can be deleted with it: its engine
 * would delete them (`files_removable`) and can (`project_files`). The one
 * test for the tick box of its removal and for what its page says of that.
 */
export function filesCanGo(from: State, project: Project | undefined, machine: string | null): boolean {
  return project !== undefined && project.files_removable === true && can(from, PROJECT_FILES, machine);
}

export async function askToRemoveProject(dir: string, machine: string | null = null): Promise<boolean> {
  await loadArchived(machine);
  const project = projectIn(projectsOn(state, machine), dir);
  const { live, archived } = projectThreads(state, dir, machine);
  const name = project !== undefined ? projectName(project) : nameIn(null, dir);
  const files =
    project !== undefined && filesCanGo(state, project, machine) ? { dir: project.dir, computer: computerName(state, machine) } : null;
  const answer = await askQuestion(removeQuestion(name, live.length + archived.length, project?.exists !== false, files)).answer;
  if (!answer.yes) return false;
  return removeProject(dir, machine, files !== null && answer.checked);
}

/**
 * Remove a project: it leaves every list at once, with its threads; one of
 * them on screen gives way to the start of a new thread. Its engine deletes
 * the threads behind that and tells every window. A folder its engine never
 * listed (only remembered in this window) only leaves the remembered ones.
 * When the engine refuses, everything comes back and a notice gives why.
 * `files`: its folder and files are deleted too (capability `project_files`);
 * when they could not be, the engine's list shows the project again, and its
 * threads stay gone.
 */
export async function removeProject(dir: string, machine: string | null = null, files = false): Promise<boolean> {
  const project = projectIn(projectsOn(state, machine), dir);
  const gone = threadsGoingWith(dir, machine);
  const there = machine === null ? undefined : state.machines[machine];
  const recentBefore = there?.recent ?? state.recentProjects;
  const recent = recentBefore.filter((entry) => !sameFolder(entry, dir));
  const forget = (list: readonly string[]) => {
    if (there !== undefined) {
      remember(`octet.projects.${there.id}`, [...list]);
      changeMachine(there.id, { recent: list });
    } else {
      remember("octet.projects", [...list]);
      const standIn = standInOf(state);
      if (standIn !== null) remember(`octet.projects.${standIn.id}`, [...list]);
      set({ recentProjects: list });
    }
  };
  const mark = removingKey(machine, dir);
  for (const id of gone) {
    const snapshot = state.threads[id];
    if (snapshot !== undefined) deleting.set(id, snapshot);
  }
  // The archived ones known for its page leave too.
  const archivedBefore = state.archivedThreads[listKey(machine)];
  const onScreen = state.selected !== null && gone.includes(state.selected);
  set({
    threads: without(state.threads, gone),
    removingProjects: { ...state.removingProjects, [mark]: true },
    ...(archivedBefore !== undefined
      ? { archivedThreads: { ...state.archivedThreads, [listKey(machine)]: archivedBefore.filter((thread) => !gone.includes(thread.meta.id)) } }
      : {}),
    ...(onScreen ? { selected: null, reviewing: false, browsing: false, computerOpen: false } : {}),
    ...(state.projectPage !== null && sameFolder(state.projectPage.dir, dir) ? { projectPage: null } : {}),
  });
  if (onScreen) remember("octet.thread", "");
  forget(recent);
  const done = () => set({ removingProjects: without(state.removingProjects, [mark]) });
  // The next thread's folder is not one that was removed.
  const draft = there?.draft ?? state.draft;
  const clearDraft = () => {
    if (draft.project === null || !sameFolder(draft.project, dir)) return;
    if (there !== undefined) remember(`octet.project.${there.id}`, "");
    else remember("octet.project", "");
    changeDraft({ project: null }, machine);
  };
  if (project?.listed !== true && gone.length === 0) {
    done();
    clearDraft();
    return true;
  }
  try {
    projectsAnswered(machine, await ask({ project_remove: { dir: project?.dir ?? dir, ...(files ? { files: true } : {}) } }, machine));
  } catch (err) {
    const back: Record<string, ThreadSnapshot> = {};
    for (const id of gone) {
      const kept = deleting.get(id);
      deleting.delete(id);
      if (kept !== undefined && state.threads[id] === undefined) back[id] = kept;
    }
    set({
      threads: { ...state.threads, ...back },
      ...(archivedBefore !== undefined ? { archivedThreads: { ...state.archivedThreads, [listKey(machine)]: archivedBefore } } : {}),
    });
    forget(recentBefore);
    done();
    toast("error", messageOf(err), { title: NOT_REMOVED });
    return false;
  }
  for (const id of gone) deleting.delete(id);
  forgetThreads(gone);
  done();
  clearDraft();
  return true;
}

// ───────────────────────── a project's threads merged together (capability `project_merge`) ─────────────────────────

/** What runs now for a project's work from this window: a Merge all, a push, or one thread's action. */
export interface ProjectRun {
  what: "merge-all" | "push" | "pull" | "merge" | "commit-merge" | "sort-out" | "undo" | "update";
  /** The thread it is for; `null` for the whole project. */
  thread: string | null;
}

/** Whether a computer's engine (`null`: this one) can say what a project's threads have to merge, and merge them. */
export function mergesProjects(from: State, machine: string | null): boolean {
  return can(from, PROJECT_MERGE, machine);
}

/** Whether a computer is asked for a project's work now: its engine can say it, and answers itself. */
function asksWork(machine: string | null): boolean {
  if (!mergesProjects(state, machine)) return false;
  if (machine === null) return true;
  const there = state.machines[machine];
  return there !== undefined && answersItself(there);
}

/** Counts each project's answers and notices: only the newest counts. */
const workRounds = new Map<string, number>();

/**
 * Ask a computer (`null`: this one) what a project's threads have to merge.
 * Asking is also what has its engine tell this window of every change from
 * then on (`project_work`). One that cannot answer keeps what was known.
 */
export async function loadProjectWork(dir: string, machine: string | null): Promise<void> {
  if (!asksWork(machine)) return;
  const key = pinKey(machine, dir);
  const round = (workRounds.get(key) ?? 0) + 1;
  workRounds.set(key, round);
  try {
    const response = await ask({ project_work: { dir } }, machine);
    if (workRounds.get(key) !== round || !has(response, "project_work")) return;
    set({ projectWork: { ...state.projectWork, [key]: response.project_work } });
  } catch {
    // Nothing is said about it: the section is not shown.
  }
}

/** A project's work as its engine last said (`undefined`: not known). */
export function projectWorkOf(from: State, dir: string, machine: string | null): ProjectWork | undefined {
  return from.projectWork[pinKey(machine, dir)];
}

/** What runs now for a project from this window (`undefined`: nothing). */
export function projectRunOf(from: State, dir: string, machine: string | null): ProjectRun | undefined {
  return from.projectRuns[pinKey(machine, dir)];
}

/** What came of the last action of a project's section (`undefined`: nothing to say). */
export function projectSaidOf(from: State, dir: string, machine: string | null): Said | undefined {
  return from.projectSaid[pinKey(machine, dir)];
}

/** Whether a thread's AI works now, as this window knows (the engine says so only at the end of a turn). */
export function threadBusy(from: State, thread: string): boolean {
  const status = from.threads[thread]?.meta.status;
  return status === "running" || status === "waiting_approval";
}

/** A thread's title, for the section's rows and sentences (an archived one's too, once asked for). */
export function threadTitleOf(from: State, thread: string, machine: string | null): string {
  return (
    from.threads[thread]?.meta.title ??
    from.archivedThreads[listKey(machine)]?.find((entry) => entry.meta.id === thread)?.meta.title ??
    "A thread"
  );
}

/** The command a project runs after a Merge all, as its engine keeps it (`null`: none). */
export function projectCheckOf(from: State, dir: string, machine: string | null): string | null {
  return projectIn(projectsOn(from, machine), dir)?.check ?? null;
}

/** Keep the command a project runs after a Merge all; an empty one (or only spaces) takes it away. */
export function setProjectCheck(dir: string, machine: string | null, check: string): Promise<boolean> {
  return changeProject(dir, machine, { check: check.trim() });
}

/** The engine's sentence of an answer that did something. */
function doneText(response: Response): string {
  return has(response, "done") ? response.done.text : "Done.";
}

/** Merge a thread's branch into the project's (as the Changes pane's Merge); a clash says so with "Let the AI sort it out". */
export async function mergeThreadNow(thread: string, machine: string | null): Promise<SaidLine> {
  const answer = await reviewAnswer({ merge: { thread } }, machine);
  if (answer.ok) return { text: answer.text };
  return isClashRefusal(answer.text) ? { text: answer.text, warn: true, sortOut: thread } : { text: answer.text, warn: true };
}

/** Bring the project's work into a thread's copy (Update); a clash is refused, and nothing is changed. */
export async function updateThread(thread: string, machine: string | null): Promise<SaidLine> {
  try {
    return { text: doneText(await ask({ thread_update: { thread } }, machine)) };
  } catch (err) {
    return { text: messageOf(err), warn: true };
  }
}

/**
 * "Let the AI sort it out": the engine brings the project's work into the
 * thread's copy and leaves the combining open; the thread opens with the
 * text for its AI in its message box, for the person to read and send
 * (nothing is sent by itself). `null` then. When there was no clash after
 * all: "Brought in the latest from main.", with Merge offered.
 */
export async function sortOutThread(thread: string, machine: string | null, branch: string): Promise<SaidLine | null> {
  try {
    const response = await ask({ thread_update: { thread, leave_open: true } }, machine);
    if (has(response, "clash")) {
      openHit({ thread, machine });
      addToUnsent(thread, sortOutText(branch, Array.isArray(response.clash.files) ? response.clash.files : []));
      return null;
    }
    return { text: broughtIn(branch), merge: thread };
  } catch (err) {
    return { text: messageOf(err), warn: true };
  }
}

/** Undo the combining left open in a thread's copy, without asking (`askUndoCombining` asks first). */
async function undoNow(thread: string, machine: string | null): Promise<SaidLine> {
  try {
    return { text: doneText(await ask({ thread_update_undo: { thread } }, machine)) };
  } catch (err) {
    return { text: messageOf(err), warn: true };
  }
}

/** Ask first ("Undo the combining?"), then undo it; `null` when the answer is no. */
export async function askUndoCombining(thread: string, machine: string | null): Promise<SaidLine | null> {
  if (!(await confirmAsk(undoQuestion()))) return null;
  return undoNow(thread, machine);
}

/**
 * Run one action of a project's section: its buttons wait meanwhile, and
 * what came of it is said in the section afterwards (not in a notice).
 * Nothing when another one runs. Resolves with whether it ran.
 */
async function inSection(dir: string, machine: string | null, run: ProjectRun, work: () => Promise<Said | null>): Promise<boolean> {
  const key = pinKey(machine, dir);
  if (state.projectRuns[key] !== undefined) return false;
  set({ projectRuns: { ...state.projectRuns, [key]: run }, projectSaid: without(state.projectSaid, [key]) });
  try {
    const said = await work();
    set({ projectSaid: said === null ? without(state.projectSaid, [key]) : { ...state.projectSaid, [key]: said } });
    return true;
  } finally {
    set({ projectRuns: without(state.projectRuns, [key]) });
  }
}

/** The project's branch, as its engine last named it. */
function branchHere(dir: string, machine: string | null): string {
  return branchOf(projectWorkOf(state, dir, machine));
}

/** Merge one thread of a project from its page. */
export function mergeInSection(dir: string, machine: string | null, thread: string): Promise<boolean> {
  return inSection(dir, machine, { what: "merge", thread }, async () => saidOnce(await mergeThreadNow(thread, machine)));
}

/**
 * Commit a thread's changes with the person's message, then merge it, from
 * the project's page. Resolves with whether the commit went through (the
 * message's form closes then).
 */
export async function commitAndMerge(dir: string, machine: string | null, thread: string, message: string): Promise<boolean> {
  let committed = false;
  await inSection(dir, machine, { what: "commit-merge", thread }, async () => {
    const commit = await reviewAnswer({ commit: { thread, message: message.trim() } }, machine);
    if (!commit.ok) return saidOnce({ text: commit.text, warn: true });
    committed = true;
    const merged = await mergeThreadNow(thread, machine);
    return saidOnce({ ...merged, text: `${commit.text} ${merged.text}` });
  });
  return committed;
}

/** Bring the project's work into a thread's copy, from the project's page. */
export function updateInSection(dir: string, machine: string | null, thread: string): Promise<boolean> {
  return inSection(dir, machine, { what: "update", thread }, async () => saidOnce(await updateThread(thread, machine)));
}

/** "Let the AI sort it out", from the project's page (or what it said of a Merge all). */
export function sortOutInSection(dir: string, machine: string | null, thread: string): Promise<boolean> {
  return inSection(dir, machine, { what: "sort-out", thread }, async () => {
    const line = await sortOutThread(thread, machine, branchHere(dir, machine));
    return line === null ? null : saidOnce(line);
  });
}

/** Undo a thread's combining from the project's page, after asking. */
export async function undoInSection(dir: string, machine: string | null, thread: string): Promise<boolean> {
  if (!(await confirmAsk(undoQuestion()))) return false;
  return inSection(dir, machine, { what: "undo", thread }, async () => saidOnce(await undoNow(thread, machine)));
}

/** Push the project's branch, from its page. */
export function pushProject(dir: string, machine: string | null): Promise<boolean> {
  return inSection(dir, machine, { what: "push", thread: null }, async () => {
    try {
      return saidOnce({ text: doneText(await ask({ project_push: { dir } }, machine)) });
    } catch (err) {
      return saidOnce({ text: messageOf(err), warn: true });
    }
  });
}

/**
 * Merge all: the ready threads and those with changes not committed, oldest
 * activity first, after Octet's question naming them (and the check that
 * runs after). What came of it is said in the section. Resolves with whether
 * it ran.
 */
export async function mergeAll(dir: string, machine: string | null): Promise<boolean> {
  const work = projectWorkOf(state, dir, machine);
  if (work === undefined || state.projectRuns[pinKey(machine, dir)] !== undefined) return false;
  const chosen = mergeAllThreads(work, (thread) => threadBusy(state, thread));
  if (chosen.length === 0) return false;
  const branch = branchOf(work);
  const named = chosen.map((thread) => ({ title: threadTitleOf(state, thread.thread, machine), commitsFirst: thread.uncommitted }));
  if (!(await confirmAsk(mergeAllQuestion(branch, named, projectCheckOf(state, dir, machine))))) return false;
  return inSection(dir, machine, { what: "merge-all", thread: null }, async () => {
    try {
      const response = await ask({ project_merge_all: { dir, threads: chosen.map((thread) => thread.thread) } }, machine);
      if (!has(response, "merged_all")) return saidOnce({ text: "Done." });
      return mergeAllSaid(response.merged_all, branch, (thread) => threadTitleOf(state, thread, machine));
    } catch (err) {
      return saidOnce({ text: messageOf(err), warn: true });
    }
  });
}

/** Bring in what GitHub has that the project's branch has not (forward only), from its page; what came of it is said in the section. */
export function pullProject(dir: string, machine: string | null): Promise<boolean> {
  return inSection(dir, machine, { what: "pull", thread: null }, async () => {
    try {
      return saidOnce({ text: doneText(await ask({ project_pull: { dir } }, machine)) });
    } catch (err) {
      return saidOnce({ text: messageOf(err), warn: true });
    }
  });
}

// ───────────────────────── GitHub accounts and a project's repository (capability `github_accounts`) ─────────────────────────

/** Whether a computer's engine (`null`: this one) has GitHub accounts and knows each project's repository. */
export function hasGithub(from: State, machine: string | null): boolean {
  return can(from, GITHUB_ACCOUNTS, machine);
}

/** A computer's GitHub accounts as its engine last said (`undefined`: not asked yet, or it has none to say). */
export function githubAccountsOf(from: State, machine: string | null): readonly GithubAccount[] | undefined {
  return hasGithub(from, machine) ? from.githubAccounts[listKey(machine)] : undefined;
}

/** The name of one of a computer's GitHub accounts (`null`: none, or not known). */
export function githubLabelOf(from: State, machine: string | null, id: string | null | undefined): string | null {
  if (id == null) return null;
  return githubAccountsOf(from, machine)?.find((account) => account.id === id)?.label ?? null;
}

/** Whether a computer's GitHub accounts may be added and removed from here (not by a device that may only look). */
export function changesGithub(from: State, machine: string | null): boolean {
  return changesProjects(from, machine);
}

/** Only the newest answer of a computer's accounts counts. */
const githubRounds = new Map<string, number>();

/**
 * Ask a computer (`null`: this one) for its GitHub accounts. Asking is also
 * what has its engine tell this window of every change from then on. One
 * that cannot answer keeps what was known.
 */
export async function loadGithubAccounts(machine: string | null): Promise<void> {
  if (!hasGithub(state, machine)) return;
  if (machine !== null) {
    const there = state.machines[machine];
    if (there === undefined || !answersItself(there)) return;
  }
  const key = listKey(machine);
  const round = (githubRounds.get(key) ?? 0) + 1;
  githubRounds.set(key, round);
  try {
    const response = await ask({ github_accounts: {} }, machine);
    if (githubRounds.get(key) !== round || !has(response, "github_accounts") || !Array.isArray(response.github_accounts)) return;
    set({ githubAccounts: { ...state.githubAccounts, [key]: response.github_accounts } });
  } catch {
    // Nothing is said about it: what was known stays.
  }
}

/** An account an engine just answered with: in the list at once (its notice comes too). */
function githubAccountHeard(machine: string | null, account: GithubAccount): void {
  const key = listKey(machine);
  const known = state.githubAccounts[key] ?? [];
  const at = known.findIndex((entry) => entry.id === account.id);
  const list = at < 0 ? [...known, account] : known.map((entry, index) => (index === at ? account : entry));
  githubRounds.set(key, (githubRounds.get(key) ?? 0) + 1);
  set({ githubAccounts: { ...state.githubAccounts, [key]: list } });
}

/** The last answers of gh's logins and of an account's repositories (unsearched), shown at once when asked again. */
const githubSeen = new Map<string, GithubLogin[] | GithubRepo[]>();

/** The logins of a computer's gh program (never a token); rejects with the engine's sentence. */
export async function loadGithubLogins(machine: string | null): Promise<GithubLogin[]> {
  const response = await ask({ github_logins: {} }, machine);
  const logins = has(response, "github_logins") && Array.isArray(response.github_logins) ? response.github_logins : [];
  githubSeen.set(`logins\n${listKey(machine)}`, logins);
  return logins;
}

/** gh's logins as last said (`null`: not asked yet). */
export function githubLoginsSeen(machine: string | null): GithubLogin[] | null {
  return (githubSeen.get(`logins\n${listKey(machine)}`) as GithubLogin[] | undefined) ?? null;
}

/** Add a login of a computer's gh as an account (named as the login). Resolves with `null`, or the engine's sentence why not. */
export async function addGithubLogin(login: GithubLogin, machine: string | null): Promise<string | null> {
  try {
    const response = await ask({ github_account_add: ghLoginRequest(login) }, machine);
    if (has(response, "github_account")) githubAccountHeard(machine, response.github_account);
  } catch (err) {
    return messageOf(err);
  }
  toast("info", `Added ${login.login}.`);
  return null;
}

/**
 * Add a GitHub token as an account of this computer. The token goes to the
 * program around the page and nowhere else: not into this store, not into a
 * request, not to the engine. Resolves with `null` when it was added, else
 * with the sentence saying why not ("GitHub did not accept this token.").
 */
export async function addGithubToken(label: string, token: string): Promise<string | null> {
  let account: GithubAccount;
  try {
    api ??= await backend();
    account = await api.addGithubTokenAccount(label, null, token);
  } catch (err) {
    return isUnknownCommand(err) ? TOKEN_NEEDS_NEWER : messageOf(err);
  }
  if (account && typeof account.id === "string") githubAccountHeard(null, account);
  toast("info", `Added ${label}.`);
  return null;
}

/** Ask first (Octet's own question), then remove a GitHub account; a refusal is said in a notice. Resolves with whether it went. */
export async function askRemoveGithubAccount(id: string, machine: string | null): Promise<boolean> {
  const account = githubAccountsOf(state, machine)?.find((entry) => entry.id === id);
  if (account === undefined) return false;
  if (!(await confirmAsk(removeGithubQuestion(account.label)))) return false;
  try {
    await ask({ github_account_remove: { id } }, machine);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  const key = listKey(machine);
  githubRounds.set(key, (githubRounds.get(key) ?? 0) + 1);
  set({ githubAccounts: { ...state.githubAccounts, [key]: (state.githubAccounts[key] ?? []).filter((entry) => entry.id !== id) } });
  return true;
}

/** The repositories one of a computer's accounts can reach, newest pushed first; rejects with the engine's sentence. */
export async function loadGithubRepos(machine: string | null, account: string, search: string): Promise<GithubRepo[]> {
  const words = search.trim();
  const response = await ask({ github_repositories: { account, ...(words !== "" ? { search: words } : {}) } }, machine);
  const repos = has(response, "github_repositories") && Array.isArray(response.github_repositories) ? response.github_repositories : [];
  if (words === "") githubSeen.set(`repos\n${listKey(machine)}\n${account}`, repos);
  return repos;
}

// ───────────────────────── a project's servers (capability `project_servers`) ─────────────────────────

/** Whether a computer's engine (`null`: this one) keeps servers for its projects. */
export function hasServers(from: State, machine: string | null): boolean {
  return can(from, PROJECT_SERVERS, machine);
}

/** A project's servers as its engine last said (`undefined`: not asked yet, or it keeps none). */
export function projectServersOf(from: State, dir: string, machine: string | null): readonly ServerInfo[] | undefined {
  return hasServers(from, machine) ? from.projectServers[pinKey(machine, dir)] : undefined;
}

/**
 * Whether a server's key can be added or unlocked from this window: at the
 * computer whose engine keeps it (the window's own program does it, and the
 * engine takes a passphrase only from its own computer). Elsewhere the page
 * says the command to type there.
 */
export function serversHere(machine: string | null): boolean {
  return machine === null && atTheComputer();
}

/** The name of the computer a project's servers are kept on, for the sentences said elsewhere. */
export function serversComputer(from: State, machine: string | null): string {
  return machine === null ? hereName(from) : (from.machines[machine]?.name ?? machine);
}

/** Only the newest answer of a project's servers counts. */
const serverRounds = new Map<string, number>();

/**
 * Ask a computer (`null`: this one) for a project's servers. Asking is also
 * what has its engine tell this window of every change from then on. One
 * that cannot answer keeps what was known.
 */
export async function loadServers(dir: string, machine: string | null): Promise<void> {
  if (!hasServers(state, machine)) return;
  if (machine !== null) {
    const there = state.machines[machine];
    if (there === undefined || !answersItself(there)) return;
  }
  const key = pinKey(machine, dir);
  const round = (serverRounds.get(key) ?? 0) + 1;
  serverRounds.set(key, round);
  try {
    const response = await ask({ servers: { project: dir } }, machine);
    if (serverRounds.get(key) !== round || !has(response, "servers") || !Array.isArray(response.servers)) return;
    set({ projectServers: { ...state.projectServers, [key]: response.servers } });
  } catch {
    // Nothing is said about it: the section shows what was known.
  }
}

/** A server as an engine just answered with it: in the list at once (its notice comes too). */
function serverHeard(dir: string, machine: string | null, server: ServerInfo): void {
  const key = pinKey(machine, dir);
  const known = state.projectServers[key] ?? [];
  const at = known.findIndex((entry) => entry.id === server.id);
  const list = at < 0 ? [...known, server] : known.map((entry, index) => (index === at ? server : entry));
  serverRounds.set(key, (serverRounds.get(key) ?? 0) + 1);
  set({ projectServers: { ...state.projectServers, [key]: list } });
}

function serverOf(dir: string, machine: string | null, id: string): ServerInfo | undefined {
  return state.projectServers[pinKey(machine, dir)]?.find((entry) => entry.id === id);
}

/**
 * Add a server to a project of this computer. Everything goes to the window's
 * own program (it makes or reads the key, locks it and tells the engine its
 * public half): the passphrase and the key file never go into this store or a
 * request. Resolves with the server, or with the sentence why not.
 */
export async function addServer(input: ServerAddInput): Promise<{ server: ServerInfo } | { problem: string }> {
  let server: ServerInfo;
  try {
    api ??= await backend();
    server = await api.serverAdd(input);
  } catch (err) {
    return { problem: isUnknownCommand(err) ? SERVER_NEEDS_NEWER : messageOf(err) };
  }
  serverHeard(input.project, null, server);
  toast("info", `Added ${server.name}.`);
  return { server };
}

/** Open a locked key of this computer with its passphrase, through the window's own program. `null`, or the engine's sentence. */
export async function unlockServer(dir: string, id: string, passphrase: string): Promise<string | null> {
  let server: ServerInfo;
  try {
    api ??= await backend();
    server = await api.serverUnlock(id, passphrase);
  } catch (err) {
    return isUnknownCommand(err) ? SERVER_NEEDS_NEWER : messageOf(err);
  }
  serverHeard(dir, null, server);
  toast("info", `Unlocked the key of ${server.name}.`);
  return null;
}

/** Change a server's name, address, port, user, note or how it is asked. `null`, or the engine's sentence. */
export async function changeServer(dir: string, machine: string | null, id: string, change: ServerChange): Promise<string | null> {
  if (Object.keys(change).length === 0) return null;
  try {
    const response = await ask({ server_set: { id, ...change } }, machine);
    if (has(response, "server")) serverHeard(dir, machine, response.server);
  } catch (err) {
    return messageOf(err);
  }
  return null;
}

/** "Lock now": the engine lets go of an opened key. A refusal is said in a notice. */
export async function lockServer(dir: string, machine: string | null, id: string): Promise<boolean> {
  try {
    const response = await ask({ server_lock: { id } }, machine);
    if (has(response, "server")) serverHeard(dir, machine, response.server);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  return true;
}

/** Ask first (Octet's own question), then forget the identity a server was pinned to. */
export async function askForgetServerIdentity(dir: string, machine: string | null, id: string): Promise<boolean> {
  const server = serverOf(dir, machine, id);
  if (server === undefined) return false;
  if (!(await confirmAsk(forgetIdentityQuestion(server.name)))) return false;
  try {
    const response = await ask({ server_forget_host: { id } }, machine);
    if (has(response, "server")) serverHeard(dir, machine, response.server);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  return true;
}

/** Ask first (Octet's own question), then remove a server and its key. */
export async function askRemoveServer(dir: string, machine: string | null, id: string): Promise<boolean> {
  const server = serverOf(dir, machine, id);
  if (server === undefined) return false;
  const where = serversHere(machine) ? null : serversComputer(state, machine);
  if (!(await confirmAsk(removeServerQuestion(server.name, where)))) return false;
  try {
    await ask({ server_remove: { id } }, machine);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  const key = pinKey(machine, dir);
  serverRounds.set(key, (serverRounds.get(key) ?? 0) + 1);
  set({ projectServers: { ...state.projectServers, [key]: (state.projectServers[key] ?? []).filter((entry) => entry.id !== id) } });
  return true;
}

// ───────────────────────── this computer's secrets (capability `secrets`) ─────────────────────────

/** Whether a computer's engine (`null`: this one) keeps secrets the AI uses by name. */
export function hasSecrets(from: State, machine: string | null = null): boolean {
  return can(from, SECRETS, machine);
}

/** A computer's secrets and their lock as its engine last said (`undefined`: not asked yet, or it keeps none). */
export function secretsOf(from: State, machine: string | null = null): SecretList | undefined {
  return hasSecrets(from, machine) ? from.secrets[listKey(machine)] : undefined;
}

/**
 * Whether a value or the passphrase can be typed in this window: at the
 * computer whose engine keeps the secrets (the engine takes them from its
 * own computer only). Elsewhere the page says the command to type there.
 */
export function secretsHere(machine: string | null = null): boolean {
  return serversHere(machine);
}

/** Whether the secrets may be changed, locked and removed from here (not by a device that may only look). */
export function changesSecrets(from: State, machine: string | null = null): boolean {
  return changesProjects(from, machine);
}

/** The name of the computer the secrets are kept on, for the sentences said elsewhere. */
export function secretsComputer(from: State, machine: string | null = null): string {
  return serversComputer(from, machine);
}

/** Only the newest answer of a computer's secrets counts. */
const secretRounds = new Map<string, number>();

/**
 * The computers offered at the top of Settings → Secrets: this one (on a
 * phone, the one standing in, by its name) and each other one connected
 * whose engine keeps secrets. Empty when there is no such other computer.
 */
export function secretsChoicesOf(from: State): SecretsChoice[] {
  return secretsChoices(Object.values(from.machines), { label: secretsHereLabel(from), keeps: hasSecrets(from, null) });
}

/** This computer as the row of computers says it: on a phone, the name of the one standing in. */
export function secretsHereLabel(from: State): string {
  return onPhone() ? hereName(from) : THIS_PC;
}

/** The computer whose secrets the tab shows now (`null`: this one). */
export function secretsMachineOf(from: State): string | null {
  return secretsShown(from.secretsMachine, secretsChoicesOf(from), hasSecrets(from, null));
}

/** Whether Settings → Secrets is offered: this engine keeps secrets, or another connected computer's does. */
export function secretsOffered(from: State): boolean {
  return hasSecrets(from, null) || secretsChoicesOf(from).length > 0;
}

/** Show another computer's secrets (`null`: this one's), asked for afresh (its engine then tells this window of changes). */
export function chooseSecretsMachine(machine: string | null): void {
  set({ secretsMachine: machine });
  void loadSecrets(secretsMachineOf(state));
}

/**
 * The chosen computer is not offered any more (it went away, or its engine
 * keeps no secrets now): the choice goes back to this computer, and nothing
 * of the other one's is kept (an answer still on its way is not taken in).
 */
function secretsMachineLeft(): void {
  const wanted = state.secretsMachine;
  if (wanted === null || secretsMachineOf(state) === wanted) return;
  const key = listKey(wanted);
  secretRounds.set(key, (secretRounds.get(key) ?? 0) + 1);
  const secrets = { ...state.secrets };
  delete secrets[key];
  state = { ...state, secretsMachine: null, secrets };
}

function isSecretList(value: unknown): value is SecretList {
  return typeof value === "object" && value !== null && Array.isArray((value as SecretList).secrets);
}

/**
 * Ask a computer (`null`: this one) for its secrets. Asking is also what has
 * its engine tell this window of every change from then on. One that cannot
 * answer keeps what was known.
 */
export async function loadSecrets(machine: string | null = null): Promise<void> {
  if (!hasSecrets(state, machine)) return;
  if (machine !== null) {
    const there = state.machines[machine];
    if (there === undefined || !answersItself(there)) return;
  }
  const key = listKey(machine);
  const round = (secretRounds.get(key) ?? 0) + 1;
  secretRounds.set(key, round);
  try {
    const response = await ask({ secrets: {} }, machine);
    if (secretRounds.get(key) !== round || !has(response, "secrets") || !isSecretList(response.secrets)) return;
    set({ secrets: { ...state.secrets, [key]: response.secrets } });
  } catch {
    // Nothing is said about it: the section shows what was known.
  }
}

/** The list as an engine just answered with it (its notice comes too). */
function secretsHeard(machine: string | null, list: SecretList): void {
  const key = listKey(machine);
  secretRounds.set(key, (secretRounds.get(key) ?? 0) + 1);
  set({ secrets: { ...state.secrets, [key]: list } });
}

/**
 * One of the window's own program's secret commands, on this computer's
 * engine: what carries a value or the passphrase never goes into a request
 * or into this store. `null`, or the sentence why not.
 */
async function secretCommand(work: (program: Backend) => Promise<SecretList>, done: string): Promise<string | null> {
  let list: SecretList;
  try {
    api ??= await backend();
    list = await work(api);
  } catch (err) {
    return isUnknownCommand(err) ? SECRETS_NEED_NEWER : messageOf(err);
  }
  secretsHeard(null, list);
  toast("info", done);
  return null;
}

/** Keep a new secret on this computer, through the window's own program. `null`, or the engine's sentence. */
export function addSecret(input: SecretAddInput): Promise<string | null> {
  return secretCommand((program) => program.secretAdd(input), `Added ${input.name}.`);
}

/** Replace a secret's value, through the window's own program. */
export function replaceSecret(name: string, value: string): Promise<string | null> {
  return secretCommand((program) => program.secretSet(name, value), `Replaced the value of ${name}.`);
}

/** Open the secrets' lock with its passphrase, through the window's own program. */
export function unlockSecrets(passphrase: string): Promise<string | null> {
  return secretCommand((program) => program.secretUnlock(passphrase), "Unlocked the secrets.");
}

/** Set (`next` alone), change (both) or remove (`old` alone) the secrets' passphrase, through the window's own program. */
export function secretsPassphrase(old: string | null, next: string | null): Promise<string | null> {
  const done =
    old === null ? "The secrets have a passphrase now." : next === null ? "The secrets have no passphrase now." : "Changed the secrets' passphrase.";
  return secretCommand((program) => program.secretPassphrase(old, next), done);
}

/**
 * Let a secret of this computer ask only once per thread where the secrets
 * have a passphrase: name and passphrase through the window's own program
 * (`secret_ask_once`). `null`, or the engine's sentence.
 */
export function secretAskOnce(name: string, passphrase: string): Promise<string | null> {
  return secretCommand((program) => program.secretAskOnce(name, passphrase), `${name} asks once per thread now.`);
}

/** Octet's own question before the passphrase is removed. */
export function askRemovePassphrase(): Promise<boolean> {
  return confirmAsk(removePassphraseQuestion());
}

/** Change a secret's note or how it is asked (only what is given). `null`, or the engine's sentence. */
export async function changeSecret(
  machine: string | null,
  name: string,
  change: { note?: string; rule?: ServerRule },
): Promise<string | null> {
  if (Object.keys(change).length === 0) return null;
  try {
    const response = await ask({ secret_change: { name, ...change } }, machine);
    if (has(response, "secrets") && isSecretList(response.secrets)) secretsHeard(machine, response.secrets);
  } catch (err) {
    return messageOf(err);
  }
  return null;
}

/**
 * Change…'s Save: the note and how often a secret asks. From every time to
 * once per thread where the secrets have a passphrase (`lock` not "none"):
 * at this computer the passphrase goes to the window's own program
 * (`secret_ask_once`) and only a changed note in `secret_change`; at another
 * computer only a changed note is sent (the command to type there is shown).
 * Otherwise `secret_change` with what changed, as always. `null`, or the sentence.
 */
export async function saveSecretChange(
  machine: string | null,
  secret: SecretInfo,
  form: { note: string; rule: ServerRule; passphrase: string },
  lock: SecretLock,
): Promise<string | null> {
  const road = askRoad(secret, form.rule, lock, secretsHere(machine));
  const change = secretChangeOf(secret, form);
  if (road !== "change") delete change.rule;
  if (road === "passphrase") {
    if (form.passphrase === "") return "Type the passphrase.";
    const refused = await secretAskOnce(secret.name, form.passphrase);
    if (refused !== null) return refused;
  }
  return changeSecret(machine, secret.name, change);
}

/** "Lock now": the engine lets go of the opened lock. A refusal is said in a notice. */
export async function lockSecrets(machine: string | null = null): Promise<boolean> {
  try {
    const response = await ask({ secret_lock: {} }, machine);
    if (has(response, "secrets") && isSecretList(response.secrets)) secretsHeard(machine, response.secrets);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  return true;
}

/** Ask first (Octet's own question), then remove a secret and its value. */
export async function askRemoveSecret(machine: string | null, name: string): Promise<boolean> {
  const where = secretsHere(machine) ? null : secretsComputer(state, machine);
  if (!(await confirmAsk(removeSecretQuestion(name, where)))) return false;
  try {
    const response = await ask({ secret_remove: { name } }, machine);
    if (has(response, "secrets") && isSecretList(response.secrets)) secretsHeard(machine, response.secrets);
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
  return true;
}

/** "Choose the server's private key file": its path, or `null` (cancelled, or a program without the dialog). */
export async function pickKeyFile(): Promise<string | null> {
  try {
    api ??= await backend();
    return await api.pickKeyFile();
  } catch (err) {
    toast("error", isUnknownCommand(err) ? SERVER_NEEDS_NEWER : messageOf(err));
    return null;
  }
}

/** An account's repositories as last said, unsearched (`null`: not asked yet). */
export function githubReposSeen(machine: string | null, account: string): GithubRepo[] | null {
  return (githubSeen.get(`repos\n${listKey(machine)}\n${account}`) as GithubRepo[] | undefined) ?? null;
}

/** A change of a project's repository or account; resolves with `null`, or the engine's sentence why not. */
async function repositoryChange(dir: string, machine: string | null, req: Request): Promise<string | null> {
  try {
    projectsAnswered(machine, await ask(req, machine));
    // What it has to pull is asked afresh (the engine fetches as the account now).
    void loadProjectWork(dir, machine);
    return null;
  } catch (err) {
    return messageOf(err);
  }
}

/** Which GitHub account a project acts as (`null`: the computer's own); resolves with `null`, or why not. */
export function setProjectGithubAccount(dir: string, machine: string | null, account: string | null): Promise<string | null> {
  const project = projectIn(projectsOn(state, machine), dir);
  return repositoryChange(dir, machine, { project_repository_set: repositorySetRequest(project?.dir ?? dir, project, { account }) });
}

/** Say which repository on GitHub a project is (`owner/name`, or its address); resolves with `null`, or the engine's sentence why not. */
export function connectRepository(dir: string, machine: string | null, typed: string): Promise<string | null> {
  const project = projectIn(projectsOn(state, machine), dir);
  return repositoryChange(dir, machine, { project_repository_set: repositorySetRequest(project?.dir ?? dir, project, { repository: typed }) });
}

/**
 * Make a repository on GitHub for a project, after Octet's question ("Create
 * sam/shop-site on GitHub? It will be private."). `asked`: whether the
 * question was answered yes; `problem`: the engine's sentence when it was
 * refused.
 */
export async function createRepository(
  dir: string,
  machine: string | null,
  name: string,
  isPrivate: boolean,
  account: string,
): Promise<{ asked: boolean; problem: string | null }> {
  const login = githubAccountsOf(state, machine)?.find((entry) => entry.id === account)?.login ?? "";
  if (!(await confirmAsk(createQuestion(login, name, isPrivate)))) return { asked: false, problem: null };
  const project = projectIn(projectsOn(state, machine), dir);
  const problem = await repositoryChange(dir, machine, { project_repository_create: createRequest(project?.dir ?? dir, name, isPrivate, account) });
  return { asked: true, problem };
}

// ───────────────────────── Octet Connect: the user's other computers ─────────────────────────

/** The other computers whose next thread the user chose something for themselves. */
const draftsTouched = new Set<string>();
/** Counts, per computer, how often its lists were asked for: only the newest answer lands. */
const rounds = new Map<string, number>();
/** The computers whose lists are being fetched right now (`OWN_LISTS`: this computer's own, or the stand-in's). */
const asking = new Set<string>();
/** In `asking`: the lists of this computer's engine (on a phone: of the machine that stands in). No machine has this id. */
const OWN_LISTS = "";

/** `asking`, as the screen sees it (`State.catchingUp`); told when it changed. */
function askingSaid(): void {
  const now = state.catchingUp;
  const same = asking.size === Object.keys(now).length && [...asking].every((machine) => now[machine] === true);
  if (!same) set({ catchingUp: Object.fromEntries([...asking].map((machine) => [machine, true as const])) });
}

function changeMachine(machine: string, patch: Partial<MachineState>): void {
  const known = state.machines[machine];
  if (known !== undefined) set({ machines: { ...state.machines, [machine]: { ...known, ...patch } } });
}

/** The computer the next new thread is started on; `null`: this one. */
export function runsOnNow(from: State): string | null {
  const wanted = from.runsOn;
  if (wanted === null || !(wanted in from.machines) || from.connect?.rights === "look") return null;
  return wanted;
}

/** What the next new thread starts with, on the computer it will run on. */
export function draftOf(from: State): Draft {
  const machine = runsOnNow(from);
  return machine === null ? from.draft : from.machines[machine]!.draft;
}

/** The computer whose choices the message box on screen offers; `null`: this one. */
export function machineOnScreen(from: State): string | null {
  return from.selected === null ? runsOnNow(from) : (from.home[from.selected] ?? null);
}

/** Start the next new thread on another computer, or (`null`) on this one. */
export function chooseRunsOn(machine: string | null): void {
  const wanted = machine !== null && machine in state.machines ? machine : null;
  remember("octet.runsOn", wanted ?? "");
  if (state.runsOn !== wanted) set({ runsOn: wanted });
  // When switching from a local project to another computer whose draft has no
  // folder yet, auto-select the matching copy there if one already exists or was linked.
  if (wanted !== null && state.draft.project !== null) {
    const remote = state.machines[wanted];
    if (remote !== undefined && remote.draft.project === null && !remote.draft.noProject) {
      const localProject = projectIn(projectsOn(state, null), state.draft.project);
      const match = resolveRemoteMatch(
        state.draft.project,
        null,
        localProject,
        projectsOn(state, wanted),
        remoteLinksOf(state, wanted),
      );
      if (match !== null) chooseProject(match.dir, wanted);
    }
  }
}

const REMOTE_LINKS_KEY = "octet.remoteProjectLinks.";

function readRemoteLinks(machine: string): RemoteProjectLinks {
  const raw = remembered(`${REMOTE_LINKS_KEY}${machine}`);
  if (raw === null || raw === "") return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (typeof value === "string" && value.trim() !== "") {
        const norm = normalizeLocalPath(key);
        if (norm !== "") out[norm] = value;
      }
    }
    return out;
  } catch {
    return {};
  }
}

/** Remembered local-to-remote project links for a remote computer. */
export function remoteLinksOf(from: State, machine: string): RemoteProjectLinks {
  return from.remoteProjectLinks[machine] ?? readRemoteLinks(machine);
}

/** Remember that a local project folder corresponds to a folder on a remote computer. */
export function linkLocalProjectToRemote(machine: string, localDir: string, remoteDir: string): void {
  const key = normalizeLocalPath(localDir);
  const target = remoteDir.trim();
  if (key === "" || target === "") return;
  const prev = remoteLinksOf(state, machine);
  if (prev[key] === target && machine in state.remoteProjectLinks) return;
  const next: RemoteProjectLinks = { ...prev, [key]: target };
  remember(`${REMOTE_LINKS_KEY}${machine}`, JSON.stringify(next));
  set({ remoteProjectLinks: { ...state.remoteProjectLinks, [machine]: next } });
}

/** Forget a remembered local-to-remote project link for a remote computer. */
export function unlinkLocalProjectFromRemote(machine: string, localDir: string): void {
  const key = normalizeLocalPath(localDir);
  if (key === "") return;
  const prev = remoteLinksOf(state, machine);
  if (!(key in prev)) return;
  const { [key]: _removed, ...rest } = prev;
  remember(`${REMOTE_LINKS_KEY}${machine}`, JSON.stringify(rest));
  set({ remoteProjectLinks: { ...state.remoteProjectLinks, [machine]: rest } });
}

/** Whose threads the list shows: `all`, `here`, or another computer's id. */
export function chooseMachineFilter(filter: string): void {
  // On a phone "here" is the machine that stands in, which can be another one after a
  // restart: the machine itself is written down. (Shown as `here` again when it stands
  // in, as itself when another one does, all when it left the Connect: `moveStandIn`, `filterNow`.)
  const standIn = onPhone() && filter === HERE ? standInOf(state) : null;
  remember("octet.machineFilter", standIn?.id ?? filter);
  set({ machineFilter: filter });
}

function adoptMachineDefaults(machine: string, defaults: Defaults): void {
  const known = state.machines[machine];
  if (known === undefined) return;
  const kept = reconcileRememberedDraft(rememberedDraft(machine), known.profiles, known.catalog, known.accounts);
  changeMachine(machine, {
    defaults,
    draft: draftsTouched.has(machine) ? known.draft : mergeDraftWithDefaults(defaults, known.draft, kept),
  });
}

/**
 * Take in what the app says about Connect: who is in it and who is reached.
 * A computer that is no longer part of it takes its threads along; one that
 * is reached and was never asked is asked now (`all`: every one that is
 * reached, as when this window starts listening).
 */
function adoptConnect(info: ConnectInfo, all = false): void {
  // On a phone, a newer Octet is asked of Connect once the phone's connection to it is up (again).
  if (onPhone() && info.state === "up" && state.connect?.state !== "up") run(checkForUpdate(false));
  // On a phone, the machine that stands in was out of reach (the phone's own
  // connection or its line) and is reached again, still standing in: nothing
  // says `connected` then, so what it did meanwhile is asked for here.
  const reachedAgain = onPhone() && standInReachedAgain(state.connect, info);
  if (onPhone()) moveStandIn(info);
  const before = state.machines;
  const { machines, left } = machinesFrom(before, info, (machine) => ({
    noProject: remembered(`${NO_PROJECT_KEY}.${machine}`) === "1",
    project: remembered(`octet.project.${machine}`),
    recent: rememberedList(`octet.projects.${machine}`),
    draft: rememberedDraft(machine),
  }));
  let remoteProjectLinks = state.remoteProjectLinks;
  for (const id of Object.keys(machines)) {
    if (!(id in remoteProjectLinks)) {
      remoteProjectLinks = { ...remoteProjectLinks, [id]: readRemoteLinks(id) };
    }
  }
  const asksNow = asksOf(info);
  const asksCame = newAsks(asksOf(state.connect), asksNow);
  let patch: Partial<State> = {
    connect: info,
    machines,
    askAside: asideStill(state.askAside, asksNow),
    ...(remoteProjectLinks !== state.remoteProjectLinks ? { remoteProjectLinks } : {}),
  };
  let { threads, home } = state;
  const gone: string[] = [];
  for (const machine of left) {
    const rest = withoutMachine(threads, home, machine);
    ({ threads, home } = rest);
    gone.push(...rest.gone);
    // Whatever is still on its way from there is not taken in.
    rounds.set(machine, (rounds.get(machine) ?? 0) + 1);
    asking.delete(machine);
    draftsTouched.delete(machine);
  }
  if (left.length > 0) {
    patch = {
      ...patch,
      ...forgotten(gone),
      threads,
      home,
      selfUpdates: without(state.selfUpdates, left),
    };
  }
  if (state.runsOn !== null && left.includes(state.runsOn)) patch.runsOn = null;
  set(patch);
  if (left.length > 0) askingSaid();
  for (const machine of Object.values(machines)) {
    if (!lineUp(machine)) continue;
    // Reached again, or reached anew: its own engine in place of Connect's copy, or the other way round.
    const was = before[machine.id];
    const cameUp = was !== undefined && (!lineUp(was) || was.reading !== machine.reading);
    if (all || ((cameUp || !machine.ready) && !asking.has(machine.id))) void machineUp(machine.id);
  }
  // (Its lists afresh, and what this window follows there from where each conversation stopped.)
  if (reachedAgain) void refresh();
  for (const one of asksCame) askNoticed(one);
}

/**
 * A device asks to come in: the dialog shows it in the window; while the
 * window is not in front, the app's notification for alerts says so too
 * (not when the notifications are switched off, and not on a phone).
 */
function askNoticed(asking: ConnectAsking): void {
  if (onPhone() || state.settings?.notifications === false) return;
  const inFront = !document.hidden && (typeof document.hasFocus !== "function" || document.hasFocus());
  if (inFront || api === null) return;
  api.drawAttention(askNotice(asking)).catch(() => undefined);
}

/** Escape on the dialog: that request waits in Settings → Connect, and the next one is shown. */
export function putAskAside(asking: ConnectAsking): void {
  const key = askKey(asking);
  if (!state.askAside.includes(key)) set({ askAside: [...state.askAside, key] });
}

/** *Add a device* opened or closed. */
export function pairingShown(open: boolean): void {
  if (state.pairingOpen !== open) set({ pairingOpen: open });
}

/** Let a device into the Connect. Resolves with the devices afterwards; rejects with a sentence. */
export async function letIn(id: string): Promise<ConnectDevice[]> {
  api ??= await backend();
  try {
    return await api.connectLetIn(id);
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/** Refuse a device that waits to be let in. Resolves like `letIn`. */
export async function refuseDevice(id: string): Promise<ConnectDevice[]> {
  api ??= await backend();
  try {
    return await api.connectRefuse(id);
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/**
 * How new devices come into the Connect, as far as it is known here; `null`
 * when nothing is (an older program or Connect): then nothing is said.
 */
export async function loadGate(): Promise<ConnectGate | null> {
  try {
    api ??= await backend();
    return await api.connectGate();
  } catch {
    return null;
  }
}

/** On a phone: the same machine stands in before and after, and only now is it reached itself. */
function standInReachedAgain(before: ConnectInfo | null, after: ConnectInfo): boolean {
  const reached = (info: ConnectInfo | null): MachineInfo | null => {
    const machine = info?.machines.find((entry) => entry.here) ?? null;
    return info?.state === "up" && machine !== null && machine.reach === "up" && machine.reading !== "copy" ? machine : null;
  };
  const was = before?.machines.find((entry) => entry.here) ?? null;
  const now = reached(after);
  return was !== null && now !== null && was.id === now.id && reached(before) === null;
}

/**
 * On a phone, another machine stands in now (or none does): what the page
 * kept as this computer's becomes the machine's it was, and what it kept of
 * the new one becomes this computer's. Every thread stays in the list once,
 * with what this window has of it (its conversation, what it follows, the
 * files waiting to go with it); the thread on screen stays on screen. Said
 * once, unless the person chose.
 */
/** The machine that stands in, as one of the others would be held: with what this window has of it. */
function asMachine(from: State, machine: MachineInfo): MachineState {
  return {
    id: machine.id,
    name: machine.name,
    online: machine.online,
    reach: machine.reach,
    why: machine.why,
    copy: machine.copy,
    closed: machine.closed,
    reading: machine.reading,
    stopped: null,
    version: machine.version,
    capabilities: from.capabilities ?? machine.capabilities,
    accounts: from.accounts,
    catalog: from.catalog,
    profiles: from.profiles,
    defaults: null,
    elsewhere: from.elsewhere,
    // Its threads are here already.
    ready: true,
    connection: 0,
    draft: from.draft,
    recent: from.recentProjects,
  };
}

/**
 * On a phone: the machine that stands in, for listing its folders (a phone
 * has no folder window of its own). `null` on a computer and with none on.
 */
export function standInFolders(from: State): MachineState | null {
  const standIn = standInOf(from);
  return standIn === null ? null : asMachine(from, standIn);
}

function moveStandIn(info: ConnectInfo): void {
  const was = standInOf(state);
  const now = info.machines.find((machine) => machine.here) ?? null;
  standsInNow(now?.name ?? null);
  if ((was?.id ?? null) === (now?.id ?? null)) return;
  standInMoves += 1;
  const byHand = movedByHand;
  movedByHand = false;
  let home: Record<string, string> = { ...state.home };
  const machines: Record<string, MachineState> = { ...state.machines };
  const patch: Partial<State> = {};
  // The one that stood in is an ordinary machine from now on, with what this window has of it.
  const stays = was !== null && info.joined !== null && info.machines.some((machine) => machine.id === was.id);
  const local = Object.keys(state.threads).filter((thread) => !(thread in state.home));
  if (was !== null) {
    if (stays) {
      for (const thread of local) home[thread] = was.id;
      remember(`octet.project.${was.id}`, state.draft.project ?? "");
      remember(`octet.projects.${was.id}`, [...state.recentProjects]);
      remember(`${NO_PROJECT_KEY}.${was.id}`, state.draft.noProject === true ? "1" : "");
      writeDraftKeys(state.draft, was.id);
      machines[was.id] = asMachine(state, was);
      if (draftTouched) draftsTouched.add(was.id);
    } else {
      Object.assign(patch, forgotten(local));
      patch.threads = Object.fromEntries(Object.entries(state.threads).filter(([thread]) => !local.includes(thread)));
    }
  }
  // The new one's threads are this computer's now.
  if (now !== null) {
    const known = machines[now.id];
    home = Object.fromEntries(Object.entries(home).filter(([, machine]) => machine !== now.id));
    delete machines[now.id];
    // Whatever was on its way from it as another machine is not taken in.
    rounds.set(now.id, (rounds.get(now.id) ?? 0) + 1);
    asking.delete(now.id);
    draftTouched = draftsTouched.delete(now.id);
    patch.capabilities = known?.capabilities ?? now.capabilities;
    patch.accounts = known?.accounts ?? [];
    patch.catalog = known?.catalog ?? [];
    patch.profiles = known?.profiles ?? [];
    patch.elsewhere = known?.elsewhere ?? null;
    patch.draft =
      known?.draft ??
      mergeDraftWithDefaults(
        null,
        {
          ...(remembered(`${NO_PROJECT_KEY}.${now.id}`) === "1"
            ? { project: null, noProject: true }
            : { project: remembered(`octet.project.${now.id}`) || null, noProject: false }),
          isolation: "auto",
        },
        rememberedDraft(now.id),
      );
    patch.recentProjects = known?.recent ?? rememberedList(`octet.projects.${now.id}`);
  } else {
    draftTouched = false;
  }
  // Its settings and automations are asked for afresh.
  patch.settings = null;
  patch.automations = null;
  // So are its projects.
  patch.projectLists = without(state.projectLists, [""]);
  patch.archivedThreads = without(state.archivedThreads, [""]);
  // And its GitHub accounts.
  patch.githubAccounts = without(state.githubAccounts, [""]);
  patch.automationsProblem = null;
  // So are its speech models. (Where speech is turned into text is the phone's own choice, and stays:
  // it means "the computer that stands in".)
  patch.voice = { ...state.voice, models: null };
  // "Runs on" and the list's choice keep what they meant.
  if (now !== null && state.runsOn === now.id) patch.runsOn = null;
  if (state.machineFilter === HERE) patch.machineFilter = stays ? was!.id : ALL;
  else if (now !== null && state.machineFilter === now.id) patch.machineFilter = HERE;
  // A sign-in under way goes on with the machine it was started on.
  const flow = state.signIn;
  if (flow !== null) {
    const on = flow.machine ?? null;
    if (on === null && was !== null) patch.signIn = { ...flow, machine: was.id, where: was.name };
    else if (now !== null && on === now.id) patch.signIn = { ...flow, machine: null, where: now.name };
  }
  set({ ...patch, home, machines });
  askingSaid();
  // The one it was cannot be reached: what was under way there is said, not waited for.
  if (was !== null && stays && !lineUp(machines[was.id]!)) lineLost(was.id, was.name);
  if (was !== null && now !== null && !byHand) {
    const left = info.machines.find((machine) => machine.id === was.id);
    const why =
      left === undefined
        ? `${was.name} is not part of your Connect any more.`
        : left.online
          ? `${was.name} cannot be reached right now.`
          : `${was.name} is off.`;
    toast("info", `${why} Showing ${now.name}'s settings meanwhile.`);
  }
  // Its own lists are asked for (the layer says `connected` too; the second ask waits for the first).
  if (now === null) void refresh();
}

/** What goes with threads that are no longer there: everything this window kept of them. */
function forgotten(gone: readonly string[]): Partial<State> {
  for (const thread of gone) following.delete(thread);
  recentTranscripts = dropRecent(recentTranscripts, gone);
  return {
    transcripts: without(state.transcripts, gone),
    loaded: without(state.loaded, gone),
    unread: without(state.unread, gone),
    preparing: without(state.preparing, gone),
    attached: without(state.attached, gone),
    terminals: without(state.terminals, gone),
    terminalsShown: without(state.terminalsShown, gone),
    terminalsOpening: without(state.terminalsOpening, gone),
    terminalInFront: without(state.terminalInFront, gone),
    browsers: without(state.browsers, gone),
    browserTab: without(state.browserTab, gone),
    browserOpening: without(state.browserOpening, gone),
    browserProblem: without(state.browserProblem, gone),
    browserServers: without(state.browserServers, gone),
    computers: without(state.computers, gone),
    computerAlert:
      state.computerAlert !== null &&
      state.computerAlert.thread != null &&
      gone.includes(state.computerAlert.thread)
        ? null
        : state.computerAlert,
    // A thread of it that was on screen gives way to the new-thread screen.
    selected: state.selected !== null && gone.includes(state.selected) ? null : state.selected,
    focus: state.focus !== null && gone.includes(state.focus.thread) ? null : state.focus,
  };
}

/** Read what is true about Connect right now. A program from before Connect has nothing to say. */
async function readConnect(all: boolean): Promise<void> {
  try {
    api ??= await backend();
    adoptConnect(await api.connectInfo(), all);
  } catch {
    // Nothing is shown of Connect then, and nothing else is affected.
  }
}

/**
 * Another computer is reached (again): ask it for its threads and lists, put
 * them in all at once, and follow again what this window was following
 * there, from where each conversation stopped.
 */
async function machineUp(machine: string): Promise<void> {
  if (!(machine in state.machines)) return;
  const round = (rounds.get(machine) ?? 0) + 1;
  rounds.set(machine, round);
  asking.add(machine);
  askingSaid();
  try {
    api ??= await backend();
    // Connect's copy of a computer that is off or closed only lists and reads
    // threads: what belongs to its engine is kept as it was last known.
    const copy = readsCopy(state.machines[machine]);
    const quietly = (req: Request) => (copy ? Promise.resolve(null) : ask(req, machine).catch(() => null));
    const [capabilities, threads, accounts, catalog, defaults, profiles, terminals] = await Promise.all([
      copy ? null : api.capabilities(machine).catch(() => null),
      ask({ thread_list: { include_archived: false } }, machine),
      quietly("account_list"),
      quietly({ catalog: { refresh: false } }),
      quietly("defaults"),
      quietly("profile_list"),
      quietly({ terminals: {} }),
    ]);
    const known = state.machines[machine];
    // It left, or was reached anew, while the answers were on their way.
    if (rounds.get(machine) !== round || known === undefined || !has(threads, "threads")) return;
    const listed = withMachineThreads(
      state.threads,
      state.home,
      machine,
      threads.threads.map((thread) => shownAsRead(thread, known)),
    );
    // (Not one being deleted right now: it is out of the list until its engine says how that went.)
    for (const one of threads.threads) {
      if (!deleting.has(one.meta.id) && one.draft !== undefined && one.draft !== null) {
        applyRemoteDraft(one.meta.id, one.draft);
      }
    }
    const patch: Partial<State> = { ...forgotten(listed.gone), threads: without(listed.threads, [...deleting.keys()]), home: listed.home };
    const said = defaults !== null && has(defaults, "defaults") ? defaults.defaults : known.defaults;
    const kept = reconcileRememberedDraft(
      rememberedDraft(machine),
      profiles !== null && has(profiles, "profiles") ? profiles.profiles : known.profiles,
      catalog !== null && has(catalog, "catalog") ? catalog.catalog : known.catalog,
      accounts !== null && has(accounts, "accounts") ? accounts.accounts : known.accounts,
    );
    const now: MachineState = {
      ...known,
      capabilities: capabilities ?? known.capabilities,
      accounts: accounts !== null && has(accounts, "accounts") ? accounts.accounts : known.accounts,
      catalog: catalog !== null && has(catalog, "catalog") ? catalog.catalog : known.catalog,
      profiles: profiles !== null && has(profiles, "profiles") ? profiles.profiles : known.profiles,
      defaults: said,
      draft: draftsTouched.has(machine) ? known.draft : mergeDraftWithDefaults(said, known.draft, kept),
      ready: true,
      connection: known.connection + 1,
    };
    patch.machines = { ...state.machines, [machine]: now };
    // Connect's copy keeps no projects: what was last listed stays for their names.
    if (!copy && !now.capabilities.includes(PROJECT_PAGES)) patch.projectLists = without(state.projectLists, [machine]);
    if (terminals !== null && has(terminals, "terminals")) {
      patch.terminals = withMachineTerminals(
        (patch.terminals ?? state.terminals) as State["terminals"],
        listed.home,
        machine,
        terminals.terminals,
      );
    }
    set(patch);
    reopen();
    // What it lacks of the user's subscriptions (only its own engine can say).
    if (!copy) void loadElsewhere(machine);
    // Its projects (asking is also what has it tell this window of their changes).
    if (!copy) void loadProjects(machine);
    // Its Octet self-update status (refreshes cleanly after a restart onto a new version too).
    if (!copy) void loadSelfUpdate(machine, false);
    // Its threads' branches and pull requests (Connect's copy of it has none).
    void askPullRequests(machine, threadsOn(state.threads, state.home, machine), false);
    // Every event ends up in the conversation once: what is asked for starts
    // after the last one that is here, and a repeat is dropped by its number.
    const followed = [...following].filter((thread) => state.home[thread] === machine);
    await Promise.all(followed.map((thread) => follow(thread).catch(() => undefined)));
  } catch {
    // It went away again before it had answered. What is here stays; it is asked again when it is back.
  } finally {
    if (rounds.get(machine) === round) asking.delete(machine);
    askingSaid();
  }
}

/** What of a thread's conversation goes along when it is continued on another computer. */
export function carriedFrom(from: State, thread: string): Carried {
  return carriedOf((from.transcripts[thread] ?? EMPTY).items);
}

/**
 * Continue a thread's conversation as a new thread on another computer
 * (`machine`; `null`: this one), in a folder there. What the person and the
 * AI said goes along (its earliest part left out when it is very long),
 * with the title and the name of the computer it came from. The new thread
 * is opened. Resolves with `null` when that worked, else with the sentence.
 */
export async function continueOn(thread: string, machine: string | null, project: string): Promise<string | null> {
  const meta = state.threads[thread]?.meta;
  if (meta === undefined) return "That thread is not there any more.";
  const { messages } = carriedFrom(state, thread);
  if (messages.length === 0) return "There is nothing to continue yet: the conversation has no messages.";
  const source = state.home[thread];
  const own = onPhone() ? hereName(state) : (state.connect?.joined?.name ?? THIS_PC);
  const from = source === undefined ? own : (state.machines[source]?.name ?? "another computer");
  try {
    const response = await ask({ thread_adopt: { project_dir: project, title: meta.title, from, messages } }, machine);
    if (!has(response, "thread")) throw new Error(needsNewer("Continuing a conversation elsewhere"));
    const made = response.thread;
    set({
      threads: { ...state.threads, [made.meta.id]: made },
      home: machine === null ? state.home : { ...state.home, [made.meta.id]: machine },
    });
    if (machine !== null) chooseProject(project, machine);
    selectThread(made.meta.id);
    return null;
  } catch (err) {
    return isTooOld(err) ? needsNewer("Continuing a conversation elsewhere") : messageOf(err);
  }
}

// ───────────────────────── subscriptions on the other computers ─────────────────────────

/**
 * Ask a computer (`null`: this one) which of the user's subscriptions it
 * lacks that their other computers have. An engine that cannot say is not
 * asked; one that fails to answer keeps what was known.
 */
async function loadElsewhere(machine: string | null): Promise<void> {
  if (!can(state, "accounts_elsewhere", machine)) return;
  if (machine !== null) {
    const there = state.machines[machine];
    if (there === undefined || !answersItself(there)) return;
  }
  try {
    const response = await ask({ accounts_elsewhere: {} }, machine);
    if (!has(response, "accounts_elsewhere") || !Array.isArray(response.accounts_elsewhere)) return;
    if (machine === null) set({ elsewhere: response.accounts_elsewhere });
    else changeMachine(machine, { elsewhere: response.accounts_elsewhere });
  } catch {
    // Nothing is said about it then, and nothing else is affected.
  }
}

/** Close the "Set up … like your other computers" card of a computer: it stays closed in this window. */
export function closeSetUp(machine: string): void {
  if (state.setUpClosed.includes(machine)) return;
  const closed = [...state.setUpClosed, machine];
  remember("octet.setUpClosed", closed);
  set({ setUpClosed: closed });
}

// ───────────────────────── projects on other computers ─────────────────────────

/**
 * Where the project in a folder came from: its address, its branch, and
 * whether there is work that was never pushed. `machine`: the computer the
 * folder is on (`null`: this one). `null` when that computer cannot say.
 */
export async function loadOrigin(cwd: string, machine: string | null = null): Promise<Origin | null> {
  if (!can(state, "projects", machine)) return null;
  try {
    const response = await ask({ project_origin: { cwd } }, machine);
    return has(response, "project_origin") ? response.project_origin : null;
  } catch {
    return null;
  }
}

/** Notices about a clone that arrived before the computer's answer said its id. */
let cloneEarly: { machine: string | null; note: Notification }[] = [];

/**
 * Fetch a project onto another computer with git there. What git says shows
 * while it works (`state.clone`); when it is done the new folder is chosen
 * as the next thread's there, unless `forDraft` is false (whoever asked
 * takes it from `state.clone.done`).
 */
export async function startClone(
  machine: string | null,
  address: string,
  branch: string | null,
  forDraft = true,
  /** A GitHub account it is fetched as (`address` may then be `owner/name`). */
  account: string | null = null,
  /** Local project folder on this PC being cloned onto `machine`, for auto-linking when done. */
  localDir: string | null = null,
): Promise<void> {
  const there = machine === null ? { name: hereName(state) } : state.machines[machine];
  if (there === undefined) return;
  const flow: CloneFlow = {
    machine,
    name: there.name,
    address: address.trim(),
    branch,
    id: null,
    path: null,
    said: [],
    done: null,
    problem: null,
    stopping: false,
    forDraft,
    ...(localDir !== null ? { localDir } : {}),
  };
  cloneEarly = [];
  abandonSend();
  set({ clone: flow });
  try {
    const response = await ask(
      { project_clone: { address: flow.address, ...(branch !== null ? { branch } : {}), ...(account !== null ? { account } : {}) } },
      machine,
    );
    if (!has(response, "project_clone")) throw new Error(needsNewer(`Fetching a project onto ${there.name}`));
    if (state.clone !== flow) {
      // Closed (or another started) meanwhile: nobody waits for it.
      ask({ project_clone_cancel: { id: response.project_clone.id } }, machine).catch(() => undefined);
      return;
    }
    set({ clone: { ...flow, id: response.project_clone.id, path: response.project_clone.path } });
    const early = cloneEarly;
    cloneEarly = [];
    for (const { machine: from, note } of early) cloneHeard(from, note);
  } catch (err) {
    if (state.clone === flow) set({ clone: { ...flow, problem: isTooOld(err) ? needsNewer(`Fetching a project onto ${there.name}`) : messageOf(err) } });
  }
}

/** A notice about a clone: a line of git's, or its end. */
function cloneHeard(machine: string | null, note: Notification): void {
  if (unpackWaiting !== null && unpackWaiting.machine === machine) {
    const id = "project_clone_said" in note ? note.project_clone_said.id : "project_clone_done" in note ? note.project_clone_done.id : null;
    if (id === unpackWaiting.id) {
      if ("project_clone_said" in note) {
        const flow = state.clone;
        if (sendSerial === unpackWaiting.serial && flow !== null && flow.done === null && flow.problem === null) {
          set({ clone: { ...flow, said: withSaid(flow.said, note.project_clone_said.text) } });
        }
        return;
      }
      if ("project_clone_done" in note) {
        const waiting = unpackWaiting;
        unpackWaiting = null;
        waiting.resolve(note.project_clone_done);
        return;
      }
    }
  }
  const flow = state.clone;
  if (flow === null || flow.send != null || flow.machine !== machine) return;
  const id = "project_clone_said" in note ? note.project_clone_said.id : "project_clone_done" in note ? note.project_clone_done.id : null;
  if (id === null) return;
  if (flow.id === null) {
    // Its id is not known yet: kept until it is.
    if (flow.problem === null) cloneEarly.push({ machine, note });
    return;
  }
  if (id !== flow.id) return;
  if ("project_clone_said" in note) {
    if (flow.done === null && flow.problem === null) set({ clone: { ...flow, said: withSaid(flow.said, note.project_clone_said.text) } });
    return;
  }
  if (!("project_clone_done" in note)) return;
  const end = note.project_clone_done;
  const path = typeof end.path === "string" && end.path !== "" ? end.path : null;
  if (path === null) {
    set({ clone: { ...flow, stopping: false, problem: (end.error ?? "").trim() || "The project could not be fetched." } });
    return;
  }
  set({ clone: { ...flow, stopping: false, done: path } });
  if (flow.machine !== null && flow.localDir != null) {
    linkLocalProjectToRemote(flow.machine, flow.localDir, path);
  }
  // (After the batch of notices this came in is taken in: that sets the computers as it found them.)
  if (flow.forDraft) queueMicrotask(() => (flow.machine === null || flow.machine in state.machines) && chooseProject(path, flow.machine));
  // A project fetched as a GitHub account is one of that computer's projects now.
  void loadProjects(machine);
}

/** Push a local project's current branch to its remote, returning an error sentence or `null` when it succeeded. */
export async function pushLocalForRemote(localDir: string): Promise<string | null> {
  try {
    await ask({ project_push: { dir: localDir } }, null);
    return null;
  } catch (err) {
    return messageOf(err);
  }
}

/**
 * Fetch a repository from GitHub onto a computer (`null`: this one) as one
 * of its accounts, through the same progress as a clone from an address.
 */
export function cloneFromGithub(machine: string | null, repo: Pick<GithubRepo, "owner" | "name">, account: string, forDraft: boolean): Promise<void> {
  const { address } = cloneRequest(repo, account);
  return startClone(machine, address, null, forDraft, account);
}

/** Give the clone under way up: it ends with the sentence its computer says. */
export function stopClone(): void {
  const flow = state.clone;
  if (flow === null || flow.done !== null || flow.problem !== null) return;
  if (flow.send != null) {
    const serial = activeSend?.serial;
    const phase = flow.send.phase;
    set({ clone: { ...flow, stopping: true } });
    if (activeSend !== null) activeSend.stopped = true;
    if (phase === "packing") {
      const packId = activeSend?.packId ?? null;
      activeSend?.cancelPack?.(packId !== null);
      if (packId !== null) {
        ask({ project_pack_drop: { id: packId } }, null).then(
          () => {
            const now = state.clone;
            if (sendSerial === serial && now?.send != null && now.done === null && now.problem === null) {
              set({ clone: { ...now, stopping: false, problem: SEND_STOPPED } });
            }
          },
          (err: unknown) => {
            const now = state.clone;
            if (sendSerial === serial && now?.send != null && now.done === null && now.problem === null) {
              set({ clone: { ...now, stopping: false, problem: messageOf(err) } });
            }
          },
        );
      } else {
        const now = state.clone;
        if (sendSerial === serial && now?.send != null && now.done === null && now.problem === null) {
          set({ clone: { ...now, stopping: false, problem: SEND_STOPPED } });
        }
      }
      return;
    }
    const take = flow.id;
    if (phase === "sending") {
      if (take !== null) {
        if (activeSend !== null) activeSend.cancelSent = true;
        run(
          backend()
            .then((api) => api.stopSendingProject(take))
            .catch((err: unknown) => {
              const now = state.clone;
              if (sendSerial === serial && now?.id === take && now.done === null && now.problem === null) {
                set({ clone: { ...now, stopping: false, problem: messageOf(err) } });
              }
            }),
        );
      }
      return;
    }
    // unpacking
    if (take !== null) {
      if (activeSend !== null) activeSend.cancelSent = true;
      ask({ project_clone_cancel: { id: take } }, flow.machine).catch((err: unknown) => {
        const now = state.clone;
        if (sendSerial === serial && now?.id === take && now.done === null && now.problem === null) {
          set({ clone: { ...now, stopping: false, problem: messageOf(err) } });
        }
      });
    }
    return;
  }
  if (flow.id === null) {
    // Not started there yet: it is given up as soon as it is.
    set({ clone: null });
    return;
  }
  set({ clone: { ...flow, stopping: true } });
  ask({ project_clone_cancel: { id: flow.id } }, flow.machine).catch((err: unknown) => {
    const now = state.clone;
    if (now?.id === flow.id && now.done === null) set({ clone: { ...now, stopping: false, problem: messageOf(err) } });
  });
}

/** Done with what the clone showed (it is over, or it is left to go on unwatched). */
export function closeClone(): void {
  const flow = state.clone;
  if (flow === null) return;
  if (flow.send != null) {
    abandonSend();
    set({ clone: null });
    return;
  }
  // One that still runs is given up: nobody would see it end.
  if (flow.done === null && flow.problem === null) stopClone();
  set({ clone: null });
}

// ───────────────────────── copying a folder from this PC to another computer ─────────────────────────

const SEND_BESIDE_KEY = "octet.sendBeside";

/** Whether this window can copy a folder of this computer to `machine`. */
export function canSendTo(from: State, machine: string): boolean {
  return (
    atTheComputer() &&
    can(from, "project_send") &&
    can(from, "project_send", machine) &&
    from.connect?.rights !== "look"
  );
}

function readSendBeside(): Record<string, string[]> {
  const raw = remembered(SEND_BESIDE_KEY);
  if (raw === null || raw === "") return {};
  try {
    const parsed: unknown = JSON.parse(raw);
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, string[]> = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (!Array.isArray(value)) continue;
      const names = value.filter((entry): entry is string => typeof entry === "string" && entry.trim() !== "");
      const norm = normalizeLocalPath(key);
      if (norm !== "" && names.length > 0) out[norm] = names;
    }
    return out;
  } catch {
    return {};
  }
}

/** The neighbours ticked for a project the last time (folder names), newest choice. */
export function besideRemembered(project: string): string[] {
  const key = normalizeLocalPath(project);
  if (key === "") return [];
  return readSendBeside()[key] ?? [];
}

export function rememberBeside(project: string, names: readonly string[]): void {
  const key = normalizeLocalPath(project);
  if (key === "") return;
  const map = readSendBeside();
  const clean = names.filter((name) => name.trim() !== "");
  if (clean.length === 0) delete map[key];
  else map[key] = clean;
  remember(SEND_BESIDE_KEY, JSON.stringify(map));
}

let sendSerial = 0;

let activeSend: {
  serial: number;
  machine: string;
  phase: "packing" | "sending" | "unpacking";
  packId: string | null;
  takeId: string | null;
  stopped: boolean;
  cancelSent: boolean;
  cancelPack: ((dropped: boolean) => void) | null;
} | null = null;

let packWaiting: {
  serial: number;
  id: string | null;
  early: Notification[];
  resolve: (end: { about?: ProjectSent | null; error?: string | null }) => void;
} | null = null;

let unpackWaiting: {
  serial: number;
  machine: string;
  id: string;
  resolve: (end: { path?: string | null; error?: string | null }) => void;
} | null = null;

/**
 * Give up any send currently under way: bump the serial so it never touches
 * `state.clone` again, cancel any in-flight upload or unpack on the far side,
 * and settle every waiter so the run unwinds and drops its pack in `finally`.
 */
function abandonSend(reason = SEND_STOPPED): void {
  sendSerial += 1;
  const prev = activeSend;
  activeSend = null;
  if (prev !== null) {
    prev.stopped = true;
    if (!prev.cancelSent && prev.takeId !== null) {
      if (prev.phase === "sending") {
        prev.cancelSent = true;
        const take = prev.takeId;
        run(
          backend()
            .then((api) => api.stopSendingProject(take))
            .catch(() => undefined),
        );
      } else if (prev.phase === "unpacking") {
        prev.cancelSent = true;
        ask({ project_clone_cancel: { id: prev.takeId } }, prev.machine).catch(() => undefined);
      }
    }
  }
  const pw = packWaiting;
  packWaiting = null;
  pw?.resolve({ error: reason });
  const uw = unpackWaiting;
  unpackWaiting = null;
  uw?.resolve({ error: reason });
}

function packHeard(note: Notification): void {
  if (packWaiting === null) return;
  const id = "project_pack_said" in note ? note.project_pack_said.id : "project_pack_done" in note ? note.project_pack_done.id : null;
  if (id === null) return;
  if (packWaiting.id === null) {
    packWaiting.early.push(note);
    return;
  }
  if (id !== packWaiting.id) return;
  if ("project_pack_said" in note) {
    const flow = state.clone;
    if (sendSerial === packWaiting.serial && flow?.send != null && flow.done === null && flow.problem === null) {
      set({ clone: { ...flow, said: withSaid(flow.said, note.project_pack_said.text) } });
    }
    return;
  }
  if ("project_pack_done" in note) {
    const waiting = packWaiting;
    packWaiting = null;
    waiting.resolve(note.project_pack_done);
  }
}

/**
 * Copy `project` (a folder of this computer) to `machine`, the folders in `beside` (whole paths of
 * this computer) first. Shown as `state.clone` with `send`; when the project is there its folder is
 * chosen as the next thread's there unless `forDraft` is false, and the link between the two folders
 * is remembered, exactly as after a clone.
 */
export async function startSend(
  machine: string,
  project: string,
  beside: readonly string[] = [],
  forDraft = true,
): Promise<void> {
  const there = state.machines[machine];
  if (there === undefined) return;
  const initialQueue = sendQueue(project, beside);
  rememberBeside(
    project,
    initialQueue.slice(0, -1).map((dir) => folderName(dir)),
  );
  abandonSend();
  const mySerial = sendSerial;
  const mine = {
    serial: mySerial,
    machine,
    phase: "packing" as "packing" | "sending" | "unpacking",
    packId: null as string | null,
    takeId: null as string | null,
    stopped: false,
    cancelSent: false,
    cancelPack: null as ((dropped: boolean) => void) | null,
  };
  activeSend = mine;

  const [first, ...rest] = initialQueue;
  set({
    clone: {
      machine,
      name: there.name,
      address: project,
      branch: null,
      id: null,
      path: null,
      said: [],
      done: null,
      problem: null,
      stopping: false,
      forDraft,
      localDir: project,
      send: {
        phase: "packing",
        folder: first!,
        sent: 0,
        size: 0,
        waiting: rest,
        project,
      },
    },
  });

  const stillActive = () =>
    sendSerial === mySerial && !mine.stopped && state.clone?.send != null && state.clone.done === null && state.clone.problem === null;

  const fail = (sentence: string) => {
    const flow = state.clone;
    if (sendSerial === mySerial && flow?.send != null && flow.done === null && flow.problem === null) {
      set({ clone: { ...flow, stopping: false, problem: sentence } });
    }
  };

  const addSaid = (line: string) => {
    const flow = state.clone;
    if (sendSerial === mySerial && flow?.send != null && flow.done === null && flow.problem === null) {
      set({ clone: { ...flow, said: withSaid(flow.said, line) } });
    }
  };

  // Before anything is packed, ask the other computer once for its projects folder.
  let queue = initialQueue;
  try {
    const response = await ask({ folders: { path: null } }, machine);
    if (!stillActive()) return;
    if (has(response, "folders")) {
      const list = response.folders;
      const projectName = folderName(project);
      if (isThere(projectName, list)) {
        fail(alreadyThereWords(projectName, list.path, there.name));
        return;
      }
      const kept: string[] = [];
      for (let i = 0; i < initialQueue.length; i += 1) {
        const dir = initialQueue[i]!;
        const isProject = i === initialQueue.length - 1;
        if (!isProject && isThere(folderName(dir), list)) {
          addSaid(skippedLine(folderName(dir), there.name));
        } else {
          kept.push(dir);
        }
      }
      queue = kept;
    }
  } catch {
    if (!stillActive()) return;
  }

  const api = await backend();
  for (let i = 0; i < queue.length; i += 1) {
    if (!stillActive()) return;
    const folder = queue[i]!;
    const waiting = queue.slice(i + 1);
    const isProject = i === queue.length - 1;
    const name = folderName(folder);
    const problemFor = (sentence: string) => (isProject || mine.stopped ? sentence : besideProblem(name, sentence));

    {
      const flow = state.clone;
      if (sendSerial !== mySerial || flow?.send == null) return;
      set({
        clone: {
          ...flow,
          id: null,
          send: { phase: "packing", folder, sent: 0, size: 0, waiting, project },
        },
      });
    }

    let packId: string | null = null;
    let packDropped = false;
    const dropPack = () => {
      if (packId === null || packDropped) return;
      packDropped = true;
      const idToDrop = packId;
      if (mine.packId === idToDrop) mine.packId = null;
      ask({ project_pack_drop: { id: idToDrop } }, null).catch(() => undefined);
    };

    try {
      // 1. Packing
      let resolvePack!: (end: { about?: ProjectSent | null; error?: string | null }) => void;
      const packDone = new Promise<{ about?: ProjectSent | null; error?: string | null }>((resolve) => {
        resolvePack = resolve;
      });
      packWaiting = { serial: mySerial, id: null, early: [], resolve: resolvePack };
      mine.phase = "packing";
      mine.cancelPack = (dropped) => {
        if (dropped) packDropped = true;
        const w = packWaiting?.serial === mySerial ? packWaiting : null;
        if (w !== null) packWaiting = null;
        w?.resolve({ error: SEND_STOPPED });
      };

      let packResp: Response;
      try {
        packResp = await ask({ project_pack: { cwd: folder } }, null);
      } catch (err) {
        if (packWaiting?.serial === mySerial) packWaiting = null;
        mine.cancelPack = null;
        if (stillActive()) fail(problemFor(messageOf(err)));
        return;
      }

      if (!has(packResp, "project_pack")) {
        if (packWaiting?.serial === mySerial) packWaiting = null;
        mine.cancelPack = null;
        if (stillActive()) fail(problemFor(needsNewer("Copying a project from this PC")));
        return;
      }

      packId = packResp.project_pack.id;
      mine.packId = packId;

      if (!stillActive()) {
        if (packWaiting?.serial === mySerial) packWaiting = null;
        mine.cancelPack = null;
        return;
      }

      if (packWaiting !== null && packWaiting.serial === mySerial) {
        packWaiting.id = packId;
        const early = packWaiting.early;
        packWaiting.early = [];
        for (const note of early) packHeard(note);
      }

      const packed = await packDone;
      mine.cancelPack = null;
      if (packWaiting?.serial === mySerial) packWaiting = null;

      if (!stillActive()) return;

      if (packed.about == null) {
        const sentence = (packed.error ?? "").trim() || `${name} could not be packed.`;
        fail(problemFor(sentence));
        return;
      }
      const about = packed.about;

      // 2. Sending
      const take = takeId();
      mine.phase = "sending";
      mine.takeId = take;
      mine.cancelSent = false;
      let resolveUnpack!: (end: { path?: string | null; error?: string | null }) => void;
      const unpackDone = new Promise<{ path?: string | null; error?: string | null }>((resolve) => {
        resolveUnpack = resolve;
      });
      unpackWaiting = { serial: mySerial, machine, id: take, resolve: resolveUnpack };

      {
        const flow = state.clone;
        if (sendSerial !== mySerial || flow?.send == null) return;
        set({
          clone: {
            ...flow,
            id: take,
            send: { ...flow.send, phase: "sending", sent: 0, size: about.size },
          },
        });
      }

      let destPath: string;
      try {
        destPath = await api.sendProject(machine, packId, take, about, null);
      } catch (err) {
        if (unpackWaiting?.serial === mySerial) unpackWaiting = null;
        mine.takeId = null;
        const sentence = messageOf(err);
        if (!isProject && !mine.stopped && sentence.includes("is already there and holds something")) {
          if (stillActive()) addSaid(skippedLine(name, there.name));
          continue;
        }
        if (sendSerial === mySerial) fail(problemFor(sentence));
        return;
      }

      if (sendSerial !== mySerial) {
        // Closed or replaced right as the last piece arrived: give up unpacking there.
        if (!mine.cancelSent) {
          mine.cancelSent = true;
          ask({ project_clone_cancel: { id: take } }, machine).catch(() => undefined);
        }
        if (unpackWaiting?.serial === mySerial) unpackWaiting = null;
        return;
      }

      // 3. Unpacking
      mine.phase = "unpacking";
      {
        const flow = state.clone;
        if (flow?.send == null) return;
        set({
          clone: {
            ...flow,
            path: destPath,
            send: { ...flow.send, phase: "unpacking", sent: 0, size: 0 },
          },
        });
      }

      if (mine.stopped && !mine.cancelSent) {
        mine.cancelSent = true;
        ask({ project_clone_cancel: { id: take } }, machine).catch(() => undefined);
      }

      const unpacked = await unpackDone;
      mine.takeId = null;
      if (unpackWaiting?.serial === mySerial) unpackWaiting = null;

      if (sendSerial !== mySerial) return;

      const finalPath = typeof unpacked.path === "string" && unpacked.path !== "" ? unpacked.path : null;
      if (finalPath === null) {
        const sentence = (unpacked.error ?? "").trim() || "The project could not be unpacked.";
        fail(problemFor(sentence));
        return;
      }

      if (isProject) {
        const flow = state.clone;
        if (flow === null) return;
        set({ clone: { ...flow, stopping: false, done: finalPath } });
        if (flow.machine !== null && flow.localDir != null) {
          linkLocalProjectToRemote(flow.machine, flow.localDir, finalPath);
        }
        if (flow.forDraft) {
          queueMicrotask(() => (flow.machine === null || flow.machine in state.machines) && chooseProject(finalPath, flow.machine));
        }
        void loadProjects(machine);
      }
    } finally {
      dropPack();
      mine.cancelPack = null;
      mine.takeId = null;
    }
  }
  if (activeSend?.serial === mySerial) activeSend = null;
}

// ───────────────────────── a project's set-up command ─────────────────────────

/** Let a project's set-up command (exactly this text) run in each new copy of it. Only that project's entry changes. */
export function allowSetup(root: string, command: string): void {
  changeSettings({ trusted_setup: trustedWith(state.settings?.trusted_setup, root, command) });
}

/** Stop a project's set-up command from running in new copies. Only that project's entry changes. */
export function stopAllowingSetup(root: string): void {
  changeSettings({ trusted_setup: trustedWith(state.settings?.trusted_setup, root, null) });
}

// ───────────────────────── usage of all the computers ─────────────────────────

/** The usage of the computers that were asked, as one, and what could not be counted. */
export interface UsageEverywhere {
  history: MergedUsage;
  /** The names of the computers that were counted, this one first. */
  counted: string[];
  notCounted: NotCounted[];
}

/** Why a computer's usage cannot be asked for right now, in a few words; `null`: it can be. */
function notAskable(machine: MachineState): string | null {
  if (answersItself(machine)) return null;
  if (readsCopy(machine)) return machine.closed ? "it is closed to other devices" : "it is off";
  return awayKind(machine) === "off" ? "it is off" : "it cannot be reached right now";
}

/**
 * What was used in the last `days` days on the computers the choice names
 * (`all`, `here`, or another computer's id), the same account on two
 * computers as one line. Rejects with a sentence only when this computer
 * alone was asked, and it could not say.
 */
export async function loadUsageEverywhere(days: number, filter: string): Promise<UsageEverywhere> {
  const chosen = searchedBy(filterNow(filter, state.machines), state.machines);
  const { others } = chosen;
  const here = chosen.here && nobodyHere(state) === null;
  const own = hereName(state);
  const parts: (UsageFrom | null)[] = [];
  const notCounted: NotCounted[] = [];
  const asked: Promise<void>[] = [];
  if (here) {
    const at = parts.push(null) - 1;
    const local = loadUsage(days).then((history) => {
      parts[at] = { name: own, history, accounts: state.accounts };
    });
    if (others.length === 0) {
      await local;
      return { history: mergeUsage(parts.filter((part): part is UsageFrom => part !== null)), counted: [own], notCounted };
    }
    asked.push(local.catch(() => void notCounted.push({ name: own, why: "it could not say what it used" })));
  }
  for (const machine of others) {
    const why = notAskable(machine);
    if (why !== null) {
      notCounted.push({ name: machine.name, why });
      continue;
    }
    const at = parts.push(null) - 1;
    asked.push(
      ask({ usage_history: { days } }, machine.id).then(
        (response) => {
          if (!has(response, "usage_history")) throw new Error(needsNewer("The usage history"));
          const history = response.usage_history;
          parts[at] = {
            name: machine.name,
            history: { days: Array.isArray(history.days) ? history.days : [], totals: Array.isArray(history.totals) ? history.totals : [] },
            accounts: state.machines[machine.id]?.accounts ?? machine.accounts,
          };
        },
        () => void notCounted.push({ name: machine.name, why: "it could not say what it used" }),
      ),
    );
  }
  await Promise.all(asked);
  const counted = parts.filter((part): part is UsageFrom => part !== null);
  return { history: mergeUsage(counted), counted: counted.map((part) => part.name), notCounted };
}

/** What the user's computers have in common, as Connect holds it. Rejects with a sentence. */
export async function loadShared(): Promise<SharedOverview> {
  api ??= await backend();
  try {
    return await api.connectShared();
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/** Make a kept version (its id) the one all the user's computers have. Resolves with the set then; rejects with a sentence. */
export async function chooseKeptVersion(id: string): Promise<SharedOverview> {
  api ??= await backend();
  try {
    return await api.connectSharedUse(id);
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/** Throw a kept version away for good. Resolves with the set then; rejects with a sentence. */
export async function dropKeptVersion(id: string): Promise<SharedOverview> {
  api ??= await backend();
  try {
    return await api.connectSharedDrop(id);
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/** The window came to the front, or the network changed: have the connection to Connect checked now. */
export function probeConnect(): void {
  // On a phone the app came to the front: back from Android's installer (the person said no, or
  // nothing happened), and a newer Octet is asked of Connect again.
  if (onPhone() && state.connect?.joined != null) {
    if (state.update.phase === "asked") setUpdate({ phase: "idle" });
    run(checkForUpdate(false));
    // Notifications may have been switched off in Android's settings meanwhile.
    void loadStayConnected();
  }
  // (On a phone: perhaps a tap on one of its notifications brought it to the front.)
  if (onPhone()) run(openTapped());
  if (state.connect?.joined == null) return;
  void backend().then((program) => program.connectProbe().catch(() => undefined));
}

// ───────────────────────── the phone: notifications while Octet is not on the screen ─────────────────────────

/** What the phone says when Android does not let Octet show notifications. */
export const NOTIFICATIONS_REFUSED =
  "Android does not let Octet show notifications. To allow them, open Android's Settings, then Apps → Octet → Notifications, and switch this on again.";

/**
 * On a phone: whether it stays connected for notifications; `null` elsewhere (and from an older
 * phone app). Asked when Settings opens and when the app comes to the front: when Android no
 * longer lets Octet show notifications, the phone turns it off and says `refused`.
 */
export async function loadStayConnected(): Promise<StayConnected | null> {
  if (!onPhone()) return null;
  try {
    api ??= await backend();
    const asked = await api.stayConnected();
    // Off because Android refused: the way to allow it stays said until the person changes the switch.
    const stay = !asked.on && state.stay?.refused === true ? { on: false, refused: true } : asked;
    set({ stay });
    return stay;
  } catch {
    return null;
  }
}

/** On a phone: switch it on (Android asks whether Octet may show notifications) or off. Rejects with a sentence. */
export async function changeStayConnected(on: boolean): Promise<StayConnected> {
  api ??= await backend();
  try {
    const stay = await api.setStayConnected(on);
    set({ stay });
    return stay;
  } catch (err) {
    throw new Error(messageOf(err));
  }
}

/** How long the thread a tap asked for is waited for (its machine's list may still be on its way). */
export const TAP_WAIT_MS = 10_000;
/** Counts the taps: a newer one ends the wait for an older one. */
let taps = 0;

/**
 * On a phone: when a tap on one of its notifications opened the app, put that
 * thread of that machine on screen, once the page has it. When the thread or
 * the machine is gone (or the person goes elsewhere meanwhile), the app just
 * stays where it is.
 */
export async function openTapped(): Promise<void> {
  if (!onPhone()) return;
  let tap: NotificationTap | null;
  try {
    api ??= await backend();
    tap = await api.notificationOpened();
  } catch {
    return;
  }
  if (tap === null || tap.thread === null) return;
  const mine = ++taps;
  const { machine, thread } = tap;
  // (Not the thread of last time, then: neither now nor when the first list arrives.)
  reopening = null;
  reopened = true;
  const before = state.selected;
  // A thread of the machine that stands in is this computer's on the page.
  const there = () => thread in state.threads && (state.home[thread] ?? standInOf(state)?.id ?? null) === machine;
  for (let waited = 0; waited <= TAP_WAIT_MS; waited += 100) {
    if (mine !== taps || state.selected !== before) return;
    if (there()) {
      selectThread(thread);
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

const CONNECT_NEEDS_NEWER = "Octet Connect needs a newer version of Octet. It works once Octet has updated itself.";

/**
 * Join a Connect with the pairing link from the computer it runs on. Resolves
 * with `null` when this computer has joined, else with the sentence saying
 * why not. The link is handed to the program and kept nowhere.
 */
export async function joinConnect(link: string, name: string): Promise<string | null> {
  try {
    api ??= await backend();
    adoptConnect(await api.connectJoin(link.trim(), name.trim() === "" ? null : name.trim()));
    return null;
  } catch (err) {
    return isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err);
  }
}

/** Take this computer out of its Connect. Resolves like `joinConnect`. */
export async function leaveConnect(): Promise<string | null> {
  try {
    api ??= await backend();
    adoptConnect(await api.connectLeave());
    // (On a phone the switch went off with it; joined again, it starts afresh.)
    set({ stay: null });
    return null;
  } catch (err) {
    return isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err);
  }
}

/** The devices that may come into the Connect. Rejects with a sentence. */
export async function loadDevices(): Promise<ConnectDevice[]> {
  api ??= await backend();
  return api.connectDevices();
}

/** Remove a device from the Connect. Resolves with the ones that are left; rejects with a sentence. */
export async function removeDevice(id: string): Promise<ConnectDevice[]> {
  api ??= await backend();
  return api.connectRemoveDevice(id);
}

/**
 * A pairing link for a new device (`look`: it may only look), with its QR
 * code. Rejects with a sentence. Nothing of it is kept here: whoever asked
 * holds it while it is shown, and forgets it when it is closed.
 */
export async function pairDevice(look: boolean): Promise<ConnectPairing> {
  api ??= await backend();
  try {
    return await api.connectPair(look);
  } catch (err) {
    throw new Error(isUnknownCommand(err) ? CONNECT_NEEDS_NEWER : messageOf(err));
  }
}

/**
 * The folders inside a folder of another computer, for choosing where a
 * thread works there (`null`: where it starts from). Rejects with that
 * computer's sentence.
 */
export async function loadFolders(machine: string, path: string | null): Promise<FolderList> {
  const response = await ask({ folders: { path } }, machine);
  if (!has(response, "folders")) throw new Error("That computer did not list its folders.");
  return response.folders;
}

/** The folders inside a folder of this computer (for the folders beside a project). Rejects with the engine's sentence. */
export async function loadFoldersHere(path: string | null): Promise<FolderList> {
  const response = await ask({ folders: { path } }, null);
  if (!has(response, "folders")) throw new Error("This computer did not list its folders.");
  return response.folders;
}

const NO_ACCOUNTS: readonly Account[] = [];
const NO_MODELS: readonly ProviderCatalog[] = [];
const NO_PROFILES: readonly Profile[] = [];

/** The accounts of a computer's engine; `null`: this computer's. */
export function accountsOf(from: State, machine: string | null): readonly Account[] {
  return machine === null ? from.accounts : (from.machines[machine]?.accounts ?? NO_ACCOUNTS);
}

/** The models a computer's engine offers; `null`: this computer's. */
export function catalogOf(from: State, machine: string | null): readonly ProviderCatalog[] {
  return machine === null ? from.catalog : (from.machines[machine]?.catalog ?? NO_MODELS);
}

/** Re-probe a computer's signed-in CLIs / API keys for its model list on demand. */
export async function refreshCatalog(machine: string | null = machineOnScreen(state)): Promise<void> {
  try {
    const response = await ask({ catalog: { refresh: true } }, machine);
    if (!has(response, "catalog")) return;
    if (machine === null) {
      set({ catalog: response.catalog });
    } else {
      const known = state.machines[machine];
      if (known !== undefined) {
        set({ machines: { ...state.machines, [machine]: { ...known, catalog: response.catalog } } });
      }
    }
  } catch (err) {
    toast("error", messageOf(err));
  }
}

/**
 * Quietly ask a computer's engine to check whether its cached model list is
 * stale or its CLI binary updated, refreshing in the background if needed.
 */
export async function checkCatalog(machine: string | null = machineOnScreen(state)): Promise<void> {
  if (machine !== null) {
    const known = state.machines[machine];
    if (known === undefined || readsCopy(known)) return;
  }
  try {
    const response = await ask({ catalog: { refresh: false } }, machine);
    if (!has(response, "catalog")) return;
    if (machine === null) {
      set({ catalog: response.catalog });
    } else {
      const known = state.machines[machine];
      if (known !== undefined) {
        set({ machines: { ...state.machines, [machine]: { ...known, catalog: response.catalog } } });
      }
    }
  } catch {
    // Opening the model picker must stay quiet if the engine is unreachable.
  }
}

/** The Model Profiles of a computer; `null`: this computer's. */
export function profilesOf(from: State, machine: string | null): readonly Profile[] {
  return machine === null ? from.profiles : (from.machines[machine]?.profiles ?? NO_PROFILES);
}

/** The other computer a thread lives on, as this window knows it; `undefined` for a thread of this computer. */
export function machineOf(from: State, thread: string | null): MachineState | undefined {
  return thread === null ? undefined : from.machines[from.home[thread] ?? ""];
}

/** The choice of the thread list that is in force. */
export function machineFilterNow(from: State): string {
  return filterNow(from.machineFilter, from.machines);
}

/** Whether a new thread can be started on another computer from here right now. */
export function offersRunsOn(from: State): boolean {
  return runChoices(from.connect, from.machines).length > 0;
}

// ───────────────────────── terminals ─────────────────────────

/** One piece of what a terminal printed (base64), with its number. */
export interface TerminalPiece {
  id: string;
  data: string;
  seq?: number;
}

const terminalListeners = new Set<(piece: TerminalPiece) => void>();

/** Hear what the terminals this window follows print. */
export function onTerminalOutput(listener: (piece: TerminalPiece) => void): () => void {
  terminalListeners.add(listener);
  return () => terminalListeners.delete(listener);
}

/** All the terminals that are open (at start and after reconnecting). */
async function loadTerminals(): Promise<void> {
  try {
    const response = await ask({ terminals: {} });
    // (The terminals of the other computers' threads stay as they are.)
    if (has(response, "terminals")) {
      set({ terminals: withMachineTerminals(state.terminals, state.home, null, response.terminals) });
    }
  } catch {
    // An engine from before terminals has none.
    set({ terminals: withMachineTerminals(state.terminals, state.home, null, []) });
  }
}

/** The engine said which terminals a thread has now. */
function terminalsChanged(thread: string, list: readonly TerminalInfo[]): void {
  const { [thread]: _before, ...others } = state.terminals;
  if (list.length > 0) {
    set({ terminals: { ...others, [thread]: list } });
    return;
  }
  // The last one was closed: its place on the screen goes with it.
  const patch: Partial<State> = { terminals: others };
  if (state.terminalsOpening[thread] !== true) {
    const { [thread]: _shown, ...shown } = state.terminalsShown;
    patch.terminalsShown = shown;
  }
  set(patch);
}

/** Open one more terminal in a thread's folder and put it in front. */
export async function openTerminal(thread: string): Promise<boolean> {
  if (state.terminalsOpening[thread] === true) return false;
  // An engine that has no terminals is not asked for one.
  const machine = state.home[thread] ?? null;
  if ((machine !== null || state.capabilities !== null) && !can(state, "terminals", machine)) {
    toast("error", needsNewer("Opening a terminal"));
    return false;
  }
  set({ terminalsOpening: { ...state.terminalsOpening, [thread]: true } });
  try {
    // The size is set to what fits as soon as it is on screen.
    const response = await ask({ terminal_open: { thread, cols: 100, rows: 24 } });
    if (!has(response, "terminal")) return false;
    const opened = response.terminal;
    const list = state.terminals[thread] ?? [];
    set({
      // The engine tells every window too; whichever comes first.
      terminals: list.some((terminal) => terminal.id === opened.id)
        ? state.terminals
        : { ...state.terminals, [thread]: [...list, opened] },
      terminalInFront: { ...state.terminalInFront, [thread]: opened.id },
    });
    return true;
  } catch (err) {
    toast("error", isTooOld(err) ? needsNewer("Opening a terminal") : messageOf(err));
    return false;
  } finally {
    const { [thread]: _done, ...rest } = state.terminalsOpening;
    set({ terminalsOpening: rest });
  }
}

/** Show or hide a thread's terminals. Showing them opens one when there is none. */
export function showTerminals(thread: string, shown: boolean): void {
  const { [thread]: _was, ...others } = state.terminalsShown;
  set({ terminalsShown: shown ? { ...others, [thread]: true } : others });
  if (!shown || (state.terminals[thread]?.length ?? 0) > 0) return;
  run(
    openTerminal(thread).then((opened) => {
      // Nothing to show after all.
      if (!opened && (state.terminals[thread]?.length ?? 0) === 0) {
        const { [thread]: _shown, ...rest } = state.terminalsShown;
        set({ terminalsShown: rest });
      }
    }),
  );
}

export function bringTerminalToFront(thread: string, id: string): void {
  set({ terminalInFront: { ...state.terminalInFront, [thread]: id } });
}

/**
 * Start following a terminal: what it printed lately (pieces of base64) and
 * the number of the last piece. `null` when it is not open any more.
 */
export async function followTerminal(id: string): Promise<{ output: string[]; seq: number } | null> {
  try {
    const response = await ask({ terminal_attach: { id } });
    if (!has(response, "terminal_attached")) return null;
    return { output: response.terminal_attached.output, seq: response.terminal_attached.seq ?? 0 };
  } catch {
    return null;
  }
}

/** What was typed, per terminal, that has not been sent yet. */
const typed = new Map<string, string>();
const typing = new Set<string>();

/**
 * Pass on what was typed. One piece is sent at a time, so that the keys
 * arrive in the order they were pressed; what is typed meanwhile goes
 * together in the next piece.
 */
export function typeInTerminal(id: string, text: string): void {
  typed.set(id, (typed.get(id) ?? "") + text);
  if (typing.has(id)) return;
  typing.add(id);
  void (async () => {
    try {
      for (let next = typed.get(id); next !== undefined && next !== ""; next = typed.get(id)) {
        typed.delete(id);
        await ask({ terminal_input: { id, text: next } });
      }
    } catch {
      // The terminal has closed: there is nobody to type to.
      typed.delete(id);
    } finally {
      typing.delete(id);
    }
  })();
}

export function resizeTerminal(id: string, cols: number, rows: number): void {
  ask({ terminal_resize: { id, cols, rows } }).catch(() => undefined);
}

export function closeTerminal(id: string): void {
  run(ask({ terminal_close: { id } }));
}

// ───────────────────────── a thread's browser ─────────────────────────
//
// The browser runs on the thread's computer (its helper, `octet __browser`);
// this window only watches it, and while the person has it, passes on what
// they do. Pictures go straight to the pane that follows a tab
// (`onBrowserFrame`) and are kept nowhere. What is typed is passed on and
// kept nowhere either: not in the state, not in a log.

/** A picture of a tab, as it arrives. */
export type BrowserFrame = Extract<Notification, { browser_frame: unknown }>["browser_frame"];

const frameListeners = new Set<(frame: BrowserFrame) => void>();

/** Hear the pictures of the tabs this window follows. */
export function onBrowserFrame(listener: (frame: BrowserFrame) => void): () => void {
  frameListeners.add(listener);
  return () => frameListeners.delete(listener);
}

/** The connection a thread's requests go over: its computer's, else this one's (counted, as for terminals). */
export function connectionOf(from: State, thread: string): number {
  return machineOf(from, thread)?.connection ?? from.connection;
}

const NO_BROWSER: BrowserOf = { tabs: [], current: null, state: null, heard: 0 };

/** A thread's browser as this window knows it. */
export function browserOf(from: State, thread: string): BrowserOf {
  return from.browsers[thread] ?? NO_BROWSER;
}

function changeBrowser(thread: string, change: Partial<BrowserOf>): void {
  set({ browsers: { ...state.browsers, [thread]: { ...browserOf(state, thread), ...change } } });
}

function setProblem(thread: string, text: string | null): void {
  if (text === null) {
    if (thread in state.browserProblem) set({ browserProblem: without(state.browserProblem, [thread]) });
    return;
  }
  set({ browserProblem: { ...state.browserProblem, [thread]: text } });
}

/** Forget the sentence the pane shows about something that was refused. */
export function clearBrowserProblem(thread: string): void {
  setProblem(thread, null);
}

/** Whether a thread's engine has a browser to offer (an engine from before it has not). */
export function canBrowse(from: State, thread: string): boolean {
  return can(from, "browser", from.home[thread] ?? null);
}

/** Whether a remote Connect machine supports loopback port forwarding (`port_forward`). */
export function canPortForward(from: State, machine: string | null | undefined): boolean {
  if (machine === null || machine === undefined || machine === "") return false;
  return can(from, "port_forward", machine);
}

/** Start (or reuse) a local loopback forwarder to `port` on remote Connect machine `machine`. */
export async function portForwardStart(machine: string, port: number): Promise<number> {
  api ??= await backend();
  return api.portForwardStart(machine, port);
}

/** Stop forwarding `port` on remote Connect machine `machine`. */
export async function portForwardStop(machine: string, port: number): Promise<void> {
  api ??= await backend();
  await api.portForwardStop(machine, port).catch(() => undefined);
}

/** Ask a thread's engine for its tabs and the state of its browser (when the pane opens, and on every new connection). */
export async function loadBrowser(thread: string): Promise<void> {
  if (!canBrowse(state, thread)) return;
  const heard = connectionOf(state, thread);
  try {
    const response = await ask({ browser_tabs: { thread } });
    if (!has(response, "browser_tabs")) return;
    const { tabs, current, state: now } = response.browser_tabs;
    changeBrowser(thread, { tabs: tabs ?? [], current: current ?? null, state: now, heard });
  } catch {
    // Not reached, or an engine that cannot say: the pane says what it knows of the computer.
    changeBrowser(thread, { heard });
  }
}

/** Whether a thread's engine can say which servers the thread's programs run. */
export function canListServers(from: State, thread: string): boolean {
  return can(from, "browser_servers", from.home[thread] ?? null);
}

/** Whether a thread's engine has *Keep me signed in here*. */
export function canKeepSignIns(from: State, thread: string): boolean {
  return can(from, "browser_kept", from.home[thread] ?? null);
}

const NO_SERVERS: readonly LocalServer[] = [];

/** The servers the thread's programs ran when they were last asked. */
export function localServersOf(from: State, thread: string): readonly LocalServer[] {
  return from.browserServers[thread] ?? NO_SERVERS;
}

/**
 * Ask which servers the thread's programs run now, on its computer (the pane
 * does every few seconds while it shows them). `null`: it could not be asked;
 * what was known goes, so that nothing stale is offered.
 */
export async function loadBrowserServers(thread: string): Promise<readonly LocalServer[] | null> {
  if (!canListServers(state, thread)) return null;
  let servers: LocalServer[] | null = null;
  try {
    const response = await ask({ browser_servers: { thread } });
    if (has(response, "browser_servers")) servers = response.browser_servers.servers ?? [];
  } catch {
    servers = null;
  }
  const before = state.browserServers[thread];
  if (servers === null) {
    if (before !== undefined) set({ browserServers: without(state.browserServers, [thread]) });
  } else if (before === undefined || JSON.stringify(before) !== JSON.stringify(servers)) {
    set({ browserServers: { ...state.browserServers, [thread]: servers } });
  }
  return servers;
}

/** *Keep me signed in here* on or off for the thread; the state that comes says so. Resolves with whether it was done. */
export async function keepSignedIn(thread: string, keep: boolean): Promise<boolean> {
  return (await act(thread, { browser_keep: { thread, keep } })) !== null;
}

/** Forget the sign-ins kept for the thread's project. Resolves with whether it was done. */
export async function forgetSignIns(thread: string): Promise<boolean> {
  return (await act(thread, { browser_forget: { thread } })) !== null;
}

// ── which browser a computer uses, and Google's browser downloaded for it ──

/** Whether a thread's engine can say which browser it uses and download one (capability `browser_download`). */
export function canSetUpBrowser(from: State, thread: string): boolean {
  return can(from, "browser_download", from.home[thread] ?? null);
}

/** Which browser the thread's computer uses, as this window knows it. */
export function browserSetupOf(from: State, thread: string): BrowserSetup {
  return from.browserSetup[from.home[thread] ?? ""] ?? NO_SETUP;
}

function changeSetup(machine: string | null, change: (before: BrowserSetup) => BrowserSetup): void {
  const key = machine ?? "";
  set({ browserSetup: { ...state.browserSetup, [key]: change(state.browserSetup[key] ?? NO_SETUP) } });
}

function statusHeard(machine: string | null, status: BrowserStatus, heard: number): void {
  changeSetup(machine, (before) => withStatus(before, status, heard));
  // A browser is there now: the sentence that there was none is old.
  if (status.using !== null && status.using !== undefined) {
    const stale = Object.entries(state.browserProblem)
      .filter(([thread, text]) => (state.home[thread] ?? null) === machine && text.startsWith(NO_BROWSER_SAID))
      .map(([thread]) => thread);
    if (stale.length > 0) set({ browserProblem: without(state.browserProblem, stale) });
  }
}

/** Ask the thread's computer which browser it uses (when the pane shows no page, on every new connection, and with *Check again*). */
export async function loadBrowserStatus(thread: string): Promise<void> {
  await loadStatusOn(state.home[thread] ?? null);
}

async function loadStatusOn(machine: string | null): Promise<void> {
  if (!can(state, "browser_download", machine)) return;
  const heard = machine === null ? state.connection : (state.machines[machine]?.connection ?? state.connection);
  changeSetup(machine, (before) => ({ ...before, asking: true }));
  try {
    const response = await ask({ browser_status: {} }, machine);
    if (has(response, "browser_status")) statusHeard(machine, response.browser_status, heard);
  } catch (err) {
    changeSetup(machine, (before) => ({ ...before, heard, problem: messageOf(err) }));
  } finally {
    changeSetup(machine, (before) => ({ ...before, asking: false }));
  }
}

/** Download the browser Octet offers onto the thread's computer (the person pressed the button). Never sent twice. */
export async function installBrowser(thread: string): Promise<void> {
  const machine = state.home[thread] ?? null;
  const heard = connectionOf(state, thread);
  changeSetup(machine, (before) => ({ ...before, problem: null }));
  try {
    const response = await ask({ browser_install: {} }, machine);
    if (has(response, "browser_status")) statusHeard(machine, response.browser_status, heard);
  } catch (err) {
    changeSetup(machine, (before) => ({ ...before, problem: messageOf(err) }));
  }
}

/** Stop the download under way on the thread's computer. */
export async function cancelBrowserInstall(thread: string): Promise<void> {
  const machine = state.home[thread] ?? null;
  try {
    await ask({ browser_install_cancel: {} }, machine);
  } catch (err) {
    changeSetup(machine, (before) => ({ ...before, problem: messageOf(err) }));
  }
}

/** A computer's download ended: which browser it uses now is asked again. */
function browserInstallEnded(machine: string | null): void {
  void loadStatusOn(machine);
}

/** Show this tab of the thread's browser in the pane. */
export function chooseBrowserTab(thread: string, tab: string): void {
  set({ browserTab: { ...state.browserTab, [thread]: tab } });
}

/**
 * Something that acts on the browser, which is never sent twice: when it
 * fails, or its answer is lost, the pane says the sentence and nothing is
 * sent again by itself.
 */
async function act(thread: string, req: Request): Promise<Response | null> {
  setProblem(thread, null);
  try {
    return await ask(req);
  } catch (err) {
    setProblem(thread, messageOf(err));
    return null;
  }
}

/**
 * Open a page in a new tab of the thread's browser: the address as typed
 * (`addressbar.ts` makes an address, or a search, of it). The thread's first
 * page can be opened while the AI has the browser: it gives the browser to
 * the person. Resolves with whether it opened.
 */
export async function openInBrowser(thread: string, address: string): Promise<boolean> {
  if (state.browserOpening[thread] === true) return false;
  set({ browserOpening: { ...state.browserOpening, [thread]: true } });
  try {
    const response = await act(thread, { browser_open: { thread, address } });
    if (response === null || !has(response, "browser_tab")) return false;
    const { tab, load } = response.browser_tab;
    const list = browserOf(state, thread).tabs;
    // The engine tells every window too; whichever comes first.
    if (!list.some((known) => known.id === tab.id)) changeBrowser(thread, { tabs: [...list, tab] });
    chooseBrowserTab(thread, tab.id);
    const said = loadLine(load, address);
    if (said !== null) setProblem(thread, said);
    return true;
  } finally {
    set({ browserOpening: without(state.browserOpening, [thread]) });
  }
}

/** Take the thread's browser over (`take`), or hand it back to the AI. */
export async function takeBrowser(thread: string, take: boolean): Promise<void> {
  await act(thread, { browser_control: { thread, take } });
}

/** Go back, forward, load again, or to an address. */
export async function goInBrowser(thread: string, tab: string, go: BrowserGo): Promise<void> {
  await act(thread, { browser_go: { thread, tab, go } });
}

export async function closeBrowserTab(thread: string, tab: string): Promise<void> {
  await act(thread, { browser_close: { thread, tab } });
}

/** The size of the thread's pages and light or dark (what is left out stays). */
export async function setBrowserSize(
  thread: string,
  size: { width?: number; height?: number; mobile?: boolean; dark?: boolean },
): Promise<void> {
  await act(thread, { browser_set: { thread, ...size } });
}

// ── the browser's more (capability `browser_more`): stop, hard reload, zoom, find, a screenshot ──

/** Whether a thread's engine has stop, hard reload, zoom, find on page and a picture of the page. */
export function canBrowseMore(from: State, thread: string): boolean {
  return can(from, "browser_more", from.home[thread] ?? null);
}

/** Stop the tab's page loading (a page opened or loaded that was waiting answers then). */
export async function stopBrowserPage(thread: string, tab: string): Promise<void> {
  const response = await act(thread, { browser_go: { thread, tab, go: { stop: {} } } });
  // The tab as it is now (no longer loading), before the engine tells every window.
  if (response !== null && has(response, "browser_tab")) {
    const now = response.browser_tab.tab;
    const list = browserOf(state, thread).tabs;
    if (list.some((known) => known.id === now.id && known.loading === true)) {
      changeBrowser(thread, { tabs: list.map((known) => (known.id === now.id ? now : known)) });
    }
  }
}

/** The pages' zoom of the thread's browser, in percent (the engine takes the nearest level). */
export async function zoomBrowser(thread: string, percent: number): Promise<void> {
  await act(thread, { browser_set: { thread, zoom: percent } });
}

/**
 * Find `text` on the tab's page: `fresh` from the top, else the next
 * (`forward`) or previous match. `null`: it could not be asked (the pane
 * says why).
 */
export async function findInBrowser(thread: string, tab: string, text: string, forward: boolean, fresh: boolean): Promise<PageFound | null> {
  const response = await act(thread, { browser_find: { thread, tab, text, forward, fresh } });
  return response !== null && has(response, "browser_found") ? response.browser_found : null;
}

/** Clear what finding marked on the tab's page (the find bar closed). Nothing is said when it cannot be. */
export function stopFindingInBrowser(thread: string, tab: string): void {
  ask({ browser_find_stop: { thread, tab } }).catch(() => undefined);
}

/**
 * "Screenshot": a picture of the tab's page as shown, saved in the Pictures
 * folder of the computer this window is on (`Octet\<host> <date time>.png`),
 * then T3 Code's notice "Screenshot saved" with what can be done with it.
 */
export async function takeBrowserShot(thread: string, tab: string, url: string): Promise<void> {
  try {
    api ??= await backend();
    const response = await ask({ browser_shot: { thread, tab } });
    if (!has(response, "browser_shot")) throw new Error("The engine sent no picture.");
    const png = response.browser_shot.png;
    const path = await api.saveScreenshot(shotName(url, new Date()), png);
    toast("info", fileNameOf(path), { title: SHOT_SAVED, shot: { path, png } });
  } catch (err) {
    toast("error", messageOf(err), { title: SHOT_FAILED });
  }
}

/** "Copy image" of a saved screenshot: the program puts it on the clipboard (on Windows), else the page. Resolves with whether it was copied. */
export async function copyBrowserShot(png: string): Promise<boolean> {
  try {
    api ??= await backend();
    try {
      await api.copyImage(png);
      return true;
    } catch (err) {
      if (!isUnknownCommand(err) && !/left to the page/i.test(messageOf(err))) throw err;
    }
    if (!pageCopiesPictures()) throw new Error("this window cannot put a picture on the clipboard.");
    await navigator.clipboard.write([new ClipboardItem({ "image/png": pngBlob(png) })]);
    return true;
  } catch (err) {
    toast("error", `Could not copy the screenshot: ${messageOf(err)}`);
    return false;
  }
}

/** "Copy path" of a saved screenshot. Resolves with whether it was copied. */
export async function copyBrowserShotPath(path: string): Promise<boolean> {
  if (await copyText(path)) return true;
  toast("error", "Could not copy the screenshot's path: the clipboard cannot be reached.");
  return false;
}

/** "Show in folder" for a saved screenshot. */
export async function showBrowserShot(path: string): Promise<void> {
  try {
    api ??= await backend();
    await api.showScreenshot(path);
  } catch (err) {
    toast("error", messageOf(err));
  }
}

/** Answer the question a page asks: OK or Cancel, with the text for a prompt. */
export async function answerBrowserDialog(thread: string, tab: string, accept: boolean, text?: string): Promise<void> {
  await act(thread, { browser_dialog: { thread, tab, accept, ...(text !== undefined ? { text } : {}) } });
}

/**
 * Follow a tab as pictures of at most `width` × `height` (again with another
 * size when the pane's size changed). Resolves with whether it is followed.
 */
export async function followBrowser(thread: string, tab: string, width: number, height: number): Promise<boolean> {
  try {
    const response = await ask({ browser_attach: { thread, tab, width, height } });
    return has(response, "browser_tab");
  } catch {
    return false;
  }
}

export function unfollowBrowser(thread: string, tab: string): void {
  ask({ browser_detach: { thread, tab } }).catch(() => undefined);
}

/** A picture of a tab was taken in (drawn or not): the next may come. */
export function ackBrowserFrame(thread: string, tab: string, seq: number): void {
  ask({ browser_ack: { thread, tab, seq } }).catch(() => undefined);
}

/** What the person did in a tab, per thread, that has not been sent yet. Kept only until it is sent. */
const inputs = new Map<string, { tab: string; input: BrowserInput }[]>();
const sending = new Set<string>();

/** Whether a newer input can stand for the one before it: the pointer moved again, the wheel turned more. */
function joined(before: { tab: string; input: BrowserInput }, next: { tab: string; input: BrowserInput }): BrowserInput | null {
  if (before.tab !== next.tab) return null;
  const [a, b] = [before.input, next.input];
  if ("mouse" in a && "mouse" in b && a.mouse.action === "move" && b.mouse.action === "move" && a.mouse.button === b.mouse.button) return b;
  if ("wheel" in a && "wheel" in b) {
    return { wheel: { ...b.wheel, dx: a.wheel.dx + b.wheel.dx, dy: a.wheel.dy + b.wheel.dy } };
  }
  return null;
}

/**
 * Pass on what the person did in a tab (they have the browser). One input is
 * sent at a time, in order; a move of the pointer that waits is replaced by
 * the newer one, turns of the wheel that wait are added up. When one is
 * refused, what waits is dropped and the pane says why; nothing is sent again.
 */
export function browserInput(thread: string, tab: string, input: BrowserInput): void {
  const queue = inputs.get(thread) ?? [];
  const entry = { tab, input };
  const last = queue[queue.length - 1];
  const instead = last !== undefined ? joined(last, entry) : null;
  if (instead !== null) queue[queue.length - 1] = { tab, input: instead };
  else queue.push(entry);
  inputs.set(thread, queue);
  if (sending.has(thread)) return;
  sending.add(thread);
  void (async () => {
    let next = inputs.get(thread)?.shift();
    try {
      for (; next !== undefined; next = inputs.get(thread)?.shift()) {
        await ask({ browser_input: { thread, tab: next.tab, input: next.input } });
      }
    } catch (err) {
      inputs.delete(thread);
      // A move, a release or a turn of the wheel refused is not said (a click that made the page ask is
      // followed by its release, refused while the page asks): a press, a key or text is.
      const quiet = next !== undefined && ("wheel" in next.input || ("mouse" in next.input && next.input.mouse.action !== "press"));
      if (!quiet) setProblem(thread, messageOf(err));
    } finally {
      if (inputs.get(thread)?.length === 0) inputs.delete(thread);
      sending.delete(thread);
    }
  })();
}

// ───────────────────────── desktop computer use ─────────────────────────
//
// Computer Use runs strictly on the thread's engine (opt-in per machine);
// live preview frames go straight to active frame subscribers (`onComputerFrame`)
// with zero store state churn, and typed input is never kept in state or logs.

/** A live preview frame of a Computer Use window, as it arrives. */
export type ComputerFrame = Extract<Notification, { computer_frame: unknown }>["computer_frame"];

const computerFrameListeners = new Set<(frame: ComputerFrame) => void>();

/** Subscribe to live Computer Use preview frames (never kept in store state). */
export function onComputerFrame(listener: (frame: ComputerFrame) => void): () => void {
  computerFrameListeners.add(listener);
  return () => computerFrameListeners.delete(listener);
}

/**
 * Whether the engine owning `threadOrMachine` (a thread id, a Connect machine
 * id, or `null`/omitted for this computer) supports Computer Use (`computer_use`).
 */
export function canComputerUse(from: State, threadOrMachine?: string | null): boolean {
  if (threadOrMachine === undefined || threadOrMachine === null || threadOrMachine === "") {
    return can(from, COMPUTER_CAP, null);
  }
  if (threadOrMachine in from.threads || threadOrMachine in from.home) {
    return can(from, COMPUTER_CAP, from.home[threadOrMachine] ?? null);
  }
  return can(from, COMPUTER_CAP, threadOrMachine);
}

/** A thread's Computer Use state and window list (`Object.is`-stable fallback). */
export function computerOf(from: State, thread: string): ComputerOf {
  return from.computers[thread] ?? NO_COMPUTER;
}

/** A computer's Computer Use readiness and active status (`Object.is`-stable fallback). */
export function computerStatusOf(from: State, machine?: string | null): ComputerStatus | null {
  return from.computerStatuses[machine ?? ""] ?? null;
}

function changeComputer(thread: string, change: Partial<ComputerOf>): void {
  set({ computers: { ...state.computers, [thread]: { ...computerOf(state, thread), ...change } } });
}

/** Ask a computer's engine (`null`/omitted: this computer) for its Computer Use readiness and status. */
export async function loadComputerStatus(machine: string | null = null): Promise<ComputerStatus | null> {
  if (!can(state, COMPUTER_CAP, machine)) return null;
  try {
    const response = await ask({ computer_status: {} }, machine);
    if (!has(response, "computer_status")) return null;
    const status = response.computer_status;
    set({ computerStatuses: { ...state.computerStatuses, [machine ?? ""]: status } });
    return status;
  } catch {
    return null;
  }
}

/** Ask a thread's engine for its live Computer Use state. */
export async function loadComputerState(thread: string): Promise<ComputerState | null> {
  if (!canComputerUse(state, thread)) return null;
  const heard = connectionOf(state, thread);
  try {
    const response = await ask({ computer_state: { thread } });
    if (!has(response, "computer_state")) return null;
    const next = response.computer_state;
    changeComputer(thread, { state: next, heard, problem: null });
    return next;
  } catch (err) {
    changeComputer(thread, { heard, problem: messageOf(err) });
    return null;
  }
}

/** Ask a computer's engine for desktop windows visible to Computer Use. */
export async function loadComputerWindows(
  thread?: string | null,
  includeVirtual = false,
  machine?: string | null,
): Promise<readonly ComputerWindow[]> {
  const targetMachine = machine ?? (thread ? (state.home[thread] ?? null) : null);
  if (!can(state, COMPUTER_CAP, targetMachine)) return EMPTY_COMPUTER_WINDOWS;
  try {
    const response = await ask(
      {
        computer_windows: {
          ...(thread ? { thread } : {}),
          include_virtual: includeVirtual,
        },
      },
      targetMachine,
    );
    if (!has(response, "computer_windows")) return EMPTY_COMPUTER_WINDOWS;
    const list = response.computer_windows.windows;
    const windows = list.length > 0 ? list : EMPTY_COMPUTER_WINDOWS;
    if (thread) {
      changeComputer(thread, { windows, heard: connectionOf(state, thread), problem: null });
    }
    return windows;
  } catch (err) {
    if (thread) changeComputer(thread, { problem: messageOf(err) });
    return EMPTY_COMPUTER_WINDOWS;
  }
}

/** Start receiving live preview frames for `thread`'s Computer Use session. */
export async function followComputer(
  thread: string,
  width: number,
  height: number,
  window?: string | null,
): Promise<boolean> {
  if (!canComputerUse(state, thread)) return false;
  try {
    const response = await ask({
      computer_follow: {
        thread,
        ...(window ? { window } : {}),
        width: Math.max(1, Math.round(width)),
        height: Math.max(1, Math.round(height)),
      },
    });
    if (has(response, "computer_state")) {
      changeComputer(thread, {
        state: response.computer_state,
        heard: connectionOf(state, thread),
        problem: null,
      });
      return true;
    }
    return response === "ok";
  } catch (err) {
    changeComputer(thread, { problem: messageOf(err) });
    return false;
  }
}

/** Stop receiving live preview frames for `thread`'s Computer Use session. */
export function unfollowComputer(thread: string): void {
  if (!canComputerUse(state, thread)) return;
  ask({ computer_unfollow: { thread } }).catch(() => undefined);
}

/** Acknowledge receipt of live preview frame `seq` so the next frame may be sent. */
export function ackComputerFrame(thread: string, seq: number): void {
  ask({ computer_frame_ack: { thread, seq } }).catch(() => undefined);
}

/** Send a Computer Use control action (take over, hand back, pause, emergency stop, revoke app(s)). */
export async function controlComputer(
  thread: string,
  control: ComputerControlAction,
): Promise<ComputerState | null> {
  if (!canComputerUse(state, thread)) return null;
  changeComputer(thread, { problem: null });
  try {
    const response = await ask({ computer_control: { thread, control } });
    if (!has(response, "computer_state")) return null;
    const next = response.computer_state;
    changeComputer(thread, { state: next, heard: connectionOf(state, thread), problem: null });
    return next;
  } catch (err) {
    const msg = messageOf(err);
    changeComputer(thread, { problem: msg });
    toast("error", msg);
    return null;
  }
}

/** Forward direct pointer or keyboard input to `window` while taking over Computer Use. Never stored or logged. */
export async function sendComputerInput(
  thread: string,
  window: string,
  input: ComputerInput,
): Promise<boolean> {
  if (!canComputerUse(state, thread)) return false;
  try {
    await ask({ computer_input: { thread, window, input } });
    if (computerOf(state, thread).problem !== null) changeComputer(thread, { problem: null });
    return true;
  } catch (err) {
    const quiet = input.kind === "move" || input.kind === "scroll";
    if (!quiet) changeComputer(thread, { problem: messageOf(err) });
    return false;
  }
}

/** Start, stop, or inspect an isolated virtual desktop or sandbox backend on `machine` (`null`: this computer). */
export async function controlComputerSandbox(
  sandbox: ComputerSandboxAction,
  machine: string | null = null,
): Promise<ComputerStatus | null> {
  if (!can(state, COMPUTER_CAP, machine)) return null;
  try {
    const response = await ask({ computer_sandbox: { sandbox } }, machine);
    if (!has(response, "computer_status")) return null;
    const status = response.computer_status;
    set({ computerStatuses: { ...state.computerStatuses, [machine ?? ""]: status } });
    return status;
  } catch (err) {
    toast("error", messageOf(err));
    return null;
  }
}

// ───────────────────────── updates ─────────────────────────

function setUpdate(patch: Partial<UpdateState>): void {
  set({ update: { ...state.update, ...patch } });
}

/** The check begun is still what the update is doing (read anew: it may have changed while waiting). */
function stillChecking(): boolean {
  return state.update.phase === "checking";
}

function syncLocalUpdate(before: UpdateState, status: OctetUpdateStatus, explicitCheck: boolean): UpdateState {
  const installed = status.installed ?? null;
  const available = installed ?? status.available ?? null;
  const phase: UpdateState["phase"] =
    status.phase === "updating" || status.phase === "restarting"
      ? "installing"
      : status.phase === "checking"
        ? "checking"
        : "idle";
  return {
    ...before,
    available,
    installed,
    phase,
    problem: status.error ?? (explicitCheck ? null : before.problem),
    checkedNow: explicitCheck || before.checkedNow,
  };
}

/** Octet self-update status for a Connect machine (`here` reads `""`, others read `machine.id`). */
export function selfUpdateOf(from: State, machine: Pick<MachineInfo, "id" | "here">): OctetUpdateStatus | undefined {
  return from.selfUpdates[machine.here ? "" : machine.id];
}

/**
 * Ask a computer's engine (`null`: this computer / phone stand-in; or a
 * Connect machine id) for its Octet self-update status (`self_update`).
 */
export async function loadSelfUpdate(machine: string | null, now = false): Promise<OctetUpdateStatus | null> {
  if (!can(state, SELF_UPDATE, machine)) return null;
  const key = machine ?? "";
  if (now) {
    const prev = state.selfUpdates[key];
    set({
      selfUpdates: {
        ...state.selfUpdates,
        [key]: {
          current: prev?.current ?? (machine === null ? (state.info?.version ?? "") : (state.machines[machine]?.version ?? "")),
          available: prev?.available ?? null,
          installed: prev?.installed ?? null,
          phase: "checking",
          error: null,
          checked_at: prev?.checked_at ?? null,
        },
      },
    });
  }
  try {
    const response = await ask({ octet_update_check: now ? { now: true } : {} }, machine);
    if (!has(response, "octet_update")) return null;
    const status = response.octet_update;
    const patch: Partial<State> = {
      selfUpdates: { ...state.selfUpdates, [key]: status },
    };
    if (machine === null && !onPhone()) {
      patch.update = syncLocalUpdate(state.update, status, now);
    }
    set(patch);
    return status;
  } catch (err) {
    if (now) {
      const prev = state.selfUpdates[key];
      const msg = messageOf(err);
      const next: OctetUpdateStatus = {
        current: prev?.current ?? (machine === null ? (state.info?.version ?? "") : (state.machines[machine]?.version ?? "")),
        available: prev?.available ?? null,
        installed: prev?.installed ?? null,
        phase: "idle",
        error: msg,
        checked_at: prev?.checked_at ?? null,
      };
      const patch: Partial<State> = { selfUpdates: { ...state.selfUpdates, [key]: next } };
      if (machine === null && !onPhone()) {
        patch.update = { ...state.update, phase: "idle", problem: msg, checkedNow: true };
      }
      set(patch);
    } else if (machine === null && !onPhone() && state.update.phase === "checking") {
      setUpdate({ phase: "idle" });
    }
    return null;
  }
}

/**
 * Ask a computer's engine (`null`: this computer / stand-in; or a Connect
 * machine id) to download, verify, install and restart into the newest Octet.
 */
export async function updateMachineOctet(machine: string | null): Promise<void> {
  if (!can(state, SELF_UPDATE, machine)) return;
  const key = machine ?? "";
  const prev = state.selfUpdates[key];
  const alreadyInstalled = prev?.installed ?? null;
  const optimistic: OctetUpdateStatus = {
    current: prev?.current ?? (machine === null ? (state.info?.version ?? "") : (state.machines[machine]?.version ?? "")),
    available: prev?.available ?? alreadyInstalled,
    installed: alreadyInstalled,
    phase: alreadyInstalled !== null ? "restarting" : "updating",
    error: null,
    checked_at: prev?.checked_at ?? null,
  };
  const patch: Partial<State> = { selfUpdates: { ...state.selfUpdates, [key]: optimistic } };
  if (machine === null && !onPhone()) {
    patch.update = { ...state.update, phase: "installing", problem: null };
  }
  set(patch);
  try {
    const response = await ask({ octet_update: {} }, machine);
    if (has(response, "octet_update")) {
      const status = response.octet_update;
      const donePatch: Partial<State> = { selfUpdates: { ...state.selfUpdates, [key]: status } };
      if (machine === null && !onPhone()) {
        donePatch.update = syncLocalUpdate(state.update, status, false);
      }
      set(donePatch);
    }
  } catch (err) {
    const msg = messageOf(err);
    const failed: OctetUpdateStatus = {
      ...optimistic,
      phase: "idle",
      error: msg,
    };
    const errPatch: Partial<State> = { selfUpdates: { ...state.selfUpdates, [key]: failed } };
    if (machine === null && !onPhone()) {
      errPatch.update = { ...state.update, phase: "idle", problem: msg };
    }
    set(errPatch);
    toast("error", msg);
  }
}

/** Check all reachable Connect computers (with `self_update`) for Octet updates. */
export async function checkAllOtherOctetUpdates(now = true): Promise<void> {
  const machines = state.connect?.machines ?? [];
  const targets = machines.filter((m) => !m.here && can(state, SELF_UPDATE, m.id));
  await Promise.all(targets.map((m) => loadSelfUpdate(m.id, now)));
}

/** Start Octet updates on every other Connect computer that has one ready and can be updated from here. */
export async function updateAllOtherMachines(): Promise<void> {
  const connect = state.connect;
  if (connect === null || connect.rights === "look") return;
  const newest = newestKnownVersion(state.info?.version, state.update.available, state.selfUpdates, connect.machines);
  const targets = connect.machines.filter((m) => {
    if (m.here) return false;
    const view = machineUpdateView(m, state.machines[m.id], selfUpdateOf(state, m), connect.rights, newest);
    return view.action === "update" || view.action === "restart";
  });
  await Promise.all(targets.map((m) => updateMachineOctet(m.id)));
}

/** `now`: the user asked, so ask GitHub right away and say what came of it. */
export async function checkForUpdate(now: boolean): Promise<void> {
  api ??= await backend();
  if (!onPhone() && can(state, SELF_UPDATE)) {
    if (state.update.phase !== "idle") return;
    setUpdate({ phase: "checking", problem: now ? null : state.update.problem });
    await loadSelfUpdate(null, now);
    return;
  }
  if (state.update.phase !== "idle") return;
  setUpdate({ phase: "checking", problem: now ? null : state.update.problem });
  try {
    const available = await api.updateCheck(now);
    // (On a phone Install may have been tapped meanwhile: what it is doing is not overwritten.)
    if (!stillChecking()) return;
    // On a phone, why the last Install did not work stays said until the next one.
    const problem = onPhone() && !now ? state.update.problem : null;
    setUpdate({ phase: "idle", available, problem, checkedNow: now || state.update.checkedNow });
  } catch (err) {
    if (!stillChecking()) return;
    // A check nobody asked for fails quietly.
    setUpdate({ phase: "idle", problem: now ? messageOf(err) : state.update.problem, checkedNow: now });
  }
}

/** How often a phone asks Connect for a newer Octet while the app runs. */
export const PHONE_UPDATE_EVERY_MS = 3 * 60 * 60 * 1000;

export async function installUpdate(): Promise<void> {
  api ??= await backend();
  if (onPhone()) return installOnPhone(api);
  if (can(state, SELF_UPDATE)) {
    if (state.update.phase === "installing") return;
    await updateMachineOctet(null);
    return;
  }
  if (state.update.phase === "installing") return;
  setUpdate({ phase: "installing", problem: null });
  try {
    await api.updateInstall();
    // The window reopens on the new version by itself in a moment.
  } catch (err) {
    setUpdate({ phase: "idle", problem: messageOf(err) });
    toast("error", messageOf(err));
  }
}

/**
 * On a phone: fetch the newer Octet from Connect (the program checks Octet's
 * signature itself), then hand it to Android's installer, which asks the
 * person. When Android first asks whether Octet may install updates at all,
 * the page says so before handing it over. Nothing is installed when anything
 * fails: the banner says why, and Install tries again.
 */
async function installOnPhone(program: Backend): Promise<void> {
  // (A quiet check that is under way does not hold Install up: tapping the app itself starts one.)
  if (state.update.phase === "fetching") return;
  setUpdate({ phase: "fetching", progress: null, problem: null });
  try {
    const version = await program.updateInstall();
    const can = await program.appUpdateCanInstall();
    setUpdate({ phase: can ? "asked" : "allow", progress: null, available: version, dismissed: null });
    await program.appUpdateInstall();
  } catch (err) {
    setUpdate({ phase: "idle", progress: null, problem: messageOf(err) });
  }
}

/** The banner on a phone about a newer Octet: its words, whether it waits, whether it offers Install and Later. */
export interface PhoneUpdateBanner {
  text: string;
  busy: boolean;
  buttons: boolean;
}

/** What the banner on a phone says about a newer Octet; `null`: none is shown. */
export function phoneUpdateBanner(update: UpdateState): PhoneUpdateBanner | null {
  const version = update.available;
  if (version === null) return null;
  if (update.phase === "fetching") {
    const far = update.progress;
    const share = far !== null && far.size > 0 ? ` ${Math.min(100, Math.floor((far.done / far.size) * 100))}%` : "";
    return { text: `Getting Octet ${version} from your Connect…${share}`, busy: true, buttons: false };
  }
  if (update.phase === "asked") return { text: ANDROID_ASKS, busy: false, buttons: false };
  // Later puts it away in every state that offers it.
  if (update.dismissed === version) return null;
  if (update.phase === "allow") return { text: `${phoneUpdateReady(version)} ${ALLOW_FIRST}`, busy: false, buttons: true };
  const why = update.problem === null ? "" : ` ${update.problem}`;
  return { text: `${phoneUpdateReady(version)}${why}`, busy: false, buttons: true };
}

export function dismissUpdate(): void {
  // On a phone Later also stops waiting for Android's permission. What was
  // fetched and checked stays in the phone's cache: a later Install does not
  // fetch it again.
  const phase = onPhone() && state.update.phase === "allow" ? "idle" : state.update.phase;
  setUpdate({ dismissed: state.update.available, phase });
}

/**
 * Remove Octet from this computer. Resolves with `true` once the removing
 * has started: the window closes by itself a moment later.
 */
export async function uninstallOctet(everything: boolean): Promise<boolean> {
  api ??= await backend();
  try {
    await api.uninstall(everything);
    return true;
  } catch (err) {
    toast("error", messageOf(err));
    return false;
  }
}

/** The page has drawn itself: let the window appear. */
export async function shown(): Promise<void> {
  api ??= await backend();
  api.ready().catch(() => undefined);
}

/**
 * Whether an incoming thread snapshot update should mark the thread unread in
 * this window. An interrupted (stopped) turn never becomes unread / "Done".
 */
export function shouldMarkUnreadOnThreadUpdate(
  before: ThreadSnapshot | undefined,
  now: ThreadSnapshot,
  looking: boolean,
): boolean {
  const wasBusy = before !== undefined && before.meta.status !== "idle" && before.meta.status !== "error";
  const interrupted = now.meta.last_stop === "interrupted";
  const finished = wasBusy && (now.meta.status === "idle" || now.meta.status === "error") && !interrupted;
  const asks = now.meta.status === "waiting_approval" && before?.meta.status !== "waiting_approval";
  return (finished || asks) && !looking && now.meta.parent === null && (now.meta.side_of ?? null) === null;
}

/**
 * Whether an incoming thread snapshot update represents a top-level thread
 * finishing normally (busy -> idle, not interrupted and not errored).
 */
export function shouldPlayFinishSound(before: ThreadSnapshot | undefined, now: ThreadSnapshot): boolean {
  const wasBusy = before !== undefined && before.meta.status !== "idle" && before.meta.status !== "error";
  const completed = wasBusy && now.meta.status === "idle" && now.meta.last_stop !== "interrupted";
  return completed && now.meta.parent === null && (now.meta.side_of ?? null) === null;
}
