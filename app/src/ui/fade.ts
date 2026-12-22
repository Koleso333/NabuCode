import { onCleanup } from "solid-js";

const FADE = 16;

/** Края прокрутки тают, пока за ними что-то есть. Вызывать в onMount, у элемента должен быть класс fade-edges. */
export function fadeEdges(scroller: HTMLElement, onChange?: () => void) {
  const sync = () => {
    onChange?.();
    scroller.style.setProperty("--fade-top", `${Math.min(FADE, scroller.scrollTop)}px`);
    scroller.style.setProperty("--fade-bottom", `${Math.max(0, Math.min(FADE, scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop))}px`);
  };
  sync();
  const sizes = new ResizeObserver(sync);
  sizes.observe(scroller);
  for (const child of scroller.children) sizes.observe(child);
  scroller.addEventListener("scroll", sync, { passive: true });
  onCleanup(() => { sizes.disconnect(); scroller.removeEventListener("scroll", sync); });
}
