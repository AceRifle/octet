// The pull request of a thread's branch, as the list's rows show it
// (lib/pullrequests.ts has the words and which threads are asked about;
// the thread's details card has its own row for it, plus expandable checks
// and review comments when the engine supports `pr_extras`).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { failedRunIds, failingChecks, formatPrCommentsForChat } from "../lib/prformat";
import { prLabel, prNumber, prShown, prTitle, prTone } from "../lib/pullrequests";
import { canPrCheckLogs, loadPrCheckLog, loadPullRequestDetails, openLink, rerunFailedChecks, toast, useStore } from "../lib/store";
import type { PrCheck, PrComment, PullRequestDetails, PullRequestInfo, PullRequestState } from "../lib/types";
import { addToUnsent } from "../lib/unsent";
import { Icon, IconButton, Spinner, type IconName } from "./ui";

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

function checkTone(check: PrCheck): "fail" | "pending" | "pass" | "other" {
  const bucket = check.bucket.trim().toLowerCase();
  if (bucket === "fail") return "fail";
  if (bucket === "pending") return "pending";
  if (bucket === "pass") return "pass";
  const state = check.state.trim().toUpperCase();
  if (state === "FAILURE" || state === "ERROR" || state === "TIMED_OUT" || state === "ACTION_REQUIRED") return "fail";
  if (state === "PENDING" || state === "IN_PROGRESS" || state === "QUEUED") return "pending";
  if (state === "SUCCESS") return "pass";
  return "other";
}

function focusComposer(): void {
  const composer = document.querySelector<HTMLTextAreaElement>(".composer-field textarea");
  if (composer) {
    composer.focus();
    composer.setSelectionRange(composer.value.length, composer.value.length);
  }
}

/**
 * Expandable "Checks & reviews" panel for a thread's pull request
 * (capability `pr_extras`). Loads checks and review comments on open/refresh,
 * lets the user re-run failed Actions workflows, and inserts selected review
 * comments into the thread's composer.
 */
