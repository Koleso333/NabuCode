import { Show } from "solid-js";
import { Icon } from "./icon";
import { Label } from "./label";
import { Pressable, type PressableProps } from "./pressable";
import "./button.css";

export type Tone = "plain" | "strong" | "muted" | "good" | "warning" | "bad";
type Look = "plain" | "outline" | "primary" | "danger";

export function Button(props: PressableProps & { look?: Look; icon?: string }) {
  return <Pressable {...props} class={`button ${props.look ?? "outline"}`}>
    <Show when={props.icon}>{icon => <Icon name={icon()} />}</Show><Label text={props.label} />
  </Pressable>;
}

export function IconButton(props: PressableProps & { icon: string; size?: "small" | "row" | "side" | "field" | "bar"; active?: boolean }) {
  return <Pressable {...props} title={props.title ?? props.label} class={`icon-only size-${props.size ?? "row"}${props.active === undefined ? "" : props.active ? " switchable active" : " switchable"}`}><Icon name={props.icon} size={props.size === "bar" ? 20 : 16} /></Pressable>;
}

/** Нажимаемый текст без своих полей: почта, состояние с пояснением. Пластина выходит за буквы. */
export function TextButton(props: PressableProps & { tone?: Tone; dotted?: boolean }) {
  return <Pressable {...props} class={`text-button tone-${props.tone ?? "plain"}${props.dotted ? " dotted" : ""}`}><Label text={props.label} /></Pressable>;
}

/** Метка-плашка; с onClick нажимается. */
export function Tag(props: { text: string; color?: string; off?: boolean; title?: string; onClick?: () => void }) {
  const look = () => ({ class: `tag${props.color ? " colored" : ""}${props.off ? " off" : ""}`, style: props.color ? { "--tag-color": props.color } : undefined });
  return props.onClick ? <Pressable label={props.text} title={props.title} class={look().class} onClick={props.onClick}><Label text={props.text} /></Pressable>
    : <span class={look().class} style={look().style} title={props.title}><Label text={props.text} /></span>;
}
