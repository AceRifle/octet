// A skill or command Octet recognised in a message: the name in the link
// colour, and a small card with what it is when the pointer rests on it (as
// T3 Code shows a chosen skill; its tooltip's look, MIT, see
// THIRD-PARTY-NOTICES.md). lib/slashmark.ts decides what is recognised.

import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type Ref } from "react";
import { createPortal } from "react-dom";

import { KIND_WORD } from "../lib/commands";
import { markedParts, spoken, type Box, type SlashMark } from "../lib/slashmark";

/** How long the pointer rests on a name before its card shows. */
export const CARD_DELAY = 500;

/** The card: `/name`, its kind as the `/` menu says it, and at most three lines of its description. */
export function SlashCard({ mark, anchor }: { mark: SlashMark; anchor: Box }) {
  const card = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<CSSProperties>({ left: anchor.left, top: anchor.top, visibility: "hidden" });

  useLayoutEffect(() => {
    const element = card.current;
    if (!element) return;
    const margin = 8;
    const gap = 4;
    const width = element.offsetWidth;
    const height = element.offsetHeight;
    // Above the name (as T3 Code's tooltip opens), below it where there is no room above.
    const above = anchor.top - gap - height >= margin;
    const left = Math.max(margin, Math.min(anchor.left, window.innerWidth - width - margin));
    setStyle(above ? { left, bottom: window.innerHeight - anchor.top + gap } : { left, top: anchor.bottom + gap });
  }, [anchor.left, anchor.top, anchor.bottom]);

  const { entry } = mark;
  const shown = (
    <div className="slash-card" ref={card} style={style} role="tooltip">
      <div className="slash-card-head">
        <span className="slash-card-name">/{entry.name}</span>
        <span className="slash-card-kind">{KIND_WORD[entry.kind]}</span>
      </div>
      {entry.description.trim() !== "" && <p className="slash-card-about">{entry.description}</p>}
    </div>
  );
  // Over everything, so that no scrolling or clipping parent cuts it (drawn in place where there is no page).
  return typeof document === "undefined" ? shown : createPortal(shown, document.body);
}

/** The card of one name: shown after the pointer rests, hidden at once. */
export function useSlashCard() {
  const [shown, setShown] = useState<{ mark: SlashMark; anchor: Box } | null>(null);
  const timer = useRef<number | null>(null);
  const waiting = useRef<SlashMark | null>(null);

  const cancel = () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = null;
    waiting.current = null;
  };
  useEffect(() => cancel, []);

  return {
    shown,
    /** The pointer is on this name (or the keyboard is): show its card, after a moment unless `now`. */
    over(mark: SlashMark, anchor: Box, now = false) {
      if (shown !== null && shown.mark.start === mark.start && shown.mark.entry.name === mark.entry.name) return;
      if (now) {
        cancel();
        setShown({ mark, anchor });
        return;
      }
      if (waiting.current !== null && waiting.current.start === mark.start && waiting.current.entry.name === mark.entry.name) return;
      cancel();
      waiting.current = mark;
      timer.current = window.setTimeout(() => {
        timer.current = null;
        waiting.current = null;
        setShown({ mark, anchor });
      }, CARD_DELAY);
    },
    /** The pointer left, typing went on, or Escape: the card goes. */
    away() {
      cancel();
      setShown(null);
    },
  };
}

/** The box of an element, as a plain rectangle. */
function boxOf(element: Element): Box {
  const rect = element.getBoundingClientRect();
  return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
}

/**
 * The copy of the message box's text drawn behind it, with the recognised
 * name in the link colour; the box's own text is transparent over it.
 * The text is exactly the box's, plus a zero-width space so that a final new
 * line takes its line here as it does in the box.
 */
export function TextLayer({
  text,
  marks,
  layerRef,
  innerRef,
}: {
  text: string;
  marks: readonly SlashMark[];
  layerRef?: Ref<HTMLDivElement>;
  innerRef?: Ref<HTMLDivElement>;
}) {
  return (
    <div className="composer-layer" ref={layerRef} aria-hidden="true">
      <div className="composer-layer-text" ref={innerRef}>
        {markedParts(text, marks).map((part, index) =>
          part.mark ? (
            <span key={index} className="slash-mark" data-mark={part.mark.start}>
              {part.text}
            </span>
          ) : (
            part.text
          ),
        )}
        {"​"}
      </div>
    </div>
  );
}

/** A sent message's text, with its recognised name in the link colour and its card on hover and focus. */
export function MarkedText({ text, marks }: { text: string; marks: readonly SlashMark[] }) {
  const card = useSlashCard();
  if (marks.length === 0) return <>{text}</>;
  return (
    <>
      {markedParts(text, marks).map((part, index) => {
        const mark = part.mark;
        if (mark === null) return part.text;
        return (
          <span
            key={index}
            className="slash-mark"
            tabIndex={0}
            aria-description={spoken(mark.entry)}
            onMouseEnter={(event) => card.over(mark, boxOf(event.currentTarget))}
            onMouseLeave={card.away}
            onFocus={(event) => card.over(mark, boxOf(event.currentTarget), true)}
            onBlur={card.away}
            onKeyDown={(event) => {
              if (event.key === "Escape" && card.shown) {
                event.stopPropagation();
                card.away();
              }
            }}
          >
            {part.text}
          </span>
        );
      })}
      {card.shown && <SlashCard mark={card.shown.mark} anchor={card.shown.anchor} />}
    </>
  );
}
