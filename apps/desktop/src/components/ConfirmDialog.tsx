// Octet's own yes/no question, at the top of the app (T3 Code's alert dialog,
// MIT; see THIRD-PARTY-NOTICES.md): the question as the title, what will be
// lost under it, Cancel and the yes button at the foot, the yes in red when it
// destroys something. Escape and a press outside are no; the keyboard starts
// on Cancel for a destructive question and on the yes button otherwise, stays
// inside, and goes back where it was. On the phone it is a sheet at the
// bottom, the full width. The queue is `lib/confirm.ts`, held by the store.

import { useEffect, useRef, useState } from "react";

import { answersOf, CANCEL, firstFocus, type Answer, type Asked } from "../lib/confirm";
import { answerQuestion, useStore } from "../lib/store";
import { Dialog } from "./ui";

export function ConfirmDialog() {
  const asked = useStore((state) => state.asking);
  if (asked === null) return null;
  // A question of its own each time: its box unticked, the keyboard where it starts.
  return <ConfirmQuestion key={asked.id} asked={asked} />;
}

export function ConfirmQuestion({
  asked,
  answer = answerQuestion,
}: {
  asked: Asked;
  answer?: (id: number, answer: Answer) => void;
}) {
  const [checked, setChecked] = useState(false);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const yesButton = useRef<HTMLButtonElement>(null);
  const said = answersOf(asked.id, answer, () => checked);
  const destroys = asked.destroys === true;

  // (After `Dialog` has moved the keyboard inside: this decides which button has it.)
  useEffect(() => {
    (firstFocus(asked) === "cancel" ? cancelButton : yesButton).current?.focus();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const about = `confirm-about-${asked.id}`;
  return (
    <Dialog
      title={asked.title}
      onClose={said.close}
      className="dialog-confirm"
      alert
      describedBy={about}
      actions={
        <>
          <button ref={cancelButton} type="button" className="button button-plain" onClick={said.cancel}>
            {CANCEL}
          </button>
          <button
            ref={yesButton}
            type="button"
            className={`button ${destroys ? "button-destructive" : "button-primary"}`}
            onClick={said.yes}
          >
            {asked.yes}
          </button>
        </>
      }
    >
      <div id={about}>
        {asked.body !== undefined && asked.body !== "" && <p className="confirm-text">{asked.body}</p>}
        {/* What the engine says a moment later comes in here; the buttons stay where they are. */}
        {asked.detail != null && asked.detail !== "" && <p className="confirm-text confirm-detail">{asked.detail}</p>}
      </div>
      {asked.check != null && (
        <label className="check confirm-check">
          <input type="checkbox" checked={checked} onChange={(event) => setChecked(event.target.checked)} />
          <span>
            <span className="confirm-check-label">{asked.check.label}</span>
            {asked.check.note !== undefined && <span className="confirm-check-note">{asked.check.note}</span>}
          </span>
        </label>
      )}
    </Dialog>
  );
}
