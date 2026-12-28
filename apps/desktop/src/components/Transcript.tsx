// The conversation of one thread.

import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { browserAsk, browserTool, type BrowserAskKind } from "../lib/browser";
import { computerAsk, type ComputerAsk } from "../lib/computer";
import { BY_OCTET, failureTitle } from "../lib/carryon";
import { copyText } from "../lib/clipboard";
import { toggleDictation } from "../lib/dictation";
import { formatQuote, rangeTouchesThinking } from "../lib/quote";
import { formatSideQuote } from "../lib/sidequestion";
import { addToUnsent } from "../lib/unsent";
import {
  duration,
  keepsItsPlace,
  opensByItself,
  stabilizeTimeline,
  summarizeBurst,
  timeline,
  workHeading,
  workSteps,
  workSummary,
  type BurstIcon,
  type Entry,
} from "../lib/timeline";
import { targetLabel } from "../lib/format";
import { isNarrow } from "../lib/narrow";
import { atTheComputer, dictationOffered } from "../lib/phone";
import { dimmedFrom, goBackTo } from "../lib/goingback";
import {
  accountsOf,
  approve,
  can,
  canForceStop,
  canSideQuestion,
  catalogOf,
  clearFocus,
  forceStopThread,
  forkThread,
  machineOf,
  openSettings,
  openSideQuestionWithQuote,
  projectKey,
  selectThread,
  useStore,
} from "../lib/store";
import { resolvedRow } from "../lib/questions";
import { secretAsk, secretUseHead, type SecretAsk, type SecretUse } from "../lib/secrets";
import { exitWords, runOutput, serverAsk, serverUseHead, type ServerAsk, type ServerUse } from "../lib/servers";
import { SENT, slashMarks } from "../lib/slashmark";
import { hasExtraTroubleDetail, troubleCardFor } from "../lib/troubles";
import {
  CLEARED_DIVIDER,
  COMPACTED_DIVIDER,
  EMPTY,
  clipOutput,
  firstNonEmptyLine,
  helperSilentText,
  lastUserMessageKey,
  rewoundText,
  toolHeadline,
  type Item,
  type OpenQuestion,
  type Transcript as TranscriptData,
} from "../lib/transcript";
import type { Attachment, ThreadSnapshot } from "../lib/types";
import { SentAttachments } from "./Attachments";
import { Markdown, MarkdownLinkProvider, StreamingMarkdown } from "./Markdown";
import { MarkedText } from "./SlashMark";
import { Button, Icon, IconButton, Popover, Spinner, type IconName } from "./ui";

/** How many of the newest items are drawn until the user asks for more. */
const PAGE = 150;

/**
 * The person's own message, with the skill or command it used in the link
 * colour. That is known from what the engine listed for the thread's project,
 * when it is loaded (the message box loads it for the thread on screen);
 * nothing is fetched for this. Without the list it stays plain.
 */
function SentText({ thread, text, steer }: { thread: string; text: string; steer: boolean }) {
  const listed = useStore((state) => {
    const meta = state.threads[thread]?.meta;
    if (!meta) return undefined;
    const project = meta.no_project === true ? null : meta.project_dir;
    return state.commands[projectKey(project, machineOf(state, thread)?.id ?? null)];
  });
  const marks = useMemo(() => slashMarks(text, listed, { ...SENT, steers: steer }), [text, listed, steer]);
  return <MarkedText text={text} marks={marks} />;
}

const ItemView = memo(function ItemView({
  item,
  thread,
  live,
  topLevel,
  machine,
  here,
  change,
  answer = false,
  asking = false,
}: {
  item: Item;
  /** An answer of the AI, not a word on the way: it gets a copy button. */
  answer?: boolean;
  /** The AI's question with choices that this is still waits for an answer: the panel above the message box shows it. */
  asking?: boolean;
  thread: string;
  /** The AI is working in the thread right now. */
  live: boolean;
  /** Not a sub-agent's thread: its messages can be gone back to. */
  topLevel: boolean;
  /** The other computer the thread is on; `null`: this one. */
  machine: string | null;
  /** The thread's files are on this computer: its pictures can be shown and its files opened. */
  here: boolean;
  /** The thread can be changed from here (not so on a device that may only look). */
  change: boolean;
}) {
  /** Every item's element says which it is, so that a search result can be found and pointed out. */
  const at = item.key;
  switch (item.type) {
    case "user":
      // Octet's own message, carrying on by itself: said by Octet, not drawn as the person's.
      if (item.byOctet === true) {
        return (
          <div className="item item-octet" data-key={at}>
            <span className="octet-said">
              <Icon name="refresh" size={12} />
              {BY_OCTET}
            </span>
            <span className="octet-said-text">{item.text}</span>
          </div>
        );
      }
      if (typeof item.fromThread === "string" && item.fromThread !== "") {
        return <FromThreadMessage item={item} at={at} thread={thread} machine={machine} />;
      }
      return (
        <div className="item item-user" data-key={at} data-user-turn="true">
          <div className="bubble">
            {item.steer && <span className="steer-tag">steered</span>}
            <SentText thread={thread} text={item.text} steer={item.steer === true} />
            <SentAttachments thread={thread} list={item.attachments} machine={machine} />
          </div>
          {/* Under the bubble at its right, shown on hover (T3 Code's message actions). */}
          {topLevel && change && !item.steer && item.seq !== null && (
            <MessageActions
              thread={thread}
              seq={item.seq}
              text={item.text}
              // Files of another computer cannot be attached again from here.
              attachments={here ? item.attachments : NO_FILES}
              files={item.checkpoint}
              busy={live}
            />
          )}
        </div>
      );
    case "assistant":
      return (
        <div className="item item-assistant" data-key={at}>
          <Markdown text={item.text} />
          {answer && <CopyAnswer text={item.text} />}
        </div>
      );
    case "thinking":
      return <Thinking text={item.text} at={at} />;
    case "tool":
      return <Tool item={item} live={live} />;
    case "approval":
      return <Approval item={item} thread={thread} live={live} change={change} />;
    case "question":
      // (Open, it is no card here: it is the panel above the message box, as in T3 Code.)
      return asking ? null : <QuestionRow item={item} />;
    case "error":
      return <ErrorLine item={item} />;
    case "info":
      return (
        <div className="item item-note" data-key={at}>
          {item.text}
        </div>
      );
    case "switch":
      return <SwitchLine item={item} machine={machine} />;
    case "stopped":
      return (
        <div className="item item-note" data-key={at}>
          Stopped
        </div>
      );
    case "rewound":
      return (
        <div className="item item-note" data-key={at}>
          {rewoundText(item)}
        </div>
      );
    case "cleared":
      return (
        <div className="item item-cleared" role="separator" aria-label={CLEARED_DIVIDER} data-key={at}>
          <span className="cleared-line" aria-hidden="true" />
          <span className="cleared-text">{CLEARED_DIVIDER}</span>
          <span className="cleared-line" aria-hidden="true" />
        </div>
      );
    case "compacted":
      return <CompactedDivider summary={item.summary} at={at} />;
    case "helper_silent":
      return <HelperSilentCard item={item} at={at} />;
    case "agent_notice":
      return <AgentNoticeCard item={item} at={at} />;
  }
});

