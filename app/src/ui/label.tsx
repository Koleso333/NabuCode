import { createEffect, onCleanup } from "solid-js";

/** Подпись в одну строку. Ширина текста дробная, поэтому округляется вверх: всё правее стоит на целых пикселях. */
export function Label(props: { text: string; class?: string }) {
  let label!: HTMLSpanElement;
  const fit = () => {
    label.style.width = "";
    const width = parseFloat(getComputedStyle(label).width);
    if (width) label.style.width = `${Math.ceil(width)}px`;
  };
  createEffect(() => { void props.text; fit(); });
  document.fonts.addEventListener("loadingdone", fit);
  onCleanup(() => document.fonts.removeEventListener("loadingdone", fit));
  return <span ref={label} class={`ellipsis ${props.class ?? ""}`}>{props.text}</span>;
}

/** Блок в несколько строк с подложкой: ширина по тексту, но целая. Пересчитывается вместе с местом вокруг. */
export function wholeWidth(block: HTMLElement) {
  const fit = () => {
    block.style.width = "";
    const width = parseFloat(getComputedStyle(block).width);
    if (width) block.style.width = `${Math.ceil(width)}px`;
  };
  const observer = new ResizeObserver(fit);
  const content = new MutationObserver(fit);
  content.observe(block, { childList: true, characterData: true, subtree: true });
  queueMicrotask(() => { if (block.parentElement) observer.observe(block.parentElement); });
  document.fonts.addEventListener("loadingdone", fit);
  onCleanup(() => { observer.disconnect(); content.disconnect(); document.fonts.removeEventListener("loadingdone", fit); });
}
