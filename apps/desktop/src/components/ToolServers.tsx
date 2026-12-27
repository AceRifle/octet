// Settings → Tool servers: the user's own programs that give the AI extra
// tools ("MCP servers"), and the ones a project brings.

import { useEffect, useId, useState, type FormEvent } from "react";

import { folderName } from "../lib/format";
import { serverInput, serverSource, type Pair, type ServerKind } from "../lib/mcp";
import { LOCAL_ONLY, LOCAL_ONLY_ABOUT, offersLocalSwitch, takesPart, TOOL_SERVERS_SEALED } from "../lib/shared";
import {
  can,
  changeSettings,
  loadToolServers,
  removeToolServer,
  saveToolServer,
  setToolServerEnabled,
  setToolServerLocal,
  testToolServer,
  trustToolServers,
  useSay,
  useStore,
} from "../lib/store";
import { atTheComputer, TOOL_SERVERS_ON_A_COMPUTER } from "../lib/phone";
import {
  CLAUDE_TOOL_SEARCH_TITLE,
  claudeToolSearchOn,
  MCP_TOOL_GATEWAY_TITLE,
  mcpToolGatewayOn,
  TOOL_SEARCH,
  TOOL_SEARCH_API_TITLE,
  toolSearchApiOn,
} from "../lib/toolsearch";
import type { McpServerInfo } from "../lib/types";
import { Button, Dialog, Icon, IconButton, Spinner, Switch } from "./ui";
import { MarkedBox, Row, RowText, SubHead } from "./SettingRow";
import { SectionTitle, toolServersProject } from "./SettingsSearch";
import { settingTarget, thingTarget, TOOLS } from "../lib/settingstexts";

/** Said where an engine from before tool servers cannot answer. */
const NEEDS_NEWER = "This needs a newer version of Octet. It appears here once Octet has updated itself.";

function ServerRow({
  server,
  project,
  on,
  local,
  onEdit,
  onRemove,
}: {
  server: McpServerInfo;
  project: string | null;
  on: boolean;
  /** It is kept on this computer only; `null`: the choice is not offered. */
  local: boolean | null;
  onEdit: () => void;
  onRemove: () => void;
}) {
  const [testing, setTesting] = useState(false);
  /** What the last test said. */
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const own = server.source !== "project";
  const say = useSay();
  /** Its program, address and secrets are changed (and it is removed) on a computer, not on a phone: the computer's program writes them. */
  const edits = own && atTheComputer();

  // What a test said is about the server as it was then.
  useEffect(() => setResult(null), [server.summary, server.needs_trust]);

  const test = async () => {
    if (testing) return;
    setTesting(true);
    setResult(null);
    const outcome = await testToolServer(server.name, project);
    setTesting(false);
    setResult(outcome);
  };

  return (
    <MarkedBox className={`setting tool-server ${on ? "" : "setting-off"}`} target={thingTarget("tool", server.name)}>
      <div className="setting-text">
        <p className="setting-title">
          {server.name}
          <span className="tag">{serverSource(server, project)}</span>
          {server.needs_trust && <span className="tag tag-warn">not allowed yet</span>}
        </p>
        <p className="setting-about tool-server-what" title={server.kind === "http" ? "A web address" : say("A program on this computer")}>
          {server.summary}
        </p>
        {server.env_keys.length > 0 && (
          <p className="setting-about">Is given: {server.env_keys.join(", ")} (the values are never shown)</p>
        )}
        {own && local !== null && (
          <label className="check tool-local" title={say(LOCAL_ONLY_ABOUT)}>
            <input type="checkbox" checked={local} onChange={(event) => setToolServerLocal(server.name, event.target.checked)} />
            {say(LOCAL_ONLY)}
          </label>
        )}
        {testing && (
          <p className="tool-result" role="status">
            <Spinner size={12} /> Starting it and asking what it offers…
          </p>
        )}
        {result !== null && (
          <p className={`tool-result ${result.ok ? "tool-result-ok" : "tool-result-failed"}`} role="status">
            <Icon name={result.ok ? "check" : "alert"} size={14} />
            <span>{result.text}</span>
          </p>
        )}
      </div>
      <div className="setting-control tool-server-actions">
        <Button size="small" disabled={testing} onClick={() => void test()}>
          Test
        </Button>
        {edits && <IconButton icon="pencil" label={`Edit ${server.name}`} onClick={onEdit} />}
        {edits && <IconButton icon="trash" label={`Remove ${server.name}`} onClick={onRemove} />}
        <Switch label={`Use the tool server ${server.name}`} checked={on} onChange={(next) => setToolServerEnabled(server.name, next)} />
      </div>
    </MarkedBox>
  );
}

