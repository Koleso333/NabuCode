import type { HighlighterCore } from "shiki/core";
import { escapeHtml, languages } from "./languages";

// Подсветка в своём потоке: загрузка грамматики и разбор кода не держат кадры
export type Request = { id: number; code: string; lang: string };
/** Разметка каждой строки; без неё код остаётся простым текстом. */
export type Reply = { id: number; lines?: string[] };

let core: Promise<HighlighterCore> | undefined;
const loaded = new Map<string, Promise<void>>();

async function createCore() {
  const [{ createHighlighterCore, createCssVariablesTheme }, { createJavaScriptRegexEngine }] = await Promise.all([import("shiki/core"), import("shiki/engine/javascript")]);
  return createHighlighterCore({
    themes: [createCssVariablesTheme({ name: "nabu", variablePrefix: "--shiki-" })],
    langs: [],
    engine: createJavaScriptRegexEngine(),
  });
}

async function withLanguage(lang: string) {
  const highlighter = await (core ??= createCore());
  if (!loaded.has(lang)) loaded.set(lang, languages[lang]().then(module => highlighter.loadLanguage(module as never)));
  await loaded.get(lang);
  return highlighter;
}

async function highlight({ id, code, lang }: Request): Promise<Reply> {
  try {
    const { tokens } = (await withLanguage(lang)).codeToTokens(code, { lang, theme: "nabu" });
    return { id, lines: tokens.map(line => line.map(token => `<span style="color:${token.color}">${escapeHtml(token.content)}</span>`).join("")) };
  } catch (error) {
    console.error(`Could not highlight ${lang}`, error);
    return { id };
  }
}

self.onmessage = async (event: MessageEvent<Request>) => self.postMessage(await highlight(event.data));
