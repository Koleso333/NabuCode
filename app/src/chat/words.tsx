import { onCleanup, onMount } from "solid-js";
import { Markdown } from "./markdown";
import { paced } from "./pace";

const STEPS = 12;
const FADE_MS = 240;
const layers = Array.from({ length: STEPS }, () => new Highlight());
layers.forEach((layer, index) => CSS.highlights.set(`fresh-${index}`, layer));
const texts = new Set<() => boolean>();
let loop = 0;

function drawFresh() {
  for (const layer of layers) layer.clear();
  for (const text of texts) if (!text()) texts.delete(text);
  loop = texts.size ? requestAnimationFrame(drawFresh) : 0;
}

// Новые буквы проступают. Разметка не трогается: свежим отрезкам текста меняется только цвет, поэтому раскладки нет
function fadeFresh(block: HTMLElement) {
  let seen = block.textContent!.length;
  let fresh: { from: number; to: number; born: number }[] = [];
  const paint = () => {
    const now = performance.now();
    fresh = fresh.filter(piece => now - piece.born < FADE_MS);
    if (!fresh.length) return false;
    // С конца: свежее всегда в хвосте, старый текст не обходится
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    while (walker.lastChild());
    let end = seen;
    for (let node = walker.currentNode as Text | null; node && node.nodeType === 3 && end > fresh[0].from; node = walker.previousNode() as Text | null) {
      const start = end - node.length;
      for (const piece of fresh) {
        const from = Math.max(piece.from, start), to = Math.min(piece.to, end);
        if (from >= to) continue;
        const layer = layers[Math.min(STEPS - 1, Math.floor((now - piece.born) / FADE_MS * STEPS))];
        layer.add(new StaticRange({ startContainer: node, startOffset: from - start, endContainer: node, endOffset: to - start }));
      }
      end = start;
    }
    return true;
  };
  const observer = new MutationObserver(() => {
    const length = block.textContent!.length;
    if (length > seen) fresh.push({ from: seen, to: length, born: performance.now() });
    seen = length;
    texts.add(paint);
    // Сразу: иначе новое слово один кадр видно целиком
    cancelAnimationFrame(loop);
    drawFresh();
  });
  observer.observe(block, { childList: true, characterData: true, subtree: true });
  onCleanup(() => { observer.disconnect(); texts.delete(paint); });
}

/** Текст модели: идёт ровно, новые слова проступают. */
export function Words(props: { text: string; live: boolean; class?: string }) {
  let block!: HTMLDivElement;
  const text = paced(() => props.text, () => props.live);
  onMount(() => { if (props.live) fadeFresh(block); });
  return <div ref={block}><Markdown class={props.class} text={text()} live={props.live} /></div>;
}
