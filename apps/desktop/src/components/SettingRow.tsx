// A setting as Settings draws it: its title and the sentence under it from
// its section's table (`lib/settingstexts.ts`), so the search of Settings
// finds it, and the mark when the search chose it.

import type { ReactNode } from "react";

import { atTheComputer } from "../lib/phone";
import { settingTarget, textOf, type SettingText } from "../lib/settingstexts";
import { useSay, useStore } from "../lib/store";
import { rowShown, useMarked } from "./SettingsSearch";

/**
 * A setting with its control beside it. Its title and the sentence under it
 * come from its section's table (`settingstexts.ts`), so the search finds it;
 * `about` replaces the sentence where it says more here and now.
 */
export function Row({
  text,
  about,
  title,
  className,
  children,
}: {
  text: SettingText;
  about?: ReactNode;
  title?: string;
  className?: string;
  children: ReactNode;
}) {
  const shown = useText(text);
  const { marked, ref } = useMarked<HTMLDivElement>(settingTarget(text));
  return (
    <div id={settingTarget(text)} ref={ref} className={`setting${className ? ` ${className}` : ""}${marked ? " setting-marked" : ""}`}>
      <div className="setting-text">
        <p className="setting-title">{title ?? shown.title}</p>
        <p className="setting-about">{about ?? shown.about}</p>
      </div>
      <div className="setting-control">{children}</div>
    </div>
  );
}

/** What a row of a table says here (on a phone, of the computer that stands in). */
export function useText(text: SettingText): { title: string; about: string } {
  const say = useSay();
  return textOf(text, atTheComputer(), say);
}

/** A sub-heading of a section, from its table (with the note under it, when it has one). */
export function SubHead({
  text,
  className = "settings-sub",
  note = true,
  level = 3,
}: {
  text: SettingText;
  className?: string;
  note?: boolean;
  /** A part as large as the section (its own `h2`). */
  level?: 2 | 3;
}) {
  const shown = useText(text);
  const { marked, ref } = useMarked<HTMLHeadingElement>(settingTarget(text));
  const Heading = level === 2 ? "h2" : "h3";
  const classes = `${className}${marked ? " setting-marked" : ""}`;
  return (
    <>
      <Heading id={settingTarget(text)} ref={ref} className={classes === "" ? undefined : classes}>
        {shown.title}
      </Heading>
      {note && shown.about !== "" && <p className="settings-note">{shown.about}</p>}
    </>
  );
}

/** One of the person's things in a section (an account, a profile, a skill…): the search can choose it, and marks it. */
export function MarkedBox({
  target,
  className,
  title,
  children,
}: {
  target: string;
  className: string;
  /** Its tooltip. */
  title?: string;
  children: ReactNode;
}) {
  const { marked, ref } = useMarked<HTMLDivElement>(target);
  return (
    <div id={target} ref={ref} className={`${className}${marked ? " setting-marked" : ""}`} title={title}>
      {children}
    </div>
  );
}

/** Whether a row of a section's table is drawn here (the engine can, the computer or a phone). */
export function useShown(text: SettingText): boolean {
  return useStore((state) => rowShown(state, text));
}

/** A taller setting drawn its own way (a list, a box to type in under it): the search can choose it, and marks it. */
export function SettingBox({ text, className, children }: { text: SettingText; className?: string; children: ReactNode }) {
  return (
    <MarkedBox target={settingTarget(text)} className={`setting${className ? ` ${className}` : ""}`}>
      {children}
    </MarkedBox>
  );
}

/** A setting's title and the sentence under it, from its table; `about` says more here and now. */
export function RowText({
  text,
  about,
  htmlFor,
  children,
}: {
  text: SettingText;
  about?: ReactNode;
  /** The title names this field. */
  htmlFor?: string;
  children?: ReactNode;
}) {
  const shown = useText(text);
  return (
    <div className="setting-text">
      {htmlFor !== undefined ? (
        <label className="setting-title" htmlFor={htmlFor}>
          {shown.title}
        </label>
      ) : (
        <p className="setting-title">{shown.title}</p>
      )}
      <p className="setting-about">{about ?? shown.about}</p>
      {children}
    </div>
  );
}
