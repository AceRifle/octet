// The page's line to the program around it (`src-tauri/src/commands.rs` and
// `bridge.rs`). Everything the page does outside itself goes through here.
//
// Opened in a plain browser (`npm run dev`) there is no program around the
// page; a pretend engine with sample data stands in so the screens can be
// worked on. That stand-in is loaded on demand and is not part of the app.

import { pageClipboard } from "./clipboard";
import type { ServerInput } from "./mcp";
import { phoneBackend } from "./phone";
import { microphones, record, type Microphone, type Recording } from "./recorder";
import type { SecretAddInput } from "./secrets";
import type { ServerAddInput } from "./servers";
import type {
  SecretList,
  Account,
  AppInfo,
  AttachSource,
  ClassifiedPaths,
  ConnectDevice,
  ConnectGate,
  ConnectInfo,
  ConnectPairing,
  GithubAccount,
  SharedOverview,
  McpServerInfo,
  Notification,
  NotificationTap,
  ProjectSent,
  StayConnected,
  Request,
  Response,
  ServerInfo,
  Settings,
  CloudSpeechModel,
  SpeechModel,
  Target,
  ThreadDraft,
  ThreadSnapshot,
  VoiceDownload,
} from "./types";

export interface Backend {
  /**
   * Ask an engine something. Rejects with a sentence for the user.
   * `machine`: the computer whose engine is asked, by its id in the Connect
   * (`MachineInfo.id`). Left out, `null`, or this computer's own id: the
   * engine of this computer, as always. A machine that is off is not waited
   * for: the request is rejected at once, saying so — unless Connect keeps a
   * copy of its conversations (`MachineInfo.copy`): then the copy answers
   * what only reads (the thread list, a thread, a search) and rejects the
   * rest with one sentence. The same for a machine that is `closed`.
   */
  request(req: Request, machine?: string | null, requestId?: string | null): Promise<Response>;
  appInfo(): Promise<AppInfo>;
  /**
   * What the engine that is running can do, by name (`terminals`, `sign_in`,
   * …). The page offers only what is listed. `machine`: as for `request`;
   * for another computer, what its engine can do.
   */
  capabilities(machine?: string | null): Promise<string[]>;
  /**
   * Start (or reuse) a local `127.0.0.1:<local_port>` loopback forwarder to
   * `port` on remote Connect machine `machine`.
   */
  portForwardStart(machine: string, port: number): Promise<number>;
  /** Stop forwarding `port` on remote Connect machine `machine`. */
  portForwardStop(machine: string, port: number): Promise<void>;
  /**
   * What the app knows about Connect right now: whether this computer has
   * joined one, how the connection is, and the computers in it. Later
   * changes arrive through `Handlers.connect`.
   */
  connectInfo(): Promise<ConnectInfo>;
  /**
   * Join a Connect with a pairing link (`octet://join/…`, from the computer
   * Connect runs on). `name`: what this computer is called there; `null`
   * for the computer's own name. The link works once and is kept nowhere.
   * Rejects with a sentence (not a link, used up, already joined, …).
   */
  connectJoin(link: string, name: string | null): Promise<ConnectInfo>;
  /**
   * Take this computer out of its Connect. Its threads stay. Rejects on the
   * computer Connect itself runs on, saying what to do instead.
   */
  connectLeave(): Promise<ConnectInfo>;
  /**
   * The devices that may come into the Connect. Rejects with a sentence
   * when this computer has not joined one, or may only look.
   */
  connectDevices(): Promise<ConnectDevice[]>;
  /** Remove a device (by its id): it is cut off at once. Resolves with the devices that are left. */
  connectRemoveDevice(id: string): Promise<ConnectDevice[]>;
  /**
   * A pairing link for a new device (`look`: it may only look), with the
   * squares of its QR code. Rejects with Connect's sentence for a device that
   * may only look itself. The link works once; the page keeps it nowhere.
   */
  connectPair(look: boolean): Promise<ConnectPairing>;
  /**
   * Let in a device that waits to be let in (its id, `ConnectAsking.device`).
   * Resolves with the devices as they are then; rejects with Connect's
   * sentence (it is not waiting any more, this device may only look, …).
   */
  connectLetIn(id: string): Promise<ConnectDevice[]>;
  /** Refuse a device that waits to be let in. Resolves and rejects like `connectLetIn`. */
  connectRefuse(id: string): Promise<ConnectDevice[]>;
  /**
   * How new devices come in, as far as this device knows: whether they have
   * to be let in, whether the address is public, and the refused tries of the
   * last day. What is not known is `null`. Rejects only when not joined (and
   * on a program from before letting in).
   */
  connectGate(): Promise<ConnectGate>;
  /**
   * The Windows app only: the window is not in front and something wants the
   * person (a device asks to come in): its taskbar button flashes and the
   * notification the alerts use says `text`. The phone's program does not
   * have it.
   */
  drawAttention(text: string): Promise<void>;
  /** The window came to the front, or the network changed: check the connection to Connect now. */
  connectProbe(): Promise<void>;
  /**
   * What the user's computers have in common (profiles, skills, tool
   * servers, …) as Connect holds it, and the versions kept beside an item
   * after two changes met. Rejects with a sentence; an older Connect that
   * does not keep it says so at once.
   */
  connectShared(): Promise<SharedOverview>;
  /** Use a kept version (its `id`) on all the user's computers. Resolves with the set as it is then. */
  connectSharedUse(id: string): Promise<SharedOverview>;
  /** Throw a kept version away. Resolves with the set as it is then. */
  connectSharedDrop(id: string): Promise<SharedOverview>;
  /**
   * Make files ready to attach to a message of a thread on `machine`: each
   * is read on this computer and sent there in pieces (how far, through
   * `Handlers.uploadProgress`). Resolves with their paths on that machine,
   * in order: those go into `send`. For this computer itself nothing
   * travels (a path stays, data is saved as `saveAttachment` saves it).
   * Rejects with a sentence: a file that is too large (25 MB), a machine
   * whose copy is read, one with an older Octet.
   */
  attachTo(machine: string, files: AttachSource[]): Promise<string[]>;
  /**
   * Send a project this computer's engine packed (`project_pack`) to `machine`, as the copy `take`.
   * Resolves with the folder it goes into there once all of it was taken; what that computer then says
   * comes as `project_clone_said` / `project_clone_done` with `take` as their id. How far it is:
   * `Handlers.uploadProgress(take, sent, size)`. Rejects with a sentence.
   */
  sendProject(machine: string, pack: string, take: string, about: ProjectSent, into: string | null): Promise<string>;
  /** Stop a copy this window is sending: its `sendProject` then rejects. */
  stopSendingProject(take: string): Promise<void>;
  /** The page has drawn itself: show the window. */
  ready(): Promise<void>;
  /**
   * The window's own buttons, where the page draws them: the computer's
   * program on Windows, whose window has no title bar of the system's. `null`
   * everywhere else (the phone, the development page, a system that keeps
   * its own title bar).
   */
  windowFrame(): Promise<WindowFrame | null>;
  /**
   * The phone app only: Back on the first screen. The app goes to the
   * background and stays as it is (Android's `moveTaskToBack`); it is not
   * ended. A computer's program does not have it.
   */
  leaveApp(): Promise<void>;
  /**
   * The phone app only (a computer's program does not have these four): the
   * version of a newer Octet for this phone that its Connect keeps, or `null`
   * (none, or a Connect from before it kept one).
   */
  appUpdateHeld(): Promise<string | null>;
  /**
   * The phone app only: fetch that version from Connect into the app's cache
   * and check it (Octet's signature, on the phone). How far it is arrives as
   * `Handlers.appUpdateProgress`. Resolves with its version; rejects with a
   * sentence, and nothing is installed.
   */
  appUpdateFetch(): Promise<string>;
  /** The phone app only: whether Android hands an update to its installer without first asking whether Octet may install updates. */
  appUpdateCanInstall(): Promise<boolean>;
  /** The phone app only: hand the fetched update to Android's installer, which asks the person. */
  appUpdateInstall(): Promise<void>;
  /**
   * The phone app only (a computer's program does not have these three):
   * whether the phone stays connected for notifications while Octet is not
   * on the screen (kept on the phone).
   */
  stayConnected(): Promise<StayConnected>;
  /**
   * The phone app only: switch it on or off. On, Android is first asked
   * whether Octet may show notifications; refused, it stays off and
   * `refused` says so.
   */
  setStayConnected(on: boolean): Promise<StayConnected>;
  /**
   * The phone app only: the thread a tap on one of the phone's notifications
   * asked for, once (asked again, `null`); `null` when there was no tap.
   */
  notificationOpened(): Promise<NotificationTap | null>;
  pickFolder(): Promise<string | null>;
  /** Split local paths into existing files and existing folders. */
  classifyPaths(paths: string[]): Promise<ClassifiedPaths>;
  /** Link extra read-context folders to a thread. */
  setThreadExtraDirs(thread: string, dirs: string[], machine?: string | null): Promise<ThreadSnapshot>;
  /** Link extra read-context folders to a project. */
  setProjectExtraDirs(projectDir: string, dirs: string[], machine?: string | null): Promise<Settings>;
  /** Move an idle thread to another project folder. */
  moveThreadProject(thread: string, projectDir: string, machine?: string | null): Promise<ThreadSnapshot>;
  promoteWorktree(thread: string, machine?: string | null): Promise<ThreadSnapshot>;
  /** Re-point a project whose folder moved on disk from `from` to `to`. */
  relocateProject(from: string, to: string, machine?: string | null): Promise<{ moved: number }>;
  /** Open a read-only side question beside a thread. */
  createSideThread(
    thread: string,
    options?: { target?: Target | null; account?: string | null; profile?: string | null; machine?: string | null },
  ): Promise<ThreadSnapshot>;
  /** Save or clear a thread's unsent draft on its engine (capability `draft_sync`). */
  setThreadDraft(thread: string, text: string, updatedAt: string, machine?: string | null): Promise<ThreadDraft | null>;
  /** Start the provider's own sign-in in a small terminal window of its own. */
  signIn(provider: string): Promise<void>;
  openExternal(url: string): Promise<void>;
  openFolder(path: string): Promise<void>;
  /** Open a file or folder with the computer's default program. */
  openPath(path: string): Promise<void>;
  /**
   * Add an API key as an account. The program checks the key with the service
   * first and rejects with a sentence when it is not accepted. This is the
   * only place the key ever goes.
   */
  addApiAccount(provider: string, label: string, key: string, baseUrl: string | null): Promise<Account>;
  /**
   * Add a GitHub token as an account of this computer (`host` `null`:
   * github.com). The program keeps the token in this computer's key store
   * and has the engine ask GitHub whose it is; it rejects with the engine's
   * sentence ("GitHub did not accept this token.") and keeps nothing then.
   * This is the only place the token ever goes: never into a request.
   */
  addGithubTokenAccount(label: string, host: string | null, token: string): Promise<GithubAccount>;
  /**
   * Add a server to a project of this computer (capability
   * `project_servers`). The program makes the key (or reads `keyFile`, opened
   * with `keyFilePassphrase`), locks it with `passphrase` when there is one,
   * keeps it in this computer's key store and tells the engine its public
   * half only; with neither a passphrase nor a key file the engine makes a key
   * without one. Rejects with the program's or the engine's sentence. This
   * is the only place a passphrase or a key file goes: never into a request.
   */
  serverAdd(input: ServerAddInput): Promise<ServerInfo>;
  /** Open a server's locked key with its passphrase, on this computer's engine; rejects with its sentence. */
  serverUnlock(id: string, passphrase: string): Promise<ServerInfo>;
  /** "Choose the server's private key file": its path, or `null` when the person cancelled. The file is read by `serverAdd` only. */
  pickKeyFile(): Promise<string | null>;
  /**
   * Keep a new secret on this computer (capability `secrets`): the program
   * hands the value to this computer's engine. Resolves with the list as it
   * is now; rejects with the engine's sentence. This, `secretSet`,
   * `secretUnlock`, `secretPassphrase` and `secretAskOnce` are the only places
   * a value or the secrets' passphrase goes: never into a request.
   */
  secretAdd(input: SecretAddInput): Promise<SecretList>;
  /** Replace a secret's value, on this computer's engine. */
  secretSet(name: string, value: string): Promise<SecretList>;
  /** Open the secrets' lock with its passphrase, on this computer's engine. */
  secretUnlock(passphrase: string): Promise<SecretList>;
  /** The secrets' passphrase: `next` alone sets one, `old` and `next` change it, `old` alone removes it. */
  secretPassphrase(old: string | null, next: string | null): Promise<SecretList>;
  /** Let a secret ask only once per thread, with the secrets' passphrase (where they have one), on this computer's engine. */
  secretAskOnce(name: string, passphrase: string): Promise<SecretList>;
  /**
   * Ask where to save a piece of text ("Save as") and write it there.
   * Resolves with the file written, or `null` when the user cancelled.
   */
  saveTextFile(suggestedName: string, text: string): Promise<string | null>;
  /**
   * "Save image…": ask where to save a picture (its data in base64) and
   * write it there. Resolves with the file written, or `null` when the user
   * cancelled (or, on the development page, when it was handed to the
   * browser as a download).
   */
  saveImage(suggestedName: string, dataBase64: string): Promise<string | null>;
  /**
   * "Copy image": put a picture (a PNG, in base64) on the clipboard as a
   * picture. Rejects where the program does not do it (the page tries
   * itself then).
   */
  copyImage(pngBase64: string): Promise<void>;
  /**
   * The browser pane's "Screenshot": write the PNG (base64) into the
   * person's Pictures folder, in `Octet`, under `name` (made safe; never over
   * another file). Resolves with where it was written.
   */
  saveScreenshot(name: string, pngBase64: string): Promise<string>;
  /** "Show in folder" for a screenshot `saveScreenshot` wrote: selected in the file manager. */
  showScreenshot(path: string): Promise<void>;
  /**
   * Open a file attached to a message of `thread` (`null`: not sent yet)
   * with this computer's program for it; with `reveal`, show it in its
   * folder instead.
   */
  openAttached(thread: string | null, path: string, reveal: boolean): Promise<void>;
  /**
   * The text on the clipboard, for "Paste" in Octet's own right-click menu
   * (a page may not read it by itself). `null` when it holds no text, or it
   * cannot be read.
   */
  clipboardText(): Promise<string | null>;
  /**
   * Save data that has no file of its own (a pasted picture) so it can be
   * attached. Resolves with the path of the file written.
   */
  saveAttachment(name: string, dataBase64: string): Promise<string>;
  /** Let the user choose files to attach. Empty when they cancel. */
  pickFiles(): Promise<string[]>;
  /**
   * A picture that is attached to a message, as a `data:` address for showing
   * it. `thread`: the thread whose message it belongs to; `null` for a file
   * that is attached but not sent yet. Rejects for anything else.
   * `machine`: the computer of the Connect the thread is on, when it is not
   * this one; the picture is fetched from there and kept while the window
   * is open. While that machine's copy is read, rejects saying it is off.
   */
  readImage(thread: string | null, path: string, machine?: string | null): Promise<string>;
  /**
   * Write down one of the user's own tool servers, replacing the one of that
   * name. The values of `env` and `headers` are usually secrets: the program
   * writes them to the file itself, and this is the only place they ever go.
   */
  saveMcpServer(server: ServerInput): Promise<McpServerInfo[]>;
  removeMcpServer(name: string): Promise<McpServerInfo[]>;
  /**
   * Hear about files dragged over the window and dropped on it, where the
   * program tells the page (then with their paths). Resolves with a way to
   * stop listening.
   */
  onFileDrop(handlers: DropHandlers): Promise<() => void>;
  /** A newer version that can be installed, if there is one. */
  updateCheck(now: boolean): Promise<string | null>;
  updateInstall(): Promise<string>;
  /**
   * Remove Octet from this computer; with `everything`, the chats, accounts
   * and settings too. Everything running is stopped and the window closes by
   * itself a moment later.
   */
  uninstall(everything: boolean): Promise<void>;
  /** The speech models Octet knows, and which of them are on this computer. */
  voiceModels(): Promise<SpeechModel[]>;
  /**
   * Download a speech model. Resolves with `done`, or with `cancelled` when
   * it was stopped (what arrived is kept, and the next try carries on from
   * there). Rejects with a sentence; one model is downloaded at a time.
   */
  voiceDownload(id: string): Promise<"done" | "cancelled">;
  /** Stop the download that is running, if one is. */
  voiceCancelDownload(): Promise<void>;
  /** Delete a speech model from this computer. */
  voiceRemove(id: string): Promise<void>;
  /**
   * Turn a recording into text. `audioBase64`: the sound as signed 16-bit
   * samples, low byte first, 16 kHz, one channel. `language`: a short code,
   * or `null` when none was chosen (the program works out what the model
   * is told). On a computer the sound and the text go to the speech helper
   * and back, and nowhere else. On a phone (`lib/phone.ts`) they go through
   * Connect to the one machine that stands in, are held in its memory only
   * until the text is answered, and are kept nowhere. Rejects with
   * `Stopped.` after `voiceStop`, and with a sentence for anything else.
   */
  voiceTranscribe(
    model: string,
    language: string | null,
    words: string[],
    audioBase64: string,
  ): Promise<string>;
  /** The speech models OpenRouter offers (its public list; no key is sent). Rejects with a sentence. */
  voiceCloudModels(): Promise<CloudSpeechModel[]>;
  /**
   * Turn a recording into text at a service on the internet, with the key
   * of one of the person's API-key accounts (`account`, its id; the key
   * itself never comes near the page). `model`: OpenRouter's model, `null`
   * for the other two. Rejects like `voiceTranscribe`.
   */
  voiceTranscribeCloud(
    provider: "openai" | "xai" | "openrouter",
    account: string,
    model: string | null,
    language: string | null,
    words: string[],
    audioBase64: string,
  ): Promise<string>;
  /** Give up the recording that is being turned into text. */
  voiceStop(): Promise<void>;
  /**
   * Switch the microphone on and listen. `deviceId`: the microphone to use,
   * `null` for the computer's own choice. `onLevel` hears how loud it is, 0
   * to 1, a few times a second. The sound stays in the page's memory until
   * the recording is stopped or thrown away. Rejects with what the browser
   * said (a `DOMException`, told apart by its `name`).
   */
  record(deviceId: string | null, onLevel: (level: number) => void): Promise<Recording>;
  /** The microphones of this computer that can be chosen. Empty until a recording was allowed. */
  microphones(): Promise<Microphone[]>;
  /**
   * Hear how far the download of a speech model has come. Resolves with a
   * way to stop listening.
   */
  onVoiceDownload(handler: (progress: VoiceDownload) => void): Promise<() => void>;
  /** Start listening. Resolves once every listener is in place. */
  listen(handlers: Handlers): Promise<void>;
}

