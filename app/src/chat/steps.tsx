import { createEffect, createMemo, createSignal, For, Match, onCleanup, onMount, Show, Switch, type JSX } from "solid-js";
import { Arrive, Chevron, FlapFold, Icon, Pressable, staggered, Stretch, Swap } from "../ui";
import { tr } from "../i18n";
import { preferences } from "../preferences";
import { CANCELLED } from "./engine";
import { DiffCounts } from "./diff";
import { FailureDialog, failureTitle } from "./failure";
import { isRunning, type FailurePart, type Message, type MessageFailure, type Part, type RetryPart, type TextPart, type ToolPart } from "./model";
import { hasBody, isOpen, toggleOpen, ToolBody } from "./parts";
import { changedFiles, diffTotal, failed, stepsPhrase, toolIcon, toolLabel, toolVerb } from "./tools";
import { Words } from "./words";

export type Item = { part: Part; message: Message };
export const sameKeys = (a: string[], b: string[]) => a.length === b.length && a.every((key, index) => key === b[index]);

// Статус за это время уходит ниже, и новая строка раскрывается на пустом месте
const ROW_DELAY = 70;
/** Перспектива створки у блока в одну строку. */
export const ROW_DEPTH = 420;

type LineProps = {
  icon: string; title: string; running?: boolean; tone?: "error" | "retry"; redness?: number;
  about?: string; mono?: boolean; note?: string; /** late — появилось уже после самой строки */ extra?: (late: boolean) => JSX.Element;
  /** Что под строкой, если есть что показать */
  id: string; expandable?: boolean; unfolded?: boolean; onClick?: () => void; children?: JSX.Element;
};

function StepLine(props: LineProps & { still: boolean }) {
  const key = () => `row:${props.id}`;
  const open = () => !!props.expandable && isOpen(key(), props.unfolded);
  // Что пришло вместе со строкой, показывается с ней, остальное раскрывается само
  let late = false;
  onMount(() => { late = true; });
  return <>
    <Arrive side="left" still={props.still} delay={ROW_DELAY} depth={ROW_DEPTH}>
      <Pressable class={`step-row ${props.tone ?? ""}`} style={{ "--redness": `${props.redness ?? 0}%` }} expanded={props.expandable ? open() : undefined}
        disabled={!props.expandable && !props.onClick} onClick={() => props.onClick ? props.onClick() : toggleOpen(key(), props.unfolded)}>
        <Icon name={props.icon} />
        <Swap class="step-title" text={props.title} shimmer={props.running} />
        <Show when={props.about}>{about => <Swap appear={late} class={`step-about ${props.mono ? "mono" : ""}`} text={about()} />}</Show>
        <Show when={props.note}>{note => <Swap appear={late} class="step-note" text={note()} />}</Show>
        {props.extra?.(late)}
        <Show when={!props.onClick}><span class="step-chevron" classList={{ hidden: !props.expandable }}><Chevron open={open()} /></span></Show>
      </Pressable>
    </Arrive>
    <Show when={props.expandable}><FlapFold open={open()} appear={late || !props.still}><div class="step-body">{props.children}</div></FlapFold></Show>
  </>;
}

function ToolLine(props: { part: ToolPart; still: boolean }) {
  const label = createMemo(() => toolLabel(props.part));
  const stopped = () => props.part.state.error === CANCELLED;
  const note = () => stopped() ? tr().chat.stopped : label().args?.join(" · ");
  const diff = createMemo(() => props.part.state.status === "error" ? undefined : diffTotal(changedFiles(props.part)));
  const unfolded = () => props.part.tool === "edit" || props.part.tool === "write" ? preferences.chat.expandEdits
    : props.part.tool === "bash" || props.part.tool === "powershell" ? preferences.chat.expandCommands : false;
  const counted = () => !!diff() && diff()!.additions + diff()!.deletions > 0;
  return <StepLine id={props.part.id} still={props.still} icon={toolIcon(props.part.tool)} title={toolVerb(props.part)} running={isRunning(props.part)}
    tone={failed(props.part) ? "error" : undefined} about={label().about} mono={label().mono} note={note()} expandable={hasBody(props.part)} unfolded={unfolded()}
    extra={late => <Show when={counted()}><Stretch appear={late}><DiffCounts additions={diff()!.additions} deletions={diff()!.deletions} /></Stretch></Show>}>
    <ToolBody part={props.part} />
  </StepLine>;
}

