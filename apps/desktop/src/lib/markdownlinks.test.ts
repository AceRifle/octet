import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { Markdown, MarkdownLinkProvider } from "../components/Markdown";
import { citedFilePath, classifyMarkdownLink, fileUrlFor, markdownUrlTransform } from "./markdownlinks";

describe("markdownUrlTransform", () => {
  it("preserves web, mail, local file URLs, Windows paths, and relative links", () => {
    const allowed = [
      "https://github.com/AceRifle/octet",
      "http://localhost:3000/docs",
      "mailto:owner@example.com",
      "file:///C:/Users/sam/Documents/my-app/.git/hooks/commit-msg",
      "file:///C:/Users/sam/Documents/my-app/.claude/settings.local.json",
      "file:///C:/Users/sam/Documents/my-app/AGENTS.md#L1648-L1651",
      "file://localhost/C:/repo/AGENTS.md",
      "file://C:/repo/AGENTS.md",
      "file:///home/sam/repo/src/main.rs#L12",
      "C:/repo/AGENTS.md",
      "AGENTS.md",
      "./docs/GUIDE.md#accounts",
      ".git/hooks/commit-msg",
      "#section",
    ];
    for (const url of allowed) {
      expect(markdownUrlTransform(url)).toBe(url);
    }
  });

  it("strips unsafe schemes, remote UNC file shares, protocol-relative URLs, and control characters", () => {
    const blocked = [
      "javascript:alert(1)",
      "JAVASCRIPT:alert(1)",
      "java\tscript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "vbscript:msgbox(1)",
      "file://evil.example/share/secret.txt",
      "file://10.0.0.1/c$/Windows/win.ini",
      "file:relative/path.txt",
      "//evil.example/payload",
      "",
      "   ",
    ];
    for (const url of blocked) {
      expect(markdownUrlTransform(url)).toBe("");
    }
  });
});

describe("classifyMarkdownLink", () => {
  it("classifies local file:/// URLs on Windows and Unix and strips line fragments and queries", () => {
    expect(
      classifyMarkdownLink("file:///C:/Users/sam/Documents/my-app/.git/hooks/commit-msg", null),
    ).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\Documents\\my-app\\.git\\hooks\\commit-msg",
    });

    expect(
      classifyMarkdownLink("file:///C:/Users/sam/Documents/my-app/.claude/settings.local.json", null),
    ).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\Documents\\my-app\\.claude\\settings.local.json",
    });

    expect(
      classifyMarkdownLink("file:///C:/Users/sam/Documents/my-app/AGENTS.md#L1648-L1651", null),
    ).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\Documents\\my-app\\AGENTS.md",
    });

    expect(classifyMarkdownLink("file:///C:/Users/sam/My%20Docs/notes.md?view=1#L10", null)).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\My Docs\\notes.md",
    });

    expect(classifyMarkdownLink("file:///C%3A/repo/src/main.rs:42:5", null)).toEqual({
      kind: "file",
      path: "C:\\repo\\src\\main.rs",
    });

    expect(classifyMarkdownLink("file://localhost/home/sam/repo/src/lib.rs#L12", null)).toEqual({
      kind: "file",
      path: "/home/sam/repo/src/lib.rs",
    });

    expect(classifyMarkdownLink("file://C:/repo/README.md", null)).toEqual({
      kind: "file",
      path: "C:\\repo\\README.md",
    });
  });

  it("resolves relative project file links against baseDir", () => {
    expect(classifyMarkdownLink(".git/hooks/commit-msg", "C:\\Users\\sam\\repo")).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\repo\\.git\\hooks\\commit-msg",
    });
    expect(classifyMarkdownLink("./.claude/settings.local.json#L2", "C:\\Users\\sam\\repo")).toEqual({
      kind: "file",
      path: "C:\\Users\\sam\\repo\\.claude\\settings.local.json",
    });
    expect(classifyMarkdownLink("docs/My%20Guide.md", "/home/sam/repo")).toEqual({
      kind: "file",
      path: "/home/sam/repo/docs/My Guide.md",
    });
    expect(classifyMarkdownLink("AGENTS.md", null)).toEqual({ kind: "none" });
  });

  it("distinguishes external URLs, anchors, and rejected schemes", () => {
    expect(classifyMarkdownLink("https://github.com/AceRifle/octet", "C:\\repo")).toEqual({
      kind: "external",
      url: "https://github.com/AceRifle/octet",
    });
    expect(classifyMarkdownLink("mailto:owner@example.com", "C:\\repo")).toEqual({
      kind: "external",
      url: "mailto:owner@example.com",
    });
    expect(classifyMarkdownLink("#heading", "C:\\repo")).toEqual({ kind: "none" });
    expect(classifyMarkdownLink("file://evil.example/share/a.txt", "C:\\repo")).toEqual({ kind: "none" });
    expect(classifyMarkdownLink("javascript:alert(1)", "C:\\repo")).toEqual({ kind: "none" });
    expect(classifyMarkdownLink(undefined, "C:\\repo")).toEqual({ kind: "none" });
  });
});

