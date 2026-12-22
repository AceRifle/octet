// Signing in to a subscription without leaving the app. The provider's own
// sign-in program runs beside the engine; this shows where it wants the
// person to go, and passes on a code they paste.

import { type FormEvent, useEffect, useId, useState } from "react";

import { signInTitle, signsItself } from "../lib/elsewhere";
import {
  offersOwnSignIn,
  ownScreenLink,
  sameSignIn,
  type SignInFlow,
  type SignInScreen as Screen,
  showsSignInScreen,
  signInScreenWords,
  signInWords,
} from "../lib/signin";
import { cancelSignIn, openLink, sendSignInCode, signIn, signInInTerminal, signInScreen, useStore } from "../lib/store";
import { SignInScreen } from "./SignInScreen";
import { Button, Dialog, Spinner } from "./ui";

/** A button that copies a text and says so for a moment. */
function Copy({ text, what }: { text: string; what: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <Button
      size="small"
      aria-label={`Copy ${what}`}
      onClick={() => void navigator.clipboard.writeText(text).then(() => setCopied(true), () => undefined)}
    >
      {copied ? "Copied" : "Copy"}
    </Button>
  );
}

/** The provider's own sign-in screen, in a terminal inside the dialog. */
function ScreenDialog({ flow, screen }: { flow: SignInFlow; screen: Screen }) {
  const words = signInScreenWords(screen, flow.name, flow.problem);
  const running = !words.failed && screen.ended === null;
  return (
    <Dialog
      wide
      title={signInTitle(flow.name, null)}
      onClose={cancelSignIn}
      actions={
        <>
          {running && screen.terminal !== null && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> Waiting for you to finish…
            </span>
          )}
          {words.failed && (
            <Button kind="primary" onClick={() => void signInScreen(flow.provider)}>
              Try again
            </Button>
          )}
          <Button onClick={cancelSignIn}>{running ? "Cancel" : "Close"}</Button>
        </>
      }
    >
      <p>{words.lead}</p>
      {screen.terminal !== null ? (
        <SignInScreen key={screen.terminal} id={screen.terminal} name={flow.name} ended={!running} />
      ) : (
        flow.problem === null && (
          <p className="starting">
            <Spinner /> Starting {flow.name}'s own sign-in…
          </p>
        )
      )}
      {words.status !== null && (
        <p className={words.failed ? "dialog-problem" : "sign-in-note"} role={words.failed ? "alert" : "status"}>
          {words.status}
        </p>
      )}
      <p className="settings-foot sign-in-foot">
        Octet shows what {flow.name}'s sign-in says and passes on what you type; it keeps neither, and it never sees your
        password. Closing this stops the sign-in.
      </p>
    </Dialog>
  );
}

