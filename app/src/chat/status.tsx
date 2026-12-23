import { createEffect, createMemo, createSignal, on, onCleanup, Show, type Accessor } from "solid-js";
import { unwrap } from "solid-js/store";
import { Arrive, Stretch, Swap } from "../ui";
import { language, tr } from "../i18n";
import type { Message, Part } from "./model";
import { ROW_DEPTH } from "./steps";

// Строка приходит вслед за сообщением, а не вместе с ним
const DELAY = 260;
// Пока провайдер не прислал точное число
const CHARS_PER_TOKEN = 4;

/** Время хода словами. */
export const clock = (seconds: number) => seconds < 60 ? tr().chat.seconds(seconds) : tr().chat.minutes(Math.floor(seconds / 60), seconds % 60);

function written(part: Part) {
  if (part.type === "text" || part.type === "reasoning") return part.text.length;
  // Статус меняется, когда вызов дописан: до тех пор следить не за чем
  return part.type === "tool" && part.state.status ? JSON.stringify(unwrap(part.state.input)).length : 0;
}
const estimate = (message: Message) => Math.round(message.parts.reduce((sum, part) => sum + written(part), 0) / CHARS_PER_TOKEN);
const tokensOf = (message: Message) => message.completed && message.output || Math.max(message.output ?? 0, estimate(message));

function tokensText(count: number) {
  const shown = count < 1000 ? String(count) : new Intl.NumberFormat(language(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(count / 1000) + tr().usage.thousands;
  return tr().chat.tokens(shown, count);
}

function secondsSince(start: Accessor<number>) {
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 250);
  onCleanup(() => clearInterval(timer));
  return () => Math.max(0, Math.floor((now() - start()) / 1000));
}

function StatusLine(props: { stage: string; start: number; ended: boolean; assistants: Message[]; still: boolean; leaving: boolean; onLeft: () => void }) {
  const running = secondsSince(() => props.start);
  // Ответ готов или строка уходит — счёт стоит
  const seconds = createMemo<number>(last => props.leaving || props.ended ? last : running(), 0);
  // Оценка может оказаться больше точного числа: назад счёт не идёт
  const tokens = createMemo<number>(most => Math.max(most, props.assistants.reduce((sum, message) => sum + tokensOf(message), 0)), 0);
  return <Arrive side="left" still={props.still} leaving={props.leaving} onLeft={props.onLeft} depth={ROW_DEPTH} class="status">
    <span class="status-spinner" aria-hidden="true"><i /><i /><i /></span>
    <Swap class="status-stage" text={props.stage} shimmer />
    <Stretch class="chat-count">{clock(seconds())}</Stretch>
    <Show when={tokens()}><Stretch appear={!props.still} class="chat-count">{tokensText(tokens())}</Stretch></Show>
  </Arrive>;
}

/** Строка под ответом, пока он идёт: чем занята модель, сколько времени и токенов прошло. shown — видна ли строка, вместе с уходом. */
export function createStatus(wanted: Accessor<boolean>, already: boolean) {
  const [shown, setShown] = createSignal(already && wanted());
  let left = false;
  createEffect(on(wanted, now => {
    if (!now || shown()) return;
    const timer = setTimeout(() => setShown(true), DELAY);
    onCleanup(() => clearTimeout(timer));
  }, { defer: already }));
  const View = (props: { stage: string; start: number; ended: boolean; assistants: Message[] }) => <Show when={shown()}>
    <StatusLine {...props} still={already && !left} leaving={!wanted()} onLeft={() => { left = true; setShown(false); }} />
  </Show>;
  return { shown, View };
}
