// Settings → Connect: joining the user's own Connect, and, once joined, what
// it looks like from this computer: the address, the computers, the devices
// (and adding one, with a QR code), what the others may do here, and leaving.

import { useEffect, useId, useState, type FormEvent, type ReactNode } from "react";

import { answersItself, lookOnlySignIn, maySignInThere, missingLead, setUpWanted, signedInWords } from "../lib/elsewhere";
import { connectionWords, deviceWords, hubTag, machineWords, nameOffered, removable, THIS_PC } from "../lib/machines";
import { asksOf, deviceAsks, gateWords, shownAsk, triesWords, waitingCode, waitingFirst } from "../lib/letin";
import {
  choose,
  CODE_PIXELS,
  codePath,
  codeSize,
  copyLink,
  failed,
  joinedWords,
  KINDS,
  lastingWords,
  made,
  making,
  mayAddDevice,
  ON_COMPUTER,
  ON_PHONE,
  RAN_OUT,
  seen,
  START,
  ticked,
  type Adding,
} from "../lib/pairing";
import {
  changedLast,
  countWords,
  DROP_QUESTION,
  KEPT_LEAD,
  keptWords,
  localOverridesWith,
  mayChoose,
  notSharedWords,
  overrideDriftSummary,
  secretsWords,
  SHARED_SETTINGS,
  standingWords,
} from "../lib/shared";
import {
  can,
  changeSettings,
  dropKeptVersion,
  hereName,
  joinConnect,
  leaveConnect,
  loadDevices,
  loadGate,
  loadSelfUpdate,
  loadShared,
  pairDevice,
  pairingShown,
  pushLocalOverrideToShared,
  putAskAside,
  removeDevice,
  resetAllLocalOverrides,
  chooseKeptVersion,
  updateMachineOctet,
  useStore,
} from "../lib/store";
import { machineUpdateView, newestKnownVersion } from "../lib/selfupdate";
import type { ConnectAccess, ConnectDevice, ConnectGate, ConnectInfo, MachineInfo, SharedOverview } from "../lib/types";
import { atTheComputer } from "../lib/phone";
import { MissingList, SetUpCard } from "./Elsewhere";
import { AskInline, TurnedAway, Waiting } from "./LetIn";
import { RemovePhone } from "./PhoneParts";
import { ProgramsThere } from "./ProgramInstall";

/** On a phone: the tag of the computer that stands in, and of the phone among the devices. */
const STANDS_IN = "Stands in";
const THIS_PHONE_TAG = "This phone";
import { Button, Dialog, Icon, Spinner } from "./ui";
import { MarkedBox, Row, RowText, SettingBox, SubHead } from "./SettingRow";
import { SectionTitle, useMarked } from "./SettingsSearch";
import { CONNECT, settingTarget, thingTarget, type SettingText } from "../lib/settingstexts";

export function ConnectSettings() {
  const connect = useStore((state) => state.connect);
  // (Before the app has said anything about Connect, and with a program from before it: not joined.)
  if (connect === null || connect.joined === null) return <NotJoined />;
  // Joined, and waiting to be let in: only that, until it is in (or refused: then not joined, with why).
  const code = waitingCode(connect);
  if (code !== null) {
    return (
      <section>
        <SectionTitle tab="connect" />
        <Waiting connect={connect} code={code} />
      </section>
    );
  }
  return <Joined connect={connect} joined={connect.joined} />;
}

// ───────────────────────── not joined ─────────────────────────

