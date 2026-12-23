import { createMemo, createRenderEffect, createSignal, For } from "solid-js";
import { Marked, type Token } from "marked";
import { escapeHtml } from "./languages";
import { highlight, languageOf } from "./highlight";
import { copyText } from "./copy";
import { attachHover } from "../ui/hover";
import { iconMarkup } from "../ui/icon";

const copyIcons = ["copy", "check"].map(name => `<span class="icon ${name}">${iconMarkup(`grid/${name}`)}</span>`).join("");

// Код приходит разметкой: подсветка вешается, когда указатель впервые заходит на кнопку
const lit = new WeakSet<Element>();
function lightCopy(event: PointerEvent) {
  const button = (event.target as HTMLElement).closest<HTMLElement>(".md-copy");
  if (!button || lit.has(button)) return;
  lit.add(button);
  attachHover(button);
  button.dispatchEvent(new PointerEvent("pointerenter"));
}

// Set while the unfinished block renders: it changes on every chunk, so it skips highlighting
let plainCode = false;
// Код блока ещё разбирается: такую разметку запоминать рано
let unpainted = false;

function codeHtml(code: string, lang: string | undefined) {
  const painted = !plainCode && lang ? highlight(code, lang) : undefined;
  if (lang && !painted) unpainted = true;
  return painted ?? `<pre><code>${escapeHtml(code)}</code></pre>`;
}

const marked = new Marked({
  gfm: true,
  renderer: {
    // Model output is shown as text, never as markup
    html: token => escapeHtml(token.text),
    code: token => `<div class="md-code"><button type="button" class="pressable icon-only size-small md-copy" aria-label="copy">${copyIcons}</button>${codeHtml(token.text, languageOf(token.lang))}</div>`,
    link(token) {
      return `<a href="${escapeHtml(token.href)}" title="${escapeHtml(token.title ?? token.href)}">${this.parser.parseInline(token.tokens)}</a>`;
    },
  },
});

type Block = { tokens: Token[] };

const cache = new Map<string, string>();
const cacheLimit = 600;

function remember(key: string, html: string) {
  cache.delete(key);
  cache.set(key, html);
  if (cache.size > cacheLimit) cache.delete(cache.keys().next().value!);
  return html;
}

function renderBlock(block: Block) {
  const key = JSON.stringify(block.tokens);
  const cached = cache.get(key);
  if (cached !== undefined) return remember(key, cached);
  unpainted = false;
  const html = marked.parser(block.tokens);
  return unpainted ? html : remember(key, html);
}

// Index of the first token that may still change when more text arrives
function liveFrom(tokens: Token[]) {
  let last = tokens.length - 1;
  while (last >= 0 && tokens[last].type === "space") last--;
  if (last <= 0) return 0;
  let previous = last - 1;
  while (previous >= 0 && tokens[previous].type === "space") previous--;
  // Two lists in a row may still merge into one
  if (previous >= 0 && tokens[previous].type === "list" && tokens[last].type === "list") return previous;
  return last;
}

// Finished blocks render once; each new chunk only re-renders the unfinished last block
export function Markdown(props: { text: string; live?: boolean; class?: string }) {
  const [blocks, setBlocks] = createSignal<Block[]>([], { equals: false });
  const [tail, setTail] = createSignal("");
  let frozen: Block[] = [];
  let offset = 0;
  let previous = "";

  createRenderEffect(() => {
    const text = props.text.replace(/\r\n?/g, "\n");
    const live = !!props.live;
    if (!live || !text.startsWith(previous)) {
      frozen = [];
      setBlocks([]);
      offset = 0;
    }
    previous = text;
    const tokens = marked.lexer(text.slice(offset));
    const cut = live ? liveFrom(tokens) : tokens.length;
    if (cut > 0) {
      const done = tokens.slice(0, cut);
      offset += done.reduce((sum, token) => sum + token.raw.length, 0);
      for (const token of done) {
        if (token.type !== "space") frozen.push({ tokens: [token] });
      }
      setBlocks([...frozen]);
    }
    plainCode = true;
    setTail(cut < tokens.length ? marked.parser(tokens.slice(cut)) : "");
    plainCode = false;
  });

  function copyCode(event: MouseEvent) {
    const button = (event.target as HTMLElement).closest(".md-copy");
    const code = button?.parentElement?.querySelector("pre");
    if (!button || !code) {
      if ((event.target as HTMLElement).closest("a")) event.preventDefault();
      return;
    }
    void copyText(code.textContent ?? "").then(copied => {
      if (!copied) return;
      button.classList.add("copied");
      setTimeout(() => button.classList.remove("copied"), 2000);
    });
  }

  return <div class={`markdown ${props.class ?? ""}`} onClick={copyCode} onPointerOver={lightCopy}>
    <For each={blocks()}>{block => {
      const html = createMemo(() => renderBlock(block));
      return <div class="md-block" innerHTML={html()} />;
    }}</For>
    <div class="md-block" innerHTML={tail()} />
  </div>;
}
