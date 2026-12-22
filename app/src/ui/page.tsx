import { onMount, Show, type JSX } from "solid-js";
import { IconButton } from "./button";
import { fadeEdges } from "./fade";
import { Icon } from "./icon";
import { Label } from "./label";
import "./page.css";

/** Страница настроек: заголовок, справа действие, ниже поиск и карточки. */
export function Page(props: { title: string; icon?: string; back?: { label: string; onClick: () => void }; action?: JSX.Element; search?: JSX.Element; children: JSX.Element }) {
  let page!: HTMLDivElement;
  onMount(() => fadeEdges(page));
  return <div class="page">
    <div class="page-head">
      <div class="page-title">
        <Show when={props.back}>{back => <IconButton icon="grid/back" label={back().label} onClick={() => back().onClick()} />}</Show>
        <Show when={props.icon}>{icon => <Icon name={icon()} size={20} />}</Show>
        <h2 class="ellipsis">{props.title}</h2>
        {props.action}
      </div>
      <Show when={props.search}><div class="page-search">{props.search}</div></Show>
    </div>
    <div ref={page} class="page-body fade-edges"><div>{props.children}</div></div>
  </div>;
}

/** Карточка со строками. tools — тихие кнопки справа от заголовка, note — пояснение под ней. */
export function Card(props: { title?: string; icon?: string; search?: JSX.Element; tools?: JSX.Element; note?: string; children: JSX.Element }) {
  return <section class="card-section">
    <Show when={props.title}><div class="card-head">
      <Show when={props.icon}>{icon => <Icon name={icon()} size={20} />}</Show>
      <h3>{props.title}</h3>
      <div class="card-search">{props.search}</div>
      <div class="card-tools">{props.tools}</div>
    </div></Show>
    <div class="card">{props.children}</div>
    <Show when={props.note}><div class="card-note">{props.note}</div></Show>
  </section>;
}

export type CardRowProps = {
  title?: string;
  description?: string;
  icon?: JSX.Element;
  /** Метки и кнопки сразу за названием */
  marks?: JSX.Element;
  /** Погашена: провайдер или скилл выключен */
  off?: boolean;
  failed?: boolean;
  /** Обычный вес у названия: списки моделей и сочетаний */
  light?: boolean;
  /** Поля справа растягиваются */
  wide?: boolean;
  code?: "title" | "description";
  more?: JSX.Element;
  onMenu?: (event: MouseEvent) => void;
  children?: JSX.Element;
};

export function CardRow(props: CardRowProps) {
  const look = () => ["card-row", props.off && "off", props.failed && "failed", props.light && "light", props.wide && "wide", props.code && `code-${props.code}`].filter(Boolean).join(" ");
  return <div class={look()} onContextMenu={event => props.onMenu?.(event)}>
    <Show when={props.icon}><div class="card-row-icon">{props.icon}</div></Show>
    <Show when={props.title || props.marks || props.description}><div class="card-row-text">
      <div class="card-row-name"><Show when={props.title}>{title => <Show when={props.marks} fallback={<span class="card-row-title">{title()}</span>}><Label class="card-row-title" text={title()} /></Show>}</Show>{props.marks}</div>
      <Show when={props.description}><span class="card-row-description">{props.description}</span></Show>
      {props.more}
    </div></Show>
    <Show when={props.children}><div class="card-row-control">{props.children}</div></Show>
  </div>;
}

/** Строка без настройки: пусто, загрузка, результат проверки. */
export function CardNote(props: { text: string; icon?: string; tone?: "good" | "bad"; hint?: string }) {
  return <div class="card-row card-message" classList={{ centered: !props.icon, bad: props.tone === "bad", good: props.tone === "good" }}>
    <Show when={props.icon}>{icon => <Icon name={icon()} />}</Show>
    <span>{props.text}<Show when={props.hint}><span class="card-row-description">{props.hint}</span></Show></span>
  </div>;
}
