// The page in the phone app. A phone runs no engine of its own: it is only a
// window onto the person's computers, through Connect. The rest of the page
// is built around "this computer's engine" (Settings, accounts, profiles, the
// first list of threads, the place a new thread runs). This layer, wrapped
// around the phone's program (`bridge.ts` does it when `appInfo().phone`),
// lets one machine of the Connect play that part: the stand-in.
//
// - Which one: the one the person chose (kept by this window), while this
//   window's line to it is up and reads the machine itself; otherwise one
//   that is, and it stays that one until it goes away or the person chooses.
//   At the very first start (and after joining): the one Connect runs on,
//   when the devices say which (waited for a moment while it is on but not
//   reached yet); else the first that is reached.
// - How: a request without a machine goes to it; what it says unasked
//   arrives as `notify`; it becoming the stand-in is `connected(version)`
//   (the page loads everything afresh), it stopping being one
//   `disconnected()`. In `ConnectInfo` it is the machine marked `here`.
// - When its line drops while Connect says it is on, it is waited for a few
//   seconds (lines come back one by one after a blip), and so is the one that
//   stood in last once the phone's connection to Connect is up again; only
//   then does the layer move to another that is reached. With none, no
//   machine is marked `here` and the page reads what Connect kept.
// - While the phone's own connection to Connect is not up, nothing moves, and
//   a request that names no machine is refused with `PHONE_TRYING`.
//
// A newer Octet for the phone comes through Connect, not from GitHub: the
// page's update calls are mapped onto the phone's program (`updateCheck`: is
// a newer one held by Connect; `updateInstall`: fetch it and check it). Handing
// it to Android's installer is the store's next step (`appUpdateCanInstall`,
// `appUpdateInstall`), so that the page can say first what Android will ask.
//
// Dictation: the phone records, and the machine that stands in writes it
// down (capability `dictation`), with its speech model or a service and one
// of its API-key accounts. The page's dictation calls are mapped onto
// requests to that machine: the recording goes there in pieces
// (`dictation_put`), then `dictation_write` answers the text. It is held in
// that machine's memory only until then, and kept nowhere; nothing of it
// stays here once the page has the text. Speech models are listed from that
// machine; downloading and removing them is done at the computer itself.
//
// Nothing here keeps anything but the choice (`localStorage`).

import type { Backend, Handlers } from "./bridge";
import {
  ATTACHMENT_PUT_PIECE,
  type AppInfo,
  type CloudSpeechModel,
  type ConnectInfo,
  type DictationPlace,
  type MachineInfo,
  type Notification,
  type Response,
  type Services,
  type SpeechModel,
} from "./types";

/** Where this window keeps the machine the person chose to stand in. */
export const CHOSEN_KEY = "octet.phone.standIn";
/** How long, at the first start, the computer Connect runs on (or the chosen one) is waited for while it is on but not reached yet. */
export const FIRST_WAIT_MS = 3000;
/** What a request that names no machine is told while no computer is on. */
export const NONE_ON = "None of your computers is on right now. You can read what Connect kept of their conversations.";
/**
 * What the page says, and a request that names no machine is told, while the
 * phone's own connection to Connect is not up (`connecting`, `down`): the
 * computers may all be on. (As the page says it of a computer: "… is not
 * connected to your Connect …", "Octet keeps trying.")
 */
export const PHONE_TRYING = "This phone is not connected to your Connect right now. Octet keeps trying.";

/** The phone's own switch in Settings → General: notifications while Octet is not on the screen. */
export const STAY_CONNECTED = "Stay connected for notifications";
export const STAY_CONNECTED_ABOUT =
  "Tells you when a thread on one of your computers finishes, needs an answer, or has run out of usage, also while Octet is closed.";
/** What it costs, said under it. */
export const STAY_CONNECTED_COST = "While it is on, Android shows a permanent line for Octet among your notifications, and it uses some battery.";

/** Where the button for adding an API key is on a computer. */
export const API_KEYS_ON_A_COMPUTER = "API keys are added on one of your computers; your other computers then have them too.";

