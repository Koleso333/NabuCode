import type { JSX } from "solid-js";
import { tr } from "./i18n";
import { CardRow, Field, Select, Toggle, type SelectItem } from "./ui";

export type Text = { title: string; description?: string };

export function TextRow(props: { text: Text; children?: JSX.Element }) {
  return <CardRow title={props.text.title} description={props.text.description}>{props.children}</CardRow>;
}

export function ToggleRow(props: { text: Text; on: boolean; onChange: (on: boolean) => void }) {
  return <TextRow text={props.text}><Toggle label={props.text.title} on={props.on} onChange={props.onChange} /></TextRow>;
}

/** Выбор из известных значений, подписи даёт name. */
export function Choice<T extends string>(props: {
  options: T[]; value: T; label: string; name?: (value: T) => string; icon?: (value: T) => string;
  onChange: (value: T) => void; onPreview?: (value: T) => void; onPreviewEnd?: () => void;
}) {
  const items = (): SelectItem[] => props.options.map(value => ({ value, label: props.name?.(value) ?? value, icon: props.icon?.(value) }));
  return <Select label={props.label} value={props.value} items={items()} onPick={value => props.onChange(value as T)}
    onPreview={value => props.onPreview?.(value as T)} onPreviewEnd={props.onPreviewEnd} />;
}

export function FilterField(props: { value: string; placeholder: string; onInput: (value: string) => void }) {
  return <Field icon="grid/search" value={props.value} placeholder={props.placeholder} clearLabel={tr().common.clear} onInput={props.onInput} />;
}
