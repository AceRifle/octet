// What only the page in the phone app shows: which of the person's computers
// stands in for the phone (and changing it), the pairing screen before the
// phone has joined, the screen once it has been taken out, the line while
// none of the computers is on, a newer Octet that came through Connect, and
// taking the phone out of the Connect.
// On a computer none of these draws anything.

import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from "react";

import { nameOffered } from "../lib/machines";
import { NONE_ON, onPhone, PHONE_TRYING } from "../lib/phone";
import {
  decodePixelsAsync,
  LOOK_EVERY_MS,
  LOOK_SIZE,
  OFF,
  POINT_AT_CODE,
  readPairingLink,
  refused,
  seen,
  started,
  type Scan,
} from "../lib/scan";
import {
  chooseStandIn,
  dismissUpdate,
  installUpdate,
  joinConnect,
  leaveConnect,
  noneOn,
  phoneTrying,
  phoneUpdateBanner,
  standInOf,
  useStore,
} from "../lib/store";
import type { MachineInfo } from "../lib/types";
import { TurnedAway } from "./LetIn";
import { Button, Dialog, Spinner } from "./ui";

/** Where a pairing link comes from, said on the pairing screen. */
export const PAIR_FROM_COMPUTER = "On your computer: open Octet → Settings → Connect → Add a device";
export const PAIR_FROM_HUB = "where Connect runs";
/** Above **Scan the code**. */
export const SCAN_FROM_COMPUTER = "Scan the code your computer shows in Octet under Settings → Connect → Add a device.";
/** Said once the line has stopped for good and the program gave no reason. */
export const PHONE_STOPPED = "This phone is not connected to your Connect any more.";

/** A machine that may stand in: its own engine answers on this phone's line. */
export function mayStandIn(machine: MachineInfo): boolean {
  return machine.reach === "up" && machine.reading === "machine";
}

/** "These are Server's settings." and **Change**, at the top of Settings on a phone. */
export function StandInBar() {
  const connect = useStore((state) => state.connect);
  const standIn = useStore(standInOf);
  const [open, setOpen] = useState(false);
  if (!onPhone() || standIn === null || connect === null) return null;
  const others = connect.machines.filter((machine) => machine.id !== standIn.id && mayStandIn(machine));
  return (
    <div className="card stand-in">
      <div className="setting">
        <div className="setting-text">
          <p className="setting-title">These are {standIn.name}'s settings.</p>
          <p className="setting-about">New threads run on {standIn.name} too.</p>
        </div>
        <div className="setting-control">
          <Button aria-expanded={open} onClick={() => setOpen(!open)}>
            Change
          </Button>
        </div>
      </div>
      {open && (
        <div className="stand-in-choices" role="group" aria-label="Show the settings of">
          {others.length === 0 ? (
            <p className="setting-about">None of your other computers is on right now.</p>
          ) : (
            others.map((machine) => (
              <Button
                key={machine.id}
                kind="quiet"
                onClick={() => {
                  setOpen(false);
                  chooseStandIn(machine.id);
                }}
              >
                {machine.name}
              </Button>
            ))
          )}
        </div>
      )}
    </div>
  );
}

/**
 * The one line while the phone is not connected to Connect (Octet keeps
 * trying), or while none of the person's computers is on. What is on screen
 * stays, and can be read.
 */
export function NoneOnLine() {
  const trying = useStore(phoneTrying);
  const none = useStore(noneOn);
  if (!trying && !none) return null;
  return (
    <div className="banner banner-quiet" role="status">
      {trying && <Spinner size={12} />}
      <span className="banner-text">{trying ? PHONE_TRYING : NONE_ON}</span>
    </div>
  );
}

/**
 * A newer Octet for the phone that its Connect keeps: Install hands it to
 * Android's installer. Shown above what is on screen (`Banners`), and in the
 * phone layout also at the top of the list, which then has the screen to
 * itself (only one of the two is on screen at a time).
 */
export function PhoneUpdate() {
  const update = useStore((state) => state.update);
  const banner = phoneUpdateBanner(update);
  if (banner === null) return null;
  return (
    <div className="banner" role="status">
      {banner.busy && <Spinner size={12} />}
      <span className="banner-text">{banner.text}</span>
      {banner.buttons && (
        <>
          <Button kind="primary" size="small" onClick={() => void installUpdate()}>
            Install
          </Button>
          <Button kind="quiet" size="small" onClick={dismissUpdate}>
            Later
          </Button>
        </>
      )}
    </div>
  );
}

