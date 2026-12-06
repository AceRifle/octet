// The usage card behind the chart button at the foot of the thread list
// (capability `usage_check`): every AI program with an account, each
// account's limits, how old the readings are, and "Check now". Also the age
// and the button that Settings → Usage and the account cards show. What it
// lists and when it asks is lib/usagecard.ts.

import { useEffect, useState } from "react";

import { can, checkUsage, checkUsageIfOld, openSettings, signIn, usageChecking, useStore } from "../lib/store";
import type { Account } from "../lib/types";
import {
  ALL_USAGE,
  askable,
  bodyWords,
  CARD_TITLE,
  CHECK_NOW,
  cardPrograms,
  headerAge,
  oldestAge,
  SIGN_IN_AGAIN,
  SIGNED_OUT,
  USAGE_CHECK,
} from "../lib/usagecard";
import { LimitMeters } from "./Limits";
import { ProviderIcon } from "./ProviderIcon";
import { Icon, IconButton, Popover } from "./ui";

/** The time now, again each half minute: ages and countdowns move on while they are on screen (nothing is asked). */
function useNow(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

/** Whether the engine can check usage without a thread. */
export function useUsageCheck(): boolean {
  return useStore((state) => can(state, USAGE_CHECK));
}

/**
 * "checked 5m ago", muted: the oldest of these accounts' readings; nothing
 * without one. `header`: the age of a list's header, which counts only the
 * accounts a check can renew (when any can be asked).
 */
export function UsageAge({ accounts, header = false }: { accounts: readonly Account[]; header?: boolean }) {
  const now = useNow();
  const words = header ? headerAge(accounts, now) : oldestAge(accounts, now);
  return words === null ? null : <span className="usage-age">{words}</span>;
}

/** The reload button: asks now (one account, or every one that can be asked), and spins while it does. */
export function CheckNow({ account }: { account?: string }) {
  const checking = useStore((state) => usageChecking(state, account));
  return (
    <IconButton
      icon="refresh-cw"
      label={CHECK_NOW}
      size={14}
      className={`usage-check${checking ? " usage-check-on" : ""}`}
      aria-busy={checking}
      onClick={() => void checkUsage(account)}
    />
  );
}

/** Notice shown when a usage check found the account's program is signed out. */
export function SignedOutNotice({ account, onAction }: { account: Account; onAction?: () => void }) {
  if (account.signed_out !== true) return null;
  return (
    <p className="usage-signed-out" role="status">
      <Icon name="alert" size={12} />
      <span>{SIGNED_OUT}</span>
      <button
        type="button"
        className="link usage-signed-out-action"
        onClick={() => {
          onAction?.();
          void signIn(account.provider);
        }}
      >
        {SIGN_IN_AGAIN}
      </button>
    </p>
  );
}

/** What the card holds; mounted when it opens, which asks afresh when a reading is old. */
export function UsageCardBody({ onAll }: { onAll: () => void }) {
  const accounts = useStore((state) => state.accounts);
  const catalog = useStore((state) => state.catalog);
  const now = useNow();
  useEffect(() => checkUsageIfOld(), []);
  const programs = cardPrograms(accounts, catalog);
  return (
    <div className="usage-pop">
      <div className="usage-pop-head">
        <span className="usage-pop-title">{CARD_TITLE}</span>
        <UsageAge accounts={accounts} header />
        {/* Offered only when a check asks for some account (a subscription of Claude Code or Codex, not set aside). */}
        {askable(accounts).length > 0 && <CheckNow />}
      </div>
      <div className="usage-pop-list">
        {programs.length === 0 && <p className="usage-none">No accounts yet.</p>}
        {programs.map((program) => (
          <section className="usage-pop-program" key={program.provider}>
            <p className="usage-pop-name">
              <ProviderIcon provider={program.provider} name={program.name} size={14} />
              {program.name}
            </p>
            {program.accounts.map(({ account, label, body }) => (
              <div className="usage-pop-account" key={account.id}>
                {(label !== null || account.paused) && (
                  <p className="usage-pop-label">
                    {label}
                    {account.paused && <span className="tag">set aside</span>}
                  </p>
                )}
                <SignedOutNotice account={account} />
                {body === "limits" ? (
                  <LimitMeters account={account} now={now} />
                ) : account.signed_out !== true ? (
                  <p className="usage-none">{bodyWords(account, body)}</p>
                ) : null}
              </div>
            ))}
          </section>
        ))}
      </div>
      <div className="usage-pop-foot">
        <button type="button" className="usage-pop-all" onClick={onAll}>
          {ALL_USAGE}
        </button>
      </div>
    </div>
  );
}

/** The chart button at the foot of the thread list, with its card. */
export function UsageCardButton() {
  return (
    <Popover
      width={340}
      side="top"
      label={CARD_TITLE}
      button={({ open, toggle }) => (
        <button
          type="button"
          className={`foot-button ${open ? "foot-button-on" : ""}`}
          title={CARD_TITLE}
          aria-label={CARD_TITLE}
          aria-expanded={open}
          onClick={toggle}
        >
          <Icon name="chart" size={16} />
        </button>
      )}
    >
      {(close) => (
        <UsageCardBody
          onAll={() => {
            close();
            openSettings("usage");
          }}
        />
      )}
    </Popover>
  );
}