export function PullRequestExtras({
  threadId,
  pr,
  mayAct,
  canInsert,
}: {
  threadId: string;
  pr: PullRequestInfo;
  mayAct: boolean;
  canInsert: boolean;
}) {
  const canLogs = useStore((state) => canPrCheckLogs(state, threadId));
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [rerunning, setRerunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [details, setDetails] = useState<PullRequestDetails | null>(null);
  const [selected, setSelected] = useState<Record<string, boolean>>({});
  const [openLogs, setOpenLogs] = useState<Record<string, boolean>>({});
  const [logLoading, setLogLoading] = useState<Record<string, boolean>>({});
  const [logData, setLogData] = useState<Record<string, { log: string; truncated: boolean }>>({});
  const [logError, setLogError] = useState<Record<string, string>>({});
  const reqIdRef = useRef(0);

  // Reset when thread or PR number changes and invalidate any in-flight load.
  useEffect(() => {
    reqIdRef.current += 1;
    setOpen(false);
    setLoading(false);
    setRerunning(false);
    setDetails(null);
    setError(null);
    setSelected({});
    setOpenLogs({});
    setLogLoading({});
    setLogData({});
    setLogError({});
  }, [threadId, pr.number]);

  const refresh = useCallback(async () => {
    const reqId = ++reqIdRef.current;
    setLoading(true);
    setError(null);
    try {
      const loaded = await loadPullRequestDetails(threadId);
      if (reqId !== reqIdRef.current) return;
      setDetails(loaded);
      setSelected({});
    } catch (err) {
      if (reqId !== reqIdRef.current) return;
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (reqId === reqIdRef.current) {
        setLoading(false);
      }
    }
  }, [threadId]);

  const toggleOpen = () => {
    const next = !open;
    setOpen(next);
    if (next && details === null && !loading) {
      void refresh();
    }
  };

  const checks = details?.checks ?? [];
  const comments = details?.comments ?? [];
  const failed = useMemo(() => failingChecks(checks), [checks]);
  const rerunIds = useMemo(() => failedRunIds(checks), [checks]);
  const activeChecks = useMemo(
    () => checks.filter((c) => {
      const tone = checkTone(c);
      return tone === "fail" || tone === "pending";
    }),
    [checks],
  );
  const selectedComments = useMemo(
    () => comments.filter((c) => selected[c.id]),
    [comments, selected],
  );

  const onRerunFailed = async () => {
    if (rerunIds.length === 0 || rerunning) return;
    setRerunning(true);
    try {
      const count = await rerunFailedChecks(threadId, rerunIds);
      toast(
        "info",
        count === 1 ? "Asked GitHub to re-run 1 failed workflow." : `Asked GitHub to re-run ${count} failed workflows.`,
      );
      void refresh();
    } catch (err) {
      toast("error", err instanceof Error ? err.message : String(err));
    } finally {
      setRerunning(false);
    }
  };

  const insertComments = (list: readonly PrComment[]) => {
    const text = formatPrCommentsForChat(details?.number ?? pr.number, list);
    if (text === "") return;
    addToUnsent(threadId, text);
    focusComposer();
    toast(
      "info",
      list.length === 1 ? "Inserted review comment into message." : `Inserted ${list.length} review comments into message.`,
    );
  };

  const toggleCheckLog = async (checkKey: string, runIdStr: string) => {
    const nextOpen = !openLogs[checkKey];
    setOpenLogs((prev) => ({ ...prev, [checkKey]: nextOpen }));
    if (!nextOpen || logData[checkKey] !== undefined || logLoading[checkKey]) return;
    const runId = Number(runIdStr);
    if (!Number.isSafeInteger(runId) || runId <= 0) return;
    const reqId = reqIdRef.current;
    setLogLoading((prev) => ({ ...prev, [checkKey]: true }));
    setLogError((prev) => {
      const copy = { ...prev };
      delete copy[checkKey];
      return copy;
    });
    try {
      const result = await loadPrCheckLog(threadId, runId);
      if (reqId !== reqIdRef.current) return;
      setLogData((prev) => ({ ...prev, [checkKey]: result }));
    } catch (err) {
      if (reqId !== reqIdRef.current) return;
      setLogError((prev) => ({
        ...prev,
        [checkKey]: err instanceof Error ? err.message : String(err),
      }));
    } finally {
      if (reqId === reqIdRef.current) {
        setLogLoading((prev) => ({ ...prev, [checkKey]: false }));
      }
    }
  };

  const sendLogToChat = (check: PrCheck, log: string) => {
    const heading = check.workflow ? `${check.workflow} / ${check.name}` : check.name;
    const snippet = `Failing CI check: ${heading}\n\`\`\`\n${log.trimEnd()}\n\`\`\``;
    addToUnsent(threadId, snippet);
    focusComposer();
    toast("info", "Added failing check log to message.");
  };

  const panelId = `pr-extras-${threadId}`;

  return (
    <div className="pr-extras">
      <button
        type="button"
        className="details-row details-button pr-extras-toggle"
        aria-expanded={open}
        aria-controls={open ? panelId : undefined}
        onClick={toggleOpen}
      >
        <Icon name="check" size={14} className="details-icon" />
        <span className="details-words">Checks &amp; reviews</span>
        <span className="details-end">
          {details !== null && failed.length > 0 && (
            <span className="pr-check-badge pr-check-fail">{failed.length} failed</span>
          )}
          <Icon name="down" size={14} className={`details-chevron ${open ? "details-chevron-open" : ""}`} />
        </span>
      </button>
      {open && (
        <div id={panelId} className="pr-extras-panel">
          <div className="pr-extras-bar">
            <span className="pr-extras-summary">
              {loading
                ? "Loading…"
                : details !== null
                  ? `${checks.length} ${checks.length === 1 ? "check" : "checks"}, ${comments.length} ${comments.length === 1 ? "comment" : "comments"}`
                  : "Pull request details"}
            </span>
            <IconButton
              icon="refresh"
              size={12}
              label="Refresh checks and review comments"
              disabled={loading}
              onClick={() => void refresh()}
            />
          </div>

          {error !== null && <p className="pr-extras-error">{error}</p>}

          {loading && details === null && (
            <div className="pr-extras-loading">
              <Spinner size={12} />
              <span>Checking GitHub…</span>
            </div>
          )}

          {details !== null && (
            <>
              <div className="pr-extras-section">
                <div className="pr-extras-section-head">
                  <span className="details-heading">Checks</span>
                  {rerunIds.length > 0 && mayAct && (
                    <button
                      type="button"
                      className="button button-quiet pr-rerun-button"
                      disabled={rerunning}
                      onClick={() => void onRerunFailed()}
                    >
                      {rerunning ? "Re-running…" : "Re-run failed checks"}
                    </button>
                  )}
                </div>
                {checks.length === 0 ? (
                  <p className="pr-extras-empty">No checks reported.</p>
                ) : activeChecks.length === 0 ? (
                  <p className="pr-extras-empty">All {checks.length} checks passing.</p>
                ) : (
                  <ul className="pr-checks-list" aria-label="Pull request checks">
                    {activeChecks.map((check) => {
                      const tone = checkTone(check);
                      const checkKey = `${check.workflow ?? ""}-${check.name}`;
                      const hasLog = canLogs && tone === "fail" && Boolean(check.run_id && /^\d+$/.test(check.run_id));
                      const isLogOpen = openLogs[checkKey] === true;
                      const isLogLoading = logLoading[checkKey] === true;
                      const loadedLog = logData[checkKey];
                      const loadedErr = logError[checkKey];
                      return (
                        <li key={checkKey} className="pr-check-item pr-check-item-col">
                          <div className="pr-check-row">
                            <span className={`pr-check-badge pr-check-${tone}`}>{check.bucket || check.state}</span>
                            <span className="pr-check-name" title={check.workflow ? `${check.workflow}: ${check.name}` : check.name}>
                              {check.name}
                            </span>
                            {hasLog && (
                              <button
                                type="button"
                                className="button button-quiet pr-check-link"
                                aria-expanded={isLogOpen}
                                onClick={() => void toggleCheckLog(checkKey, check.run_id!)}
                              >
                                {isLogOpen ? "Hide log" : "View log"}
                              </button>
                            )}
                            {check.link && (
                              <button
                                type="button"
                                className="button button-quiet pr-check-link"
                                onClick={() => void openLink(check.link!)}
                              >
                                Open
                              </button>
                            )}
                          </div>
                          {isLogOpen && (
                            <div className="pr-check-log-box">
                              {isLogLoading && (
                                <div className="pr-extras-loading">
                                  <Spinner size={12} />
                                  <span>Loading failed check log…</span>
                                </div>
                              )}
                              {loadedErr && <p className="pr-extras-error">{loadedErr}</p>}
                              {loadedLog && (
                                <>
                                  <div className="pr-check-log-bar">
                                    <span className="pr-check-log-meta">
                                      {loadedLog.truncated ? "Last 200 lines / 32 KiB" : "Failed check log"}
                                    </span>
                                    {canInsert && loadedLog.log.trim() !== "" && (
                                      <button
                                        type="button"
                                        className="button button-quiet pr-check-link"
                                        onClick={() => sendLogToChat(check, loadedLog.log)}
                                      >
                                        Send log to chat
                                      </button>
                                    )}
                                  </div>
                                  <pre className="pr-check-log-pre">
                                    {loadedLog.log.trim() === "" ? "(No failed log output returned.)" : loadedLog.log}
                                  </pre>
                                </>
                              )}
                            </div>
                          )}
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>

              <div className="pr-extras-section">
                <div className="pr-extras-section-head">
                  <span className="details-heading">Review comments</span>
                  {canInsert && selectedComments.length > 0 && (
                    <button
                      type="button"
                      className="button button-quiet pr-insert-button"
                      onClick={() => insertComments(selectedComments)}
                    >
                      Insert into message ({selectedComments.length})
                    </button>
                  )}
                </div>
                {comments.length === 0 ? (
                  <p className="pr-extras-empty">No review comments.</p>
                ) : (
                  <ul className="pr-comments-list" aria-label="Pull request review comments">
                    {comments.map((comment) => {
                      const loc =
                        comment.path && comment.path.trim() !== ""
                          ? comment.line !== null && comment.line !== undefined
                            ? `${comment.path}:${comment.line}`
                            : comment.path
                          : null;
                      return (
                        <li key={comment.id} className="pr-comment-item">
                          <div className="pr-comment-head">
                            {canInsert && (
                              <input
                                type="checkbox"
                                className="pr-comment-check"
                                aria-label={`Select comment by ${comment.author}`}
                                checked={Boolean(selected[comment.id])}
                                onChange={(e) =>
                                  setSelected((prev) => ({ ...prev, [comment.id]: e.target.checked }))
                                }
                              />
                            )}
                            <span className="pr-comment-author">@{comment.author}</span>
                            {loc && (
                              <span className="mono pr-comment-loc" title={loc}>
                                {loc}
                              </span>
                            )}
                            {canInsert && (
                              <button
                                type="button"
                                className="button button-quiet pr-comment-insert"
                                title="Insert this comment into the message composer"
                                onClick={() => insertComments([comment])}
                              >
                                Insert
                              </button>
                            )}
                          </div>
                          <p className="pr-comment-body">{comment.body}</p>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}