const NO_PAIR: Pair = { key: "", value: "" };

/**
 * The form for one of the user's own tool servers. What is typed as a value
 * lives in this form only, and only while it is open.
 */
function ServerDialog({
  original,
  taken,
  onClose,
  onSaved,
}: {
  /** The server being changed; `null` for a new one. */
  original: McpServerInfo | null;
  /** The names of the user's other tool servers. */
  taken: readonly string[];
  onClose: () => void;
  onSaved: () => void;
}) {
  const [name, setName] = useState(original?.name ?? "");
  const [kind, setKind] = useState<ServerKind>(original?.kind ?? "stdio");
  const [commandLine, setCommandLine] = useState(original?.kind === "stdio" ? original.summary : "");
  const [url, setUrl] = useState(original?.kind === "http" ? original.summary : "");
  const [eager, setEager] = useState(original?.kind === "stdio" && original.eager === true);
  // The names of the saved values are known, the values are not: they start out empty.
  const [pairs, setPairs] = useState<Pair[]>(() => (original?.env_keys ?? []).map((key) => ({ key, value: "" })));
  const [shown, setShown] = useState(false);
  const [saving, setSaving] = useState(false);
  /** Why the last try did not work. */
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();

  const stdio = kind === "stdio";
  const what = stdio ? "environment value" : "header";

  const setPair = (index: number, patch: Partial<Pair>) => {
    setPairs(pairs.map((pair, at) => (at === index ? { ...pair, ...patch } : pair)));
    setProblem(null);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (saving) return;
    const made = serverInput({ name, kind, commandLine, url, pairs, eager }, taken);
    if ("problem" in made) {
      setProblem(made.problem);
      return;
    }
    setProblem(null);
    setSaving(true);
    const failure = await saveToolServer(made.input);
    setSaving(false);
    if (failure !== null) {
      // What was typed stays, so it can be put right.
      setProblem(failure);
      return;
    }
    setPairs([]);
    onSaved();
  };

  return (
    <Dialog
      wide
      title={original === null ? "Add a tool server" : `Change the tool server ${original.name}`}
      onClose={() => !saving && onClose()}
      actions={
        <>
          {saving && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> Saving…
            </span>
          )}
          <Button disabled={saving} onClick={onClose}>
            Cancel
          </Button>
          <Button kind="primary" type="submit" form={id} disabled={saving}>
            {original === null ? "Add" : "Save"}
          </Button>
        </>
      }
    >
      <form id={id} className="key-form" onSubmit={(event) => void submit(event)} noValidate>
        <label className="field">
          <span className="field-label">Name (letters, digits, - and _)</span>
          <input
            className="text-input"
            value={name}
            // Saving under another name would add a second one, not rename this one.
            readOnly={saving || original !== null}
            autoFocus={original === null}
            autoComplete="off"
            spellCheck={false}
            placeholder="github"
            onChange={(event) => {
              setName(event.target.value);
              setProblem(null);
            }}
          />
        </label>

        <fieldset className="field tool-kind">
          <legend className="field-label">What it is</legend>
          <label className="check">
            <input type="radio" name={`${id}-kind`} checked={stdio} disabled={saving} onChange={() => setKind("stdio")} />
            A program on this computer
          </label>
          <label className="check">
            <input type="radio" name={`${id}-kind`} checked={!stdio} disabled={saving} onChange={() => setKind("http")} />
            A web address
          </label>
        </fieldset>

        {stdio ? (
          <>
            <label className="field">
              <span className="field-label">The command that starts it</span>
              <input
                className="text-input mono"
                value={commandLine}
                readOnly={saving}
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder="npx -y @modelcontextprotocol/server-github"
                onChange={(event) => {
                  setCommandLine(event.target.value);
                  setProblem(null);
                }}
              />
              <span className="key-note">Put quotes around a part that has spaces in it, such as a folder name.</span>
            </label>
            <label className="check">
              <input
                type="checkbox"
                checked={eager}
                disabled={saving}
                onChange={(event) => setEager(event.target.checked)}
              />
              Start immediately (do not wait for first tool call)
            </label>
          </>
        ) : (
          <label className="field">
            <span className="field-label">The address</span>
            <input
              className="text-input"
              type="url"
              value={url}
              readOnly={saving}
              autoComplete="off"
              spellCheck={false}
              placeholder="https://…/mcp"
              onChange={(event) => {
                setUrl(event.target.value);
                setProblem(null);
              }}
            />
          </label>
        )}

        <div className="field">
          <div className="pairs-head">
            <span className="field-label">
              {stdio ? "Environment values it needs (for example an access token)" : "Headers it needs (for example Authorization)"}
            </span>
            {pairs.length > 0 && (
              <Button size="small" kind="quiet" aria-pressed={shown} onClick={() => setShown(!shown)}>
                {shown ? "Hide values" : "Show values"}
              </Button>
            )}
          </div>
          {pairs.map((pair, index) => (
            <div className="pair-row" key={index}>
              <input
                className="text-input mono"
                value={pair.key}
                readOnly={saving}
                autoComplete="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder={stdio ? "GITHUB_TOKEN" : "Authorization"}
                aria-label={`Name of ${what} ${index + 1}`}
                onChange={(event) => setPair(index, { key: event.target.value })}
              />
              <input
                className="text-input"
                type={shown ? "text" : "password"}
                value={pair.value}
                readOnly={saving}
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder="Value"
                aria-label={`Value of ${pair.key.trim() === "" ? `${what} ${index + 1}` : pair.key.trim()}`}
                onChange={(event) => setPair(index, { value: event.target.value })}
              />
              <IconButton
                icon="x"
                label="Remove this line"
                disabled={saving}
                onClick={() => {
                  setPairs(pairs.filter((_, at) => at !== index));
                  setProblem(null);
                }}
              />
            </div>
          ))}
          <Button size="small" icon="plus" disabled={saving} onClick={() => setPairs([...pairs, NO_PAIR])}>
            {stdio ? "Add a value" : "Add a header"}
          </Button>
        </div>

        {problem !== null && (
          <p className="dialog-problem" role="alert">
            {problem}
          </p>
        )}
        {original !== null && (
          <p className="key-note">
            Enter the values again to change this tool server. Octet never shows a saved value, and saving replaces
            everything that was written down for it.
          </p>
        )}
        <p className="key-note">
          The values are written to a file in Octet's own folder on this computer and are given only to this tool
          server.
        </p>
      </form>
    </Dialog>
  );
}

