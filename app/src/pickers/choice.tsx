import { createMemo, createSignal, Show } from "solid-js";
import { tr } from "../i18n";
import { Field, IconButton, List, ListNote, Row, Separator } from "../ui";
import "./choice.css";

export type Choice = { key: string; label: string; icon: string; hint?: string; picked: boolean; onPick: () => void };

/** Поиск и список: проекты, ветки. last — особый выбор под чертой, поиск его не прячет. */
export function ChoicePicker(props: { choices: Choice[]; last?: Choice; search: string; error?: string; action?: { icon: string; label: string; onClick: () => void } }) {
  const [text, setText] = createSignal("");
  const found = createMemo(() => props.choices.filter(choice => `${choice.label} ${choice.hint ?? ""}`.toLowerCase().includes(text().trim().toLowerCase())));
  const items = (): { key: string; height: number; choice?: Choice }[] => found().length ? found().map(choice => ({ key: choice.key, height: 30, choice })) : [{ key: "empty", height: 30, choice: undefined }];
  const row = (choice: Choice) => <Row icon={choice.icon} label={choice.label} hint={choice.hint} picked={choice.picked} onClick={choice.onPick} />;
  return <>
    <div class="popup-head">
      <Field icon="grid/search" value={text()} placeholder={props.search} autofocus onInput={setText} onEnter={() => found()[0]?.onPick()} />
      <Show when={props.action}>{action => <IconButton size="field" icon={action().icon} label={action().label} onClick={() => action().onClick()} />}</Show>
    </div>
    <Show when={props.error}><div class="choice-error">{props.error}</div></Show>
    <List items={items()}>{item => <Show when={item().choice} fallback={<ListNote text={tr().common.nothingFound} />}>{choice => <>{row(choice())}</>}</Show>}</List>
    <Show when={props.last}>{choice => <><Separator />{row(choice())}</>}</Show>
  </>;
}