function NotJoined() {
  const [link, setLink] = useState("");
  // Filled in with this computer's own name until something else is typed there.
  const info = useStore((state) => state.info);
  const [typed, setTyped] = useState<string | null>(null);
  const name = nameOffered(typed, info);
  const [joining, setJoining] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const linkId = useId();
  const nameId = useId();
  const problemId = useId();
  const joinMark = useMarked<HTMLFormElement>(settingTarget(CONNECT.join));

  const join = async (event: FormEvent) => {
    event.preventDefault();
    if (joining || link.trim() === "") return;
    setJoining(true);
    setProblem(null);
    // The link works once and is kept nowhere: it goes to the program, and the field is emptied.
    const failed = await joinConnect(link, name);
    setJoining(false);
    if (failed === null) setLink("");
    else setProblem(failed);
  };

  return (
    <section>
      <SectionTitle tab="connect" />
      <p className="settings-lead">
        Octet Connect links your computers through a server of your own: that server is the meeting point. Threads you
        start there keep working when this PC is off, and you follow them from here. Nothing goes to anybody else.
      </p>
      <TurnedAway />
      <form
        id={settingTarget(CONNECT.join)}
        ref={joinMark.ref}
        className={`card connect-join${joinMark.marked ? " setting-marked" : ""}`}
        onSubmit={(event) => void join(event)}
      >
        <p className="setting-title">{CONNECT.join.title}</p>
        <p className="setting-about">
          On the computer where Connect runs, type <code>octet connect pair</code> and paste the link it prints here.
        </p>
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
          What this computer is called there
        </label>
        <input
          id={nameId}
          className="text-input"
          type="text"
          value={name}
          spellCheck={false}
          autoComplete="off"
          placeholder="This computer's own name"
          disabled={joining}
          onChange={(event) => setTyped(event.target.value)}
        />
        <p className="setting-about">Left empty, it goes by the computer's own name.</p>
        <div className="connect-join-actions">
          <Button kind="primary" type="submit" disabled={joining || link.trim() === ""}>
            {joining ? "Joining…" : "Join"}
          </Button>
          {joining && <Spinner size={13} />}
        </div>
      </form>
      <p className="settings-foot">
        Signing in to your AI accounts is never copied between computers: each one signs in itself.
      </p>
    </section>
  );
}

// ───────────────────────── joined ─────────────────────────

function Joined({ connect, joined }: { connect: ConnectInfo; joined: NonNullable<ConnectInfo["joined"]> }) {
  const words = connectionWords(connect);
  const machines = useStore((state) => state.machines);
  const closed = useStore((state) => state.setUpClosed);
  const setUp = setUpWanted(machines, closed);
  const phone = !atTheComputer();
  const gate = useGate(connect);
  return (
    <section>
      <SectionTitle tab="connect" />
      {setUp.map((machine) => (
        <SetUpCard key={machine.id} machine={machine} />
      ))}
      <div className="card">
        <Fact text={CONNECT.address} more={[gateWords(gate), triesWords(gate)]}>
          <span className="mono connect-value">{joined.address}</span>
        </Fact>
        <Fact
          text={CONNECT.name}
          about={phone || joined.machine ? undefined : "It only looks at the others: it runs no threads for them."}
        >
          <span className="connect-value">{joined.name}</span>
        </Fact>
        <Fact text={CONNECT.connection} about={words.detail ?? undefined} more={words.todo}>
          <span className={`connect-state connect-state-${words.kind}`} role="status">
            {words.kind === "trying" && <Spinner size={12} />}
            {words.text}
          </span>
        </Fact>
      </div>
      {connect.rights === "look" && (
        <p className="settings-note">This device may only look at your other computers: it cannot change anything there.</p>
      )}

      <SubHead text={CONNECT.computers} />
      <div className="card">
        {connect.machines.map((machine) => (
          <MarkedBox className="account" key={machine.id} target={thingTarget("computer", machine.id)}>
            <div className="account-main">
              <p className="account-name">
                {machine.name}
                {machine.here && <span className="tag">{phone ? STANDS_IN : THIS_PC}</span>}
              </p>
              {/* (Once the connection has stopped for good, what was last known is not said to be on or off.) */}
              <p className="account-who">{machineWords(machine, connect.state === "stopped")}</p>
              <OctetThere machine={machine} connect={connect} />
              <SignedInThere machine={machine} connect={connect} />
            </div>
          </MarkedBox>
        ))}
        {connect.machines.length === 0 && <p className="provider-empty">No computer of your Connect runs threads yet.</p>}
      </div>

      <Devices connect={connect} own={joined.device} />

      <Shared connect={connect} />

      {joined.machine && !phone && <AccessHere />}

      <SubHead text={CONNECT.leaving} />
      {phone ? (
        <RemovePhone />
      ) : connect.hub ? (
        <p className="settings-note">
          Connect itself runs on this computer, so this computer cannot leave it. To take Connect away altogether, type{" "}
          <code>octet connect remove</code> in a terminal here.
        </p>
      ) : (
        <Leave />
      )}
    </section>
  );
}