describe("fileUrlFor", () => {
  it("encodes Windows and Unix paths as safe file:/// URLs", () => {
    expect(fileUrlFor("C:\\Users\\sam\\My Docs\\a#b.md")).toBe("file:///C:/Users/sam/My%20Docs/a%23b.md");
    expect(fileUrlFor("/home/sam/repo/AGENTS.md")).toBe("file:///home/sam/repo/AGENTS.md");
  });
});

describe("Markdown rendered links", () => {
  it("preserves file:/// links and relative project links instead of stripping them", () => {
    const html = renderToStaticMarkup(
      createElement(
        MarkdownLinkProvider,
        { openFiles: true, baseDir: "C:\\Users\\sam\\Documents\\my-app" },
        createElement(Markdown, {
          text: [
            "[.git/hooks/commit-msg](file:///C:/Users/sam/Documents/my-app/.git/hooks/commit-msg)",
            "[.claude/settings.local.json](.claude/settings.local.json)",
            "[AGENTS.md](file:///C:/Users/sam/Documents/my-app/AGENTS.md#L1648-L1651)",
            "[bad](javascript:alert(1))",
            "[unc](file://evil/share/a.txt)",
          ].join(" "),
        }),
      ),
    );
    expect(html).toContain(
      'href="file:///C:/Users/sam/Documents/my-app/.git/hooks/commit-msg" title="C:\\Users\\sam\\Documents\\my-app\\.git\\hooks\\commit-msg"',
    );
    expect(html).toContain(
      'href="file:///C:/Users/sam/Documents/my-app/.claude/settings.local.json" title="C:\\Users\\sam\\Documents\\my-app\\.claude\\settings.local.json"',
    );
    expect(html).toContain(
      'href="file:///C:/Users/sam/Documents/my-app/AGENTS.md" title="C:\\Users\\sam\\Documents\\my-app\\AGENTS.md"',
    );
    expect(html).not.toContain("javascript:");
    expect(html).not.toContain("evil/share");
  });

  it("omits href on file links when viewing a thread on another computer", () => {
    const html = renderToStaticMarkup(
      createElement(
        MarkdownLinkProvider,
        { openFiles: false, baseDir: null },
        createElement(Markdown, {
          text: "[AGENTS.md](file:///C:/repo/AGENTS.md)",
        }),
      ),
    );
    expect(html).toContain('title="C:\\repo\\AGENTS.md"');
    expect(html).not.toContain("href=");
  });

  it("recognizes cited inline-code file paths and rejects commands, URLs, and plain code", () => {
    expect(citedFilePath("src/foo.rs")).toBe("src/foo.rs");
    expect(citedFilePath("crates/octet-core/src/proto.rs:42")).toBe("crates/octet-core/src/proto.rs");
    expect(citedFilePath("apps/desktop/src/App.tsx:10-20")).toBe("apps/desktop/src/App.tsx");
    expect(citedFilePath("C:\\Users\\sam\\repo\\file.md")).toBe("C:\\Users\\sam\\repo\\file.md");
    expect(citedFilePath("/abs/path/file.ts:12:3")).toBe("/abs/path/file.ts");
    expect(citedFilePath("docker/Dockerfile")).toBe("docker/Dockerfile");

    for (const nonPath of [
      "",
      "cargo test -p octet-core",
      "https://example.com/foo.ts",
      "http://localhost:3000/app.js",
      "javascript:alert(1)",
      "file:///C:/repo/foo.rs",
      "123",
      "10/20",
      "state.settings",
      "claude/sonnet",
      "--flag=value",
      "src/*.rs",
    ]) {
      expect(citedFilePath(nonPath), nonPath).toBeNull();
    }
  });

  it("renders cited inline-code paths as links only when openFiles is true", () => {
    const localHtml = renderToStaticMarkup(
      createElement(
        MarkdownLinkProvider,
        { openFiles: true, baseDir: "/home/sam/repo" },
        createElement(Markdown, { text: "Check `src/foo.rs:42`." }),
      ),
    );
    expect(localHtml).toContain('class="cited-path-link"');
    expect(localHtml).toContain('title="Open /home/sam/repo/src/foo.rs"');

    const remoteHtml = renderToStaticMarkup(
      createElement(
        MarkdownLinkProvider,
        { openFiles: false, baseDir: "/home/sam/repo" },
        createElement(Markdown, { text: "Check `src/foo.rs:42`." }),
      ),
    );
    expect(remoteHtml).not.toContain("cited-path-link");
    expect(remoteHtml).not.toContain("Open /home/sam/repo");
    expect(remoteHtml).toContain("<code>src/foo.rs:42</code>");
  });
});