/** What a phone says instead of the buttons that download and remove speech models. */
export const speechModelsOn = (name: string): string =>
  `Speech models are downloaded and removed in Octet on ${name}, under Settings → Voice.`;
/** What a phone says when the computer that stands in has no speech model yet. */
export const noSpeechModelOn = (name: string): string =>
  `${name} has no speech model yet. Download one in Octet on ${name}, under Settings → Voice.`;
/** What choosing where speech is turned into text means on a phone. */
export const dictationGoesTo = (name: string): string =>
  `What you say is recorded on this phone and sent to ${name} through your Connect, to be turned into text there. ${name} does not keep it.`;
/** What a phone is told when it asks to download or remove a speech model. */
const MODELS_AT_THE_COMPUTER = "Speech models are downloaded and removed on the computer itself.";
/** What `voiceStop` makes the dictation it gives up answer, as on a computer. */
const STOPPED = "Stopped.";

/** Where adding a tool server or changing what it runs would be offered. */
export const TOOL_SERVERS_ON_A_COMPUTER =
  "Tool servers are added, changed and removed on one of your computers. Here they can be tested and switched on or off.";

/** What the banner says once a newer Octet for the phone has come from Connect. */
export const phoneUpdateReady = (version: string): string => `Octet ${version} is ready.`;
/** Said once the update is handed to Android's installer. */
export const ANDROID_ASKS = "Android now asks you to confirm.";
/** Said before the update is handed over while Android does not let Octet install updates yet. */
export const ALLOW_FIRST =
  "Android will first ask whether Octet may install updates. Allow it, come back, and tap Install again.";
/** Settings on a phone: where updates come from. */
export const UPDATES_THROUGH_CONNECT = "Updates come through your Connect.";
/** Settings on iOS: Apple does not allow in-app binary self-updates. */
export const UPDATES_ON_IOS = "Updates on iOS are installed through TestFlight or Xcode.";

let phone = false;
let phoneOs: "android" | "ios" | null = null;

/** Whether the page is in the phone app. Known once `backend()` has resolved. */
export function onPhone(): boolean {
  return phone;
}

/** Whether the phone app is running on iOS (iPhone or iPad). */
export function onIos(): boolean {
  if (!phone) return false;
  if (phoneOs !== null) return phoneOs === "ios";
  return typeof navigator !== "undefined" && /iPhone|iPad|iPod/i.test(navigator.userAgent);
}

/**
 * Whether the page runs on the computer itself: only there is offered what
 * makes sense at a computer (opening a folder, a file or an editor, saving a
 * file, choosing a folder or files with the computer's own dialog, dropping
 * files on the window, adding an API key or a tool server's program and
 * secrets, importing chats, updating or removing Octet, speech models).
 */
export function atTheComputer(): boolean {
  return !phone;
}

/**
 * Whether the microphone button (and Settings → Voice) is offered: always on
 * a computer; on a phone when the machine that stands in can write a
 * recording down for it (`standInDictates`: it lists `dictation`). An older
 * machine: the microphone stays out.
 */
export function dictationOffered(standInDictates: boolean): boolean {
  return !phone || standInDictates;
}

