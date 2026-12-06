// How much of an account's limits is left right now (and API-key spend or
// balance, when reported): one bar per limit, as the provider reports them.
// Shown with the account, on the Usage page and in the usage card. A limit
// whose reset time has passed is not known any more: "—" and an empty bar
// instead of the old percent.

import { isExhausted, remainingPercent, spendSummary, until, usageSummary } from "../lib/format";
import type { Account } from "../lib/types";
import { isStale, resetTooltip } from "../lib/usagecard";
import { Meter } from "./ui";

export function LimitMeters({ account, now = Date.now() }: { account: Account; now?: number }) {
  const out = isExhausted(account, now);
  const isKey = account.kind === "api_key";
  const spendText = spendSummary(account.spend);
  const spendUsed =
    typeof account.spend?.used === "number" && Number.isFinite(account.spend.used) && account.spend.used >= 0
      ? account.spend.used
      : null;
  const spendLimit =
    typeof account.spend?.limit === "number" && Number.isFinite(account.spend.limit) && account.spend.limit > 0
      ? account.spend.limit
      : null;
  const spendRemaining =
    spendUsed !== null && spendLimit !== null
      ? Math.max(0, Math.min(100, ((spendLimit - spendUsed) / spendLimit) * 100))
      : null;
  return (
    <div className="usage">
      {account.usage.map((window) => {
        const stale = isStale(window, now);
        const known = !stale && window.used_percent !== null ? remainingPercent(window.used_percent) : null;
        return (
          <div
            className={`usage-row${stale ? " usage-row-stale" : ""}`}
            key={window.name}
            title={!stale && window.resets_at !== null ? resetTooltip(window.resets_at) : undefined}
          >
            <span className="usage-name">{window.name}</span>
            {known !== null ? (
              <>
                <Meter percent={known} label={`${window.name}: ${Math.round(known)}% left`} />
                <span className="usage-number">{Math.round(known)}%</span>
              </>
            ) : (
              <>
                {stale && <Meter percent={null} label={`${window.name}: not known since it reset`} />}
                <span className="usage-number">—</span>
              </>
            )}
            {!stale && window.resets_at !== null && <span className="usage-reset">resets {until(window.resets_at, now)}</span>}
          </div>
        );
      })}
      {spendText !== null &&
        (spendRemaining !== null ? (
          <div className="usage-row usage-row-spend">
            <span className="usage-spend">{spendText}</span>
            <Meter percent={spendRemaining} label={`${spendText} (${Math.round(spendRemaining)}% left)`} />
            {account.spend?.period && <span className="usage-reset">resets {account.spend.period}</span>}
          </div>
        ) : (
          <p className="usage-spend">{spendText}</p>
        ))}
      {/* A key's service rarely reports usage: nothing is said rather than "none yet". */}
      {account.usage.length === 0 && spendText === null && (!isKey || account.paused) && (
        <p className="usage-none">{usageSummary(account, now)}</p>
      )}
      {out && account.exhausted_until !== null && (
        <p className="usage-none">Usable again {until(account.exhausted_until, now)}.</p>
      )}
    </div>
  );
}
