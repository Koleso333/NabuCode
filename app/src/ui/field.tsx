import { onMount, Show } from "solid-js";
import { IconButton } from "./button";
import { Icon } from "./icon";
import "./field.css";

/** Правка названия прямо в строке: Enter или щелчок мимо сохраняют, Escape оставляет прежнее. */
export function RowField(props: { value: string; label: string; indent?: boolean; onDone: (value?: string) => void }) {
  let input!: HTMLInputElement;
  let done = false;
  const finish = (value?: string) => { if (!done) { done = true; props.onDone(value); } };
  onMount(() => { input.focus({ preventScroll: true }); input.select(); });
  return <input ref={input} class="row-field" classList={{ indent: props.indent }} value={props.value} aria-label={props.label} spellcheck={false} autocomplete="off" onBlur={() => finish(input.value)}
    onKeyDown={event => {
      if (event.key !== "Enter" && event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      finish(event.key === "Enter" ? input.value : undefined);
    }} />;
}

export function Field(props: { value: string; placeholder: string; icon?: string; autofocus?: boolean; clearLabel?: string; onInput: (value: string) => void; onEnter?: () => void }) {
  let input!: HTMLInputElement;
  onMount(() => { if (props.autofocus) input.focus({ preventScroll: true }); });
  return <label class="field">
    <Show when={props.icon}>{icon => <Icon name={icon()} />}</Show>
    <input ref={input} value={props.value} placeholder={props.placeholder} aria-label={props.placeholder} spellcheck={false} autocomplete="off"
      onInput={event => props.onInput(event.currentTarget.value)} onKeyDown={event => { if (event.key === "Enter") props.onEnter?.(); }} />
    <Show when={props.clearLabel}>{label => <span class="field-clear" classList={{ shown: !!props.value }} inert={!props.value}>
      <IconButton size="small" icon="grid/close" label={label()} onClick={() => { props.onInput(""); input.focus(); }} /></span>}</Show>
  </label>;
}

export type TextBoxProps = {
  label: string; value: string; placeholder?: string; type?: "text" | "number" | "password"; focus?: boolean;
  /** Без ширины поле растягивается */
  width?: number;
  onInput?: (value: string) => void;
  /** По уходу из поля; значение, которое не приняли, возвращается к прежнему */
  onChange?: (value: string) => void;
  onEnter?: () => void;
  onLeave?: () => void;
};

/** Поле значения в строке настроек и в окне. */
export function TextBox(props: TextBoxProps) {
  let input!: HTMLInputElement;
  onMount(() => { if (props.focus) { input.focus({ preventScroll: true }); input.select(); } });
  return <input ref={input} class="text-box" type={props.type ?? "text"} value={props.value} placeholder={props.placeholder} aria-label={props.label} spellcheck={false}
    autocomplete={props.type === "password" ? "new-password" : "off"} style={props.width ? { flex: "none", width: `${props.width}px` } : undefined}
    onInput={event => props.onInput?.(event.currentTarget.value)} onBlur={() => props.onLeave?.()}
    onChange={event => { if (!props.onChange) return; props.onChange(event.currentTarget.value); event.currentTarget.value = props.value; }}
    onKeyDown={event => { if (event.key === "Enter") props.onEnter?.(); }} />;
}