export function ToolServers() {
  const settings = useStore((state) => state.settings);
  const connect = useStore((state) => state.connect);
  const hasToolSearch = useStore((state) => can(state, TOOL_SEARCH));
  /** The project of the thread on screen: its own tool servers are listed too. */
  // (A thread's own empty folder is no project with servers of its own.)
  const project = useStore(toolServersProject);
  /** `null`: not arrived yet. `"none"`: the engine cannot say. */
  const [servers, setServers] = useState<McpServerInfo[] | "none" | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  /** Counted up to fetch the list again. */
  const [asked, setAsked] = useState(0);
  /** The server in the form; `"new"` for a new one. */
  const [editing, setEditing] = useState<McpServerInfo | "new" | null>(null);
  const [removing, setRemoving] = useState<McpServerInfo | null>(null);
  const [removeProblem, setRemoveProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Allowing a project changes what its servers are listed as.
  const trusted = (settings?.trusted_mcp_projects ?? []).join("\n");
  useEffect(() => {
    let current = true;
    loadToolServers(project).then(
      (list) => {
        if (!current) return;
        setServers(list ?? "none");
        setProblem(null);
      },
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, [project, trusted, asked]);

  if (settings === null) {
    return (
      <p className="starting">
        <Spinner /> Loading…
      </p>
    );
  }

  const list = servers !== null && servers !== "none" ? servers : [];
  const off = settings.disabled_mcp_servers;
  // What was just switched shows at once; an engine that does not say uses what it listed.
  const isOn = (server: McpServerInfo) => (off !== undefined ? !off.includes(server.name) : server.enabled);
  const waiting = list.filter((server) => server.needs_trust);
  const ownNames = list.filter((server) => server.source !== "project").map((server) => server.name);
  // On a computer of a Connect, each of the user's own servers can be kept here only.
  const offerLocal = offersLocalSwitch(connect);
  const localOnes = settings.local_mcp_servers ?? [];

  const remove = async () => {
    if (removing === null || busy) return;
    setBusy(true);
    const failure = await removeToolServer(removing.name);
    setBusy(false);
    if (failure !== null) {
      setRemoveProblem(failure);
      return;
    }
    setRemoving(null);
    setAsked(asked + 1);
  };

  return (
    <section>
      <SectionTitle tab="tools" />
      <p className="settings-lead">
        Small programs that give the AI extra abilities, such as reading your GitHub issues. Every AI in Octet can use
        the ones you add here.
      </p>
      {!atTheComputer() && <p className="settings-note">{TOOL_SERVERS_ON_A_COMPUTER}</p>}

      {servers === "none" ? (
        <p className="settings-note">{NEEDS_NEWER}</p>
      ) : problem !== null && servers === null ? (
        <p className="dialog-problem" role="alert">
          {problem}
        </p>
      ) : servers === null ? (
        <p className="starting">
          <Spinner /> Loading…
        </p>
      ) : (
        <>
          {project !== null && waiting.length > 0 && (
            <MarkedBox className="card tool-trust" target={settingTarget(TOOLS.projectAsks)}>
              <RowText
                text={TOOLS.projectAsks}
                about={`The project “${folderName(project)}” lists ${waiting.map((server) => server.name).join(", ")} in its own file. ${TOOLS.projectAsks.about}`}
              />
              <Button kind="primary" size="small" onClick={() => trustToolServers(project)}>
                Allow for this project
              </Button>
            </MarkedBox>
          )}
          {takesPart(connect) && <p className="settings-note tool-sealed">{TOOL_SERVERS_SEALED}</p>}
          <div className="card">
            {list.map((server) => (
              <ServerRow
                key={`${server.source}/${server.name}`}
                server={server}
                project={project}
                on={isOn(server)}
                local={offerLocal ? localOnes.includes(server.name) : null}
                onEdit={() => setEditing(server)}
                onRemove={() => {
                  setRemoveProblem(null);
                  setRemoving(server);
                }}
              />
            ))}
            {list.length === 0 && <p className="provider-empty">You have no tool servers yet.</p>}
          </div>
          {atTheComputer() && (
            <Button icon="plus" onClick={() => setEditing("new")}>
              Add a tool server
            </Button>
          )}
          {problem !== null && (
            <p className="dialog-problem" role="alert">
              {problem}
            </p>
          )}
          <p className="settings-foot">
            {project !== null
              ? `Shown for the project “${folderName(project)}”: your own tool servers, and the ones that project brings. `
              : "Only your own tool servers are shown. Open a thread to also see the ones its project brings. "}
            A tool server that is switched off is not offered to any AI. New conversations pick up a change.
          </p>
        </>
      )}

      {hasToolSearch && (
        <>
          <SubHead text={TOOLS.experimentalOnDemand} />
          <div className="card">
            <Row text={TOOLS.toolSearchApi}>
              <Switch
                label={TOOL_SEARCH_API_TITLE}
                checked={toolSearchApiOn(settings)}
                onChange={(tool_search_api) => changeSettings({ tool_search_api })}
              />
            </Row>
            <Row text={TOOLS.claudeToolSearch}>
              <Switch
                label={CLAUDE_TOOL_SEARCH_TITLE}
                checked={claudeToolSearchOn(settings)}
                onChange={(claude_tool_search) => changeSettings({ claude_tool_search })}
              />
            </Row>
            <Row text={TOOLS.mcpToolGateway}>
              <Switch
                label={MCP_TOOL_GATEWAY_TITLE}
                checked={mcpToolGatewayOn(settings)}
                onChange={(mcp_tool_gateway) => changeSettings({ mcp_tool_gateway })}
              />
            </Row>
          </div>
        </>
      )}

      {editing !== null && (
        <ServerDialog
          original={editing === "new" ? null : editing}
          taken={ownNames.filter((name) => editing === "new" || name !== editing.name)}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            setAsked(asked + 1);
          }}
        />
      )}
      {removing !== null && (
        <Dialog
          title={`Remove “${removing.name}”?`}
          onClose={() => !busy && setRemoving(null)}
          actions={
            <>
              <Button disabled={busy} onClick={() => setRemoving(null)}>
                Keep
              </Button>
              <Button kind="danger" disabled={busy} onClick={() => void remove()}>
                Remove
              </Button>
            </>
          }
        >
          Octet forgets this tool server and the values saved for it. No AI is offered its tools any more. You can add
          it again at any time.
          {removeProblem !== null && (
            <p className="dialog-problem" role="alert">
              {removeProblem}
            </p>
          )}
        </Dialog>
      )}
    </section>
  );
}
