import { createResource, createSignal, For, Show, type JSX } from "solid-js";
import type { ContextParts, UsageBar } from "@nabu/protocol";
import { tr } from "../i18n";
import { preferences } from "../preferences";
import { Chevron, Collapse, Label, Meter, Pressable, Separator, type MeterPart } from "../ui";
import { barAmount, barFraction, barLabel, countdown, percent, share, tokenCount, usedShares, watchClock } from "../usage";
import "./usage.css";

const WARN_AT = 0.8;
type Context = { used: number; limit: number; estimated?: boolean };

// Без действия блок просто текст, с действием подсвечивается как строка
function Block(props: { label: string; expanded?: boolean; onClick?: () => void; children: JSX.Element }) {
  return <Show when={props.onClick} fallback={<div class="usage-block">{props.children}</div>}>
    <Pressable label={props.label} class="usage-block" expanded={props.expanded} onClick={props.onClick}>{props.children}</Pressable>
  </Show>;
}

/** Одна квота: имя, сброс, процент и полоса, у денег и кредитов под ней сумма. С onOpen нажимается. */
export function Quota(props: { bar: UsageBar; onOpen?: () => void }) {
  watchClock();
  const reset = () => props.bar.idle ? tr().usage.notStarted : props.bar.reset ? countdown(props.bar.reset) : "";
  const warning = () => barFraction(props.bar) >= WARN_AT;
  return <Block label={barLabel(props.bar)} onClick={props.onOpen}>
    <div class="usage-head">
      <Label class="usage-name" text={barLabel(props.bar)} />
      <Show when={reset()}><span class="usage-hint ellipsis">{tr().usage.reset(reset())}</span></Show>
      <span class="usage-value" classList={{ warning: warning() }}>{percent(barFraction(props.bar))}</span>
    </div>
    <Meter fraction={barFraction(props.bar)} warning={warning()} />
    <Show when={barAmount(props.bar)}>{amount => <div class="usage-foot"><span>{amount()}</span></div>}</Show>
  </Block>;
}

function Part(props: { name: string; tokens: number; limit?: number; color?: string }) {
  return <div class="usage-part">
    <i style={{ background: props.color }} />
    <span class="ellipsis">{props.name}</span>
    <span>{tokenCount(props.tokens)}</span>
    <span>{props.limit ? share(props.tokens / props.limit) : "—"}</span>
  </div>;
}

function Breakdown(props: { parts: ContextParts; context: Context; compactAt?: number }) {
  const text = () => tr().usage;
  const shares = () => usedShares(props.parts, props.context.used);
  const taken = () => shares().taken.reduce((sum, part) => sum + part.tokens, 0);
  const free = () => Math.max(0, props.context.limit - taken());
  const untilCompact = () => props.compactAt === undefined ? free() : Math.max(0, props.compactAt * props.context.limit - taken());
  const about = (tokens: number) => `${props.context.estimated ? "≈" : ""}${tokenCount(tokens)}`;
  return <div class="usage-parts">
    <div class="usage-hint">{text().taken(about(taken()))}</div>
    <For each={shares().taken}>{part => <Part name={part.name} tokens={part.tokens} color={part.color} limit={props.context.limit} />}</For>
    <div class="usage-hint">{text().free(about(free()))}</div>
    <Part name={props.compactAt === undefined ? text().untilLimit : text().untilCompactRow} tokens={untilCompact()} limit={props.context.limit} />
    <Show when={props.compactAt !== undefined}><Part name={text().reserve} tokens={free() - untilCompact()} limit={props.context.limit} /></Show>
    <Show when={shares().deferred}>
      <div class="usage-hint">{text().outside}</div>
      <Part name={text().deferred} tokens={shares().deferred} />
    </Show>
  </div>;
}

function ContextWindow(props: { context: Context; loadParts?: () => Promise<ContextParts> }) {
  const [wanted, setWanted] = createSignal(false);
  const [parts] = createResource(() => wanted() && props.loadParts && { load: props.loadParts, used: props.context.used }, ({ load }) => load());
  // Раскрывается, когда доли уже есть: блок не показывает пустоту
  const open = () => wanted() && !!parts.latest;
  const filled = () => Math.min(1, props.context.used / props.context.limit);
  const compactAt = () => preferences.compaction.auto ? preferences.compaction.threshold / 100 : undefined;
  const colored = (): MeterPart[] | undefined => open() ? usedShares(parts.latest!, props.context.used).taken.map(part => ({ weight: part.tokens, color: part.color! })) : undefined;
  return <>
    <Block label={tr().usage.contextWindow} expanded={open()} onClick={props.loadParts && (() => setWanted(!wanted()))}>
      <div class="usage-head">
        <Label class="usage-name" text={tr().usage.contextWindow} />
        <Show when={props.loadParts}><Chevron open={open()} /></Show>
        <span class="usage-value">{props.context.estimated ? "≈" : ""}{percent(filled())}</span>
      </div>
      <Meter fraction={filled()} marker={compactAt()} parts={colored()} />
      <div class="usage-foot">
        <span>{tokenCount(props.context.used)} / {tokenCount(props.context.limit)}</span>
        <Show when={compactAt() !== undefined}><span>{tr().usage.untilCompact(percent(Math.max(0, compactAt()! - filled())))}</span></Show>
      </div>
    </Block>
    <Collapse open={open()}><Show when={parts.latest}>{loaded => <Breakdown parts={loaded()} context={props.context} compactAt={compactAt()} />}</Show></Collapse>
  </>;
}

export function UsagePicker(props: { bars: UsageBar[]; context?: Context; onOpen?: () => void; loadParts?: () => Promise<ContextParts> }) {
  return <>
    <For each={props.bars}>{bar => <Quota bar={bar} onOpen={props.onOpen} />}</For>
    <Show when={props.context}>{context => <>
      <Show when={props.bars.length}><Separator /></Show>
      <ContextWindow context={context()} loadParts={props.loadParts} />
    </>}</Show>
  </>;
}
