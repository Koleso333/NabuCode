import { createEffect, createSignal, on, onCleanup, onMount, Show, untrack, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { createFlap, type FlapSide } from "./flap";
import { closeOnOutside } from "./layers";
import { Shadow } from "./shadow";
import "./popup.css";

// Зазор между кнопкой и попапом, поля окна
const GAP = 10;
const EDGE = 4;
// Снизу хватает и такого места: список прокручивается, а поле ввода остаётся видно
const ENOUGH = 240;

/** Место курсора. owner — кнопка, открывшая меню: щелчок по ней решает она сама. */
export type Point = { x: number; y: number; owner?: HTMLElement };
type PopupProps = {
  open: boolean;
  /** Кнопка: попап встаёт центр к центру, сверху или снизу. Точка: раскрывается от неё вправо вниз. */
  anchor: () => HTMLElement | Point | undefined;
  label: string;
  /** Без ширины попап по содержимому */
  width?: number;
  maxHeight?: number;
  role?: "menu" | "dialog";
  onClose: () => void;
  /** Указатель ушёл с попапа */
  onLeave?: () => void;
  children: JSX.Element;
};

/** Единственный способ показать слой у кнопки или у курсора. Содержимое живёт, пока доигрывает закрытие. */
export function Popup(props: PopupProps) {
  const [shown, setShown] = createSignal(false);
  createEffect(() => { if (props.open) setShown(true); });
  return <Show when={shown()}><Portal><Layer {...props} onClosed={() => setShown(false)} /></Portal></Show>;
}

function Layer(props: PopupProps & { onClosed: () => void }) {
  let layer!: HTMLDivElement;
  let side: FlapSide = "down";
  const anchor = untrack(props.anchor);
  const atElement = anchor instanceof HTMLElement;
  const owner = () => { const now = props.anchor(); return now instanceof HTMLElement ? now : now?.owner; };

  const atPoint = ({ x, y }: Point) => {
    layer.style.left = `${Math.round(Math.max(EDGE, Math.min(x, innerWidth - layer.offsetWidth - EDGE)))}px`;
    layer.style.top = `${Math.round(Math.max(EDGE, Math.min(y, innerHeight - layer.offsetHeight - EDGE)))}px`;
  };

  // Прижат к кнопке краем петли: меняется высота, а сам край стоит на месте
  const atButton = (box: DOMRect) => {
    const above = Math.floor(box.top) - GAP - EDGE, below = innerHeight - Math.ceil(box.bottom) - GAP - EDGE;
    const room = side === "up" ? above : below;
    layer.style.maxHeight = `${Math.max(0, Math.min(props.maxHeight ?? Infinity, room))}px`;
    const left = box.left + box.width / 2 - layer.offsetWidth / 2;
    layer.style.left = `${Math.round(Math.max(EDGE, Math.min(left, innerWidth - layer.offsetWidth - EDGE)))}px`;
    if (side === "up") layer.style.bottom = `${innerHeight - Math.floor(box.top) + GAP}px`;
    else layer.style.top = `${Math.ceil(box.bottom) + GAP}px`;
  };

  onMount(() => {
    if (!anchor) return;
    if (atElement) {
      const box = anchor.getBoundingClientRect();
      const below = innerHeight - box.bottom - GAP - EDGE;
      const wanted = Math.min(layer.offsetHeight, props.maxHeight ?? Infinity);
      side = below >= Math.min(wanted, ENOUGH) || below >= box.top ? "down" : "up";
    } else side = "corner";
    if (atElement) atButton(anchor.getBoundingClientRect());
    else atPoint(anchor);

    // Кнопка может сдвинуться вместе с полем ввода или сайдбаром: попап идёт за ней.
    // Закрываясь, стоит на месте: выбор мог поменять кнопке ширину или пересоздать её
    let last = "";
    let frame = 0;
    const follow = () => {
      frame = requestAnimationFrame(follow);
      const target = owner();
      if (!props.open || !target?.isConnected) return;
      const box = target.getBoundingClientRect();
      const now = [box.left, box.top, box.width, innerWidth, innerHeight, layer.offsetWidth].join();
      if (now !== last) { last = now; atButton(box); }
    };
    if (atElement) follow();

    const flap = createFlap(layer, () => side);
    createEffect(on(() => props.open, open => {
      if (open) return flap.open();
      if (layer.contains(document.activeElement)) owner()?.focus({ preventScroll: true });
      flap.close(props.onClosed);
    }));
    createEffect(on(props.anchor, next => {
      if (atElement || !next) return;
      atPoint(next as Point);
      flap.restart();
    }, { defer: true }));
    closeOnOutside(layer, owner, () => props.onClose(), atElement);
    onCleanup(() => { cancelAnimationFrame(frame); flap.stop(); });
  });

  return <div ref={layer} class="popup-layer" role={props.role ?? "dialog"} aria-label={props.label} style={{ width: props.width ? `${props.width}px` : undefined }}
    onPointerLeave={() => props.onLeave?.()} onContextMenu={event => event.preventDefault()}><Shadow /><div class="popup-box">{props.children}</div></div>;
}
