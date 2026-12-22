import { createSignal, For, Index, onCleanup, onMount, Show } from "solid-js";
import { createStore } from "solid-js/store";
import { Button, Icon, Pressable } from "../ui";
import { tr } from "../i18n";
import { answerAsk, dismissAsk } from "./actions";
import { chats, type PendingAsk } from "./model";

function newAnswers(count: number) {
  return {
    step: createSignal(0),
    choices: createStore<string[][]>(Array.from({ length: count }, () => [])),
    text: createStore<string[]>(Array(count).fill("")),
  };
}

const answers = new Map<string, ReturnType<typeof newAnswers>>();

// Takes the composer's place while the model waits for answers
export function QuestionDock(props: { chatId: string; ask: PendingAsk; onHeight: (height: number) => void }) {
  const chat = props.chatId;
  const key = chat + "/" + (props.ask.requestId ?? props.ask.partId);
  const state = answers.get(key) ?? newAnswers(props.ask.questions.length);
  answers.set(key, state);
  const { step: [index, setIndex], choices: [picked, setPicked], text: [custom, setCustom] } = state;
  onCleanup(() => {
    const current = chats[chat]?.ask;
    if (chat + "/" + (current?.requestId ?? current?.partId) !== key) answers.delete(key);
  });
  const question = () => props.ask.questions[index()];
  const last = () => index() === props.ask.questions.length - 1;
  const answerOf = (at: number) => [...picked[at], ...(custom[at].trim() ? [custom[at].trim()] : [])];

  function pick(label: string) {
    const at = index();
    if (question().multiple) {
      setPicked(at, list => list.includes(label) ? list.filter(item => item !== label) : [...list, label]);
      return;
    }
    setPicked(at, [label]);
    setCustom(at, "");
  }

  function type(value: string) {
    const at = index();
    setCustom(at, value);
    if (!question().multiple && value.trim()) setPicked(at, []);
  }

  function next() {
    if (!answerOf(index()).length) return;
    if (!last()) return setIndex(index() + 1);
    const values = props.ask.questions.map((_, at) => answerOf(at));
    const empty = values.findIndex(value => !value.length);
    if (empty >= 0) return setIndex(empty);
    answerAsk(chat, values);
  }

  let dock!: HTMLDivElement;
  onMount(() => {
    const observer = new ResizeObserver(() => props.onHeight(dock.offsetHeight));
    observer.observe(dock);
    onCleanup(() => { observer.disconnect(); props.onHeight(0); });
  });

  return <div ref={dock} class="question-dock panel-frame" role="dialog" aria-label={tr().chat.tool.ask}>
    <div class="question-head">
      <span class="question-progress-text">{tr().chat.question.progress(index() + 1, props.ask.questions.length)}</span>
      <div class="question-progress">
        <Index each={props.ask.questions}>{(_, at) =>
          <Pressable class={`question-segment${at === index() ? " active" : ""}${answerOf(at).length ? " answered" : ""}`}
            label={`${tr().chat.tool.ask} ${at + 1}`} onClick={() => setIndex(at)}><i /></Pressable>}</Index>
      </div>
    </div>
    <div class="question-body"><div class="question-text">{question().question}</div>
    <div class="question-hint">{question().multiple ? tr().chat.question.multi : tr().chat.question.single}</div>
    <div class="question-options">
      <For each={question().options}>{option => {
        const chosen = () => picked[index()].includes(option.label);
        return <Pressable label={option.label} class={chosen() ? "question-option picked" : "question-option"} onClick={() => pick(option.label)}>
          <span class="question-box" classList={{ radio: !question().multiple, picked: chosen() }}><Show when={chosen() && question().multiple}><Icon name="grid/check" size={12} /></Show></span>
          <span class="question-option-main"><span class="question-label">{option.label}</span><span class="question-description">{option.description}</span></span>
        </Pressable>;
      }}</For>
      <input class="question-custom" placeholder={tr().chat.question.custom} value={custom[index()]} onInput={event => type(event.currentTarget.value)}
        onKeyDown={event => { if (event.key === "Enter" && !event.isComposing) next(); }} />
    </div>
    </div>
    <div class="question-footer">
      <Button look="plain" label={tr().chat.question.dismiss} onClick={() => dismissAsk(props.chatId)} />
      <div class="question-actions">
        <Show when={index() > 0}><Button look="plain" label={tr().chat.question.back} onClick={() => setIndex(index() - 1)} /></Show>
        <Button look="primary" label={last() ? tr().chat.question.submit : tr().chat.question.next} onClick={next} disabled={answerOf(index()).length === 0} />
      </div>
    </div>
  </div>;
}