/** Секунды до следующей попытки, пока её ждём. */
function secondsLeft(until: () => number | undefined) {
  const [now, setNow] = createSignal(Date.now());
  createEffect(() => {
    if (!until()) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 250);
    onCleanup(() => clearInterval(timer));
  });
  return () => until() ? Math.max(0, Math.ceil((until()! - now()) / 1000)) : 0;
}

function RetryLine(props: { part: RetryPart; message: Message; live: boolean; still: boolean }) {
  const live = () => props.live && !props.message.completed;
  const left = secondsLeft(() => live() ? props.part.next : undefined);
  const text = () => !live() && props.message.error?.kind !== "failed" ? tr().chat.retry.done(props.part.attempt) : tr().chat.retry.attempt(props.part.attempt, props.part.max);
  // Без предела попыток строка краснеет с десятой
  const redness = () => props.part.max ? 0 : Math.min(Math.max((props.part.attempt - 10) / 20, 0), 1) * 92;
  return <StepLine id={props.part.id} still={props.still} icon="grid/reload" tone="retry" redness={redness()} title={text()} running={live()} expandable={!!props.part.error}
    extra={late => <Show when={left()}><Stretch appear={late} class="chat-count">{tr().chat.retry.seconds(left())}</Stretch></Show>}>
    <div class="tool-output"><div class="retry-reason">{props.part.error}</div></div>
  </StepLine>;
}

function ThoughtLine(props: { part: TextPart; live: boolean; still: boolean }) {
  return <StepLine id={props.part.id} still={props.still} icon="grid/chat" title={tr().chat.steps.reasoning} running={props.live} expandable={!!props.part.text.trim()}>
    <Words class="step-thought" text={props.part.text.trim()} live={props.live} />
  </StepLine>;
}

function FailureLine(props: { message: Message; failure: MessageFailure; still: boolean }) {
  const [open, setOpen] = createSignal(false);
  return <>
    <StepLine id={props.message.id} still={props.still} icon="grid/alert" tone="error" title={failureTitle(props.failure)} onClick={() => setOpen(true)} />
    <FailureDialog message={props.message} failure={props.failure} open={open()} onClose={() => setOpen(false)} />
  </>;
}

/** waiting — ствол до строки ещё не дорос, last — дорос до неё, passed — ушёл дальше. */
type Branch = "waiting" | "last" | "passed";

function StepRow(props: { item: Item; live: boolean; still: boolean; next: boolean; branch: Branch; onGrown: () => void }) {
  const part = <T extends Part>(type: T["type"]) => props.item.part.type === type ? props.item.part as T : undefined;
  return <div class="step" classList={{ still: props.still }}>
    <span class="step-rail">
      <Show when={props.branch !== "waiting"}><i class="step-elbow" /></Show>
      <Show when={props.next && props.branch !== "waiting"}><i class="step-trunk" classList={{ growing: props.branch === "last" }} onAnimationEnd={() => props.onGrown()} /></Show>
    </span>
    <Switch>
      <Match when={part<ToolPart>("tool")}>{tool => <ToolLine part={tool()} still={props.still} />}</Match>
      <Match when={part<RetryPart>("retry")}>{retry => <RetryLine part={retry()} message={props.item.message} live={props.live} still={props.still} />}</Match>
      <Match when={part<TextPart>("reasoning")}>{thought => <ThoughtLine part={thought()} live={props.live} still={props.still} />}</Match>
      <Match when={part<FailurePart>("failure") && props.item.message.error}>{failure => <FailureLine message={props.item.message} failure={failure()} still={props.still} />}</Match>
    </Switch>
  </div>;
}

