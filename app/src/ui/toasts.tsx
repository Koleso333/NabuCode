import { createSignal, For, onCleanup, onMount } from "solid-js";
import { IconButton } from "./button";
import { Icon } from "./icon";
import { Shadow } from "./shadow";
import "./toasts.css";

const LIFE = 6000;
const LEAVE = 200;
const GAP = 8;

type Toast = { id: number; tone: "error" | "info"; text: string };
const [toasts, setToasts] = createSignal<Toast[]>([]);
let nextId = 1;

/** Уведомление справа сверху. Повтор того, что уже видно, второй раз не показывается. */
export function notify(tone: Toast["tone"], text: string) {
  if (!toasts().some(toast => toast.text === text)) setToasts(list => [...list, { id: nextId++, tone, text }]);
}

export function Toasts(props: { closeLabel: string }) {
  const slots = new Map<number, HTMLElement>();
  const arrange = () => {
    let top = 0;
    for (const { id } of toasts()) {
      const slot = slots.get(id);
      if (!slot) continue;
      slot.style.translate = `0 ${top}px`;
      top += slot.offsetHeight + GAP;
    }
  };
  const sizes = new ResizeObserver(arrange);
  onCleanup(() => sizes.disconnect());
  return <div class="toasts" aria-live="polite">
    <For each={toasts()}>{toast => <div class="toast-slot" ref={slot => {
      slots.set(toast.id, slot);
      sizes.observe(slot);
      onCleanup(() => { slots.delete(toast.id); sizes.unobserve(slot); queueMicrotask(arrange); });
    }}><ToastCard toast={toast} closeLabel={props.closeLabel} /></div>}</For>
  </div>;
}

function ToastCard(props: { toast: Toast; closeLabel: string }) {
  const [shown, setShown] = createSignal(false);
  let card!: HTMLDivElement;
  let timer = 0;
  const leave = () => {
    setShown(false);
    timer = window.setTimeout(() => setToasts(list => list.filter(item => item !== props.toast)), LEAVE);
  };
  // Под курсором уведомление не уходит
  const hold = () => clearTimeout(timer);
  const wait = () => { if (!shown()) return; hold(); timer = window.setTimeout(leave, LIFE); };
  onMount(() => {
    // Расчёт раскладки фиксирует начальное положение, иначе появления не видно
    card.getBoundingClientRect();
    setShown(true);
    wait();
  });
  onCleanup(hold);
  return <div ref={card} class={`toast ${props.toast.tone}`} classList={{ shown: shown() }} role={props.toast.tone === "error" ? "alert" : "status"} onPointerEnter={() => { if (shown()) hold(); }} onPointerLeave={wait}>
    <Shadow />
    <Icon name="grid/alert" />
    <span class="toast-text">{props.toast.text}</span>
    <IconButton icon="grid/close" label={props.closeLabel} onClick={() => { hold(); leave(); }} />
  </div>;
}