/** A name for one recording, made up here (1 to 64 letters, digits, - and _). */
function recordingId(): string {
  return `rec-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

/** The layer, as the store uses it beside the `Backend` it is. */
export interface PhoneLayer extends Backend {
  /** The program underneath (for the tests). */
  readonly program: Backend;
  /** The machine that stands in now; `null` while none is on. */
  standIn(): string | null;
  /** The person chose a machine (one that is on): it stands in from now on. Resolves with whether it could. */
  choose(machine: string): boolean;
}

let current: PhoneLayer | null = null;

/** The layer in use; `null` on a computer. */
export function phoneLayer(): PhoneLayer | null {
  return current;
}

function remembered(): string | null {
  try {
    return localStorage.getItem(CHOSEN_KEY) || null;
  } catch {
    return null;
  }
}

function remember(machine: string): void {
  try {
    localStorage.setItem(CHOSEN_KEY, machine);
  } catch {
    // Not being able to remember a convenience is not worth a message.
  }
}

/** What a line to a machine reads: its own engine, Connect's copy, or nothing. */
type Line = MachineInfo["reading"];

/**
 * Wrap the phone's program. `now` is the clock (for the tests); the first
 * wait is skipped as soon as the one waited for is reached.
 */
export function phoneBackend(program: Backend, initialInfo?: AppInfo): PhoneLayer {
  phone = true;
  phoneOs = initialInfo?.phone_os ?? null;
  /** What the program said last about Connect. */
  let latest: ConnectInfo | null = null;
  /** What the program said last about each line, newer than `latest` where both say something. */
  const said = new Map<string, Line>();
  const versions = new Map<string, string>();
  let standIn: string | null = null;
  /** The machine that stood in last, kept while none does: it is preferred, and waited for, when lines come back. */
  let last: string | null = null;
  /** The device Connect runs on, when the devices said it. */
  let hub: string | null = null;
  let page: Handlers | null = null;
  /** The program's own answer about the services, per machine that stands in. */
  const servicesOf = new Map<string, Services | null>();
  /**
   * Until when a choice waits for the machine it would rather have (the one
   * that stood in last, the chosen one, the one Connect runs on) while that
   * one is on but its line is not up yet: from the first start, from the
   * moment the phone's connection to Connect is up again, and from the moment
   * the stand-in's line dropped while Connect stayed up. `0`: it does not wait.
   */
  let waitUntil = 0;
  let waitTimer: ReturnType<typeof setTimeout> | null = null;
  /** The first choice has been made (or nothing is joined): `connectInfo` answers. */
  let decided: Promise<void>;
  let decide: () => void = () => undefined;
  const restart = () => {
    decided = new Promise<void>((resolve) => (decide = resolve));
    waitUntil = Date.now() + FIRST_WAIT_MS;
  };
  restart();

  const lineOfInfo = (machine: MachineInfo): Line =>
    machine.reach === "up" ? (machine.reading ?? "machine") : machine.reading === "copy" ? "copy" : null;
  const lineOf = (machine: MachineInfo): Line => (said.has(machine.id) ? (said.get(machine.id) ?? null) : lineOfInfo(machine));
  const reachedItself = (id: string | null): boolean => {
    if (id === null) return false;
    const machine = latest?.machines.find((entry) => entry.id === id);
    return machine !== undefined && lineOf(machine) === "machine";
  };
  const onNow = (id: string | null): boolean => id !== null && latest?.machines.some((entry) => entry.id === id && entry.online) === true;
  const joined = () => latest !== null && latest.joined !== null && latest.state !== "stopped";
  /** The phone's own connection to Connect is up: only then does a line that is not up say anything about its machine. */
  const connectUp = () => latest?.state === "up";

  /** The machine that should stand in now; `undefined`: wait a moment longer before choosing. */
  const pick = (): string | null | undefined => {
    if (!joined()) return null;
    // While the phone itself is not connected, no line says anything about its machine: nothing moves.
    if (!connectUp()) return standIn;
    if (reachedItself(standIn)) return standIn;
    const waiting = Date.now() < waitUntil;
    // The one that stood in last (still standing in, or until a moment ago) comes first, and is
    // waited for while Connect says it is on: lines come back one by one after a blip.
    const before = standIn ?? last;
    if (reachedItself(before)) return before;
    if (waiting && onNow(before)) return undefined;
    const chosen = remembered();
    if (reachedItself(chosen)) return chosen;
    // At first, the one the person chose or the one Connect runs on is worth a moment's wait.
    if (waiting && onNow(chosen)) return undefined;
    if (reachedItself(hub)) return hub;
    if (waiting && onNow(hub)) return undefined;
    return latest!.machines.find((machine) => lineOf(machine) === "machine")?.id ?? null;
  };

  /** `ConnectInfo` as the page is given it: the stand-in marked `here`, each line as it was said last. */
  const shown = (info: ConnectInfo): ConnectInfo => ({
    ...info,
    machines: info.machines.map((machine): MachineInfo => {
      const here = machine.id === standIn;
      if (!said.has(machine.id)) return { ...machine, here };
      const line = said.get(machine.id) ?? null;
      if (line === lineOfInfo(machine)) return { ...machine, here };
      if (line === "machine") return { ...machine, here, reach: "up", reading: line, why: null };
      if (line === "copy") return { ...machine, here, reading: line };
      return {
        ...machine,
        here,
        reach: machine.online ? "down" : "off",
        reading: null,
        why: machine.online ? (machine.why ?? `${machine.name} cannot be reached right now.`) : machine.why,
      };
    }),
  });

  const tell = () => {
    if (latest !== null) page?.connect(shown(latest));
  };

  /** Choose again after something changed, and tell the page what came of it. */
  const settle = (quiet = false) => {
    const next = pick();
    if (next === undefined) {
      // (The wait may have been made longer meanwhile: the timer looks again when it fires.)
      waitTimer ??= setTimeout(() => {
        waitTimer = null;
        settle();
      }, Math.max(0, waitUntil - Date.now()) + 1);
      if (!quiet) tell();
      return;
    }
    decide();
    if (next === standIn) {
      if (!quiet) tell();
      return;
    }
    const before = standIn;
    standIn = next;
    if (next !== null) last = next;
    if (before !== null) page?.disconnected();
    tell();
    if (next !== null) page?.connected(versionOf(next));
  };

  /** Lines of the stand-in that came up reading Connect's copy, told to the page once it has stopped standing in. */
  const comingUp = new Map<string, string>();
  let settling: ReturnType<typeof setTimeout> | null = null;
  /** Choose again in a moment, once what the program says alongside has arrived. */
  const later = () => {
    settling ??= setTimeout(() => {
      settling = null;
      settle();
      for (const [machine, version] of comingUp) {
        if (machine === standIn || said.get(machine) !== "copy") continue;
        page?.remoteConnected(machine, version, true);
      }
      comingUp.clear();
    }, 0);
  };

  const versionOf = (machine: string): string =>
    versions.get(machine) ?? latest?.machines.find((entry) => entry.id === machine)?.version ?? "";

  /** Ask which device Connect runs on (a device that may only look is not told: then it is not known). */
  const findHub = async () => {
    try {
      hub = (await program.connectDevices()).find((device) => device.hub === true)?.id ?? null;
    } catch {
      hub = null;
    }
  };

  /** Wait a few seconds from now for the machine the layer would rather have (see `waitUntil`). */
  const waitAMoment = () => {
    waitUntil = Math.max(waitUntil, Date.now() + FIRST_WAIT_MS);
  };

  const adopt = (info: ConnectInfo) => {
    const wasJoined = joined();
    const wasUp = connectUp();
    latest = info;
    if (!joined()) {
      said.clear();
      hub = null;
      last = null;
    } else if (!wasJoined) {
      // Joined (again): the first choice is made afresh.
      restart();
      void findHub().then(() => settle());
    } else if (!wasUp && connectUp()) {
      // The phone is connected again: its lines come back one by one, the one that stood in among them.
      waitAMoment();
    }
  };

  /**
   * A request that names no machine goes to the stand-in; while the phone is
   * not connected to Connect it goes nowhere (`null`), the stand-in kept.
   */
  const target = (machine: string | null | undefined): string | null => {
    if (machine != null && machine !== "") return machine;
    return joined() && !connectUp() ? null : standIn;
  };
  /** Why a request that names no machine goes nowhere. */
  const nobody = () => (joined() && !connectUp() ? PHONE_TRYING : NONE_ON);

  /** The recording being handed over or written down, and the machine it goes to. */
  let dictating: { id: string; machine: string } | null = null;

  /** A request to the machine that stands in, or the sentence why there is none. */
  const toStandIn = (req: Parameters<Backend["request"]>[0]): Promise<Response> => {
    const to = target(null);
    if (to === null) return Promise.reject(new Error(nobody()));
    return program.request(req, to);
  };

  /**
   * Have the machine that stands in write a recording down: the pieces first,
   * one after the other, then the text. Rejects with `Stopped.` once given up
   * (`voiceStop`), and with that machine's sentence for anything else.
   */
  const dictate = async (place: DictationPlace, language: string | null, words: string[], audio: string): Promise<string> => {
    const machine = target(null);
    if (machine === null) throw new Error(nobody());
    // Nothing was said: no words, and nothing to send.
    if (audio === "") return "";
    const mine = { id: recordingId(), machine };
    dictating = mine;
    try {
      for (let index = 0, at = 0; at < audio.length; index += 1, at += ATTACHMENT_PUT_PIECE) {
        if (dictating !== mine) throw new Error(STOPPED);
        const data = audio.slice(at, at + ATTACHMENT_PUT_PIECE);
        await program.request({ dictation_put: { id: mine.id, index, data } }, machine);
      }
      if (dictating !== mine) throw new Error(STOPPED);
      const answer = await program.request({ dictation_write: { id: mine.id, place, language, words } }, machine);
      if (dictating !== mine) throw new Error(STOPPED);
      if (typeof answer === "object" && answer !== null && "text" in answer) return answer.text.text;
      throw new Error(`${machineName(machine)} did not answer with the text. Try again.`);
    } finally {
      if (dictating === mine) dictating = null;
    }
  };

  const machineName = (machine: string): string =>
    latest?.machines.find((entry) => entry.id === machine)?.name ?? "The computer";

  const services = async (machine: string): Promise<Services | null> => {
    if (servicesOf.has(machine)) return servicesOf.get(machine) ?? null;
    const capabilities = latest?.machines.find((entry) => entry.id === machine)?.capabilities ?? [];
    let known: Services | null = null;
    if (capabilities.includes("services")) {
      try {
        const answer: Response = await program.request({ services: {} }, machine);
        if (typeof answer === "object" && answer !== null && "services" in answer) known = answer.services;
      } catch {
        return null;
      }
    }
    servicesOf.set(machine, known);
    return known;
  };

  // Everything the layer does not change goes to the program as it is (looked up at each call).
  const calls = program as unknown as Record<string, (...args: unknown[]) => unknown>;
  const through = Object.fromEntries(
    Object.keys(program).map((name) => [name, (...args: unknown[]) => calls[name]!(...args)]),
  ) as unknown as Backend;
  const layer: PhoneLayer = {
    ...through,
    program,
    standIn: () => standIn,
    choose: (machine) => {
      if (!reachedItself(machine)) return false;
      remember(machine);
      if (machine === standIn) return true;
      standIn = machine;
      last = machine;
      tell();
      page?.connected(versionOf(machine));
      return true;
    },
    request: (req, machine, requestId) => {
      const to = target(machine);
      if (to === null) return Promise.reject(new Error(nobody()));
      return program.request(req, to, requestId);
    },
    capabilities: async (machine) => {
      const to = target(machine);
      return to === null ? [] : program.capabilities(to);
    },
    readImage: (thread, path, machine) => {
      const to = target(machine);
      if (to === null) return Promise.reject(new Error(nobody()));
      return program.readImage(thread, path, to);
    },
    // A phone has no file of its own to save: data goes to the machine that stands in.
    saveAttachment: async (name, data) => {
      const to = target(null);
      if (to === null) throw new Error(nobody());
      const [path] = await program.attachTo(to, [{ name, data }]);
      if (typeof path !== "string" || path === "") throw new Error(`${name} did not arrive.`);
      return path;
    },
    sendProject: () => Promise.reject(new Error("A project is copied from a computer. This device has no project folders.")),
    stopSendingProject: async () => undefined,
    appInfo: async (): Promise<AppInfo> => {
      const info = await program.appInfo();
      const known = standIn === null ? null : await services(standIn);
      // What this version of Octet knows comes from the machine that stands in (`services`); an older one says nothing.
      return { ...info, phone: true, home: null, providers: known?.providers ?? [], api_providers: known?.api_providers ?? [] };
    },
    // A phone's screen has no window to minimize or close: no buttons, and its program is not asked.
    windowFrame: async () => null,
    // A newer Octet for the phone: what Connect keeps (Android only; iOS updates via TestFlight/Xcode).
    updateCheck: () => (onIos() ? Promise.resolve(null) : program.appUpdateHeld()),
    updateInstall: () => program.appUpdateFetch(),
    // Dictation: the machine that stands in writes it down (see the top of this file).
    voiceModels: async (): Promise<SpeechModel[]> => {
      const answer = await toStandIn({ speech_models: {} });
      return typeof answer === "object" && answer !== null && "speech_models" in answer ? answer.speech_models : [];
    },
    voiceCloudModels: async (): Promise<CloudSpeechModel[]> => {
      const answer = await toStandIn({ cloud_speech_models: {} });
      return typeof answer === "object" && answer !== null && "cloud_speech_models" in answer
        ? answer.cloud_speech_models
        : [];
    },
    voiceTranscribe: (model, language, words, audio) => dictate({ computer: { model } }, language, words, audio),
    voiceTranscribeCloud: (provider, account, model, language, words, audio) =>
      dictate({ service: { provider, account, model } }, language, words, audio),
    voiceStop: async () => {
      const given = dictating;
      dictating = null;
      if (given === null) return;
      // (What it answers does not matter: the dictation is gone from the page already.)
      await program.request({ dictation_stop: { id: given.id } }, given.machine).catch(() => undefined);
    },
    voiceDownload: () => Promise.reject(new Error(MODELS_AT_THE_COMPUTER)),
    voiceRemove: () => Promise.reject(new Error(MODELS_AT_THE_COMPUTER)),
    voiceCancelDownload: async () => undefined,
    onVoiceDownload: async () => () => undefined,
    connectInfo: async () => {
      if (latest === null) {
        adopt(await program.connectInfo());
        // (Joined: the first choice is under way.)
        if (!joined()) decide();
      }
      await decided;
      return shown(latest!);
    },
    connectJoin: async (link, name) => {
      const info = await program.connectJoin(link, name);
      adopt(info);
      return shown(info);
    },
    connectLeave: async () => {
      const info = await program.connectLeave();
      adopt(info);
      settle(true);
      return shown(info);
    },
    listen: async (handlers) => {
      page = handlers;
      await program.listen({
        // (A phone's program never says these: there is no engine here.)
        connected: () => undefined,
        disconnected: () => undefined,
        engineError: () => undefined,
        notify: () => undefined,
        connect: (info) => {
          adopt(info);
          settle();
        },
        remoteConnected: (machine, version, copy) => {
          said.set(machine, copy ? "copy" : "machine");
          if (version !== "") versions.set(machine, version);
          servicesOf.delete(machine);
          if (machine === standIn && copy) {
            // The stand-in is read from Connect's copy now: it is leaving (see below), and is told
            // as an ordinary machine once it has.
            comingUp.set(machine, version);
            later();
            return;
          }
          settle(true);
          // The stand-in's coming up was `connected`; any other machine is told as it is, and the
          // list with it (a line can come back after what Connect said alongside).
          if (machine !== standIn) page?.remoteConnected(machine, version, copy);
          tell();
        },
        remoteDisconnected: (machine, why) => {
          said.set(machine, null);
          comingUp.delete(machine);
          if (machine !== standIn) {
            page?.remoteDisconnected(machine, why);
            tell();
            return;
          }
          // The stand-in's line went down. While Connect says it is on, it is waited for a moment (a
          // blip); what Connect says about it alongside (it is off, say) is taken in first, so that a
          // move is said the way it is.
          if (connectUp()) waitAMoment();
          later();
        },
        remoteNotify: (machine, batch: Notification[]) => {
          if (machine === standIn) page?.notify(batch);
          else page?.remoteNotify(machine, batch);
        },
        uploadProgress: (id, sent, size) => page?.uploadProgress(id, sent, size),
        appUpdateProgress: (done, size) => page?.appUpdateProgress?.(done, size),
      });
    },
  };
  current = layer;
  return layer;
}
