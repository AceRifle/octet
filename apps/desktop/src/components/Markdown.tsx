// The AI's answers are Markdown. They are shown as formatted text, with four
// rules that keep the window safe: no raw HTML is ever interpreted, web/mail
// links open in the user's browser (the window itself never leaves the app),
// local file links open through Octet's `open_path` check (only files inside a
// thread's project folder; runnable files are revealed rather than executed),
// and pictures from the internet are not loaded.

import { createContext, memo, useContext, useMemo, useState, type ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";

import { citedFilePath, classifyMarkdownLink, fileUrlFor, markdownUrlTransform } from "../lib/markdownlinks";
import { atTheComputer } from "../lib/phone";
import { openLink, openPath } from "../lib/store";
import { splitStreamingMarkdown } from "../lib/streamingmarkdown";
import { Icon } from "./ui";

const PLUGINS = [remarkGfm];

interface MarkdownLinkContextValue {
  /** Whether local file links can be opened on this computer (`null` = fall back to `atTheComputer()`). */
  openFiles: boolean | null;
  /** Folder used to resolve relative file links (`null` = only absolute/file:// links). */
  baseDir: string | null;
}

const DEFAULT_LINK_CONTEXT: MarkdownLinkContextValue = { openFiles: null, baseDir: null };
const MarkdownLinkContext = createContext<MarkdownLinkContextValue>(DEFAULT_LINK_CONTEXT);
const InsidePreContext = createContext<boolean>(false);

export function MarkdownLinkProvider({
  openFiles,
  baseDir,
  children,
}: {
  openFiles: boolean;
  baseDir: string | null;
  children?: ReactNode;
}) {
  const value = useMemo<MarkdownLinkContextValue>(() => ({ openFiles, baseDir }), [openFiles, baseDir]);
  return <MarkdownLinkContext.Provider value={value}>{children}</MarkdownLinkContext.Provider>;
}

function MarkdownLink({ href, children }: { href?: string; children?: ReactNode }) {
  const { openFiles, baseDir } = useContext(MarkdownLinkContext);
  const target = classifyMarkdownLink(href, baseDir);
  if (target.kind === "external") {
    return (
      <a
        href={target.url}
        title={target.url}
        onClick={(event) => {
          event.preventDefault();
          void openLink(target.url);
        }}
      >
        {children}
      </a>
    );
  }
  if (target.kind === "file") {
    const canOpen = openFiles ?? atTheComputer();
    return (
      <a
        href={canOpen ? fileUrlFor(target.path) : undefined}
        title={target.path}
        onClick={(event) => {
          event.preventDefault();
          if (canOpen) void openPath(target.path);
        }}
      >
        {children}
      </a>
    );
  }
  return (
    <a
      href={href && href.startsWith("#") ? href : undefined}
      title={href || undefined}
      onClick={(event) => {
        event.preventDefault();
      }}
    >
      {children}
    </a>
  );
}

function MarkdownCode({ className, children }: { className?: string; children?: ReactNode }) {
  const insidePre = useContext(InsidePreContext);
  const { openFiles, baseDir } = useContext(MarkdownLinkContext);
  if (!insidePre && openFiles === true) {
    const raw = textOf(children);
    const cited = citedFilePath(raw);
    if (cited !== null) {
      const target = classifyMarkdownLink(cited, baseDir);
      if (target.kind === "file") {
        return (
          <code className={className ? `${className} cited-path-code` : "cited-path-code"}>
            <a
              href={fileUrlFor(target.path)}
              className="cited-path-link"
              title={`Open ${target.path}`}
              onClick={(event) => {
                event.preventDefault();
                void openPath(target.path);
              }}
            >
              {children}
            </a>
          </code>
        );
      }
    }
  }
  return <code className={className}>{children}</code>;
}

const COMPONENTS = {
  a: MarkdownLink,
  code: MarkdownCode,
  img: ({ alt }: { alt?: string }) => <span className="markdown-image">[picture{alt ? `: ${alt}` : ""}]</span>,
  pre: ({ children }: { children?: ReactNode }) => <CodeBlock>{children}</CodeBlock>,
  table: ({ children }: { children?: ReactNode }) => (
    <div className="table-wrap">
      <table>{children}</table>
    </div>
  ),
};

function textOf(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (node !== null && typeof node === "object" && "props" in node) {
    return textOf((node as { props: { children?: ReactNode } }).props.children);
  }
  return "";
}

function CodeBlock({ children }: { children?: ReactNode }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    void navigator.clipboard.writeText(textOf(children).replace(/\n$/, "")).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };
  return (
    <div className="code-block">
      <button type="button" className="code-copy" onClick={copy} title="Copy" aria-label="Copy code">
        <Icon name={copied ? "check" : "copy"} size={14} />
      </button>
      <InsidePreContext.Provider value={true}>
        <pre>{children}</pre>
      </InsidePreContext.Provider>
    </div>
  );
}

const MarkdownBody = memo(function MarkdownBody({ text }: { text: string }) {
  return (
    <ReactMarkdown remarkPlugins={PLUGINS} urlTransform={markdownUrlTransform} components={COMPONENTS}>
      {text}
    </ReactMarkdown>
  );
});

export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="markdown">
      <MarkdownBody text={text} />
    </div>
  );
});

/**
 * Live streaming answer: completed top-level blocks stay memoized so only the
 * trailing block is re-parsed on each frame. All blocks share one `.markdown`
 * container so spacing matches the finished message pixel-for-pixel.
 */
export const StreamingMarkdown = memo(function StreamingMarkdown({ text }: { text: string }) {
  const { stable, tail } = useMemo(() => splitStreamingMarkdown(text), [text]);
  if (stable.length === 0) return <Markdown text={tail} />;
  return (
    <div className="markdown">
      {stable.map((block, index) => (
        <MarkdownBody key={index} text={block} />
      ))}
      {tail.trim() !== "" && <MarkdownBody text={tail} />}
    </div>
  );
});
