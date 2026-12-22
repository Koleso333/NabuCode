import { createMemo } from "solid-js";
import { tr } from "./i18n";
import { Button, Dialog } from "./ui";

/** Вопрос перед необратимым. Тексты можно собирать из уже сброшенной цели: закрываясь, окно держит прежние. */
export function ConfirmDialog(props: { open: boolean; title: string; description: string; action: string; cancel?: string; danger?: boolean; onConfirm: () => void; onClose: () => void }) {
  const text = createMemo<{ title: string; description: string; action: string; danger: boolean }>(last =>
    props.open || !last ? { title: props.title, description: props.description, action: props.action, danger: !!props.danger } : last);
  return <Dialog open={props.open} title={text().title} onClose={props.onClose} actions={<>
    <Button look="plain" label={props.cancel ?? tr().common.cancel} onClick={props.onClose} />
    <Button look={text().danger ? "danger" : "primary"} label={text().action} onClick={() => { props.onConfirm(); props.onClose(); }} />
  </>}>{text().description}</Dialog>;
}
