// The pull request of a thread's branch, as the list's rows show it
// (lib/pullrequests.ts has the words and which threads are asked about;
// the thread's details card has its own row for it).

import { prLabel, prNumber, prShown, prTitle, prTone } from "../lib/pullrequests";
import { openLink } from "../lib/store";
import type { PullRequestInfo, PullRequestState } from "../lib/types";
import { Icon, type IconName } from "./ui";

const ICON: Record<PullRequestState, IconName> = {
  open: "pull-request",
  draft: "pull-request-draft",
  merged: "merged",
  closed: "pull-request-closed",
  other: "pull-request",
};

/**
 * A pull request's mark: an icon in its state's colour and its number
 * (`words: "state"`: and the state, "#123 Open"). A click opens it in the
 * browser, and nothing else (a row under it is not opened).
 */
export function PullRequestMark({
  pr,
  words,
  className,
}: {
  pr: PullRequestInfo;
  words: "number" | "state";
  className?: string;
}) {
  const tone = prTone(pr);
  return (
    <button
      type="button"
      className={`pr-mark pr-${tone} ${className ?? ""}`}
      title={prTitle(pr)}
      aria-label={prLabel(pr)}
      onClick={(event) => {
        event.stopPropagation();
        void openLink(pr.url);
      }}
    >
      <Icon name={ICON[tone]} size={12} className="pr-icon" />
      <span className="pr-words">{words === "state" ? prShown(pr) : prNumber(pr)}</span>
    </button>
  );
}
