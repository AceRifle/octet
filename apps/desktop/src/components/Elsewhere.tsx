// The subscriptions a computer lacks that the user's other computers have,
// with a Sign in for each, and the card that offers to set another computer
// up like the others. Each computer signs in itself, on the service's own
// page: Sign in starts that computer's own sign-in, and nothing of a sign-in
// goes from one computer to another.

import {
  API_KEYS_ARRIVE,
  asWhom,
  lookOnlySignIn,
  maySignInThere,
  setUpLead,
  setUpTitle,
  subscriptionWords,
  whereWords,
} from "../lib/elsewhere";
import { closeSetUp, signIn, useStore, type MachineState } from "../lib/store";
import type { AccountElsewhere } from "../lib/types";
import { ownDeviceName } from "../lib/words";
import { Button } from "./ui";

/** A device id's name, as the user knows it: "this computer" for this one. */
export function useNameOf(): (device: string) => string {
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  return (device: string) => {
    if (connect?.joined?.device === device) return ownDeviceName();
    return (
      connect?.machines.find((entry) => entry.id === device)?.name ?? machines[device]?.name ?? "another of your computers"
    );
  };
}

/**
 * What a computer lacks, one row each. `machine`: the other computer it is
 * about (`null`: this one). `buttons`: Sign in is offered (not to a device
 * that may only look).
 */
export function MissingList({
  list,
  machine,
  buttons,
}: {
  list: readonly AccountElsewhere[];
  machine: MachineState | null;
  buttons: boolean;
}) {
  const programs = useStore((state) => state.info?.providers ?? []);
  const nameOf = useNameOf();
  return (
    <ul className="elsewhere-list">
      {list.map((entry) => {
        const what = subscriptionWords(entry.provider, entry.label, programs);
        const who = asWhom(entry);
        return (
          <li className="elsewhere-entry" key={`${entry.provider}\n${entry.account}`}>
            <div className="elsewhere-text">
              <p className="elsewhere-what">{what}</p>
              <p className="setting-about">
                {whereWords(entry, nameOf)}
                {who !== null && ` ${who}`}
              </p>
            </div>
            {buttons && (
              <div className="account-actions">
                <Button
                  size="small"
                  aria-label={machine === null ? `Sign in to ${what}` : `Sign ${machine.name} in to ${what}`}
                  onClick={() =>
                    void signIn(entry.provider, machine !== null, { machine: machine?.id ?? null, account: entry.account })
                  }
                >
                  Sign in
                </Button>
              </div>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** "Set up ‹Server› like your other computers": shown until it is closed (in this window), or nothing is missing. */
export function SetUpCard({ machine }: { machine: MachineState }) {
  const rights = useStore((state) => state.connect?.rights ?? null);
  const list = machine.elsewhere ?? [];
  if (list.length === 0) return null;
  const buttons = maySignInThere(rights);
  return (
    <div className="card set-up-card" role="region" aria-label={setUpTitle(machine.name)}>
      <div className="set-up-head">
        <p className="setting-title">{setUpTitle(machine.name)}</p>
        <Button size="small" kind="quiet" aria-label={`Close: ${setUpTitle(machine.name)}`} onClick={() => closeSetUp(machine.id)}>
          Close
        </Button>
      </div>
      <p className="setting-about">{setUpLead(machine.name)}</p>
      <MissingList list={list} machine={machine} buttons={buttons} />
      <p className="setting-about">{API_KEYS_ARRIVE}</p>
      {!buttons && <p className="setting-about">{lookOnlySignIn(machine.name)}</p>}
    </div>
  );
}
