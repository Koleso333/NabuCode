import { For, Show, type JSX } from "solid-js";
import { IconButton } from "./button";
import { Icon } from "./icon";
import { Label } from "./label";
import { Pressable, type PressableProps } from "./pressable";
import { Spinner } from "./spinner";
import "./row.css";

/** Тихая кнопка внутри строки, видна при наведении. */
export type RowAction = { icon: string; label: string; onClick: (button: HTMLElement) => void };

export type RowProps = PressableProps & {
  icon?: string;
  /** small — меню, row — попапы, side — сайдбар */
  size?: "small" | "row" | "side";
  /** Строка-значение: выбрана, справа галочка */
  picked?: boolean;
  /** Второстепенная строка вроде «Ещё»: тот же цвет, мельче кегль */
  minor?: boolean;
  danger?: boolean;
  /** Подпись встаёт под подпись строки с иконкой */
  indent?: boolean;
  /** Серое пояснение после подписи */
  hint?: string;
  /** Готовая картинка вместо иконки: значок программы */
  image?: string;
  /** Начертание подписи: списки шрифтов */
  font?: string;
  /** Крутилка: у строки с отступом слева, на месте иконки, у остальных сразу за подписью */
  busy?: boolean;
  tail?: JSX.Element;
  actions?: RowAction[];
};

function RowButton(props: RowProps & { area?: () => HTMLElement }) {
  const spins = () => props.busy !== undefined;
  const look = () => [`row size-${props.size ?? "row"}`, props.picked && "picked", props.minor && "minor", props.danger && "danger", props.indent && "indent"].filter(Boolean).join(" ");
  return <Pressable {...props} class={look()}>
    <Show when={props.icon}>{icon => <Icon name={icon()} />}</Show>
    <Show when={props.image}>{image => <img class="row-image" src={image()} alt="" draggable={false} />}</Show>
    <Show when={spins() && props.indent}><Spinner on={!!props.busy} /></Show>
    <Show when={spins() && !props.indent} fallback={<span class="row-label ellipsis" style={{ "font-family": props.font }}>{props.label}</span>}>
      <Label text={props.label} /><Spinner on={!!props.busy} /><span class="row-space" />
    </Show>
    <Show when={props.hint}><span class="row-hint ellipsis">{props.hint}</span></Show>
    {props.tail}
    <Show when={props.picked}><Icon name="grid/check" /></Show>
  </Pressable>;
}

export function Row(props: RowProps) {
  return <Show when={props.actions} fallback={<RowButton {...props} />}>{actions => {
    // Кнопка в кнопке недопустима: действия лежат поверх строки, а наведение у них общее
    let box!: HTMLDivElement;
    return <div ref={box} class="row-box" classList={{ tailed: props.tail !== undefined }} style={{ "--actions": actions().length }} onContextMenu={event => props.onMenu?.(event)}>
      <RowButton {...props} onMenu={undefined} area={() => box} />
      <div class="row-actions">
        <For each={actions()}>{action => <IconButton size="small" icon={action.icon} label={action.label} onClick={event => action.onClick(event.currentTarget)} />}</For>
      </div>
    </div>;
  }}</Show>;
}

/** Стрелка справа в строке: вниз, когда раскрыто. */
export function Chevron(props: { open: boolean }) {
  return <span class="chevron-turn" classList={{ closed: !props.open }}><Icon name="grid/chevron" /></span>;
}

export function Separator() {
  return <div class="separator" role="separator" />;
}