/** Something that finds the text of a QR code in the live picture: the browser's own detector when there is one, and `jsqr` when that finds nothing. */
type Looker = (video: HTMLVideoElement) => Promise<string | null>;

interface Detected {
  rawValue: string;
}
type DetectorClass = new (options: { formats: string[] }) => { detect(source: HTMLVideoElement): Promise<Detected[]> };

function makeLooker(): Looker {
  const Detector = (window as unknown as { BarcodeDetector?: DetectorClass }).BarcodeDetector;
  let detector: InstanceType<DetectorClass> | null = null;
  try {
    if (Detector !== undefined) detector = new Detector({ formats: ["qr_code"] });
  } catch {
    detector = null;
  }
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("2d", { willReadFrequently: true });
  return async (video) => {
    if (video.readyState < 2 || video.videoWidth === 0 || video.videoHeight === 0) return null;
    if (detector !== null) {
      try {
        const texts = (await detector.detect(video)).map((code) => code.rawValue).filter((text) => text !== "");
        // A pairing link first, when several codes are in the picture.
        const text = texts.find((text) => readPairingLink(text) !== null) ?? texts[0] ?? null;
        // (Nothing found: the small decoder looks too. A WebView may offer the detector and never read a code
        // with it — seen in Android 17's virtual phone, where it reads none even in a clean picture.)
        if (text !== null) return text;
      } catch {
        // It cannot read this picture: the small decoder does from now on.
        detector = null;
      }
    }
    if (context === null) return null;
    const scale = Math.min(1, LOOK_SIZE / Math.max(video.videoWidth, video.videoHeight));
    const width = Math.max(1, Math.round(video.videoWidth * scale));
    const height = Math.max(1, Math.round(video.videoHeight * scale));
    canvas.width = width;
    canvas.height = height;
    context.drawImage(video, 0, 0, width, height);
    return decodePixelsAsync(context.getImageData(0, 0, width, height).data, width, height);
  };
}

/**
 * Scan the code: the back camera, a live picture with a frame, a code looked
 * for a few times a second. A pairing link stops the camera and shows where it
 * leads and what this phone will be called there; nothing is joined before
 * **Join**. The camera is switched off when this screen is left or the app
 * goes to the background.
 */