/**
 * How new devices come in, as far as it is known here: asked again when the
 * line, what this device may do, who waits, or what Connect says about
 * letting devices in changes. `null` while nothing
 * is known (and from an older program or Connect, which says nothing of it).
 */
function useGate(connect: ConnectInfo): ConnectGate | null {
  const [gate, setGate] = useState<ConnectGate | null>(null);
  useEffect(() => {
    if (connect.state !== "up") return;
    let current = true;
    void loadGate().then((got) => current && setGate(got));
    return () => {
      current = false;
    };
  }, [connect.state, connect.rights, connect.hub, connect.asking, connect.letting_in?.approval, connect.letting_in?.public]);
  return gate;
}

/**
 * Octet's own version on a Connect computer, with an inline Update / Restart
 * button when a newer signed version is available (shown for every other
 * computer on desktop, and for all computers including the stand-in on phone).
 */
function OctetThere({ machine, connect }: { machine: MachineInfo; connect: ConnectInfo }) {
  const phone = !atTheComputer();
  const there = useStore((state) => state.machines[machine.id]);
  const selfUpdates = useStore((state) => state.selfUpdates);
  const localVersion = useStore((state) => state.info?.version ?? "");
  const localAvailable = useStore((state) => state.update.available);
  const status = selfUpdates[machine.here ? "" : machine.id];

  useEffect(() => {
    if (machine.here && !phone) return;
    if (connect.state !== "up") return;
    void loadSelfUpdate(machine.here ? null : machine.id, false);
  }, [connect.state, machine.id, machine.here, phone]);

  if (machine.here && !phone) return null;
  if (connect.state === "stopped") return null;

  const newest = newestKnownVersion(localVersion, localAvailable, selfUpdates, connect.machines);
  const view = machineUpdateView(machine, there, status, connect.rights, newest);
  if (view.version === "" && status === undefined) return null;

  const target = machine.here ? null : machine.id;
  return (
    <div className="octet-there">
      <div className="program-there-head">
        <span className="elsewhere-what">Octet</span>
        {view.version !== "" && <code className="provider-version">{view.version}</code>}
        {(view.action === "update" || view.action === "restart") && view.buttonLabel !== null && (
          <span className="program-there-button">
            <Button
              kind="primary"
              size="small"
              className="button-xs"
              icon="download"
              onClick={() => void updateMachineOctet(target)}
            >
              {view.buttonLabel}
            </Button>
          </span>
        )}
        {view.action === "busy" && view.buttonLabel !== null && (
          <span className="program-there-button">
            <Button size="small" className="button-xs" disabled>
              <Spinner size={12} />
              {view.buttonLabel}
            </Button>
          </span>
        )}
      </div>
      {(view.tooOld && view.available !== null) || view.error !== null ? (
        <p className="setting-about">{view.error ?? view.summary}</p>
      ) : null}
    </div>
  );
}

/**
 * What a computer of the list is signed in to, and, for another computer,
 * what it lacks of the subscriptions the others have, with a Sign in each
 * (its own sign-in, on the service's page). Only said of a computer that
 * answers itself right now.
 */
function SignedInThere({ machine, connect }: { machine: MachineInfo; connect: ConnectInfo }) {
  const programs = useStore((state) => state.info?.providers ?? []);
  const own = useStore((state) => state.accounts);
  const there = useStore((state) => state.machines[machine.id]);
  if (machine.here) return <p className="account-who">{signedInWords(own, programs)}</p>;
  if (there === undefined || !answersItself(there)) return null;
  const missing = there.elsewhere ?? [];
  const buttons = maySignInThere(connect.rights);
  return (
    <>
      <p className="account-who">{signedInWords(there.accounts, programs)}</p>
      <ProgramsThere machine={there} programs={programs} acts={buttons} />
      {missing.length > 0 && (
        <div className="elsewhere">
          <p className="account-who elsewhere-lead">{missingLead(there.name)}</p>
          <MissingList list={missing} machine={there} buttons={buttons} />
          {!buttons && <p className="setting-about">{lookOnlySignIn(there.name)}</p>}
        </div>
      )}
    </>
  );
}

