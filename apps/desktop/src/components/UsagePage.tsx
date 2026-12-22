// Settings → Usage ("All usage"): what your accounts have left right now,
// grouped into clean per-provider cards (without pace markers), followed by
// period summary KPIs, a daily token activity chart, and a per-model breakdown
// across all computers that are on, or the one chosen.

import { useEffect, useState } from "react";

import { compactNumber, providerName } from "../lib/format";
import {
  chartSeries,
  costText,
  dayLabel,
  dayStacks,
  fillDays,
  type MergedUsage,
  niceMax,
  notCountedWords,
  OTHER,
  SERIES_SLOTS,
  seriesSlot,
  sumUsage,
  USAGE_PERIODS,
  type DayStack,
} from "../lib/library";
import { answersItself } from "../lib/elsewhere";
import { ALL, filterChoices, filterNow, HERE } from "../lib/machines";
import { loadUsageEverywhere, standInName, useStore, type UsageEverywhere } from "../lib/store";
import type { ProviderCatalog } from "../lib/types";
import { LimitMeters } from "./Limits";
import { ProviderIcon } from "./ProviderIcon";
import { askable, bodyWords, cardPrograms, checkFailed } from "../lib/usagecard";
import { weekResetTimeline } from "../lib/usagepace";
import { CheckFailedNotice, CheckNow, SignedOutNotice, UsageAge, UsagePaceLines, useUsageCheck } from "./UsageCard";
import { Spinner } from "./ui";
import { SubHead } from "./SettingRow";
import { SectionTitle } from "./SettingsSearch";
import { USAGE } from "../lib/settingstexts";

const CHART_HEIGHT = 160;

function seriesName(catalog: readonly ProviderCatalog[], provider: string): string {
  return provider === OTHER ? "Other" : providerName(catalog, provider);
}

function seriesClass(series: readonly string[], provider: string): string {
  const slot = provider === OTHER ? null : seriesSlot(series, provider);
  return slot === null ? "series-other" : `series-${slot + 1}`;
}

/** One day in words: `Mar 9 · 160k — Claude Code 120k · Codex 40k`. */
function dayInWords(day: DayStack, catalog: readonly ProviderCatalog[]): string {
  if (day.total === 0) return `${dayLabel(day.date)}: nothing used`;
  const parts = day.parts.map((part) => `${seriesName(catalog, part.provider)} ${compactNumber(part.tokens)}`);
  if (parts.length === 1) return `${dayLabel(day.date)} · ${parts[0]}`;
  return `${dayLabel(day.date)} · ${compactNumber(day.total)} (${parts.join(" · ")})`;
}

/** Top-level KPIs for the chosen period and computers. */
export function usageKpis(
  history: MergedUsage,
  period: number,
  catalog: readonly ProviderCatalog[],
): {
  totalTokens: number;
  inputTokens: number;
  outputTokens: number;
  turns: number;
  activeDays: number;
  period: number;
  cost: string;
  topProvider: { name: string; share: number } | null;
} {
  const all = sumUsage(history.totals);
  const totalTokens = all.input_tokens + all.output_tokens;
  const activeDays = history.days.filter((day) => day.rows.some((row) => row.input_tokens + row.output_tokens > 0)).length;
  const byProvider = new Map<string, number>();
  for (const row of history.totals) {
    const tokens = row.input_tokens + row.output_tokens;
    if (tokens > 0) byProvider.set(row.provider, (byProvider.get(row.provider) ?? 0) + tokens);
  }
  let top: { provider: string; tokens: number } | null = null;
  for (const [provider, tokens] of byProvider) {
    if (top === null || tokens > top.tokens) top = { provider, tokens };
  }
  return {
    totalTokens,
    inputTokens: all.input_tokens,
    outputTokens: all.output_tokens,
    turns: all.turns,
    activeDays,
    period,
    cost: costText(all.cost_usd),
    topProvider:
      top !== null && totalTokens > 0
        ? { name: providerName(catalog, top.provider), share: Math.round((top.tokens / totalTokens) * 100) }
        : null,
  };
}