function FromThreadMessage({
  item,
  at,
  thread,
  machine,
}: {
  item: Extract<Item, { type: "user" }>;
  at: number;
  thread: string;
  machine: string | null;
}) {
  const fromId = item.fromThread!;
  const exists = useStore((state) => state.threads[fromId] !== undefined);
  const liveTitle = useStore((state) => state.threads[fromId]?.meta.title);
  const label = item.fromTitle?.trim() || liveTitle?.trim() || fromId;
  return (
    <div className="item item-from-thread" data-key={at}>
      <div className="from-thread-head">
        <Icon name="chat" size={12} />
        <span className="from-thread-prefix">From thread ·</span>
        {exists ? (
          <button type="button" className="from-thread-link" onClick={() => selectThread(fromId)}>
            {label}
          </button>
        ) : (
          <span className="from-thread-title">{label}</span>
        )}
        {item.steer && <span className="steer-tag">steered</span>}
      </div>
      <div className="from-thread-text">{item.text}</div>
      <SentAttachments thread={thread} list={item.attachments} machine={machine} />
    </div>
  );
}

function AgentNoticeCard({
  item,
  at,
}: {
  item: Extract<Item, { type: "agent_notice" }>;
  at: number;
}) {
  const cls = item.urgent ? "item item-agent-notice item-agent-notice-urgent" : "item item-agent-notice";
  return (
    <div className={cls} role="status" data-key={at}>
      <div className="agent-notice-head">
        <Icon name="bell" size={13} />
        <span className="agent-notice-title">{item.title || "Notice"}</span>
        {item.urgent && <span className="agent-notice-urgent-pill">Urgent</span>}
      </div>
      <div className="agent-notice-text">{item.text}</div>
    </div>
  );
}

function HelperSilentCard({
  item,
  at,
}: {
  item: Extract<Item, { type: "helper_silent" }>;
  at: number;
}) {
  const canForce = useStore((state) => canForceStop(state, item.child));
  const childStatus = useStore((state) => state.threads[item.child]?.meta.status);
  const childActive = childStatus === undefined || childStatus === "running" || childStatus === "waiting_approval";
  return (
    <div className="item item-helper-silent" role="status" data-key={at}>
      <span className="helper-silent-text">{helperSilentText(item)}</span>
      {canForce && childActive && (
        <Button
          kind="danger"
          size="small"
          onClick={() => forceStopThread(item.child)}
        >
          Force stop helper
        </Button>
      )}
    </div>
  );
}

function CompactedDivider({ summary, at }: { summary: string; at: number }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="item item-compacted" data-key={at}>
      <div className="item-cleared" role="separator" aria-label={COMPACTED_DIVIDER}>
        <span className="cleared-line" aria-hidden="true" />
        <span className="cleared-text">{COMPACTED_DIVIDER}</span>
        {summary !== "" && (
          <button
            type="button"
            className="compacted-toggle"
            aria-expanded={open}
            onClick={() => setOpen((was) => !was)}
          >
            <span>Summary</span>
            <Icon name={open ? "down" : "right"} size={12} />
          </button>
        )}
        <span className="cleared-line" aria-hidden="true" />
      </div>
      {open && summary !== "" && (
        <div className="compacted-summary">
          <Markdown text={summary} />
        </div>
      )}
    </div>
  );
}

const WAIT = "Wait until the AI has finished, or stop it first.";
/** Said by the button while the thread goes back to its message. */
const GOING = "Going back to here…";
const NO_FILES: readonly Attachment[] = [];

/** What can be done with one of the user's own messages: go back to it, or fork from it. */
function MessageActions({
  thread,
  seq,
  text,
  attachments,
  files,
  busy,
}: {
  thread: string;
  seq: number;
  text: string;
  /** What went with the message. */
  attachments: readonly Attachment[];
  /** The files were recorded before this message, so they can be put back. */
  files: boolean;
  busy: boolean;
}) {
  const [forking, setForking] = useState(false);
  /** Going back to this message: the window shows it at once, and the button that it is working. */
  const going = useStore((state) => state.rewinding[thread] === seq);

  const back = (withFiles: boolean) => {
    // At once: the messages from here on dim, and this one goes into the message box with what was attached.
    void goBackTo(
      thread,
      seq,
      withFiles,
      text,
      attachments.map((entry) => entry.path),
    );
  };
  const fork = async () => {
    if (forking) return;
    setForking(true);
    await forkThread(thread, seq);
    setForking(false);
  };

  return (
    <div className={going || forking ? "message-actions message-actions-busy" : "message-actions"}>
      <Popover
        width={320}
        align="end"
        button={({ open, toggle }) => (
          <button
            type="button"
            className="icon-button"
            title={going ? GOING : busy ? WAIT : "Go back to here"}
            aria-label={going ? GOING : busy ? `Go back to here. ${WAIT}` : "Go back to here"}
            aria-haspopup="dialog"
            aria-expanded={open}
            aria-disabled={busy || going}
            aria-busy={going}
            onClick={() => ((!busy && !going) || open) && toggle()}
          >
            {going ? <Spinner size={12} /> : <Icon name="back" size={14} />}
          </button>
        )}
      >
        {(close) => (
          <div className="panel go-back">
            <p className="go-back-what">
              The conversation goes back to just before this message. Nothing is deleted from the history.
            </p>
            {files ? (
              <>
                <Button
                  kind="primary"
                  size="small"
                  disabled={busy}
                  onClick={() => {
                    close();
                    back(true);
                  }}
                >
                  Conversation and files
                </Button>
                <p className="go-back-note">
                  Putting the files back also undoes anything changed in this folder since then, including changes you
                  made yourself.
                </p>
              </>
            ) : (
              <p className="go-back-note">The files were not recorded for this message.</p>
            )}
            <Button
              size="small"
              disabled={busy}
              onClick={() => {
                close();
                back(false);
              }}
            >
              Conversation only
            </Button>
          </div>
        )}
      </Popover>
      <button
        type="button"
        className="icon-button"
        title="Fork from here"
        aria-label="Fork from here"
        aria-busy={forking}
        onClick={() => void fork()}
      >
        {forking ? <Spinner size={12} /> : <Icon name="branch" size={14} />}
      </button>
    </div>
  );
}

export function WorkingTimer({
  startedAt,
  verb = "Working",
}: {
  startedAt: string | null;
  verb?: string;
}) {
  const startedMs = startedAt === null ? Number.NaN : Date.parse(startedAt);
  const valid = !Number.isNaN(startedMs);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!valid) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [valid, startedMs]);
  if (!valid) return <>{verb}…</>;
  const seconds = Math.max(0, Math.floor((now - startedMs) / 1000));
  return (
    <>
      {verb} for {duration(seconds * 1000)}
    </>
  );
}

function Thinking({ text, at }: { text: string; at: number }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="item item-detail" data-key={at} data-thinking="true">
      <button type="button" className="detail-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="detail-main">
          <span className="detail-name">Thought</span>
          {!open && <span className="detail-summary">{firstLine(text)}</span>}
          <Icon name={open ? "down" : "right"} size={13} className="detail-chevron" />
        </span>
      </button>
      {open && <div className="detail-body thinking-text">{clip(text)}</div>}
    </div>
  );
}