function Fact({
  text,
  about,
  more = null,
  children,
}: {
  text: SettingText;
  /** Says more here and now than the table's sentence. */
  about?: string;
  /** More lines: what to do about it, or what else is so. (`null`: none.) */
  more?: string | null | readonly (string | null)[];
  children: ReactNode;
}) {
  return (
    <SettingBox text={text} className="connect-fact">
      <RowText text={text} about={about}>
        {(Array.isArray(more) ? more : [more]).map(
          (line, index) =>
            line !== null && (
              <p className="setting-about" key={index}>
                {line}
              </p>
            ),
        )}
      </RowText>
      <div className="setting-control">{children}</div>
    </SettingBox>
  );
}

// ───────────────────────── the devices ─────────────────────────

function Devices({ connect, own }: { connect: ConnectInfo; own: string }) {
  /** `null` until they have arrived. */
  const [devices, setDevices] = useState<ConnectDevice[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [asking, setAsking] = useState<ConnectDevice | null>(null);
  const [removing, setRemoving] = useState(false);
  const [removeProblem, setRemoveProblem] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  // Asked again whenever something about Connect changes: a device may have come or gone.
  useEffect(() => {
    let current = true;
    loadDevices().then(
      (list) => {
        if (!current) return;
        setDevices(list);
        setProblem(null);
      },
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, [connect]);

  const close = () => {
    if (removing) return;
    setAsking(null);
    setRemoveProblem(null);
  };
  const remove = async (device: ConnectDevice) => {
    setRemoving(true);
    setRemoveProblem(null);
    try {
      setDevices(await removeDevice(device.id));
      setAsking(null);
    } catch (err) {
      setRemoveProblem(err instanceof Error ? err.message : String(err));
    } finally {
      setRemoving(false);
    }
  };

  return (
    <>
      <SubHead text={CONNECT.devices} />
      <div className="card">
        {problem !== null ? (
          <p className="provider-empty" role="alert">
            {problem}
          </p>
        ) : devices === null ? (
          <p className="provider-empty">
            <Spinner size={12} /> Loading…
          </p>
        ) : (
          // Those that wait to be let in first, with the same two buttons as the dialog.
          waitingFirst(devices).map((device) => {
            const asks = connect.rights === "everything" ? deviceAsks(device) : null;
            return (
              <MarkedBox
                className={asks !== null ? "account letin-row" : "account"}
                key={device.id}
                target={thingTarget("device", device.id)}
              >
                <div className="account-main">
                  <p className="account-name">
                    {device.name}
                    {device.id === own && <span className="tag">{atTheComputer() ? THIS_PC : THIS_PHONE_TAG}</span>}
                    {hubTag(device, own) !== null && <span className="tag">{hubTag(device, own)}</span>}
                  </p>
                  <p className="account-who">{deviceWords(device)}</p>
                </div>
                {asks !== null && <AskInline asking={asks} done={setDevices} compact />}
                {/* Only a device that may do everything removes others; this computer leaves instead, and the
                    computer Connect itself runs on stays. */}
                {asks === null && removable(device, own, connect.rights) && (
                  <div className="account-actions">
                    <Button size="small" kind="quiet" aria-label={`Remove ${device.name}`} onClick={() => setAsking(device)}>
                      Remove
                    </Button>
                  </div>
                )}
              </MarkedBox>
            );
          })
        )}
      </div>
      {/* A device that may only look is not offered it: Connect would refuse. */}
      {mayAddDevice(connect) && (
        <div className="connect-add">
          <Button onClick={() => setAdding(true)}>Add a device…</Button>
        </div>
      )}
      {/* Closing takes the dialog away, and the link with it. */}
      {adding && <AddDevice onClose={() => setAdding(false)} onDevices={setDevices} />}
      {asking !== null && (
        <Dialog
          title={`Remove ${asking.name} from your Connect?`}
          onClose={close}
          actions={
            <>
              <Button kind="quiet" disabled={removing} onClick={close}>
                Cancel
              </Button>
              <Button kind="danger" disabled={removing} onClick={() => void remove(asking)}>
                {removing ? "Removing…" : "Remove"}
              </Button>
            </>
          }
        >
          <p>
            It is cut off within seconds and cannot come in again until it joins with a new link.
            {asking.machine && " The threads on it stay there."}
          </p>
          {removeProblem !== null && (
            <p className="dialog-problem" role="alert">
              {removeProblem}
            </p>
          )}
        </Dialog>
      )}
    </>
  );
}

// ───────────────────────── adding a device ─────────────────────────

const messageOf = (err: unknown) => (err instanceof Error ? err.message : String(err));

/**
 * Add a device: what it may do, then a code to point a phone at and the link
 * as text. The link is held here while it is shown and nowhere else; closing
 * the dialog forgets it. While it is shown the devices are asked for every two
 * seconds: one that was not there before has come in with it.
 */
function AddDevice({ onClose: closed, onDevices }: { onClose: () => void; onDevices: (devices: ConnectDevice[]) => void }) {
  const [adding, setAdding] = useState<Adding>(START);
  const [copied, setCopied] = useState(false);
  const group = useId();
  const showing = adding.step === "shown";
  // A device that asks to come in while this is open is shown here, in place of the code (and in no dialog
  // of its own). Closed without deciding, it waits in the list of devices.
  const asking = useStore((state) => shownAsk(asksOf(state.connect), state.askAside));
  useEffect(() => {
    pairingShown(true);
    return () => pairingShown(false);
  }, []);
  const onClose = () => {
    if (asking !== null) putAskAside(asking);
    closed();
  };

  useEffect(() => {
    if (!showing) return;
    const timer = setInterval(() => {
      setAdding((now) => ticked(now, Date.now()));
      loadDevices().then(
        (devices) => {
          onDevices(devices);
          setAdding((now) => seen(now, devices));
        },
        () => undefined,
      );
    }, 2000);
    return () => clearInterval(timer);
  }, [showing, onDevices]);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);

  const make = async () => {
    const look = adding.look;
    setAdding(making);
    setCopied(false);
    // The devices before the link: one that is not among them came in with it.
    const before = await loadDevices().catch((): ConnectDevice[] => []);
    try {
      const pairing = await pairDevice(look);
      setAdding((now) => made(now, pairing, before, Date.now()));
    } catch (err) {
      setAdding((now) => failed(now, messageOf(err)));
    }
  };
  const copy = async () => setCopied(await copyLink(adding, navigator.clipboard));

  const close = (
    <Button kind="quiet" onClick={onClose}>
      {adding.step === "choose" || adding.step === "making" ? "Cancel" : "Close"}
    </Button>
  );
  const actions =
    adding.step === "choose" ? (
      <>
        {close}
        <Button kind="primary" onClick={() => void make()}>
          Make a code
        </Button>
      </>
    ) : adding.step === "making" ? (
      close
    ) : adding.step === "joined" ? (
      <Button kind="primary" onClick={onClose}>
        Done
      </Button>
    ) : (
      <>
        {close}
        <Button kind="primary" onClick={() => void make()}>
          Make another
        </Button>
      </>
    );

  return (
    <Dialog title="Add a device" onClose={onClose} actions={asking !== null ? close : actions}>
      {asking !== null && <AskInline key={`${asking.device}|${asking.code}`} asking={asking} done={onDevices} />}
      {asking === null && adding.step === "choose" && (
        <>
          <p>What may the new device do?</p>
          <div className="pair-kinds" role="radiogroup" aria-label="What the new device may do">
            {KINDS.map((kind) => (
              <label className="setting connect-choice" key={kind.label}>
                <input
                  type="radio"
                  name={group}
                  checked={adding.look === kind.look}
                  onChange={() => setAdding((now) => choose(now, kind.look))}
                />
                <span className="setting-text">
                  <span className="setting-title">{kind.label}</span>
                  <span className="setting-about">{kind.about}</span>
                </span>
              </label>
            ))}
          </div>
          {adding.problem !== null && (
            <p className="dialog-problem" role="alert">
              {adding.problem}
            </p>
          )}
        </>
      )}
      {asking === null && adding.step === "making" && (
        <p className="dialog-status">
          <Spinner size={13} /> Making a code…
        </p>
      )}
      {asking === null && adding.step === "shown" && (
        <div className="pair-shown">
          <QrCode squares={adding.pairing.squares} />
          <p className="pair-lasting">{lastingWords(adding.pairing.minutes)}</p>
          <p>{ON_PHONE}</p>
          <p>{ON_COMPUTER}</p>
          <div className="pair-link">
            <code className="mono">{adding.pairing.link}</code>
            <Button size="small" aria-label="Copy the link" onClick={() => void copy()}>
              {copied ? "Copied" : "Copy"}
            </Button>
          </div>
        </div>
      )}
      {asking === null && adding.step === "joined" && <p role="status">{joinedWords(adding.name, adding.look)}</p>}
      {asking === null && adding.step === "over" && <p role="status">{RAN_OUT}</p>}
    </Dialog>
  );
}

/** A QR code drawn from its squares: black on white with a white border, whatever the app's colours. */
function QrCode({ squares }: { squares: boolean[][] }) {
  const size = codeSize(squares);
  return (
    <svg
      className="pair-code"
      viewBox={`0 0 ${size} ${size}`}
      width={CODE_PIXELS}
      height={CODE_PIXELS}
      shapeRendering="crispEdges"
      role="img"
      aria-label="A QR code of the pairing link"
    >
      <rect width={size} height={size} fill="#ffffff" />
      <path d={codePath(squares)} fill="#000000" />
    </svg>
  );
}

// ───────────────────────── what the computers share ─────────────────────────

type Kept = SharedOverview["kept"][number];

/** A heading inside the shared part, with its lines under it. */
function SharedPart({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="setting shared-part">
      <div className="setting-text">
        <p className="setting-title">{title}</p>
        {children}
      </div>
    </div>
  );
}

function Shared({ connect }: { connect: ConnectInfo }) {
  const accounts = useStore((state) => state.accounts);
  const settings = useStore((state) => state.settings);
  const name = useStore(hereName);
  const canSyncedSettings = useStore((state) => can(state, "synced_app_settings"));
  const [overridesOpen, setOverridesOpen] = useState(false);
  const whereLabel = atTheComputer() ? "this computer" : name;
  /** `null` until it has arrived. */
  const [overview, setOverview] = useState<SharedOverview | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  /** The version whose *Drop it* asks first. */
  const [asking, setAsking] = useState<Kept | null>(null);
  /** The version being used or dropped right now. */
  const [busy, setBusy] = useState<string | null>(null);
  const [choiceProblem, setChoiceProblem] = useState<string | null>(null);
  const [resettingOverrides, setResettingOverrides] = useState(false);
  const [pushingOverride, setPushingOverride] = useState<string | null>(null);
  const choose = mayChoose(connect.rights);
  const now = Date.now();

  // Asked again whenever this computer's link says something new about the set.
  useEffect(() => {
    let current = true;
    loadShared().then(
      (got) => {
        if (!current) return;
        setOverview(got);
        setProblem(null);
      },
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, [connect.shared, connect.secrets, connect.state]);

  const act = async (kept: Kept, how: "use" | "drop") => {
    setBusy(kept.id);
    setChoiceProblem(null);
    try {
      setOverview(await (how === "use" ? chooseKeptVersion(kept.id) : dropKeptVersion(kept.id)));
      setAsking(null);
    } catch (err) {
      setChoiceProblem(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };
  const close = () => {
    if (busy !== null) return;
    setAsking(null);
    setChoiceProblem(null);
  };

  const standing = standingWords(connect.shared);
  const secrets = secretsWords(connect.secrets);
  const notShared = notSharedWords(connect.shared, accounts);
  const changed = overview !== null ? changedLast(overview.items, accounts, now) : [];
  const localOverrides = settings?.local_setting_overrides ?? [];
  const driftSummary =
    canSyncedSettings && settings !== null ? overrideDriftSummary(localOverrides, whereLabel) : null;
  const canResetOverrides = atTheComputer() || choose;

  const resetAll = async () => {
    if (resettingOverrides) return;
    setResettingOverrides(true);
    try {
      await resetAllLocalOverrides();
    } finally {
      setResettingOverrides(false);
    }
  };

  const pushOne = async (settingName: string) => {
    if (pushingOverride !== null) return;
    setPushingOverride(settingName);
    try {
      await pushLocalOverrideToShared(settingName);
    } finally {
      setPushingOverride(null);
    }
  };

  return (
    <>
      <SubHead text={CONNECT.shared} />
      <div className="card shared-card">
        {driftSummary !== null && (
          <div className="shared-drift-banner" role="status">
            <Icon name="circle-alert" size={14} className="shared-drift-icon" />
            <span className="shared-drift-text">{driftSummary}</span>
            {canResetOverrides && (
              <Button
                size="small"
                kind="quiet"
                disabled={resettingOverrides || pushingOverride !== null}
                onClick={() => void resetAll()}
              >
                {resettingOverrides ? "Resetting…" : "Reset all to shared"}
              </Button>
            )}
          </div>
        )}
        {(standing !== null || secrets !== null) && (
          <div className="setting shared-part">
            <div className="setting-text">
              {standing !== null && (
                <p className="setting-title" role="status">
                  {standing}
                </p>
              )}
              {secrets !== null && <p className="setting-about">{secrets}</p>}
            </div>
          </div>
        )}
        {problem !== null ? (
          <p className="provider-empty" role="alert">
            {problem}
          </p>
        ) : overview === null ? (
          <p className="provider-empty">
            <Spinner size={12} /> Loading…
          </p>
        ) : (
          <>
            <SharedPart title="Shared">
              <p className="setting-about">{countWords(overview.items)}</p>
            </SharedPart>
            {changed.length > 0 && (
              <SharedPart title="Changed last">
                <ul className="shared-lines">
                  {changed.map((line, index) => (
                    <li key={index}>{line}</li>
                  ))}
                </ul>
              </SharedPart>
            )}
          </>
        )}
        {notShared.length > 0 && (
          <SharedPart title="Not shared from this computer">
            <ul className="shared-lines">
              {notShared.map((line, index) => (
                <li key={index}>{line}</li>
              ))}
            </ul>
          </SharedPart>
        )}
        {canSyncedSettings && settings !== null && (
          <SharedPart title={`Keep different on ${whereLabel}`}>
            <p className="setting-about">
              Choose shared settings to keep separate on {whereLabel} instead of syncing them across your devices.
            </p>
            {localOverrides.length > 0 && (
              <ul className="shared-lines shared-overrides-list">
                {localOverrides.map((settingName) => {
                  const label = SHARED_SETTINGS.find((entry) => entry.name === settingName)?.label ?? settingName;
                  return (
                    <li key={settingName} className="shared-override-item">
                      <span className="shared-override-label">
                        <span>{label}</span> <span className="tag">Local override</span>
                      </span>
                      <span className="shared-override-actions">
                        <Button
                          size="small"
                          kind="quiet"
                          disabled={resettingOverrides || pushingOverride !== null}
                          onClick={() =>
                            void changeSettings({
                              local_setting_overrides: localOverridesWith(
                                settings.local_setting_overrides,
                                settingName,
                                false,
                              ),
                            })
                          }
                        >
                          Use shared value
                        </Button>
                        {choose && (
                          <Button
                            size="small"
                            kind="quiet"
                            disabled={resettingOverrides || pushingOverride !== null}
                            onClick={() => void pushOne(settingName)}
                          >
                            {pushingOverride === settingName ? "Pushing…" : "Push to all computers"}
                          </Button>
                        )}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}
            <div style={{ marginTop: 6 }}>
              <Button size="small" kind="quiet" onClick={() => setOverridesOpen((open) => !open)}>
                {overridesOpen ? "Hide shared settings" : "Choose settings…"}
              </Button>
            </div>
            {overridesOpen && (
              <ul className="shared-lines" style={{ marginTop: 8 }}>
                {SHARED_SETTINGS.map((entry) => {
                  const overridden = (settings.local_setting_overrides ?? []).includes(entry.name);
                  return (
                    <li key={entry.name}>
                      <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                        <input
                          type="checkbox"
                          checked={overridden}
                          onChange={(event) =>
                            void changeSettings({
                              local_setting_overrides: localOverridesWith(
                                settings.local_setting_overrides,
                                entry.name,
                                event.target.checked,
                              ),
                            })
                          }
                        />
                        <span>{entry.label}</span>
                      </label>
                    </li>
                  );
                })}
              </ul>
            )}
          </SharedPart>
        )}
        {overview !== null && overview.kept.length > 0 && (
          <SharedPart title="Two versions exist">
            <p className="setting-about">{KEPT_LEAD}</p>
            <ul className="shared-kept">
              {overview.kept.map((kept) => {
                const words = keptWords(kept, overview.items, accounts, now);
                return (
                  <li key={kept.id} className="shared-kept-entry">
                    <div className="shared-kept-text">
                      <p className="shared-kept-what">{words.what}</p>
                      <p className="setting-about">
                        The version {words.whose}. It lost because {words.lost}.
                      </p>
                    </div>
                    {/* A device that may only look sees the versions, and chooses nothing. */}
                    {choose && (
                      <div className="account-actions">
                        <Button size="small" disabled={busy !== null} onClick={() => void act(kept, "use")}>
                          {busy === kept.id && asking === null ? "Using…" : "Use this one"}
                        </Button>
                        <Button
                          size="small"
                          kind="quiet"
                          disabled={busy !== null}
                          aria-label={`Drop the version of ${words.what} ${words.whose}`}
                          onClick={() => {
                            setChoiceProblem(null);
                            setAsking(kept);
                          }}
                        >
                          Drop it
                        </Button>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
            {choiceProblem !== null && asking === null && (
              <p className="dialog-problem" role="alert">
                {choiceProblem}
              </p>
            )}
          </SharedPart>
        )}
      </div>
      {asking !== null && (
        <Dialog
          title={DROP_QUESTION}
          onClose={close}
          actions={
            <>
              <Button kind="quiet" disabled={busy !== null} onClick={close}>
                Cancel
              </Button>
              <Button kind="danger" disabled={busy !== null} onClick={() => void act(asking, "drop")}>
                {busy !== null ? "Dropping…" : "Drop it"}
              </Button>
            </>
          }
        >
          <p>
            The version of {keptWords(asking, overview?.items ?? [], accounts, now).what}{" "}
            {keptWords(asking, overview?.items ?? [], accounts, now).whose}. What is in use on your computers stays.
          </p>
          {choiceProblem !== null && (
            <p className="dialog-problem" role="alert">
              {choiceProblem}
            </p>
          )}
        </Dialog>
      )}
    </>
  );
}

// ───────────────────────── what Connect may do here ─────────────────────────

const ACCESS: { value: ConnectAccess; label: string; about: string }[] = [
  {
    value: "everything",
    label: "Everything",
    about: "Your other devices can do here what you can do sitting at this computer.",
  },
  {
    value: "look",
    label: "Only look",
    about: "They can read the threads and changes here. Nothing can be started, answered or changed from outside.",
  },
  {
    value: "copy",
    label: "Only keep a copy",
    about: "Your other devices can read what Connect keeps of this computer's conversations, and nothing else.",
  },
];

function AccessHere() {
  const settings = useStore((state) => state.settings);
  // Only an engine that knows the switch is offered it.
  const able = useStore((state) => can(state, "connect"));
  const group = useId();
  if (!able || settings === null) return null;
  const now = settings.connect ?? "everything";
  return (
    <>
      <SubHead text={CONNECT.access} />
      <div className="card connect-access" role="radiogroup" aria-label={CONNECT.access.title}>
        {ACCESS.map((entry) => (
          <label className="setting connect-choice" key={entry.value}>
            <input
              type="radio"
              name={group}
              checked={now === entry.value}
              onChange={() => changeSettings({ connect: entry.value })}
            />
            <span className="setting-text">
              <span className="setting-title">{entry.label}</span>
              <span className="setting-about">{entry.about}</span>
            </span>
          </label>
        ))}
      </div>
    </>
  );
}

// ───────────────────────── leaving ─────────────────────────

function Leave() {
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
    // (When it worked this page shows "not joined" from here on.)
    if (failed !== null) setProblem(failed);
  };
  return (
    <>
      <div className="card">
        <Row text={CONNECT.leave}>
          <Button kind="danger" onClick={() => setAsking(true)}>
            Leave…
          </Button>
        </Row>
      </div>
      {asking && (
        <Dialog
          title="Leave this Connect?"
          onClose={close}
          actions={
            <>
              <Button kind="quiet" disabled={leaving} onClick={close}>
                Cancel
              </Button>
              <Button kind="danger" disabled={leaving} onClick={() => void leave()}>
                {leaving ? "Leaving…" : "Leave"}
              </Button>
            </>
          }
        >
          <p>
            The threads stay: this computer's stay here, and those on your other computers stay there and carry on. They
            are only no longer shown in this window, and your other devices no longer see this computer.
          </p>
          <p className="setting-about">To come back later, join again with a new link.</p>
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