/** What the window's own buttons do (`Backend.windowFrame`). */
export interface WindowFrame {
  minimize(): Promise<void>;
  /** Maximize the window, or bring a maximized one back to its size. */
  toggleMaximize(): Promise<void>;
  /** Ask the window to close, as the system's own close button does. */
  close(): Promise<void>;
  isMaximized(): Promise<boolean>;
  /**
   * Hear whether the window is maximized, whatever made it so (the button, a
   * double click on a top bar, Win+Up, snapping): told at once, then on every
   * change. Resolves with a way to stop listening.
   */
  onMaximized(listener: (maximized: boolean) => void): Promise<() => void>;
}

export interface DropHandlers {
  /** Files are being dragged over the window, or no longer. */
  over(dragging: boolean): void;
  dropped(paths: string[]): void;
}

export interface Handlers {
  /** A connection to the engine is up (again). */
  connected(engineVersion: string): void;
  disconnected(): void;
  notify(batch: Notification[]): void;
  engineError(message: string): void;
  /** What the app knows about Connect has changed (it is not said when it is the same again). */
  connect(info: ConnectInfo): void;
  /**
   * A connection to another computer's engine is up (again). Its threads
   * are subscribed to again from here: that belongs to one connection.
   * Always comes before the first `remoteNotify` of that connection.
   * `copy`: the line reads Connect's copy of its conversations (the machine
   * is off or closed): only reading works; when the machine is back the
   * line goes down and comes up again with `copy` false.
   */
  remoteConnected(machine: string, engineVersion: string, copy: boolean): void;
  /** The connection to another computer's engine is gone; `why` is a sentence. Octet keeps trying. */
  remoteDisconnected(machine: string, why: string): void;
  /** What another computer's engine says unasked, in order, 500 at most in one batch. */
  remoteNotify(machine: string, batch: Notification[]): void;
  /** How far a file `attachTo` sends is: `sent` of `size` bytes (event `octet:upload`). `id`: as the page named it, else its place in the list. */
  uploadProgress(id: string, sent: number, size: number): void;
  /** The phone app only: how far `appUpdateFetch` is, `done` of `size` bytes (event `octet:app-update`). */
  appUpdateProgress?(done: number, size: number): void;
}

