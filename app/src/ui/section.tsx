import type { JSX } from "solid-js";
import { Collapse } from "./collapse";
import { Icon } from "./icon";
import { Label } from "./label";
import { Pressable } from "./pressable";
import "./section.css";

/** Раздел сайдбара: заголовок сворачивает его, справа своя кнопка. */
export function Section(props: { title: string; open: boolean; onToggle: () => void; action?: JSX.Element; children: JSX.Element }) {
  return <>
    <div class="section-bar">
      <Pressable label={props.title} class="section-title" expanded={props.open} onClick={props.onToggle}>
        <Label text={props.title} />
        <span class="chevron-turn" classList={{ closed: !props.open }}><Icon name="grid/chevron" size={12} /></span>
      </Pressable>
      {props.action}
    </div>
    <Collapse open={props.open}>{props.children}</Collapse>
  </>;
}