function ScanCode({
  name,
  joining,
  onJoin,
}: {
  name: string;
  joining: boolean;
  onJoin: (link: string) => Promise<string | null>;
}) {
  const [scan, setScan] = useState<Scan>(OFF);
  const [problem, setProblem] = useState<string | null>(null);
  const video = useRef<HTMLVideoElement>(null);
  const stream = useRef<MediaStream | null>(null);
  /** Counts the starts: an answer for a start that was given up is not used. */
  const starts = useRef(0);

  const stop = useCallback(() => {
    starts.current += 1;
    for (const track of stream.current?.getTracks() ?? []) track.stop();
    stream.current = null;
    if (video.current !== null) video.current.srcObject = null;
  }, []);

  // Leaving the screen switches the camera off.
  useEffect(() => stop, [stop]);
  // So does the app going to the background.
  useEffect(() => {
    const onHidden = () => {
      // (Android's own question for the camera hides the page too: while the camera is still being asked for,
      // nothing runs that could be switched off, and the answer is waited for.)
      if (!document.hidden || stream.current === null) return;
      stop();
      setScan((now) => (now.step === "starting" || now.step === "looking" ? OFF : now));
    };
    document.addEventListener("visibilitychange", onHidden);
    return () => document.removeEventListener("visibilitychange", onHidden);
  }, [stop]);

  const begin = async () => {
    stop();
    const start = starts.current;
    setProblem(null);
    setScan({ step: "starting" });
    try {
      if (navigator.mediaDevices?.getUserMedia === undefined) throw new DOMException("No camera here.", "NotFoundError");
      const media = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: "environment" } }, audio: false });
      if (starts.current !== start) {
        for (const track of media.getTracks()) track.stop();
        return;
      }
      stream.current = media;
      setScan(started);
    } catch (err) {
      if (starts.current !== start) return;
      stop();
      setScan(refused(err));
    }
  };

  // While looking: the picture on screen, and a look at it a few times a second.
  const looking = scan.step === "looking";
  useEffect(() => {
    const element = video.current;
    if (!looking || element === null || stream.current === null) return;
    if (element.srcObject !== stream.current) element.srcObject = stream.current;
    void element.play().catch(() => undefined);
    const look = makeLooker();
    let busy = false;
    let alive = true;
    const timer = setInterval(() => {
      if (busy) return;
      busy = true;
      void look(element)
        .catch(() => null)
        .then((text) => {
          busy = false;
          if (alive && text !== null) setScan((now) => seen(now, text));
        });
    }, LOOK_EVERY_MS);
    return () => {
      alive = false;
      clearInterval(timer);
    };
  }, [looking]);

  // A pairing link was found: the camera is not needed any more.
  const found = scan.step === "found" ? scan.found : null;
  useEffect(() => {
    if (found !== null) stop();
  }, [found, stop]);

  const join = async () => {
    if (found === null || joining) return;
    setProblem(null);
    const failed = await onJoin(found.link);
    if (failed !== null) setProblem(failed);
  };

  return (
    <section className="card connect-join scan" aria-label="Scan the code">
      <h1 className="setting-title">Join your Connect</h1>
      {scan.step === "off" && (
        <>
          <p className="setting-about">{SCAN_FROM_COMPUTER}</p>
          <div className="connect-join-actions">
            <Button kind="primary" icon="camera" onClick={() => void begin()}>
              Scan the code
            </Button>
          </div>
        </>
      )}
      {(scan.step === "starting" || scan.step === "looking") && (
        <>
          <div className="scan-view">
            <video ref={video} className="scan-video" muted playsInline autoPlay aria-label="What the camera sees" />
            <span className="scan-frame" aria-hidden="true" />
            {scan.step === "starting" && (
              <span className="scan-wait">
                <Spinner size={16} />
              </span>
            )}
          </div>
          <p className="scan-hint">{POINT_AT_CODE}</p>
          {scan.step === "looking" && scan.note !== null && (
            <p className="scan-note" role="status">
              {scan.note}
            </p>
          )}
          <div className="connect-join-actions">
            <Button
              kind="quiet"
              onClick={() => {
                stop();
                setScan(OFF);
              }}
            >
              Stop the camera
            </Button>
          </div>
        </>
      )}
      {found !== null && (
        <>
          <p className="setting-title" role="status">
            The code leads to {found.place}.
          </p>
          <p className="setting-about">This phone will be called {name} there. You can change that below.</p>
          <div className="connect-join-actions">
            <Button kind="primary" disabled={joining} onClick={() => void join()}>
              {joining ? "Joining…" : "Join"}
            </Button>
            <Button kind="quiet" disabled={joining} onClick={() => void begin()}>
              Scan again
            </Button>
            {joining && <Spinner size={13} />}
          </div>
          {problem !== null && (
            <p className="connect-problem" role="alert">
              {problem}
            </p>
          )}
        </>
      )}
      {scan.step === "refused" && (
        <>
          <p className="setting-about" role="status">
            {scan.why}
          </p>
          <div className="connect-join-actions">
            <Button onClick={() => void begin()}>Try the camera again</Button>
          </div>
        </>
      )}
    </section>
  );
}