/** Four scannable summary cards over the chosen period. */
function SummaryStrip({
  history,
  period,
  catalog,
}: {
  history: MergedUsage;
  period: number;
  catalog: readonly ProviderCatalog[];
}) {
  const kpi = usageKpis(history, period, catalog);
  const avgTurns = kpi.activeDays > 0 ? Math.round(kpi.turns / kpi.activeDays) : 0;
  return (
    <div className="usage-kpis" aria-label="Period summary">
      <div className="usage-kpi">
        <span className="usage-kpi-label">Total tokens</span>
        <span className="usage-kpi-value" title={kpi.totalTokens.toLocaleString()}>
          {compactNumber(kpi.totalTokens)}
        </span>
        <span className="usage-kpi-sub">
          {compactNumber(kpi.inputTokens)} in · {compactNumber(kpi.outputTokens)} out
        </span>
      </div>
      <div className="usage-kpi">
        <span className="usage-kpi-label">Turns</span>
        <span className="usage-kpi-value">{kpi.turns.toLocaleString()}</span>
        <span className="usage-kpi-sub">
          {kpi.activeDays > 0 ? `${avgTurns.toLocaleString()} / active day` : "No turns"}
        </span>
      </div>
      <div className="usage-kpi">
        <span className="usage-kpi-label">Reported cost</span>
        <span className="usage-kpi-value">{kpi.cost}</span>
        <span className="usage-kpi-sub">{kpi.cost === "—" ? "Subscriptions or unreported" : "From reporting providers"}</span>
      </div>
      <div className="usage-kpi">
        <span className="usage-kpi-label">Active days</span>
        <span className="usage-kpi-value">
          {kpi.activeDays}
          <span className="usage-kpi-of"> / {kpi.period}</span>
        </span>
        <span className="usage-kpi-sub">
          {kpi.topProvider !== null ? `Top: ${kpi.topProvider.name} (${kpi.topProvider.share}%)` : "No activity"}
        </span>
      </div>
    </div>
  );
}