/** The event `octet:remote`, as the program sends it. */
type RemoteSaid =
  | { kind: "connected"; machine: string; version: string; copy?: boolean }
  | { kind: "disconnected"; machine: string; why: string }
  | { kind: "notify"; machine: string; batch: Notification[] };

function inApp(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

async function tauriBackend(): Promise<Backend> {
  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  // The program answers failures with a plain sentence.
  const call = <T>(command: string, args?: Record<string, unknown>): Promise<T> =>
    invoke<T>(command, args).catch((err: unknown) => {
      throw new Error(typeof err === "string" ? err : String(err));
    });
  return {
    request: (req, machine, requestId) =>
      call<Response>("request", { req, machine: machine ?? null, requestId: requestId ?? null }),
    appInfo: () => call<AppInfo>("app_info"),
    capabilities: (machine) => call<string[]>("capabilities", { machine: machine ?? null }),
    portForwardStart: (machine, port) => call<number>("port_forward_start", { machine, port }),
    portForwardStop: (machine, port) => call<void>("port_forward_stop", { machine, port }),
    connectInfo: () => call<ConnectInfo>("connect_info"),
    connectJoin: (link, name) => call<ConnectInfo>("connect_join", { link, name }),
    connectLeave: () => call<ConnectInfo>("connect_leave"),
    connectDevices: () => call<ConnectDevice[]>("connect_devices"),
    connectRemoveDevice: (id) => call<ConnectDevice[]>("connect_remove_device", { id }),
    connectPair: (look) => call<ConnectPairing>("connect_pair", { look }),
    connectLetIn: (id) => call<ConnectDevice[]>("connect_let_in", { id }),
    connectRefuse: (id) => call<ConnectDevice[]>("connect_refuse", { id }),
    connectGate: () => call<ConnectGate>("connect_gate"),
    drawAttention: (text) => call<void>("draw_attention", { text }),
    connectProbe: () => call<void>("connect_probe"),
    connectShared: () => call<SharedOverview>("connect_shared"),
    connectSharedUse: (id) => call<SharedOverview>("connect_shared_use", { id }),
    connectSharedDrop: (id) => call<SharedOverview>("connect_shared_drop", { id }),
    attachTo: (machine, files) => call<string[]>("attach_to", { machine, files }),
    sendProject: (machine, pack, take, about, into) => call<string>("send_project", { machine, pack, take, about, into }),
    stopSendingProject: (take) => call<void>("send_project_stop", { take }),
    ready: () => call<void>("ready"),
    windowFrame: async () => {
      // (A program from before, or the phone's, does not know the question: no buttons.)
      if ((await call<boolean>("window_buttons").catch(() => false)) !== true) return null;
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const own = getCurrentWindow();
      return {
        minimize: () => own.minimize(),
        toggleMaximize: () => own.toggleMaximize(),
        close: () => own.close(),
        isMaximized: () => own.isMaximized(),
        onMaximized: async (listener) => {
          let known: boolean | null = null;
          // (One question at a time, so that the answers arrive in order.)
          let asking = Promise.resolve();
          const look = () =>
            (asking = asking.then(async () => {
              const now = await own.isMaximized().catch(() => known);
              if (now !== null && now !== known) {
                known = now;
                listener(now);
              }
            }));
          // Maximizing and restoring change the window's size, by whatever means.
          const stop = await own.onResized(() => void look());
          await look();
          return stop;
        },
      };
    },
    leaveApp: () => call<void>("leave_app"),
    appUpdateHeld: () => call<string | null>("app_update_held"),
    appUpdateFetch: () => call<string>("app_update_fetch"),
    appUpdateCanInstall: () => call<boolean>("app_update_can_install"),
    appUpdateInstall: () => call<void>("app_update_install"),
    stayConnected: () => call<StayConnected>("stay_connected"),
    setStayConnected: (on) => call<StayConnected>("set_stay_connected", { on }),
    notificationOpened: () => call<NotificationTap | null>("notification_opened"),
    pickFolder: () => call<string | null>("pick_folder"),
    classifyPaths: (paths) => call<ClassifiedPaths>("classify_paths", { paths }),
    setThreadExtraDirs: async (thread, dirs, machine) => {
      const answer = await call<Response>("request", {
        req: { thread_extra_dirs_set: { thread, dirs } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response from engine.");
    },
    setProjectExtraDirs: async (projectDir, dirs, machine) => {
      const answer = await call<Response>("request", {
        req: { project_extra_dirs_set: { project_dir: projectDir, dirs } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "settings" in answer) return answer.settings;
      throw new Error("Unexpected response from engine.");
    },
    moveThreadProject: async (thread, projectDir, machine) => {
      const answer = await call<Response>("request", {
        req: { thread_move_project: { thread, project_dir: projectDir } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response from engine.");
    },
    promoteWorktree: async (thread, machine) => {
      const answer = await call<Response>("request", {
        req: { thread_promote_worktree: { thread } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response from engine.");
    },
    relocateProject: async (from, to, machine) => {
      const answer = await call<Response>("request", {
        req: { project_relocate: { from, to } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "project_relocated" in answer) {
        return answer.project_relocated;
      }
      throw new Error("Unexpected response from engine.");
    },
    createSideThread: async (thread, options) => {
      const answer = await call<Response>("request", {
        req: {
          thread_side_create: {
            thread,
            target: options?.target ?? null,
            account: options?.account ?? null,
            profile: options?.profile ?? null,
          },
        },
        machine: options?.machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "thread" in answer) return answer.thread;
      throw new Error("Unexpected response from engine.");
    },
    setThreadDraft: async (thread, text, updatedAt, machine) => {
      const answer = await call<Response>("request", {
        req: { thread_draft_set: { thread, text, updated_at: updatedAt } },
        machine: machine ?? null,
        requestId: null,
      });
      if (typeof answer === "object" && answer !== null && "thread_draft" in answer) {
        return answer.thread_draft.draft ?? null;
      }
      throw new Error("Unexpected response from engine.");
    },
    signIn: (provider) => call<void>("sign_in", { provider }),
    openExternal: (url) => call<void>("open_external", { url }),
    openFolder: (path) => call<void>("open_folder", { path }),
    openPath: (path) => call<void>("open_path", { path }),
    // The address is given under both spellings, so it arrives whichever one
    // the program reads; it ignores the other.
    addApiAccount: (provider, label, key, baseUrl) =>
      call<Account>("add_api_account", { provider, label, key, baseUrl, base_url: baseUrl }),
    addGithubTokenAccount: (label, host, token) => call<GithubAccount>("add_github_token_account", { label, host, token }),
    // The key file's names under both spellings, as the address above.
    serverAdd: (input) =>
      call<ServerInfo>("server_add", {
        ...input,
        port: input.port ?? null,
        note: input.note ?? null,
        rule: input.rule ?? null,
        passphrase: input.passphrase ?? null,
        keyFile: input.keyFile ?? null,
        key_file: input.keyFile ?? null,
        keyFilePassphrase: input.keyFilePassphrase ?? null,
        key_file_passphrase: input.keyFilePassphrase ?? null,
      }),
    serverUnlock: (id, passphrase) => call<ServerInfo>("server_unlock", { id, passphrase }),
    pickKeyFile: () => call<string | null>("pick_key_file"),
    secretAdd: (input) =>
      call<SecretList>("secret_add", { name: input.name, note: input.note ?? null, rule: input.rule ?? null, value: input.value }),
    secretSet: (name, value) => call<SecretList>("secret_set", { name, value }),
    secretUnlock: (passphrase) => call<SecretList>("secret_unlock", { passphrase }),
    // (`new` is the program's name for it; an empty text counts as left out there too.)
    secretPassphrase: (old, next) => call<SecretList>("secret_passphrase", { old: old ?? null, new: next ?? null }),
    secretAskOnce: (name, passphrase) => call<SecretList>("secret_ask_once", { name, passphrase }),
    // The name is given under both spellings, as the address above.
    saveTextFile: (suggestedName, text) =>
      call<string | null>("save_text_file", { suggestedName, suggested_name: suggestedName, text }),
    // Under both spellings, as above.
    saveImage: (suggestedName, dataBase64) =>
      call<string | null>("save_image", { suggestedName, suggested_name: suggestedName, dataBase64, data_base64: dataBase64 }),
    copyImage: (pngBase64) => call<void>("copy_image", { pngBase64, png_base64: pngBase64 }),
    // Under both spellings, as above.
    saveScreenshot: (name, pngBase64) => call<string>("save_screenshot", { name, pngBase64, png_base64: pngBase64 }),
    showScreenshot: (path) => call<void>("show_screenshot", { path }),
    openAttached: (thread, path, reveal) => call<void>("open_attached", { thread, path, reveal }),
    // The program reads it (on Windows); elsewhere, or in a program from before, the page asks its web view.
    clipboardText: () => call<string | null>("clipboard_text").catch(() => pageClipboard()),
    // Under both spellings, as above.
    saveAttachment: (name, dataBase64) =>
      call<string>("save_attachment", { name, dataBase64, data_base64: dataBase64 }),
    pickFiles: async () => (await call<string[] | null>("pick_files")) ?? [],
    readImage: (thread, path, machine) => call<string>("read_image", { thread, path, machine: machine ?? null }),
    saveMcpServer: (server) => call<McpServerInfo[]>("save_mcp_server", { ...server }),
    removeMcpServer: (name) => call<McpServerInfo[]>("remove_mcp_server", { name }),
    onFileDrop: async (handlers) => {
      const { getCurrentWebview } = await import("@tauri-apps/api/webview");
      return getCurrentWebview().onDragDropEvent(({ payload }) => {
        if (payload.type === "enter" || payload.type === "over") handlers.over(true);
        else if (payload.type === "leave") handlers.over(false);
        else if (payload.type === "drop") {
          handlers.over(false);
          handlers.dropped(payload.paths);
        }
      });
    },
    updateCheck: (now) => call<string | null>("update_check", { now }),
    updateInstall: () => call<string>("update_install"),
    uninstall: (everything) => call<void>("uninstall", { everything }),
    voiceModels: () => call<SpeechModel[]>("voice_models"),
    voiceDownload: (id) => call<"done" | "cancelled">("voice_download", { id }),
    voiceCancelDownload: () => call<void>("voice_cancel_download"),
    voiceRemove: (id) => call<void>("voice_remove", { id }),
    voiceTranscribe: (model, language, words, audioBase64) =>
      call<string>("voice_transcribe", { model, language, words, audio: audioBase64 }),
    voiceCloudModels: () => call<CloudSpeechModel[]>("voice_cloud_models"),
    voiceTranscribeCloud: (provider, account, model, language, words, audioBase64) =>
      call<string>("voice_transcribe_cloud", { provider, account, model, language, words, audio: audioBase64 }),
    voiceStop: () => call<void>("voice_stop"),
    record,
    microphones,
    onVoiceDownload: (handler) =>
      listen<VoiceDownload>("octet:voice-download", (event) => handler(event.payload)),
    listen: async (handlers) => {
      await Promise.all([
        listen<string>("octet:connected", (event) => handlers.connected(event.payload)),
        listen("octet:disconnected", () => handlers.disconnected()),
        listen<Notification[]>("octet:notify", (event) => handlers.notify(event.payload)),
        listen<string>("octet:engine-error", (event) => handlers.engineError(event.payload)),
        listen<ConnectInfo>("octet:connect", (event) => handlers.connect(event.payload)),
        listen<RemoteSaid>("octet:remote", ({ payload: said }) => {
          if (said.kind === "connected") handlers.remoteConnected(said.machine, said.version, said.copy === true);
          else if (said.kind === "disconnected") handlers.remoteDisconnected(said.machine, said.why);
          // (A kind this page does not know yet is skipped.)
          else if (said.kind === "notify") handlers.remoteNotify(said.machine, said.batch);
        }),
        listen<{ id: string; sent: number; size: number }>("octet:upload", ({ payload }) =>
          handlers.uploadProgress(payload.id, payload.sent, payload.size),
        ),
        // (Only the phone's program says this.)
        listen<{ done: number; size: number }>("octet:app-update", ({ payload }) =>
          handlers.appUpdateProgress?.(payload.done, payload.size),
        ),
      ]);
    },
  };
}

let loading: Promise<Backend> | null = null;

export function backend(): Promise<Backend> {
  loading ??= (inApp() ? tauriBackend() : import("./mock").then((mock) => mock.mockBackend())).then(onAPhone);
  return loading;
}

/**
 * The phone app has no engine of its own: there, one of the person's
 * computers stands in for it (`phone.ts`). A computer's program is used as
 * it is.
 */
async function onAPhone(program: Backend): Promise<Backend> {
  // (The phone's program answers this even before it has started: it waits. Asking again
  // when it fails anyway costs nothing, and a phone taken for a computer by mistake would
  // show a computer's screens for good.)
  let info = null;
  for (let tries = 0; info === null && tries < 3; tries++) {
    if (tries > 0) await new Promise((resolve) => setTimeout(resolve, 300));
    info = await program.appInfo().catch(() => null);
  }
  return info?.phone === true ? phoneBackend(program, info) : program;
}
