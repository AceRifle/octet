// The provider's own sign-in screen inside the sign-in dialog. The program
// (`octet account add <provider> --terminal`) runs in a terminal of this
// computer's engine that belongs to this window alone; this draws what it
// prints and passes on what is typed. Nothing of either is kept here: the
// terminal is given up when the dialog goes.

import type { Terminal } from "@xterm/xterm";
import { useEffect, useRef } from "react";

import { followTerminal, onTerminalOutput, resizeTerminal, typeInTerminal, type TerminalPiece } from "../lib/store";
import { bytesOf, isNewPiece } from "../lib/terminal";
import { dropTerminal, lendTerminal, makeTerminal } from "./TerminalPane";

export function SignInScreen({ id, name, ended }: { id: string; name: string; ended: boolean }) {
  const place = useRef<HTMLDivElement>(null);
  // Whether the program has ended: typing goes nowhere from then on (what it printed stays).
  const over = useRef(ended);
  over.current = ended;
  const drawn = useRef<Terminal | null>(null);

  useEffect(() => {
    const box = place.current;
    if (box === null) return;
    let gone = false;
    let seq = 0;
    // Pieces that arrive while xterm loads or what it printed before is being fetched.
    let early: TerminalPiece[] | null = [];
    // What was printed before is written again: the terminal's answers to old questions are not typed in.
    let replaying = false;
    let term: Terminal | null = null;
    let screen: HTMLDivElement | null = null;
    let frame = 0;
    let observer: ResizeObserver | null = null;

    const write = (piece: TerminalPiece) => {
      if (term === null || !isNewPiece(piece.seq, seq)) return;
      if (piece.seq !== undefined && piece.seq !== 0) seq = piece.seq;
      term.write(bytesOf(piece.data));
    };
    const unlisten = onTerminalOutput((piece) => {
      if (piece.id !== id) return;
      if (early !== null) early.push(piece);
      else write(piece);
    });

    void makeTerminal().then(({ term: made, fit }) => {
      if (gone) {
        dropTerminal(made);
        return;
      }
      term = made;
      screen = document.createElement("div");
      screen.className = "terminal-screen";
      box.replaceChildren(screen);
      made.open(screen);
      lendTerminal(screen, made);
      drawn.current = made;
      if (over.current) {
        made.options.disableStdin = true;
        made.options.cursorBlink = false;
      }

      made.onData((text) => {
        if (!replaying && !over.current) typeInTerminal(id, text);
      });
      made.onResize(({ cols, rows }) => resizeTerminal(id, cols, rows));
      const fitNow = () => {
        if (screen === null || !screen.isConnected || screen.clientHeight === 0) return;
        try {
          fit.fit();
        } catch {
          return;
        }
        resizeTerminal(id, made.cols, made.rows);
      };
      fitNow();
      void followTerminal(id).then((caught) => {
        if (gone) return;
        const waiting = early ?? [];
        early = null;
        if (caught !== null) {
          seq = caught.seq;
          if (caught.output.length > 0) {
            replaying = true;
            caught.output.forEach((piece, at) => {
              const last = at === caught.output.length - 1;
              made.write(bytesOf(piece), last ? () => (replaying = false) : undefined);
            });
          }
        }
        for (const piece of waiting) write(piece);
      });
      // The keyboard goes to the program.
      made.focus();
      observer = new ResizeObserver(() => {
        cancelAnimationFrame(frame);
        frame = requestAnimationFrame(fitNow);
      });
      observer.observe(box);
    });

    return () => {
      gone = true;
      unlisten();
      cancelAnimationFrame(frame);
      observer?.disconnect();
      drawn.current = null;
      if (term !== null) dropTerminal(term);
      screen?.remove();
    };
  }, [id]);

  useEffect(() => {
    const term = drawn.current;
    if (term === null || !ended) return;
    term.options.disableStdin = true;
    term.options.cursorBlink = false;
  }, [ended]);

  return <div className="sign-in-screen" ref={place} role="region" aria-label={`${name}'s sign-in screen`} />;
}