export function SignInDialog() {
  const flow = useStore((state) => state.signIn);
  const ownScreen = useStore((state) => showsSignInScreen(state.capabilities));
  const [code, setCode] = useState("");
  const id = useId();
  // A new sign-in starts with an empty box.
  const step = flow?.step ?? null;
  useEffect(() => setCode(""), [step?.id]);
  if (flow === null) return null;
  if (flow.screen != null) return <ScreenDialog flow={flow} screen={flow.screen} />;

  const over = flow.problem !== null;
  // Another computer of the Connect is being signed in (its name), or this one (`null`).
  const there = flow.machine != null ? (flow.where ?? "the other computer") : null;
  const note = (flow.note ?? "").trim();
  const done = note !== "";
  const words = step === null ? null : signInWords(step, flow.name);
  const offerOwn = offersOwnSignIn(flow);
  const tryAgain = () => void signIn(flow.provider, flow.device, sameSignIn(flow));
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (code.trim() === "" || flow.sending) return;
    void sendSignInCode(code);
    setCode("");
  };

  return (
    <Dialog
      title={signInTitle(flow.name, there)}
      onClose={cancelSignIn}
      actions={
        <>
          {!over && !done && words !== null && (
            <span className="dialog-status" role="status">
              <Spinner size={12} /> {flow.sending ? `${flow.name} is checking the code…` : "Waiting for you to finish…"}
            </span>
          )}
          {over && (
            <Button kind="primary" onClick={tryAgain}>
              Try again
            </Button>
          )}
          <Button kind={done ? "primary" : undefined} onClick={cancelSignIn}>
            {over || done ? "Close" : "Cancel"}
          </Button>
        </>
      }
    >
      {there !== null && <p className="sign-in-there">{signsItself(there, flow.name)}</p>}
      {done ? (
        <p className="sign-in-note" role="status">
          {note}
        </p>
      ) : over ? (
        <p className="dialog-problem" role="alert">
          {flow.problem}
        </p>
      ) : words === null ? (
        <p className="starting">
          <Spinner /> {there === null ? `Starting ${flow.name}'s own sign-in…` : `Starting ${flow.name}'s own sign-in on ${there}…`}
        </p>
      ) : (
        <div className="sign-in">
          {/* A sign-in that was to go without a code and gives one after all: why, in one line. */}
          {words.why !== null && (
            <p className="sign-in-note" role="status">
              {words.why}
            </p>
          )}
          <p>{words.lead}</p>
          {words.address !== null && (
            <div className="sign-in-part">
              <p className="field-label">{words.address.lead}</p>
              <div className="sign-in-row">
                <code className="sign-in-address" tabIndex={0}>
                  {words.address.url}
                </code>
                <Copy text={words.address.url} what="the address" />
                <Button size="small" onClick={() => void openLink(words.address!.url)}>
                  Open here
                </Button>
              </div>
            </div>
          )}
          {words.code !== null && (
            <div className="sign-in-part">
              <p className="field-label">The code to enter on that page</p>
              <div className="sign-in-row">
                <code className="sign-in-code">{words.code}</code>
                <Copy text={words.code} what="the code" />
              </div>
            </div>
          )}
          {words.wantsCode && (
            <form className="sign-in-part" onSubmit={submit} noValidate>
              <label className="field-label" htmlFor={`${id}-code`}>
                The code the page shows
              </label>
              <div className="sign-in-row">
                <input
                  id={`${id}-code`}
                  className="text-input"
                  value={code}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  placeholder="Paste the code"
                  onChange={(event) => setCode(event.target.value)}
                />
                <Button size="small" type="submit" disabled={code.trim() === "" || flow.sending}>
                  Send
                </Button>
              </div>
              {flow.said !== null && (
                <p className="dialog-problem" role="alert">
                  {flow.name} says: {flow.said}
                </p>
              )}
            </form>
          )}
        </div>
      )}
      <p className="settings-foot sign-in-foot">
        {/* Without a code (Antigravity at the computer) nothing passes through Octet but, at most, the page's address. */}
        {words !== null && words.code === null && !words.wantsCode
          ? words.address === null
            ? `This is ${flow.name}'s own sign-in, in your browser. Octet never sees your password.`
            : `This is ${flow.name}'s own sign-in, in your browser. Octet passes the page's address along and does not keep it; it never sees your password.`
          : `This is ${flow.name}'s own sign-in. Octet passes the address and the code along and keeps neither; it never sees your password.`}{" "}
        {/* (Another computer's sign-in is only ever done this way: there is nobody at it.) */}
        {there === null && !flow.device && !over && !done && (
          <>
            <button type="button" className="link" onClick={() => void signIn(flow.provider, true, { again: flow.again })}>
              Sign in on another device instead
            </button>
            {offerOwn && " · "}
          </>
        )}
        {there === null && !done && offerOwn && ownScreen && (
          <button type="button" className="link" onClick={() => void signInScreen(flow.provider)}>
            {ownScreenLink(flow.name)}
          </button>
        )}
        {/* An engine from before `sign_in_terminal`: the program's window of its own, as before. */}
        {there === null && !done && offerOwn && !ownScreen && (
          <button type="button" className="link" onClick={() => void signInInTerminal(flow.provider)}>
            Use a terminal window instead
          </button>
        )}
      </p>
    </Dialog>
  );
}
