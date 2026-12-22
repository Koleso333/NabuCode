import { createSignal, onCleanup } from "solid-js";
import type { ContextParts, UsageBar } from "@nabu/protocol";
import { language, tr } from "./i18n";

export const percent = (fraction: number) => `${Math.round(fraction * 100)}%`;

/** How much of a bar is used up; credits and money count what was spent. */
export const barFraction = (bar: UsageBar) => bar.total > 0 ? bar.used / bar.total : 0;

const [now, setNow] = createSignal(Date.now());
let watchers = 0;
let timer: ReturnType<typeof setInterval> | undefined;

// One clock for every countdown on screen, running only while one is shown
export function watchClock() {
  if (watchers++ === 0) {
    setNow(Date.now());
    timer = setInterval(() => setNow(Date.now()), 30_000);
  }
  onCleanup(() => { if (--watchers === 0) clearInterval(timer); });
}

/** "1д 5ч 40м", without leading zero units. */
export function countdown(iso: string) {
  const total = Math.max(0, Math.ceil((Date.parse(iso) - now()) / 60_000));
  const [days, hours, minutes] = [Math.floor(total / 1440), Math.floor(total % 1440 / 60), total % 60];
  const units = tr().usage.units;
  return [days && `${days}${units.days}`, (days || hours) && `${hours}${units.hours}`, `${minutes}${units.minutes}`].filter(Boolean).join(" ");
}

export function barLabel(bar: UsageBar) {
  const text = tr().usage;
  if (bar.label) return text.windows[bar.label] ?? bar.label.charAt(0).toUpperCase() + bar.label.slice(1);
  return bar.unit === "usd" ? text.dailyQuota : text.credits;
}

/** Сумма словами для денег и кредитов; у долей её нет, хватает процента. */
export function barAmount(bar: UsageBar) {
  if (bar.unit === "share") return "";
  const money = bar.unit === "usd";
  const number = (value: number) => new Intl.NumberFormat(language(), money
    ? { style: "currency", currency: "USD", maximumFractionDigits: 2 } : { maximumFractionDigits: 2 }).format(value);
  return money ? tr().usage.spent(number(bar.used), number(bar.total)) : tr().usage.left(number(Math.max(0, bar.total - bar.used)), number(bar.total));
}

export function tokenCount(tokens: number) {
  if (tokens >= 1e6) return `${Math.round(tokens / 1e5) / 10}${tr().usage.millions}`;
  return tokens >= 1e3 ? `${Math.round(tokens / 1e3)}${tr().usage.thousands}` : String(tokens);
}

export const share = (fraction: number) =>
  `${new Intl.NumberFormat(language(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(fraction * 100)}%`;

export type Share = { name: string; tokens: number; color?: string };

const colors = { messages: "var(--focus)", tools: "var(--syntax-keyword)", system: "var(--syntax-string)" };

/** The server estimates by bytes; scaled so the parts add up to what the provider counted. */
export function usedShares(parts: ContextParts, used: number): { taken: Share[]; deferred: number } {
  const text = tr().usage;
  const estimated = parts.messages + parts.tools + parts.system;
  const scale = used > 0 && estimated > 0 ? used / estimated : 1;
  const tokens = (n: number) => Math.round(n * scale);
  return {
    taken: [
      { name: text.messages, tokens: tokens(parts.messages), color: colors.messages },
      { name: text.tools, tokens: tokens(parts.tools), color: colors.tools },
      { name: text.system, tokens: tokens(parts.system), color: colors.system },
    ],
    deferred: tokens(parts.deferred),
  };
}
