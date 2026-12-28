// The card at the end of a thread that waits to carry on by itself (after a
// limit, a busy service or a lost connection): the engine's sentence, when it
// carries on, and *Continue now* and *Cancel*. The words are in `carryon.ts`.

import { useEffect, useState } from "react";

import { autoContinueOf, countdownEvery, waitCard } from "../lib/carryon";
import {
  cancelWait,
  canWaitAutoContinue,
  continueNow,
  setWaitAutoContinue,
  useStore,
  waitAskOf,
  waitingShown,
} from "../lib/store";
import { Button, Icon } from "./ui";

export function WaitCard({
  thread,
  change,
  reached,
}: {
  thread: string;
  /** This device may change the thread (one that may only look sees the card without the buttons). */
  change: boolean;
  /** The thread's computer answers right now: the buttons can do something. */
  reached: boolean;
}) {
  const waiting = useStore((state) => waitingShown(state, thread));
  const asked = useStore((state) => waitAskOf(state, thread));
  const canToggleAuto = useStore((state) => canWaitAutoContinue(state, thread));
  // The countdown moves on by itself: each second near the end, else every fifteen.
  const [now, setNow] = useState(() => Date.now());
  const until = waiting?.until ?? null;
  const every = countdownEvery(until, now);
  useEffect(() => {
    if (every === null) return;
    const timer = setTimeout(() => setNow(Date.now()), every);
    return () => clearTimeout(timer);
  }, [every, now]);
  if (waiting === null) return null;
  const card = waitCard(waiting, now);
  const autoContinue = autoContinueOf(waiting);
  const busy = asked?.busy === true;
  return (
    <section className="wait-card" aria-label="Waiting to carry on">
      <div className="wait-card-box">
        <div className="wait-card-head">
          <Icon name={waiting.reason === "offline" ? "link" : "clock"} size={15} />
          <span className="wait-card-title">{card.title}</span>
          {card.tries !== null && <span className="wait-card-tries">{card.tries}</span>}
        </div>
        <p className="wait-card-text">{card.text}</p>
        {/* (Not read out each time it moves on; not said twice when there is no time to wait for.) */}
        {card.when !== card.title && <p className="wait-card-when">{card.when}</p>}
        {asked?.problem != null && (
          <p className="wait-card-problem" role="status">
            {asked.problem}
          </p>
        )}
        {change && (
          <div className="wait-card-actions">
            <Button
              kind="primary"
              size="small"
              icon="play"
              disabled={busy || !reached}
              onClick={() => void continueNow(thread)}
            >
              Continue now
            </Button>
            <Button
              kind="quiet"
              size="small"
              title="Do not carry on by itself"
              disabled={busy || !reached}
              onClick={() => void cancelWait(thread)}
            >
              Cancel
            </Button>
            {canToggleAuto && (
              <label className="wait-card-auto" title="Carry on automatically when the wait ends">
                <input
                  type="checkbox"
                  checked={autoContinue}
                  disabled={busy || !reached}
                  onChange={(event) => void setWaitAutoContinue(thread, event.target.checked)}
                />
                <span>Continue automatically</span>
              </label>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
