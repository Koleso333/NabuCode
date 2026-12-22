import { createEffect, createSignal, on, Show } from "solid-js";
import { Field } from "./field";
import { Icon } from "./icon";
import { Label } from "./label";
import { List, ListNote } from "./list";
import { Popup } from "./popup";
import { Pressable } from "./pressable";
import { Row, Separator } from "./row";
import "./select.css";

const ROW = 30;
const MAX_HEIGHT = 320;

export type SelectItem = { value: string; label: string; icon?: string; image?: string; font?: string; hint?: string };
type SelectProps = {
  label: string;
  value: string;
  items: SelectItem[];
  /** Подпись кнопки, если выбранного нет в списке */
  shown?: SelectItem;
  /** Поле поиска над списком: искать должен тот, кто даёт items */
  search?: { text: string; placeholder: string; onInput: (text: string) => void };
  note?: string;
  width?: number;
  action?: { icon: string; label: string; onClick: () => void };
  onOpen?: () => void;
  onPick: (value: string) => void;
  onPreview?: (value: string) => void;
  onPreviewEnd?: () => void;
};

const pen = document.createElement("canvas").getContext("2d")!;

// Ширина по самой длинной подписи: целая и не меняется, пока список прокручивается
function widthOf(items: SelectItem[], button: number) {
  pen.font = `400 15px ${getComputedStyle(document.documentElement).fontFamily}`;
  const text = Math.max(0, ...items.map(item => pen.measureText(item.label).width + (item.icon || item.image ? 24 : 0)));
  return Math.min(360, Math.max(170, button, Math.ceil(text) + 56));
}

export function SelectButton(props: { label: string; text: string; icon?: string; image?: string; font?: string; open: boolean; onClick: () => void }) {
  return <Pressable label={props.label} class="select-button" expanded={props.open} selected={props.open} onClick={props.onClick}>
    <Show when={props.image} fallback={<Show when={props.icon}>{icon => <Icon name={icon()} />}</Show>}>{image => <img class="row-image" src={image()} alt="" draggable={false} />}</Show>
    <span class="select-text" style={{ "font-family": props.font }}><Label text={props.text} /></span>
    <Icon name="grid/chevron" size={12} />
  </Pressable>;
}

/** Кнопка со значением и список под ней. Один на все настройки. */
export function Select(props: SelectProps) {
  const [open, setOpen] = createSignal(false);
  const [width, setWidth] = createSignal(0);
  let box!: HTMLSpanElement;
  const chosen = () => props.shown ?? props.items.find(item => item.value === props.value);
  const toggle = () => {
    if (open()) return void setOpen(false);
    props.onOpen?.();
    setWidth(props.width ?? widthOf(props.items, box.offsetWidth));
    setOpen(true);
  };
  const pick = (value: string) => { props.onPick(value); setOpen(false); };
  createEffect(on(open, now => { if (!now) props.onPreviewEnd?.(); }, { defer: true }));
  const rows = () => props.items.map(item => ({ key: `${item.value} `, height: ROW, item }));
  const from = () => Math.max(0, (props.items.findIndex(item => item.value === props.value) - 4) * ROW);

  return <span ref={box} class="select">
    <SelectButton label={props.label} text={chosen()?.label ?? ""} icon={chosen()?.icon} image={chosen()?.image} font={chosen()?.font} open={open()} onClick={toggle} />
    <Popup open={open()} anchor={() => box} label={props.label} width={width()} maxHeight={MAX_HEIGHT} onClose={() => setOpen(false)} onLeave={props.onPreviewEnd}>
      <Show when={props.search}>{search => <div class="popup-head">
        <Field icon="grid/search" value={search().text} placeholder={search().placeholder} autofocus onInput={search().onInput} onEnter={() => { if (props.items.length === 1) pick(props.items[0].value); }} />
      </div>}</Show>
      <List items={rows()} scroll={from()}>{row =>
        <Row role="option" icon={row().item.icon} image={row().item.image} font={row().item.font} hint={row().item.hint} label={row().item.label} picked={row().item.value === props.value}
          onHover={() => props.onPreview?.(row().item.value)} onClick={() => pick(row().item.value)} />}</List>
      <Show when={props.note}>{note => <ListNote text={note()} />}</Show>
      <Show when={props.action}>{action => <><Separator /><Row icon={action().icon} label={action().label} onClick={() => { setOpen(false); action().onClick(); }} /></>}</Show>
    </Popup>
  </span>;
}
