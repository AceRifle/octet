// A provider's mark, small: drawn as T3 Code draws it (MIT, see
// THIRD-PARTY-NOTICES.md), or two letters for a provider without one.
// lib/providericon.ts chooses; components/providerMarks.ts holds the shapes.

import type { CSSProperties } from "react";

import { providerMark } from "../lib/providericon";
import { ANTIGRAVITY_PICTURE, MARKS, type Mark } from "./providerMarks";

export function ProviderIcon({
  provider,
  name,
  size = 16,
  className,
  title,
}: {
  /** Octet's provider id ("claude", "codex", "anthropic-api" …). */
  provider: string;
  /** What the provider is called (the catalog's name): for the letters of one without a mark. */
  name?: string | null;
  size?: number;
  className?: string;
  /** Said on hover and by a screen reader; without it the mark is only decoration. */
  title?: string;
}) {
  const choice = providerMark(provider, name);
  const label = title !== undefined ? { role: "img", "aria-label": title } : { "aria-hidden": true as const };
  const classes = `provider-icon${className ? ` ${className}` : ""}`;
  if ("letters" in choice) {
    return (
      <span
        className={`${classes} provider-letters`}
        style={{ width: size, height: size, fontSize: Math.max(7, Math.round(size * 0.6)) }}
        title={title}
        {...label}
      >
        {choice.letters}
      </span>
    );
  }
  if (choice.mark === "antigravity") {
    return (
      <svg className={classes} width={size} height={size} viewBox="0 0 128 128" fill="none" {...label}>
        {title !== undefined && <title>{title}</title>}
        <image href={ANTIGRAVITY_PICTURE} width="128" height="128" />
      </svg>
    );
  }
  const mark: Mark = MARKS[choice.mark];
  const style =
    mark.color !== undefined
      ? ({ "--mark-light": mark.color, "--mark-dark": mark.color } as CSSProperties)
      : mark.fill !== undefined
        ? ({ "--mark-light": mark.fill.light, "--mark-dark": mark.fill.dark } as CSSProperties)
        : undefined;
  return (
    <svg
      className={`${classes} ${style !== undefined ? "provider-mark-coloured" : "provider-mark-plain"}`}
      width={size}
      height={size}
      viewBox={mark.viewBox}
      preserveAspectRatio="xMidYMid"
      style={style}
      {...label}
    >
      {title !== undefined && <title>{title}</title>}
      {mark.paths.map((path, index) => (
        <path
          key={index}
          d={path.d}
          fillRule={path.evenodd ? "evenodd" : undefined}
          clipRule={path.evenodd ? "evenodd" : undefined}
          className={path.fill !== undefined ? "provider-mark-part" : undefined}
          style={
            path.fill !== undefined
              ? ({ "--part-light": path.fill.light, "--part-dark": path.fill.dark } as CSSProperties)
              : undefined
          }
        />
      ))}
    </svg>
  );
}