/** The phone has not joined a Connect: this is all it shows. */
export function PairingScreen() {
  const info = useStore((state) => state.info);
  const [link, setLink] = useState("");
  const [typed, setTyped] = useState<string | null>(null);
  const [joining, setJoining] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const name = nameOffered(typed, info);
  const linkId = useId();
  const nameId = useId();
  const problemId = useId();

  const join = async (event: FormEvent) => {
    event.preventDefault();
    if (joining || link.trim() === "") return;
    setJoining(true);
    setProblem(null);
    const failed = await joinConnect(link, name);
    setJoining(false);
    if (failed === null) setLink("");
    else setProblem(failed);
  };

  /** Join with the link the camera read (only once **Join** was tapped). */
  const joinScanned = async (scanned: string): Promise<string | null> => {
    if (joining) return null;
    setJoining(true);
    setProblem(null);
    const failed = await joinConnect(scanned, name);
    setJoining(false);
    return failed;
  };

  return (
    <main className="phone-screen">
      {/* (A phone's camera; a computer pastes the link.) */}
      {/* Waited to be let in and was not: why, above the ways to join again. */}
      <TurnedAway />
      {onPhone() && <ScanCode name={name} joining={joining} onJoin={joinScanned} />}
      <form className="card connect-join" onSubmit={(event) => void join(event)}>
        {/* On a phone the heading is above the camera; this is the other way in. */}
        {onPhone() ? <h2 className="setting-title">Or paste the link</h2> : <h1 className="setting-title">Join your Connect</h1>}
        <label className="field-label" htmlFor={linkId}>
          The link
        </label>
        <input
          id={linkId}
          className="text-input"
          type="text"
          value={link}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          placeholder="octet://join/…"
          disabled={joining}
          aria-describedby={problem !== null ? problemId : undefined}
          aria-invalid={problem !== null}
          onChange={(event) => setLink(event.target.value)}
        />
        {problem !== null && (
          <p className="connect-problem" id={problemId} role="alert">
            {problem}
          </p>
        )}
        <label className="field-label" htmlFor={nameId}>
          What this phone is called there
        </label>
        <input
          id={nameId}
          className="text-input"
          type="text"
          value={name}
          spellCheck={false}
          autoComplete="off"
          disabled={joining}
          onChange={(event) => setTyped(event.target.value)}
        />
        <div className="connect-join-actions">
          <Button kind="primary" type="submit" disabled={joining || link.trim() === ""}>
            {joining ? "Joining…" : "Join"}
          </Button>
          {joining && <Spinner size={13} />}
        </div>
        <p className="setting-about">{PAIR_FROM_COMPUTER}</p>
        <p className="setting-about">
          or run <code>octet connect pair</code> {PAIR_FROM_HUB}
        </p>
      </form>
    </main>
  );
}

/** The phone was taken out of the Connect (or its line stopped for good): why, and pairing again. */
export function StoppedScreen() {
  const why = useStore((state) => state.connect?.why ?? null) ?? PHONE_STOPPED;
  const [leaving, setLeaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const again = async () => {
    setLeaving(true);
    setProblem(null);
    const failed = await leaveConnect();
    setLeaving(false);
    if (failed !== null) setProblem(failed);
  };
  return (
    <main className="phone-screen">
      <div className="card connect-join">
        <p className="setting-title" role="status">
          {why}
        </p>
        <div className="connect-join-actions">
          <Button kind="primary" disabled={leaving} onClick={() => void again()}>
            Pair again
          </Button>
          {leaving && <Spinner size={13} />}
        </div>
        {problem !== null && (
          <p className="connect-problem" role="alert">
            {problem}
          </p>
        )}
      </div>
    </main>
  );
}

/** "Remove this phone from your Connect", asked once; afterwards the pairing screen shows. */
export function RemovePhone() {
  const [asking, setAsking] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const close = () => {
    if (leaving) return;
    setAsking(false);
    setProblem(null);
  };
  const leave = async () => {
    setLeaving(true);
    setProblem(null);
    const failed = await leaveConnect();
    setLeaving(false);
    if (failed !== null) setProblem(failed);
  };
  return (
    <>
      <div className="card">
        <div className="setting">
          <div className="setting-text">
            <p className="setting-title">Remove this phone from your Connect</p>
            <p className="setting-about">Your computers and their threads stay as they are.</p>
          </div>
          <div className="setting-control">
            <Button kind="danger" onClick={() => setAsking(true)}>
              Remove…
            </Button>
          </div>
        </div>
      </div>
      {asking && (
        <Dialog
          title="Remove this phone from your Connect?"
          onClose={close}
          actions={
            <>
              <Button kind="quiet" disabled={leaving} onClick={close}>
                Cancel
              </Button>
              <Button kind="danger" disabled={leaving} onClick={() => void leave()}>
                {leaving ? "Removing…" : "Remove"}
              </Button>
            </>
          }
        >
          <p>This phone no longer sees your computers. To come back later, pair it again with a new link.</p>
          {problem !== null && (
            <p className="dialog-problem" role="alert">
              {problem}
            </p>
          )}
        </Dialog>
      )}
    </>
  );
}
