import { Pressable } from "./pressable";
import "./toggle.css";

/** Рисунок переключателя без нажатия: для строки, которая переключается целиком. */
export function ToggleMark(props: { on: boolean }) {
  return <span class="toggle-mark" classList={{ on: props.on }} />;
}

export function Toggle(props: { label: string; on: boolean; disabled?: boolean; onChange: (on: boolean) => void }) {
  return <Pressable label={props.label} role="switch" checked={props.on} disabled={props.disabled} class="toggle-button" onClick={() => props.onChange(!props.on)}>
    <ToggleMark on={props.on} />
  </Pressable>;
}
