// Letting devices into Connect, on screen: a device that waits to be let in
// (its code, large), the dialog that lets one in from a device that may do
// everything, and the same request inside the devices list and *Add a
// device*. The words are in `lib/letin.ts`, the same on a computer and on a
// phone.

import { useId, useState } from "react";

import { connectionWords } from "../lib/machines";
import {
  askCode,
  askTitle,
  askWhat,
  dialogAsk,
  LET_IN,
  REFUSE,
  refusedWords,
  spokenCode,
  WAITING_CANCEL,
  WAITING_CHECK,
  WAITING_NOT_REACHED,
  WAITING_TITLE,
} from "../lib/letin";
import { leaveConnect, letIn, putAskAside, refuseDevice, useStore } from "../lib/store";
import type { ConnectAsking, ConnectDevice, ConnectInfo } from "../lib/types";
import { Button, Dialog, Spinner } from "./ui";

/** A code drawn large, and read out letter by letter. */
export function BigCode({ code, id }: { code: string; id?: string }) {
  return (
    <p className="letin-code" id={id}>
      <span aria-hidden="true">{code}</span>
      <span className="letin-spoken">{spokenCode(code)}</span>
    </p>
  );
}

// ───────────────────────── a device that waits ─────────────────────────

/**
 * This device has joined and waits to be let in: the code, the one sentence,
 * and *Cancel* (which only forgets that Connect here). Once it is let in the
 * app goes on by itself; refused, it is back at the join screen with why.
 */
export function Waiting({ connect, code }: { connect: ConnectInfo; code: string }) {
  const [cancelling, setCancelling] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const checkId = useId();
  const reached = connect.state === "waiting";
  const cancel = async () => {
    setCancelling(true);
    setProblem(null);
    const failed = await leaveConnect();
    setCancelling(false);
    if (failed !== null) setProblem(failed);
  };
  return (
    <div className="card letin-waiting" role="group" aria-labelledby={checkId}>
      <p className="setting-title letin-waiting-title" role="status">
        {WAITING_TITLE}
      </p>
      <BigCode code={code} />
      <p className="letin-check" id={checkId}>
        {WAITING_CHECK}
      </p>
      {!reached && (
        <p className="setting-about letin-not-reached">
          {connect.state === "down" ? WAITING_NOT_REACHED : connectionWords(connect).text}
        </p>
      )}
      {problem !== null && (
        <p className="connect-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="connect-join-actions">
        <Button disabled={cancelling} onClick={() => void cancel()}>
          {WAITING_CANCEL}
        </Button>
        {(cancelling || !reached) && <Spinner size={13} />}
      </div>
    </div>
  );
}

/** Connect's sentence, above the join form, once this device waited and was not let in. */
export function TurnedAway() {
  const why = useStore((state) => refusedWords(state.connect));
  if (why === null) return null;
  return (
    <p className="connect-problem letin-turned-away" role="alert">
      {why}
    </p>
  );
}

// ───────────────────────── letting one in ─────────────────────────

/** *Let in* and *Refuse* for one request: busy while Connect is asked, and its sentence when it said no. */
function useDecide(asking: ConnectAsking, done?: (devices: ConnectDevice[]) => void) {
  const [busy, setBusy] = useState<"in" | "out" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const decide = async (how: "in" | "out") => {
    setBusy(how);
    setProblem(null);
    try {
      const devices = await (how === "in" ? letIn(asking.device) : refuseDevice(asking.device));
      // Decided: not shown again while the list of requests catches up.
      putAskAside(asking);
      done?.(devices);
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };
  return { busy, problem, decide };
}

/** The two buttons, in this order everywhere. Neither is the default: Enter decides nothing. */
function Decide({
  asking,
  busy,
  decide,
  small,
}: {
  asking: ConnectAsking;
  busy: "in" | "out" | null;
  decide: (how: "in" | "out") => Promise<void>;
  small?: boolean;
}) {
  const size = small === true ? "small" : undefined;
  return (
    <>
      <Button size={size} kind="quiet" disabled={busy !== null} aria-label={`${REFUSE} ${asking.name}`} onClick={() => void decide("out")}>
        {busy === "out" ? "Refusing…" : REFUSE}
      </Button>
      <Button size={size} disabled={busy !== null} aria-label={`${LET_IN} ${asking.name}`} onClick={() => void decide("in")}>
        {busy === "in" ? "Letting in…" : LET_IN}
      </Button>
    </>
  );
}

/** What it is, what it asks for, and its code to check. */
function AskBody({ asking, id }: { asking: ConnectAsking; id: string }) {
  const [before, after] = askCode(asking.code).split(asking.code) as [string, string];
  return (
    <div id={id}>
      <p>{askWhat(asking)}</p>
      <p className="letin-code-line">
        {before}
        <span className="letin-code-inline">
          <span aria-hidden="true">{asking.code}</span>
          <span className="letin-spoken">{spokenCode(asking.code)}</span>
        </span>
        {after}
      </p>
    </div>
  );
}

/** One request as a dialog. Escape (or a click beside it) closes it without deciding. */
function AskDialog({ asking }: { asking: ConnectAsking }) {
  const { busy, problem, decide } = useDecide(asking);
  const bodyId = useId();
  return (
    <Dialog
      title={askTitle(asking)}
      noDefault
      describedBy={bodyId}
      onClose={() => busy === null && putAskAside(asking)}
      actions={<Decide asking={asking} busy={busy} decide={decide} />}
    >
      <AskBody asking={asking} id={bodyId} />
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
    </Dialog>
  );
}

/**
 * Over whatever is shown: the first request that waits, one at a time, on a
 * device that may do everything. Not while *Add a device* is open (it shows
 * the request itself). A request that goes away takes its dialog with it.
 */
export function LetInDialog() {
  const asking = useStore(dialogAsk);
  if (asking === null) return null;
  // (A new request is a new dialog: the keyboard goes into it afresh.)
  return <AskDialog key={`${asking.device}|${asking.code}`} asking={asking} />;
}

/** A request shown inside something else (the devices list, *Add a device*): the same words and buttons. */
export function AskInline({
  asking,
  done,
  compact,
}: {
  asking: ConnectAsking;
  done?: (devices: ConnectDevice[]) => void;
  /** In the devices list: one line of what it asks, the buttons beside it. */
  compact?: boolean;
}) {
  const { busy, problem, decide } = useDecide(asking, done);
  const bodyId = useId();
  if (compact === true) {
    return (
      <>
        <div className="account-actions letin-actions">
          <Decide asking={asking} busy={busy} decide={decide} small />
        </div>
        {problem !== null && (
          <p className="dialog-problem letin-row-problem" role="alert">
            {problem}
          </p>
        )}
      </>
    );
  }
  return (
    <div className="letin-inline" role="group" aria-labelledby={`${bodyId}-title`} aria-describedby={bodyId}>
      <p className="setting-title" id={`${bodyId}-title`} role="status">
        {askTitle(asking)}
      </p>
      <AskBody asking={asking} id={bodyId} />
      {problem !== null && (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="letin-inline-actions">
        <Decide asking={asking} busy={busy} decide={decide} />
      </div>
    </div>
  );
}
