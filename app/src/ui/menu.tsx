import { For } from "solid-js";
import { Popup, type Point } from "./popup";
import { Row, Separator } from "./row";

export type MenuEntry = { icon: string; label: string; danger?: boolean; run: () => void } | "separator";

/** Контекстное меню у точки. */
export function Menu(props: { at?: Point; label: string; entries: MenuEntry[]; onClose: () => void }) {
  // Закрываясь, меню доигрывает с прежними строками
  let last: MenuEntry[] = [];
  const entries = () => props.at ? last = props.entries : last;
  return <Popup open={!!props.at} anchor={() => props.at} role="menu" label={props.label} onClose={props.onClose}>
    <For each={entries()}>{entry => entry === "separator" ? <Separator />
      : <Row size="small" role="menuitem" icon={entry.icon} label={entry.label} danger={entry.danger} onClick={() => { props.onClose(); entry.run(); }} />}</For>
  </Popup>;
}