/** Tokens per day, one bar a day, each provider its own colour. */
function DayChart({
  stacks,
  series,
  catalog,
}: {
  stacks: DayStack[];
  series: readonly string[];
  catalog: readonly ProviderCatalog[];
}) {
  /** The day the pointer is on. */
  const [at, setAt] = useState<number | null>(null);
  const top = niceMax(Math.max(...stacks.map((day) => day.total)));
  const totalsBySeries = new Map<string, number>();
  for (const day of stacks) {
    for (const part of day.parts) {
      totalsBySeries.set(part.provider, (totalsBySeries.get(part.provider) ?? 0) + part.tokens);
    }
  }
  const shown = [...series.slice(0, SERIES_SLOTS), OTHER].filter((provider) => (totalsBySeries.get(provider) ?? 0) > 0);
  const pointed = at !== null ? stacks[at] : undefined;
  const step = 100 / stacks.length;
  const first = stacks[0];
  const last = stacks[stacks.length - 1];

  return (
    <figure className="usage-chart">
      <figcaption className="usage-chart-head">
        <span className="usage-chart-title">Daily activity</span>
        <span className={`usage-chart-readout${pointed ? " usage-chart-readout-on" : ""}`} aria-hidden="true">
          {pointed ? dayInWords(pointed, catalog) : "Hover a bar for daily breakdown"}
        </span>
      </figcaption>
      <div className="usage-plot">
        <div className="usage-axis" aria-hidden="true">
          <span>{compactNumber(top)}</span>
          <span>{compactNumber(top / 2)}</span>
          <span>0</span>
        </div>
        <div
          className="usage-bars"
          role="img"
          aria-label="Tokens used per day, by provider. The same numbers are in the table below."
          onMouseLeave={() => setAt(null)}
        >
          <span className="usage-grid usage-grid-top" />
          <span className="usage-grid usage-grid-half" />
          {stacks.map((day, index) => (
            <div
              key={day.date}
              className={`usage-day ${at === index ? "usage-day-on" : ""}`}
              style={{ width: `${step}%` }}
              title={dayInWords(day, catalog)}
              onMouseEnter={() => setAt(index)}
            >
              <div className="usage-bar">
                {/* The first provider sits on the axis; the last gets the rounded end. */}
                {[...day.parts].reverse().map((part) => (
                  <span
                    key={part.provider}
                    className={`usage-part ${seriesClass(series, part.provider)}`}
                    style={{ height: Math.max(2, (part.tokens / top) * CHART_HEIGHT) }}
                  />
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
      <div className="usage-dates" aria-hidden="true">
        <span>{first ? dayLabel(first.date) : ""}</span>
        <span>{last ? dayLabel(last.date) : ""}</span>
      </div>
      {shown.length > 0 && (
        <ul className="usage-legend">
          {shown.map((provider) => (
            <li key={provider}>
              <span className={`usage-swatch ${seriesClass(series, provider)}`} />
              <span>{seriesName(catalog, provider)}</span>
              <span className="usage-legend-total">{compactNumber(totalsBySeries.get(provider) ?? 0)}</span>
            </li>
          ))}
        </ul>
      )}
      <details className="usage-details">
        <summary>Show the days as a table</summary>
        <div className="table-wrap">
          <table className="data-table">
            <thead>
              <tr>
                <th scope="col">Day</th>
                {shown.map((provider) => (
                  <th scope="col" key={provider} className="number">
                    {seriesName(catalog, provider)}
                  </th>
                ))}
                <th scope="col" className="number">
                  All
                </th>
              </tr>
            </thead>
            <tbody>
              {stacks
                .filter((day) => day.total > 0)
                .map((day) => (
                  <tr key={day.date}>
                    <th scope="row">{dayLabel(day.date)}</th>
                    {shown.map((provider) => {
                      const tokens = day.parts.find((part) => part.provider === provider)?.tokens ?? 0;
                      return (
                        <td key={provider} className="number">
                          {tokens === 0 ? "—" : compactNumber(tokens)}
                        </td>
                      );
                    })}
                    <td className="number">{compactNumber(day.total)}</td>
                  </tr>
                ))}
            </tbody>
          </table>
        </div>
      </details>
    </figure>
  );
}

function Totals({ history, catalog, several }: { history: MergedUsage; catalog: readonly ProviderCatalog[]; several: boolean }) {
  const all = sumUsage(history.totals);
  const grandTokens = all.input_tokens + all.output_tokens;
  const accountName = (row: MergedUsage["totals"][number]) =>
    row.account ? (row.removed || row.label === null ? "an account that was removed" : row.label) : "—";
  return (
    <div className="card table-wrap usage-totals">
      <table className="data-table">
        <thead>
          <tr>
            <th scope="col">Provider · model</th>
            <th scope="col">Account</th>
            {several && <th scope="col">Used on</th>}
            <th scope="col" className="number">
              Turns
            </th>
            <th scope="col" className="number">
              Tokens
            </th>
            <th scope="col" className="number">
              Cost
            </th>
          </tr>
        </thead>
        <tbody>
          {history.totals.map((row) => {
            const tokens = row.input_tokens + row.output_tokens;
            const share = grandTokens > 0 ? Math.max(2, Math.round((tokens / grandTokens) * 100)) : 0;
            const name = providerName(catalog, row.provider);
            return (
              <tr key={`${row.provider}\n${row.model}\n${row.account ?? ""}`}>
                <th scope="row">
                  <span className="usage-model-cell">
                    <ProviderIcon provider={row.provider} name={name} size={14} />
                    <span>
                      {name} <span className="data-quiet">· {modelOf(catalog, row.provider, row.model)}</span>
                    </span>
                  </span>
                </th>
                <td>{accountName(row)}</td>
                {several && <td>{row.machines.join(", ")}</td>}
                <td className="number">{row.turns.toLocaleString()}</td>
                <td
                  className="number usage-tokens-cell"
                  title={`${row.input_tokens.toLocaleString()} in · ${row.output_tokens.toLocaleString()} out`}
                >
                  <span className="usage-tokens-num">{compactNumber(tokens)}</span>
                  <span className="usage-share" aria-hidden="true">
                    <span className="usage-share-fill" style={{ width: `${share}%` }} />
                  </span>
                </td>
                <td className="number">{costText(row.cost_usd)}</td>
              </tr>
            );
          })}
        </tbody>
        {history.totals.length > 1 && (
          <tfoot>
            <tr>
              <th scope="row">All together</th>
              <td />
              {several && <td />}
              <td className="number">{all.turns.toLocaleString()}</td>
              <td
                className="number"
                title={`${all.input_tokens.toLocaleString()} in · ${all.output_tokens.toLocaleString()} out`}
              >
                {compactNumber(grandTokens)}
              </td>
              <td className="number">{costText(all.cost_usd)}</td>
            </tr>
          </tfoot>
        )}
      </table>
    </div>
  );
}

function modelOf(catalog: readonly ProviderCatalog[], provider: string, model: string): string {
  const models = catalog.find((entry) => entry.provider === provider)?.models ?? [];
  return models.find((entry) => entry.id === model)?.name ?? model;
}

/** Provider-grouped quota & API-spend cards (no pace markers). */
function LimitsNow() {
  const accounts = useStore((state) => state.accounts);
  const catalog = useStore((state) => state.catalog);
  const checks = useUsageCheck();
  const programs = cardPrograms(accounts, catalog);
  if (programs.length === 0) return null;
  return (
    <>
      {checks ? (
        <div className="usage-limits-head">
          <SubHead text={USAGE.limitsNow} className="settings-sub" />
          <UsageAge accounts={accounts} header />
          {askable(accounts).length > 0 && <CheckNow />}
        </div>
      ) : (
        <SubHead text={USAGE.limitsNow} className="settings-sub settings-sub-first" />
      )}
      <div className="usage-provider-grid">
        {programs.map((program) => {
          const single = program.accounts.length === 1 ? program.accounts[0]! : null;
          const singleSameName =
            single !== null && (single.label ?? single.account.label).trim().toLowerCase() === program.name.trim().toLowerCase();
          return (
            <section className="card usage-provider-card" key={program.provider} aria-label={program.name}>
              <header className="usage-provider-head">
                <ProviderIcon provider={program.provider} name={program.name} size={15} />
                <span className="usage-provider-title">{program.name}</span>
                {program.accounts.length > 1 && <span className="tag">{program.accounts.length} accounts</span>}
                {singleSameName && single.account.plan?.trim() && (
                  <span className="tag usage-plan-tag">{single.account.plan.trim()}</span>
                )}
                {singleSameName && single.account.paused && <span className="tag">set aside</span>}
                {singleSameName && checks && askable([single.account]).length > 0 && <CheckNow account={single.account.id} />}
              </header>
              <div className="usage-provider-accounts">
                {program.accounts.map(({ account, label, body }) => {
                  const heading = label ?? account.label;
                  const plan = account.plan?.trim() || null;
                  const showHead = !singleSameName;
                  return (
                    <div className="usage-provider-account" key={account.id}>
                      {showHead && (
                        <div className="usage-provider-account-head">
                          <span className="usage-provider-account-name">{heading}</span>
                          {plan !== null && <span className="tag usage-plan-tag">{plan}</span>}
                          {account.paused && <span className="tag">set aside</span>}
                          {checks && askable([account]).length > 0 && <CheckNow account={account.id} />}
                        </div>
                      )}
                      <SignedOutNotice account={account} />
                      <CheckFailedNotice account={account} program={program.name} />
                      {body === "limits" ? (
                        <>
                          <LimitMeters account={account} />
                          <UsagePaceLines account={account} />
                        </>
                      ) : account.signed_out !== true && !checkFailed(account) ? (
                        <p className="usage-none">{bodyWords(account, body)}</p>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            </section>
          );
        })}
      </div>
    </>
  );
}

/** Compact 7-day timeline of upcoming rate-limit resets across active accounts. */
function ResetTimeline() {
  const accounts = useStore((state) => state.accounts);
  const catalog = useStore((state) => state.catalog);
  const days = weekResetTimeline(accounts);
  if (!days.some((day) => day.events.length > 0)) return null;
  return (
    <div className="usage-resets-section">
      <SubHead text={USAGE.resetsThisWeek} className="settings-sub" />
      <div className="card usage-reset-timeline" aria-label="Upcoming rate-limit resets this week">
        {days.map((day) => (
          <div key={day.dayKey} className={`usage-reset-day${day.events.length === 0 ? " usage-reset-day-empty" : ""}`}>
            <span className="usage-reset-day-label">{day.label}</span>
            <div className="usage-reset-events">
              {day.events.length === 0 ? (
                <span className="usage-reset-none">—</span>
              ) : (
                day.events.map((event) => (
                  <span
                    key={`${event.accountId}-${event.windowName}-${event.resetsAt}`}
                    className="usage-reset-chip"
                    title={`${event.accountLabel} · ${event.windowName} resets at ${event.timeLabel}`}
                  >
                    <ProviderIcon
                      provider={event.provider}
                      name={providerName(catalog, event.provider)}
                      size={12}
                    />
                    <span className="usage-reset-time">{event.timeLabel}</span>
                    <span className="usage-reset-who">{event.accountLabel}</span>
                    <span className="usage-reset-window">{event.windowName}</span>
                  </span>
                ))
              )}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

export function UsagePage() {
  const catalog = useStore((state) => state.catalog);
  const connect = useStore((state) => state.connect);
  const machines = useStore((state) => state.machines);
  const [period, setPeriod] = useState<number>(30);
  /** The computers counted: all of them that are on, this one, or another one (its id). */
  const [wanted, setWanted] = useState<string>(ALL);
  const standIn = useStore(standInName);
  const choices = filterChoices(connect, machines, standIn);
  const filter = filterNow(wanted, machines);
  /** What the engines said for the period and computers on screen; `null` until they have. */
  const [loaded, setLoaded] = useState<{ period: number; filter: string; usage: UsageEverywhere } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  // Asked again when a computer comes on or goes off.
  const answering = Object.values(machines)
    .map((machine) => `${machine.id}:${answersItself(machine) ? "on" : "away"}:${machine.accounts.length}`)
    .join(" ");

  useEffect(() => {
    let current = true;
    setProblem(null);
    loadUsageEverywhere(period, filter).then(
      (usage) => current && setLoaded({ period, filter, usage }),
      (err: unknown) => current && setProblem(err instanceof Error ? err.message : String(err)),
    );
    return () => {
      current = false;
    };
  }, [period, filter, answering]);

  const history = loaded?.usage.history ?? null;
  const notCounted = loaded === null ? null : notCountedWords(loaded.usage.notCounted);
  const several = (loaded?.usage.counted.length ?? 0) > 1;
  const waiting = problem === null && (loaded?.period !== period || loaded.filter !== filter);
  const empty = history !== null && history.totals.length === 0 && history.days.length === 0;
  const series = history ? chartSeries(catalog.map((entry) => entry.provider), history) : [];

  return (
    <section className="usage-page">
      <SectionTitle tab="usage" />
      <p className="settings-lead">Remaining limits right now, and your token and spend activity over time.</p>
      <LimitsNow />
      <ResetTimeline />

      <div className="usage-period">
        <SubHead text={USAGE.used} />
        {waiting && history !== null && <Spinner size={12} />}
        <div className="usage-controls">
          {choices.length > 0 && (
            <div className="segments usage-machines" role="group" aria-label="Computers counted">
              {choices.map((choice) => (
                <button
                  key={choice.id}
                  type="button"
                  className={`segment ${filter === choice.id ? "segment-selected" : ""}`}
                  aria-pressed={filter === choice.id}
                  title={
                    choice.away || choice.id === HERE
                      ? choice.title
                      : choice.id === ALL
                        ? "All your computers that are on"
                        : `What was used on ${choice.label}`
                  }
                  onClick={() => setWanted(choice.id)}
                >
                  {choice.label}
                </button>
              ))}
            </div>
          )}
          <div className="segments" role="group" aria-label="Period">
            {USAGE_PERIODS.map((days) => (
              <button
                key={days}
                type="button"
                className={`segment ${period === days ? "segment-selected" : ""}`}
                aria-pressed={period === days}
                onClick={() => setPeriod(days)}
              >
                {days}d
              </button>
            ))}
          </div>
        </div>
      </div>

      {problem !== null ? (
        <p className="settings-note" role="alert">
          {problem}
        </p>
      ) : history === null ? (
        <p className="starting">
          <Spinner /> Loading…
        </p>
      ) : empty ? (
        <>
          <p className="provider-empty">No usage recorded yet.</p>
          {notCounted !== null && <p className="settings-note usage-not-counted">{notCounted}</p>}
        </>
      ) : (
        <>
          <SummaryStrip history={history} period={loaded?.period ?? period} catalog={catalog} />
          <div className="card usage-card">
            <DayChart
              stacks={dayStacks(fillDays(history.days, loaded?.period ?? period, new Date()), series)}
              series={series}
              catalog={catalog}
            />
          </div>
          <Totals history={history} catalog={catalog} several={several} />
          {notCounted !== null && <p className="settings-note usage-not-counted">{notCounted}</p>}
          <p className="settings-foot">
            Tokens are the text an AI reads and writes. Cost is shown only when the provider reports it.
          </p>
        </>
      )}
    </section>
  );
}
