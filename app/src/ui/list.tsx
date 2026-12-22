import { createMemo, createSignal, For, onMount, type Accessor, type JSX } from "solid-js";
import { createFolds, Fold } from "./fold";
import { fadeEdges } from "./fade";
import "./list.css";

export type ListItem = { key: string; height: number };
type Slot<T> = { item: T; top: number; size: number; leaving: boolean };

// Запас строк над и под видимой частью, в пикселях
const OVERSCAN = 240;

// Место и высота каждой строки целые, пока она складывается или раскрывается
function createSlots<T extends ListItem>(items: () => T[]) {
  const folds = createFolds(items);
  return createMemo(() => {
    const slots = new Map<string, Slot<T>>();
    let exact = 0;
    for (const { item, weight, target } of folds()) {
      const top = Math.round(exact);
      exact += item.height * weight;
      slots.set(item.key, { item, top, size: Math.round(exact) - top, leaving: target === 0 });
    }
    return { slots, height: Math.round(exact) };
  });
}

function SlotRows<T extends ListItem>(props: { keys: string[]; slots: Map<string, Slot<T>>; children: (item: Accessor<T>) => JSX.Element }) {
  return <For each={props.keys}>{key => {
    const slot = createMemo<Slot<T>>(last => props.slots.get(key) ?? last!, props.slots.get(key)!);
    return <Fold height={slot().item.height} size={slot().size} leaving={slot().leaving}>{props.children(() => slot().item)}</Fold>;
  }}</For>;
}

/** Короткий список без своей прокрутки: строки появляются и уходят той же складкой. */
export function FoldRows<T extends ListItem>(props: { items: T[]; children: (item: Accessor<T>) => JSX.Element }) {
  const layout = createSlots(() => props.items);
  return <SlotRows keys={[...layout().slots.keys()]} slots={layout().slots}>{props.children}</SlotRows>;
}

/** Прокрутка с тающими краями. */
export function Scroller(props: { children: JSX.Element }) {
  let scroller!: HTMLDivElement;
  onMount(() => fadeEdges(scroller));
  return <div ref={scroller} class="scroller fade-edges"><div>{props.children}</div></div>;
}

/** Прокручиваемый список: строки появляются и уходят складкой, рисуются только видимые.
    Место и высота каждой строки — целые пиксели в каждом кадре, поэтому соседи не дрожат друг относительно друга. */
export function List<T extends ListItem>(props: { items: T[]; scroll?: number; onScroll?: (top: number) => void; children: (item: Accessor<T>) => JSX.Element }) {
  let list!: HTMLDivElement;
  const [view, setView] = createSignal({ top: props.scroll ?? 0, height: 0 });
  const layout = createSlots(() => props.items);

  const visible = createMemo(() => {
    const { slots, height } = layout();
    const from = view().top - OVERSCAN, to = view().top + view().height + OVERSCAN;
    const shown = [...slots].filter(([, slot]) => slot.top + slot.size >= from && slot.top <= to);
    const first = shown[0]?.[1], last = shown.at(-1)?.[1];
    return { keys: shown.map(([key]) => key), before: first?.top ?? 0, after: last ? height - last.top - last.size : 0 };
  });

  const look = () => setView({ top: list.scrollTop, height: list.clientHeight });
  onMount(() => {
    look();
    list.scrollTop = props.scroll ?? 0;
    fadeEdges(list, look);
  });

  return <div ref={list} class="list fade-edges" onScroll={() => props.onScroll?.(list.scrollTop)}>
    <div style={{ padding: `${visible().before}px 0 ${visible().after}px` }}>
      <SlotRows keys={visible().keys} slots={layout().slots}>{props.children}</SlotRows>
    </div>
  </div>;
}

export function ListHead(props: { title: string }) {
  return <div class="list-head ellipsis">{props.title}</div>;
}

export function ListNote(props: { text: string }) {
  return <div class="list-note">{props.text}</div>;
}
