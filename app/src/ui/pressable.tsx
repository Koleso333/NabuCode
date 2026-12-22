import { onCleanup, onMount, type JSX } from "solid-js";
import { attachHover } from "./hover";
import { wholeWidth } from "./label";
import "./pressable.css";

export type PressableProps = {
  label: string;
  onClick?: (event: MouseEvent & { currentTarget: HTMLButtonElement }) => void;
  selected?: boolean;
  disabled?: boolean;
  title?: string;
  role?: "menuitem" | "switch" | "option" | "tab";
  checked?: boolean;
  expanded?: boolean;
  onMenu?: (event: MouseEvent) => void;
  /** Указатель встал на кнопку: предпросмотр темы или шрифта */
  onHover?: () => void;
  /** Не сбрасывает выделение текста: кнопки «скопировать» */
  keepSelection?: boolean;
  /** Имя панели, которую открывает кнопка: по нему попап находит её заново */
  panel?: string;
  style?: JSX.CSSProperties;
};

/** Основа всего нажимаемого: одна подсветка, одно нажатие. Экраны берут готовые Button, IconButton и Row. */
export function Pressable(props: Omit<PressableProps, "label"> & { label?: string; class: string; /** Ширина по тексту, но целая */ whole?: boolean; area?: () => HTMLElement; children: JSX.Element }) {
  let button!: HTMLButtonElement;
  onMount(() => { onCleanup(attachHover(button, props.area?.())); if (props.whole) wholeWidth(button); });
  return <button ref={button} type="button" class={`pressable ${props.class}`} classList={{ selected: props.selected }}
    role={props.role} aria-label={props.label} aria-checked={props.checked} aria-expanded={props.expanded} title={props.title}
    data-panel-trigger={props.panel} style={props.style} disabled={props.disabled} onMouseDown={event => { if (props.keepSelection) event.preventDefault(); }} onPointerEnter={() => props.onHover?.()} onClick={event => props.onClick?.(event)} onContextMenu={event => props.onMenu?.(event)}>{props.children}</button>;
}
