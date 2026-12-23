import { createEffect, createMemo, createSignal, on, onCleanup, onMount, type JSX } from "solid-js";
import { createFlap } from "./flap";

const STAGGER_MS = 100;

/** Блок сразу стоит на своём месте и раскрывается створкой от левого или правого края. delay — подождать, пока соседи освободят место. */
export function Arrive(props: { side: "left" | "right"; still?: boolean; delay?: number; depth?: number; leaving?: boolean; onLeft?: () => void; class?: string; ref?: (box: HTMLElement) => void; children: JSX.Element }) {
  let box!: HTMLDivElement;
  onMount(() => {
    const flap = createFlap(box, () => props.side, props.depth);
    let timer: ReturnType<typeof setTimeout> | undefined;
    if (!props.still && props.delay) {
      box.style.opacity = "0";
      timer = setTimeout(flap.open, props.delay);
    } else if (props.still) flap.stay(); else flap.open();
    createEffect(on(createMemo(() => props.leaving), leaving => leaving ? flap.close(() => props.onLeft?.()) : flap.open(), { defer: true }));
    onCleanup(() => { clearTimeout(timer); flap.stop(); });
  });
  return <div ref={element => { box = element; props.ref?.(element); }} class={props.class}>{props.children}</div>;
}

/** Пришедшие разом показываются по одному, с шагом 100 мс. ready — то, что есть сейчас, уже было показано. */
export function staggered<T>(items: () => T[], ready: boolean) {
  const [count, setCount] = createSignal(ready ? items().length : Math.min(1, items().length));
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = ready ? -Infinity : performance.now();
  const next = () => {
    timer = undefined;
    if (count() >= items().length) return;
    const wait = last + STAGGER_MS - performance.now();
    if (wait > 1) { timer = setTimeout(next, wait); return; }
    last = performance.now();
    setCount(count() + 1);
    next();
  };
  createEffect(on(() => items().length, () => { if (!timer) next(); }));
  onCleanup(() => clearTimeout(timer));
  return () => items().slice(0, count());
}
