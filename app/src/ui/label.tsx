import { createEffect, onCleanup } from "solid-js";

/** Ширина строки целиком, вверх до целого, даже если сейчас она сжата местом. */
export function fullWidth(line: HTMLElement) {
  const { width, maxWidth, flex } = line.style;
  Object.assign(line.style, { width: "max-content", maxWidth: "none", flex: "none" });
  const full = Math.ceil(parseFloat(getComputedStyle(line).width) || 0);
  Object.assign(line.style, { width, maxWidth, flex });
  return full;
}

/** Держит ширину строки целой: пересчёт сразу, по вызову и когда догрузился шрифт. */
export function fitLine(line: () => HTMLElement) {
  const fit = () => {
    const width = fullWidth(line());
    line().style.width = width ? `${width}px` : "";
  };
  document.fonts.addEventListener("loadingdone", fit);
  onCleanup(() => document.fonts.removeEventListener("loadingdone", fit));
  return fit;
}

/** Подпись в одну строку. Ширина текста дробная, поэтому округляется вверх: всё правее стоит на целых пикселях. */
export function Label(props: { text: string; class?: string }) {
  let label!: HTMLSpanElement;
  const fit = fitLine(() => label);
  createEffect(() => { void props.text; fit(); });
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