export function Tool({
  item,
  live,
  defaultOpen = false,
}: {
  item: Extract<Item, { type: "tool" }>;
  live: boolean;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  if (item.server !== undefined) return <ServerTool item={item} use={item.server} live={live} defaultOpen={defaultOpen} />;
  if (item.secret !== undefined) return <SecretTool item={item} use={item.secret} live={live} defaultOpen={defaultOpen} />;
  const output = item.result?.output ?? "";
  const failed = item.result?.isError === true;
  const running = live && item.result === null;
  const head = toolHeadline(item, running);
  return (
    <div className={`item item-detail ${failed ? "item-failed" : ""}`} data-key={item.key}>
      <button type="button" className="detail-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="detail-main">
          <span className={running ? "detail-name live-shine" : "detail-name"}>{head.primary}</span>
          {head.secondary !== null && <span className="detail-summary mono">{head.secondary}</span>}
          <Icon name={open ? "down" : "right"} size={13} className="detail-chevron" />
        </span>
        {failed && (
          <span className="detail-state">
            <span className="failed-mark" role="img" aria-label="Failed" title="Failed">
              <Icon name="x" size={12} />
            </span>
          </span>
        )}
      </button>
      {open && (
        <div className="detail-body">
          {item.command !== undefined ? (
            <div className="work-cmd">
              <span className="work-cmd-prompt" aria-hidden="true">
                $
              </span>
              <pre className="tool-input">{clip(item.command)}</pre>
            </div>
          ) : item.inputText !== undefined || item.summary !== item.name ? (
            <pre className="tool-input">{clip(item.inputText ?? item.summary)}</pre>
          ) : null}
          {item.result === null ? (
            <p className="detail-empty">{live ? "Running…" : "No result was recorded."}</p>
          ) : output.trim() === "" ? (
            <p className="detail-empty">Finished without output.</p>
          ) : (
            <pre className="tool-output">{clip(output)}</pre>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * A use of one of the project's servers, drawn as any tool call: "Ran on
 * staging" with the command as its line; unfolded, the command whole, how it
 * ended and what it printed. One refused or denied says why under its line.
 */
function ServerTool({
  item,
  use,
  live,
  defaultOpen = false,
}: {
  item: Extract<Item, { type: "tool" }>;
  use: ServerUse;
  live: boolean;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const output = item.result?.output ?? "";
  const failed = item.result?.isError === true;
  const running = live && item.result === null;
  const ran = open && use.kind === "run" && item.result !== null && !failed ? runOutput(output) : null;
  const why = failed && !open ? firstNonEmptyLine(output, 200) : "";
  return (
    <div className={`item item-detail item-server ${failed ? "item-failed" : ""}`} data-key={item.key}>
      <button type="button" className="detail-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="detail-main">
          <span className={running ? "detail-name live-shine" : "detail-name"}>
            {serverUseHead(use, failed, item.result !== null)}
          </span>
          {use.summary !== "" && <span className="detail-summary mono">{firstLine(use.summary)}</span>}
          <Icon name={open ? "down" : "right"} size={13} className="detail-chevron" />
        </span>
        {failed && (
          <span className="detail-state">
            <span className="failed-mark" role="img" aria-label="Failed" title="Failed">
              <Icon name="x" size={12} />
            </span>
          </span>
        )}
      </button>
      {why !== "" && !open && <p className="server-why">{why}</p>}
      {open && (
        <div className="detail-body">
          {use.summary !== "" &&
            (use.kind === "run" ? (
              <div className="work-cmd">
                <span className="work-cmd-prompt" aria-hidden="true">
                  $
                </span>
                <pre className="tool-input">{clip(use.summary)}</pre>
              </div>
            ) : (
              <pre className="tool-input">{clip(use.summary)}</pre>
            ))}
          {item.result === null ? (
            <p className="detail-empty">{live ? "Running…" : "No result was recorded."}</p>
          ) : ran !== null ? (
            <>
              <p className="detail-empty server-exit">{exitWords(ran)}</p>
              {ran.stdout.trim() !== "" && <pre className="tool-output">{clip(ran.stdout)}</pre>}
              {ran.stderr.trim() !== "" && (
                <>
                  <p className="detail-empty server-errors">Errors</p>
                  <pre className="tool-output">{clip(ran.stderr)}</pre>
                </>
              )}
              {ran.stdout.trim() === "" && ran.stderr.trim() === "" && <p className="detail-empty">Finished without output.</p>}
              {ran.note !== null && <p className="detail-empty">{ran.note}</p>}
            </>
          ) : output.trim() === "" ? (
            <p className="detail-empty">Finished without output.</p>
          ) : (
            <pre className="tool-output">{clip(output)}</pre>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * A use of this computer's secrets, drawn as a server's: "Ran with
 * api-token" with the command as its line (`$secret(…)` as the AI wrote it);
 * unfolded, the command whole, how it ended and what it printed (cleaned by
 * the engine: `[secret api-token]` where a value stood). One refused or
 * denied says why under its line. `secret_list`: "Looked at the secrets".
 */
function SecretTool({
  item,
  use,
  live,
  defaultOpen = false,
}: {
  item: Extract<Item, { type: "tool" }>;
  use: SecretUse;
  live: boolean;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const output = item.result?.output ?? "";
  const failed = item.result?.isError === true;
  const running = live && item.result === null;
  const ran = open && use.kind === "run" && item.result !== null && !failed ? runOutput(output) : null;
  const why = failed && !open ? firstNonEmptyLine(output, 200) : "";
  return (
    <div className={`item item-detail item-server item-secret ${failed ? "item-failed" : ""}`} data-key={item.key}>
      <button type="button" className="detail-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <span className="detail-main">
          <span className={running ? "detail-name live-shine" : "detail-name"}>
            {secretUseHead(use, failed, item.result !== null)}
          </span>
          {use.command !== "" && <span className="detail-summary mono">{firstLine(use.command)}</span>}
          <Icon name={open ? "down" : "right"} size={13} className="detail-chevron" />
        </span>
        {failed && (
          <span className="detail-state">
            <span className="failed-mark" role="img" aria-label="Failed" title="Failed">
              <Icon name="x" size={12} />
            </span>
          </span>
        )}
      </button>
      {why !== "" && !open && <p className="server-why">{why}</p>}
      {open && (
        <div className="detail-body">
          {use.command !== "" && (
            <div className="work-cmd">
              <span className="work-cmd-prompt" aria-hidden="true">
                $
              </span>
              <pre className="tool-input">{clip(use.command)}</pre>
            </div>
          )}
          {item.result === null ? (
            <p className="detail-empty">{live ? "Running…" : "No result was recorded."}</p>
          ) : ran !== null ? (
            <>
              <p className="detail-empty server-exit">{exitWords(ran)}</p>
              {ran.stdout.trim() !== "" && <pre className="tool-output">{clip(ran.stdout)}</pre>}
              {ran.stderr.trim() !== "" && (
                <>
                  <p className="detail-empty server-errors">Errors</p>
                  <pre className="tool-output">{clip(ran.stderr)}</pre>
                </>
              )}
              {ran.stdout.trim() === "" && ran.stderr.trim() === "" && <p className="detail-empty">Finished without output.</p>}
              {ran.note !== null && <p className="detail-empty">{ran.note}</p>}
            </>
          ) : output.trim() === "" ? (
            <p className="detail-empty">Finished without output.</p>
          ) : (
            <pre className="tool-output">{clip(output)}</pre>
          )}
        </div>
      )}
    </div>
  );
}

function Approval({
  item,
  thread,
  live,
  change,
}: {
  item: Extract<Item, { type: "approval" }>;
  thread: string;
  live: boolean;
  /** This device may answer (one that may only look sees the question and no buttons). */
  change: boolean;
}) {
  const waiting = useStore((state) => state.transcripts[thread]?.pending.includes(item.id) ?? false);
  if (item.decision !== null || !waiting || !live) {
    const word =
      item.decision === "deny"
        ? "Denied"
        : item.decision === "allow_session"
          ? "Allowed for this thread"
          : item.decision === "allow"
            ? "Allowed"
            : "No longer needed";
    return (
      <div className="item item-note item-answered" data-key={item.key}>
        <span className={item.decision === "deny" ? "failed-word" : ""}>{word}</span>
        <span className="mono answered-what">{item.summary}</span>
      </div>
    );
  }
  const kind = browserTool(item.tool ?? "");
  if (kind !== null) return <BrowserApproval item={item} thread={thread} kind={kind} change={change} />;
  const computer = computerAsk(item.tool ?? "", item.summary, item.detail);
  if (computer !== null) return <ComputerApproval item={item} thread={thread} ask={computer} change={change} />;
  const server = serverAsk(item.tool ?? "", item.summary, item.detail);
  if (server !== null) return <ServerApproval item={item} thread={thread} ask={server} change={change} />;
  const secret = secretAsk(item.tool ?? "", item.summary, item.detail);
  if (secret !== null) return <SecretApproval item={item} thread={thread} ask={secret} change={change} />;
  return (
    <div className="item approval" data-key={item.key}>
      <div className="approval-question">
        <Icon name="shield" size={15} />
        <span>Octet needs your OK</span>
      </div>
      <pre className="approval-what">{item.summary}</pre>
      {!change && <p className="approval-elsewhere">It has to be answered on a device that may do more than look.</p>}
      <div className="approval-actions" hidden={!change}>
        <Button kind="primary" size="small" onClick={() => approve(thread, item.id, "allow")}>
          Allow
        </Button>
        <Button size="small" onClick={() => approve(thread, item.id, "allow_session")}>
          Allow for this thread
        </Button>
        <Button kind="quiet" size="small" onClick={() => approve(thread, item.id, "deny")}>
          Deny
        </Button>
      </div>
    </div>
  );
}

/**
 * A question of the browser's tools (opening a page, clicking and typing on
 * one, running a script in one): the site said big, a script shown whole,
 * and the answers worded for what they mean here. *Allow* is this site in
 * this thread (for a script: this one script), *Allow for this thread* every
 * site for this kind of thing in this thread.
 */
function BrowserApproval({
  item,
  thread,
  kind,
  change,
}: {
  item: Extract<Item, { type: "approval" }>;
  thread: string;
  kind: BrowserAskKind;
  change: boolean;
}) {
  const ask = browserAsk(kind, item.summary, item.detail);
  return (
    <div className="item approval approval-browser" data-key={item.key}>
      <div className="approval-question">
        <Icon name="globe" size={15} />
        <span>{ask.question}</span>
      </div>
      {ask.site !== "" && <p className="approval-site">{ask.site}</p>}
      <p className="approval-summary">{item.summary}</p>
      {ask.script ? (
        <pre className="approval-script" tabIndex={0} aria-label="The script, in full">
          {ask.detail}
        </pre>
      ) : (
        ask.detail !== "" && ask.detail !== ask.site && <p className="approval-address mono">{ask.detail}</p>
      )}
      {!change && <p className="approval-elsewhere">It has to be answered on a device that may do more than look.</p>}
      <div className="approval-actions" hidden={!change}>
        <Button
          kind="primary"
          size="small"
          title={ask.script ? "Only this script, this once" : "This site, in this thread"}
          onClick={() => approve(thread, item.id, "allow")}
        >
          {ask.allow}
        </Button>
        <Button
          size="small"
          title={
            kind === "open" || kind === "read" ? "Every site, in this thread" : "Every site, for this kind of thing, in this thread"
          }
          onClick={() => approve(thread, item.id, "allow_session")}
        >
          {ask.allowAll}
        </Button>
        <Button kind="quiet" size="small" onClick={() => approve(thread, item.id, "deny")}>
          Deny
        </Button>
      </div>
    </div>
  );
}

/**
 * Octet's question before the AI uses one of the project's servers: what is
 * done on which server, its `user@host`, the command whole (scrollable, never
 * cut), and the server's fingerprint the first time. Allow, or Deny.
 */
function ServerApproval({
  item,
  thread,
  ask,
  change,
}: {
  item: Extract<Item, { type: "approval" }>;
  thread: string;
  ask: ServerAsk;
  change: boolean;
}) {
  return (
    <div className="item approval approval-server" data-key={item.key}>
      <div className="approval-question">
        <Icon name="terminal" size={15} />
        <span>{ask.head}</span>
      </div>
      {ask.address !== "" && <p className="approval-address mono server-address">{ask.address}</p>}
      <pre className="approval-script" tabIndex={0} aria-label="What is done, in full">
        {ask.detail}
      </pre>
      {ask.firstTime !== null && <p className="approval-first">{ask.firstTime}</p>}
      {!change && <p className="approval-elsewhere">It has to be answered on a device that may do more than look.</p>}
      <div className="approval-actions" hidden={!change}>
        <Button kind="primary" size="small" onClick={() => approve(thread, item.id, "allow")}>
          Allow
        </Button>
        <Button kind="quiet" size="small" onClick={() => approve(thread, item.id, "deny")}>
          Deny
        </Button>
      </div>
    </div>
  );
}

/**
 * Octet's question before a command runs with this computer's secrets:
 * "Run a command with the secret api-token", and the command whole as the AI
 * wrote it (scrollable, never cut; `$secret(api-token)` and all). Allow, or
 * Deny: how long a yes holds is the secret's own rule.
 */
function SecretApproval({
  item,
  thread,
  ask,
  change,
}: {
  item: Extract<Item, { type: "approval" }>;
  thread: string;
  ask: SecretAsk;
  change: boolean;
}) {
  return (
    <div className="item approval approval-server approval-secret" data-key={item.key}>
      <div className="approval-question">
        <Icon name="key-round" size={15} />
        <span>{ask.head}</span>
      </div>
      <pre className="approval-script" tabIndex={0} aria-label="The command, in full">
        {ask.command}
      </pre>
      {!change && <p className="approval-elsewhere">It has to be answered on a device that may do more than look.</p>}
      <div className="approval-actions" hidden={!change}>
        <Button kind="primary" size="small" onClick={() => approve(thread, item.id, "allow")}>
          Allow
        </Button>
        <Button kind="quiet" size="small" onClick={() => approve(thread, item.id, "deny")}>
          Deny
        </Button>
      </div>
    </div>
  );
}

/**
 * Octet's question before the AI reads, controls, or launches a desktop app:
 * shows the app name, window title or launch command, any high-privilege
 * Sentinel warning, and per-app vs thread-wide buttons (high-privilege apps
 * never offer thread-wide approval).
 */
function ComputerApproval({
  item,
  thread,
  ask,
  change,
}: {
  item: Extract<Item, { type: "approval" }>;
  thread: string;
  ask: ComputerAsk;
  change: boolean;
}) {
  return (
    <div className="item approval approval-computer" data-key={item.key}>
      <div className="approval-question">
        <Icon name={ask.sentinelWarning !== null ? "shield" : "monitor"} size={15} />
        <span>{ask.head}</span>
      </div>
      {ask.app !== "" && <p className="approval-site">{ask.app}</p>}
      {ask.windowTitle !== "" && <p className="approval-summary">{ask.windowTitle}</p>}
      {ask.action !== "" && ask.action !== ask.head && <p className="approval-summary">{ask.action}</p>}
      {ask.launchCommand !== "" && (
        <pre className="approval-script" tabIndex={0} aria-label="Application to launch">
          {ask.launchCommand}
        </pre>
      )}
      {ask.sentinelWarning !== null && <p className="approval-first">{ask.sentinelWarning}</p>}
      {!change && <p className="approval-elsewhere">It has to be answered on a device that may do more than look.</p>}
      <div className="approval-actions" hidden={!change}>
        <Button kind="primary" size="small" onClick={() => approve(thread, item.id, "allow")}>
          {ask.allow}
        </Button>
        {ask.allowAll !== null && (
          <Button size="small" onClick={() => approve(thread, item.id, "allow_session")}>
            {ask.allowAll}
          </Button>
        )}
        <Button kind="quiet" size="small" onClick={() => approve(thread, item.id, "deny")}>
          Deny
        </Button>
      </div>
    </div>
  );
}

/**
 * The AI's question with choices once it is closed, as T3 Code draws an
 * answered request: one row with the header (or the question's first line)
 * and the answers given ("SQLite", "SQLite, Postgres", typed text as it is),
 * or that it was closed without an answer. Unfolded: each question with its
 * answer.
 */
export function QuestionRow({ item, startOpen = false }: { item: Extract<Item, { type: "question" }>; startOpen?: boolean }) {
  const [open, setOpen] = useState(startOpen);
  const row = resolvedRow(item.questions, item.resolved);
  return (
    <div className={`item item-detail item-question ${row.answered ? "" : "item-question-closed"}`} data-key={item.key}>
      <button type="button" className="detail-head" onClick={() => setOpen(!open)} aria-expanded={open}>
        <Icon name={open ? "down" : "right"} size={14} />
        <Icon name="message-circle" size={14} className="question-row-icon" />
        <span className="detail-name">{row.head}</span>
        <span className={`detail-summary question-row-said ${row.answered ? "question-row-answered" : ""}`}>{row.said}</span>
      </button>
      {open && (
        <div className="detail-body question-row-body">
          {row.each.map((entry) => (
            <div key={entry.id} className="question-row-entry">
              <p className="question-row-question">{entry.question}</p>
              {entry.answer !== "" && <p className="question-row-answer">{entry.answer}</p>}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function ErrorLine({ item }: { item: Extract<Item, { type: "error" }> }) {
  const trouble = troubleCardFor(item.message, item.kind);
  if (trouble !== null) {
    return (
      <div className={`item item-error trouble-card trouble-card--${trouble.tone}`} role="alert" data-key={item.key}>
        <Icon name="alert" size={15} />
        <div className="trouble-card-content">
          <p className="trouble-card-title">{trouble.title}</p>
          <p className="trouble-card-body">{trouble.body}</p>
          <p className="trouble-card-hint">{trouble.hint}</p>
          {hasExtraTroubleDetail(item.message) && (
            <details className="trouble-card-detail">
              <summary>Details</summary>
              <p>{item.message}</p>
            </details>
          )}
        </div>
      </div>
    );
  }
  // A busy service or a lost connection is said as that, not as a limit.
  const title = failureTitle(item.kind);
  return (
    <div className="item item-error" role="alert" data-key={item.key}>
      <Icon name="alert" size={15} />
      <div>
        {title !== null && <p className="error-title">{title}</p>}
        <p>{item.message}</p>
        {item.kind === "auth" && (
          <button type="button" className="link" onClick={() => openSettings("accounts")}>
            Open accounts to sign in again
          </button>
        )}
        {item.kind === "limit" && (
          <button type="button" className="link" onClick={() => openSettings("accounts")}>
            See your accounts and their usage
          </button>
        )}
      </div>
    </div>
  );
}

function SwitchLine({ item, machine }: { item: Extract<Item, { type: "switch" }>; machine: string | null }) {
  // The models and accounts of the computer the thread is on.
  const catalog = useStore((state) => catalogOf(state, machine));
  const accounts = useStore((state) => accountsOf(state, machine));
  const account = accounts.find((entry) => entry.id === item.account);
  return (
    <div className="item item-note" data-key={item.key}>
      Now on {targetLabel(catalog, item.target)}
      {account ? ` · ${account.label}` : ""}
    </div>
  );
}

/** Under an answer, on hover: copies its text as it was written. */
function CopyAnswer({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <div className="answer-tools">
      <IconButton
        icon={copied ? "check" : "copy"}
        size={14}
        label={copied ? "Copied" : "Copy this answer"}
        className="answer-copy"
        onClick={() => void copyText(text).then((done) => setCopied(done))}
      />
    </div>
  );
}

type BurstItem = Extract<Item, { type: "tool" | "thinking" }>;

type WorkSegment =
  | { kind: "burst"; key: string; items: BurstItem[]; liveThinking: boolean }
  | { kind: "other"; item: Item };

function iconForBurst(icon: BurstIcon): IconName | null {
  return icon === "thinking" ? null : icon;
}

/** A turn's work, folded under one quiet line ("Worked for 2m 14s"); the lines that keep their place stay seen. */
export function WorkGroup({
  entry,
  open,
  onToggle,
  draw,
  liveThinking = "",
  revealKey = null,
  defaultBurstsOpen,
}: {
  entry: Extract<Entry, { kind: "work" }>;
  open: boolean;
  onToggle: () => void;
  draw: (item: Item) => ReactNode;
  liveThinking?: string;
  /** Item key to reveal (e.g. search jump): expands any burst containing this key. */
  revealKey?: number | null;
  /** Optional default open state for bursts (used by tests); defaults to collapsed unless single-burst finished. */
  defaultBurstsOpen?: boolean;
}) {
  const [openBursts, setOpenBursts] = useState<Readonly<Record<string, boolean>>>({});
  const showLiveThinking = entry.live && liveThinking !== "";

  const segments = useMemo(() => {
    const out: WorkSegment[] = [];
    for (const inside of entry.items) {
      if (inside.item.type === "tool" || inside.item.type === "thinking") {
        const last = out[out.length - 1];
        if (last?.kind === "burst") {
          last.items.push(inside.item);
        } else {
          out.push({ kind: "burst", key: `burst-${inside.item.key}`, items: [inside.item], liveThinking: false });
        }
      } else {
        out.push({ kind: "other", item: inside.item });
      }
    }
    if (showLiveThinking) {
      const last = out[out.length - 1];
      if (last?.kind === "burst") {
        last.liveThinking = true;
      } else {
        out.push({ kind: "burst", key: "burst-live", items: [], liveThinking: true });
      }
    }
    return out;
  }, [entry.items, showLiveThinking]);

  // Persist a search-revealed burst open so it stays expanded after the highlight clears.
  useEffect(() => {
    if (revealKey === null) return;
    const match = segments.find(
      (segment) => segment.kind === "burst" && segment.items.some((item) => item.key === revealKey),
    );
    if (match?.kind === "burst") {
      setOpenBursts((prev) => (prev[match.key] ? prev : { ...prev, [match.key]: true }));
    }
  }, [revealKey, segments]);

  const toggleBurst = (key: string, current: boolean) => {
    setOpenBursts((prev) => ({ ...prev, [key]: !current }));
  };

  let body: ReactNode = null;
  if (!open) {
    const shown = entry.items.filter((inside) => keepsItsPlace(inside.item));
    if (shown.length > 0) {
      body = (
        <div className="work-body">
          {shown.map((inside) => (
            <Fragment key={inside.item.key}>{draw(inside.item)}</Fragment>
          ))}
        </div>
      );
    }
  } else if (segments.length > 0) {
    const directSingleBurst = !entry.live && segments.length === 1 && segments[0]!.kind === "burst";
    body = (
      <div className="work-body">
        {segments.map((segment) => {
          if (segment.kind === "other") {
            return <Fragment key={segment.item.key}>{draw(segment.item)}</Fragment>;
          }
          if (directSingleBurst) {
            return (
              <div key={segment.key} className="work-card">
                {segment.items.map((item) => (
                  <Fragment key={item.key}>{draw(item)}</Fragment>
                ))}
              </div>
            );
          }
          if (segment.items.length === 0 && segment.liveThinking) {
            return (
              <div key={segment.key} className="work-burst">
                <div className="work-burst-head work-burst-static" data-thinking="true">
                  <span className={entry.asks ? "work-burst-label" : "work-burst-label live-shine"}>Thinking</span>
                  <span className="detail-summary">{lastLine(liveThinking)}</span>
                </div>
              </div>
            );
          }
          const hasSensitiveTool = segment.items.some(
            (item) => item.type === "tool" && (item.server !== undefined || item.secret !== undefined),
          );
          const revealed = revealKey !== null && segment.items.some((item) => item.key === revealKey);
          const burstOpen = revealed || (openBursts[segment.key] ?? defaultBurstsOpen ?? hasSensitiveTool);
          const summary = summarizeBurst(segment.items, {
            live: entry.live,
            liveThinking: segment.liveThinking ? liveThinking : "",
          });
          const burstIcon = iconForBurst(summary.icon);
          return (
            <div key={segment.key} className="work-burst">
              <button
                type="button"
                className="work-burst-head"
                aria-expanded={burstOpen}
                onClick={() => toggleBurst(segment.key, burstOpen)}
              >
                {burstIcon !== null && <Icon name={burstIcon} size={14} className="work-burst-icon" />}
                <span className={summary.running && !entry.asks ? "work-burst-label live-shine" : "work-burst-label"}>
                  {summary.label}
                </span>
                {summary.secondary !== null && <span className="detail-summary">{summary.secondary}</span>}
                <Icon name={burstOpen ? "down" : "right"} size={12} className="work-burst-chevron" />
              </button>
              {burstOpen && (
                <div className="work-card">
                  {segment.items.map((item) => (
                    <Fragment key={item.key}>{draw(item)}</Fragment>
                  ))}
                  {segment.liveThinking && (
                    <div className="item item-detail item-live-thinking" data-thinking="true">
                      <div className="detail-head detail-head-static">
                        <span className="detail-main">
                          <span className="detail-name live-shine">Thinking</span>
                          <span className="detail-summary">{lastLine(liveThinking)}</span>
                        </span>
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    );
  }
  return (
    <div className={`work ${open ? "work-open" : ""}`}>
      <button
        type="button"
        className="work-line"
        aria-expanded={open}
        title={entry.live ? workSteps(entry) : workSummary(entry)}
        onClick={onToggle}
      >
        {entry.live ? (
          <span className={entry.asks ? "work-line-label" : "work-line-label live-shine"}>
            <WorkingTimer startedAt={entry.startedAt} />
          </span>
        ) : (
          <span className="work-line-label">{workHeading(entry)}</span>
        )}
        <Icon name={open ? "down" : "right"} size={13} className="work-chevron" />
      </button>
      {body}
    </div>
  );
}

function firstLine(text: string): string {
  return firstNonEmptyLine(text, 200);
}

/** Very long output is cut in the middle: its start and its end matter most. */
function clip(output: string): string {
  return clipOutput(output);
}

const MemoWorkEntry = memo(function MemoWorkEntry({
  entry,
  open,
  onToggleByKey,
  asking,
  thread,
  live,
  topLevel,
  machine,
  here,
  change,
  liveThinking,
  revealKey,
}: {
  entry: Extract<Entry, { kind: "work" }>;
  open: boolean;
  onToggleByKey: (key: number, currentOpen: boolean) => void;
  asking: readonly OpenQuestion[];
  thread: string;
  live: boolean;
  topLevel: boolean;
  machine: string | null;
  here: boolean;
  change: boolean;
  liveThinking: string;
  revealKey: number | null;
}) {
  const onToggle = useCallback(() => onToggleByKey(entry.key, open), [onToggleByKey, entry.key, open]);
  const draw = useCallback(
    (item: Item) => (
      <ItemView
        key={item.key}
        item={item}
        answer={false}
        asking={item.type === "question" && asking.some((q) => q.id === item.id)}
        thread={thread}
        live={live}
        topLevel={topLevel}
        machine={machine}
        here={here}
        change={change}
      />
    ),
    [asking, thread, live, topLevel, machine, here, change],
  );
  return (
    <WorkGroup
      entry={entry}
      open={open}
      onToggle={onToggle}
      draw={draw}
      liveThinking={liveThinking}
      revealKey={revealKey}
    />
  );
});

export function Transcript({
  thread,
  transcript: transcriptProp,
  machine = null,
  here = true,
  change = true,
  away = null,
}: {
  thread: ThreadSnapshot;
  /** Optional override for tests; in the app `Transcript` subscribes to the store directly. */
  transcript?: TranscriptData;
  /** The other computer the thread is on; `null`: this one. */
  machine?: string | null;
  /** The thread's files are on this computer. */
  here?: boolean;
  /** The thread can be changed from here. */
  change?: boolean;
  /** Why the conversation cannot be fetched right now, when its computer is off or out of reach. */
  away?: string | null;
}) {
  const id = thread.meta.id;
  const stored = useStore((state) => (transcriptProp === undefined ? state.transcripts[id] : undefined));
  const transcript = transcriptProp ?? stored ?? EMPTY;
  const loaded = useStore((state) => state.loaded[id] === true);
  const rewinding = useStore((state) => state.rewinding[id]);
  const busy = thread.meta.status === "running" || thread.meta.status === "waiting_approval";
  const compactingSince = thread.meta.compacting_since ?? null;
  const compacting = thread.meta.status === "running" && compactingSince !== null;
  const topLevel = (thread.meta.parent ?? null) === null;
  const [shown, setShown] = useState(PAGE);
  const scroller = useRef<HTMLDivElement>(null);
  /** Whether the view follows the newest text (it stops when the user scrolls up). */
  const following = useRef(true);
  /** Floating "Quote" pill shown above a non-empty text selection inside the transcript. */
  const [quotePill, setQuotePill] = useState<{ text: string; left: number; top: number } | null>(null);

  const canQuote = change && away === null && !thread.meta.archived;
  const hasSideQuestion = useStore((state) => canSideQuestion(state, thread)) && canQuote;

  useEffect(() => {
    if (!canQuote) {
      setQuotePill(null);
      return;
    }
    const updateSelection = () => {
      const container = scroller.current;
      const selection = window.getSelection();
      if (!container || !selection || selection.isCollapsed || selection.rangeCount === 0) {
        setQuotePill(null);
        return;
      }
      const range = selection.getRangeAt(0);
      const anchor = range.commonAncestorContainer;
      if (!container.contains(anchor) || rangeTouchesThinking(range, container)) {
        setQuotePill(null);
        return;
      }
      const text = selection.toString();
      if (text.trim() === "") {
        setQuotePill(null);
        return;
      }
      const rect = range.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) {
        setQuotePill(null);
        return;
      }
      const left = Math.max(48, Math.min(window.innerWidth - 48, rect.left + rect.width / 2));
      const top = Math.max(40, rect.top - 8);
      setQuotePill({ text, left, top });
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setQuotePill(null);
      else updateSelection();
    };
    const onDown = (event: MouseEvent) => {
      if (event.target instanceof Element && event.target.closest(".quote-pill") !== null) return;
      if (event.target instanceof Node && !scroller.current?.contains(event.target)) setQuotePill(null);
    };
    document.addEventListener("selectionchange", updateSelection);
    document.addEventListener("mouseup", updateSelection);
    document.addEventListener("keyup", onKey);
    document.addEventListener("mousedown", onDown);
    return () => {
      document.removeEventListener("selectionchange", updateSelection);
      document.removeEventListener("mouseup", updateSelection);
      document.removeEventListener("keyup", onKey);
      document.removeEventListener("mousedown", onDown);
    };
  }, [canQuote, id]);

  const applyQuote = () => {
    if (!quotePill) return;
    const quoted = formatQuote(quotePill.text);
    setQuotePill(null);
    window.getSelection()?.removeAllRanges();
    if (quoted === "") return;
    addToUnsent(id, quoted);
    const composer = document.querySelector<HTMLTextAreaElement>(".composer-field textarea");
    if (composer) {
      composer.focus();
      composer.setSelectionRange(composer.value.length, composer.value.length);
    }
  };

  const applySideQuestion = () => {
    if (!quotePill) return;
    const quoted = formatSideQuote(quotePill.text);
    setQuotePill(null);
    window.getSelection()?.removeAllRanges();
    openSideQuestionWithQuote(id, quoted);
  };

  const canVoice = useStore((state) => can(state, "voice") && dictationOffered(can(state, "dictation")));

  const applyDictateReply = () => {
    applyQuote();
    toggleDictation(id);
  };

  // A different thread starts at its end again.
  useEffect(() => {
    setShown(PAGE);
    following.current = true;
  }, [id]);

  // Step through user turns via customizable prev/next turn shortcuts (`octet:jump-turn`).
  useEffect(() => {
    const onJumpTurn = (event: Event) => {
      const detail = (event as CustomEvent<{ direction: "prev" | "next" }>).detail;
      const element = scroller.current;
      if (!element || !detail) return;
      const turns = [...element.querySelectorAll<HTMLElement>("[data-user-turn]")];
      if (turns.length === 0) return;
      const containerTop = element.getBoundingClientRect().top;
      let target: HTMLElement | undefined;
      if (detail.direction === "prev") {
        for (let i = turns.length - 1; i >= 0; i -= 1) {
          if (turns[i]!.getBoundingClientRect().top - containerTop < -8) {
            target = turns[i];
            break;
          }
        }
        target ??= turns[0];
      } else {
        for (let i = 0; i < turns.length; i += 1) {
          if (turns[i]!.getBoundingClientRect().top - containerTop > 8) {
            target = turns[i];
            break;
          }
        }
        target ??= turns[turns.length - 1];
      }
      if (target) {
        following.current = false;
        target.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    };
    window.addEventListener("octet:jump-turn", onJumpTurn);
    return () => window.removeEventListener("octet:jump-turn", onJumpTurn);
  }, []);

  const items = transcript.items;
  useLayoutEffect(() => {
    if (!following.current) return;
    let rafId = requestAnimationFrame(() => {
      rafId = 0;
      const element = scroller.current;
      if (element && following.current) element.scrollTop = element.scrollHeight;
    });
    return () => {
      if (rafId !== 0) cancelAnimationFrame(rafId);
    };
  }, [id, items.length, transcript.streaming.length, transcript.thinking.length, loaded, shown, compacting]);

  // In the phone layout the keyboard opening makes the conversation lower: what was at its end stays there.
  useEffect(() => {
    const element = scroller.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(() => {
      if (isNarrow() && following.current) element.scrollTop = element.scrollHeight;
    });
    watch.observe(element);
    return () => watch.disconnect();
  }, []);

  const onScroll = () => {
    const element = scroller.current;
    if (!element) return;
    following.current = element.scrollHeight - element.scrollTop - element.clientHeight < 60;
    setQuotePill(null);
  };

  const first = Math.max(0, items.length - shown);
  const prevEntries = useRef<readonly Entry[]>([]);
  const entries = useMemo(() => {
    const next = stabilizeTimeline(
      prevEntries.current,
      timeline(items, transcript.times, { busy, pending: transcript.pending, compacting }),
    );
    prevEntries.current = next;
    return next;
  }, [items, transcript.times, transcript.pending, busy, compacting]);
  /** The turns' work the person opened or folded themselves; the rest open and fold by themselves. */
  const [folds, setFolds] = useState<Readonly<Record<number, boolean>>>({});
  useEffect(() => setFolds({}), [id]);
  const toggleFold = useCallback((key: number, currentOpen: boolean) => {
    setFolds((before) => ({ ...before, [key]: !currentOpen }));
  }, []);

  // A search result was opened: bring its message into view and point it out.
  const focus = useStore((state) => (state.focus?.thread === id ? state.focus : null));
  /** The key of the item being pointed out. */
  const [pointed, setPointed] = useState<number | null>(null);
  useEffect(() => {
    if (focus === null || !loaded) return;
    // The message itself, else what follows it (it may have been shown live only).
    let index = items.findIndex((item) => item.seq === focus.seq);
    if (index === -1) index = items.findIndex((item) => item.seq !== null && item.seq > focus.seq);
    if (index === -1) {
      clearFocus();
      return;
    }
    // Outside the part that is drawn: draw as far back as the message first.
    if (items.length - index > shown) {
      setShown(items.length - index + 10);
      return;
    }
    following.current = false;
    const key = items[index]!.key;
    // Inside a turn's folded work: the work opens first.
    const holder = entries.find((entry) => entry.kind === "work" && entry.items.some((inside) => inside.item.key === key));
    if (holder?.kind === "work") setFolds((before) => ({ ...before, [holder.key]: true }));
    setPointed(key);
  }, [focus, loaded, items, shown, entries]);
  useLayoutEffect(() => {
    if (pointed === null) return;
    // Every item draws one element that carries its key.
    const element = scroller.current?.querySelector<HTMLElement>(`.item[data-key="${pointed}"]`);
    if (!element) {
      setPointed(null);
      return;
    }
    clearFocus();
    element.scrollIntoView({ block: "center" });
    element.classList.add("item-pointed");
    const timer = setTimeout(() => {
      element.classList.remove("item-pointed");
      setPointed(null);
    }, 2200);
    return () => {
      clearTimeout(timer);
      element.classList.remove("item-pointed");
    };
    // Only when another message is pointed out: the list growing meanwhile changes nothing.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pointed]);

  // "Jump back to my last message" keyboard shortcut (Item 21 — shortcut only, no button).
  const jumpTick = useStore((state) => state.jumpUserMessageTick);
  const lastJumpTick = useRef(jumpTick);
  const [jumpTarget, setJumpTarget] = useState<{ key: number; tick: number } | null>(null);
  useEffect(() => {
    if (jumpTick === lastJumpTick.current) return;
    lastJumpTick.current = jumpTick;
    const key = lastUserMessageKey(items);
    if (key === null) return;
    const index = items.findIndex((item) => item.key === key);
    if (index === -1) return;
    if (items.length - index > shown) {
      setShown(items.length - index + 10);
    }
    following.current = false;
    setJumpTarget({ key, tick: jumpTick });
  }, [jumpTick, items, shown]);
  useLayoutEffect(() => {
    if (jumpTarget === null) return;
    const element = scroller.current?.querySelector<HTMLElement>(`.item[data-key="${jumpTarget.key}"]`);
    if (!element) return;
    element.scrollIntoView({ behavior: "smooth", block: "center" });
    element.classList.add("item-jump-highlight");
    const timer = setTimeout(() => {
      element.classList.remove("item-jump-highlight");
      setJumpTarget((cur) => (cur?.tick === jumpTarget.tick ? null : cur));
    }, 1200);
    return () => {
      clearTimeout(timer);
      element.classList.remove("item-jump-highlight");
    };
  }, [jumpTarget, shown]);
  const waitsForUser = thread.meta.status === "waiting_approval";
  const quiet = transcript.streaming === "" && transcript.thinking === "";
  const hasLiveWork = entries.some((entry) => entry.kind === "work" && entry.live);
  const activeStartedAt =
    transcript.times.length > 0 && transcript.times[transcript.times.length - 1]!.ended === null
      ? transcript.times[transcript.times.length - 1]!.started
      : null;
  const liveThinking = transcript.streaming === "" ? transcript.thinking : "";
  let newestTurnStart = 0;
  for (let i = items.length - 1; i >= 0; i--) {
    const kind = items[i]!.type;
    if (kind === "user" || kind === "rewound" || kind === "cleared" || kind === "compacted") {
      newestTurnStart = i;
      break;
    }
  }
  /** One item as it is drawn; `outside`: not inside a turn's work (an answer there gets a copy button once finished). */
  const draw = (item: Item, outside: boolean, index: number) => {
    const inLiveTurn = busy && !compacting && index >= newestTurnStart;
    return (
      <ItemView
        key={item.key}
        item={item}
        answer={outside && item.type === "assistant" && !inLiveTurn}
        asking={item.type === "question" && transcript.asking.some((open) => open.id === item.id)}
        thread={id}
        live={busy}
        topLevel={topLevel}
        machine={machine}
        here={here}
        change={change}
      />
    );
  };
  const drawEntry = (entry: Entry) => {
    if (entry.kind === "item") return entry.index >= first ? draw(entry.item, true, entry.index) : null;
    if (entry.items[entry.items.length - 1]!.index < first) return null;
    const open = folds[entry.key] ?? opensByItself(entry);
    const entryRevealKey =
      pointed !== null && entry.items.some((inside) => inside.item.key === pointed) ? pointed : null;
    return (
      <MemoWorkEntry
        key={`work-${entry.key}`}
        entry={entry}
        open={open}
        onToggleByKey={toggleFold}
        asking={transcript.asking}
        thread={id}
        live={busy}
        topLevel={topLevel}
        machine={machine}
        here={here}
        change={change}
        liveThinking={entry.live ? liveThinking : ""}
        revealKey={entryRevealKey}
      />
    );
  };
  // While the thread goes back: from its message on, the conversation is dimmed.
  const dimFrom = dimmedFrom(items, rewinding);
  const startOf = (entry: Entry) => (entry.kind === "item" ? entry.index : entry.items[0]!.index);
  const kept = dimFrom === -1 ? entries : entries.filter((entry) => startOf(entry) < dimFrom);
  const undone = dimFrom === -1 ? [] : entries.filter((entry) => startOf(entry) >= dimFrom);

  const canOpenFiles = here && atTheComputer();
  const baseDir = canOpenFiles ? (thread.meta.workspace?.path ?? thread.meta.project_dir) || null : null;

  return (
    <div className="transcript" ref={scroller} onScroll={onScroll}>
      <MarkdownLinkProvider openFiles={canOpenFiles} baseDir={baseDir}>
        <div className="transcript-inner">
        {first > 0 && (
          <button type="button" className="show-earlier" onClick={() => setShown(shown + PAGE * 2)}>
            Show earlier messages ({first})
          </button>
        )}
        {!loaded && items.length === 0 && away !== null && <div className="transcript-loading">{away}</div>}
        {!loaded && items.length === 0 && away === null && (
          <div className="transcript-loading">
            <Spinner /> Loading the conversation…
          </div>
        )}
        {kept.map(drawEntry)}
        {/* Going back: what is undone stays in sight, dimmed and out of reach, until the engine says it went. */}
        {undone.length > 0 && (
          <div className="going-back-part" inert aria-busy="true">
            {undone.map(drawEntry)}
          </div>
        )}
        {!hasLiveWork && liveThinking !== "" && (
          <div className="live-status" aria-live="polite" data-thinking="true">
            <span className="live-status-label live-shine">Thinking</span>
            <span className="detail-summary">{lastLine(liveThinking)}</span>
          </div>
        )}
        {transcript.streaming !== "" && (
          <div className="item item-assistant">
            <StreamingMarkdown text={transcript.streaming} />
          </div>
        )}
        {compacting && (
          <div className="live-status" aria-live="polite" data-compacting="true">
            <span className="live-status-label live-shine">
              <WorkingTimer startedAt={compactingSince} verb="Compacting" />
            </span>
          </div>
        )}
        {!compacting && !hasLiveWork && thread.meta.status === "running" && quiet && (
          <div className="live-status" aria-live="polite">
            <span className="live-status-label live-shine">
              <WorkingTimer startedAt={activeStartedAt} />
            </span>
          </div>
        )}
        {/* (While the AI's question is open, the panel above the message box is what waits.) */}
        {waitsForUser && transcript.pending.length === 0 && transcript.asking.length === 0 && (
          <div className="working">Waiting for your answer…</div>
        )}
        </div>
      </MarkdownLinkProvider>
      {quotePill !== null && (
        <div
          className="quote-pill quote-pill-group"
          style={{ left: quotePill.left, top: quotePill.top }}
          onMouseDown={(event) => event.preventDefault()}
        >
          <button type="button" className="quote-pill-action" onClick={applyQuote}>
            Quote
          </button>
          {canVoice && change && (
            <button type="button" className="quote-pill-action" onClick={applyDictateReply}>
              Dictate reply
            </button>
          )}
          {hasSideQuestion && (
            <button type="button" className="quote-pill-action" onClick={applySideQuestion}>
              Ask side question
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function lastLine(text: string): string {
  const lines = text.trim().split("\n");
  return lines[lines.length - 1] ?? "";
}
