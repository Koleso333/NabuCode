import { For, Show } from "solid-js";
import { Row, Separator, ToggleMark } from "../ui";

export const effortName = (level: string): string =>
  /^x[a-z]{3,}/.test(level) ? `X${effortName(level.slice(1))}` : level[0].toUpperCase() + level.slice(1);

/** Уровень закрывает попап, Fast переключается на месте. */
export function EffortPicker(props: { levels: string[]; value: string; fast?: boolean; onFast?: () => void; onPick: (level: string) => void }) {
  return <>
    <For each={props.levels}>{level => <Row label={effortName(level)} picked={level === props.value} onClick={() => props.onPick(level)} />}</For>
    <Show when={props.onFast}>
      <Show when={props.levels.length}><Separator /></Show>
      <Row label="Fast" role="switch" checked={props.fast} tail={<ToggleMark on={!!props.fast} />} onClick={props.onFast} />
    </Show>
  </>;
}