// Ветки рисуются цепочкой: отвод и следующий ствол ждут, пока ствол дорастёт до строки
function createBranches(ids: () => string[], ready: boolean, hidden: () => boolean) {
  const [reached, setReached] = createSignal(ready ? ids().length : 1);
  const seen = new Set(ready ? ids() : []);
  // Строки, пришедшие в свёрнутую группу, при раскрытии уже на месте
  createEffect(() => {
    if (!hidden()) return;
    ids().forEach(id => seen.add(id));
    setReached(Math.max(1, ids().length));
  });
  return {
    wasShown: (id: string) => { const old = seen.has(id); seen.add(id); return old; },
    at: (index: number): Branch => index >= reached() ? "waiting" : index === reached() - 1 ? "last" : "passed",
    grownPast: (index: number) => setReached(index + 2),
  };
}

/** Всё, что модель делала между двумя текстами: строка с итогом и под ней дерево шагов. Пока идёт работа, группа раскрыта. */
export function StepsGroup(props: { id: string; items: Item[]; over: boolean; still: boolean }) {
  const byId = createMemo(() => new Map(props.items.map(item => [item.part.id, item])));
  const shown = staggered(createMemo(() => props.items.map(item => item.part.id), [], { equals: sameKeys }), props.still);
  const parts = createMemo(() => shown().flatMap(id => byId().get(id)?.part ?? []));
  const tools = () => parts().filter((part): part is ToolPart => part.type === "tool");
  const retries = () => parts().reduce((sum, part) => sum + (part.type === "retry" ? part.attempt : 0), 0);
  const errors = createMemo(() => {
    const count = tools().filter(failed).length + parts().filter(part => part.type === "failure").length;
    return count ? tr().chat.steps.error(count) : "";
  });
  const phrase = createMemo(() => stepsPhrase(tools(), retries()));

  // Одни рассуждения — без дерева: строка сразу раскрывает их текст
  const onlyThoughts = createMemo(() => parts().every(part => part.type === "reasoning"));
  const thoughtKey = () => `row:${props.items[0]?.part.id}`;
  const open = () => onlyThoughts() ? isOpen(thoughtKey()) : isOpen(props.id, !props.over);
  const toggle = () => onlyThoughts() ? toggleOpen(thoughtKey()) : toggleOpen(props.id, !props.over);
  const branches = createBranches(shown, props.still, () => !open() || onlyThoughts());
  const isLast = (index: number) => index === shown().length - 1;

  return <div class="steps">
    <Arrive side="left" still={props.still} delay={ROW_DELAY} depth={ROW_DEPTH}>
      <Pressable class="steps-head" expanded={open()} onClick={toggle}>
        <Chevron open={open()} />
        <Swap class={!phrase() && errors() ? "steps-errors" : ""} text={onlyThoughts() ? tr().chat.steps.reasoning : phrase() || errors()} shimmer={!props.over} />
        <Show when={phrase() && errors()}><Swap appear={!props.still} class="steps-errors after" text={`· ${errors()}`} /></Show>
      </Pressable>
    </Arrive>
    <FlapFold open={open()}>
      <Show when={onlyThoughts()} fallback={<div class="steps-list"><For each={shown()}>{(id, index) => {
        const still = branches.wasShown(id);
        return <Show when={byId().get(id)}>{item => <StepRow item={item()} live={!props.over && isLast(index())} still={still} next={!isLast(index())}
          branch={branches.at(index())} onGrown={() => branches.grownPast(index())} />}</Show>;
      }}</For></div>}>
        <div class="step-body thoughts"><For each={shown()}>{id =>
          <Words class="step-thought" text={(byId().get(id)?.part as TextPart | undefined)?.text.trim() ?? ""} live={!props.over} />}</For></div>
      </Show>
    </FlapFold>
  </div>;
}
