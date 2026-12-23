import { createSignal, type Signal } from "solid-js";
import type { Reply, Request } from "./highlight.worker";
import { languages } from "./languages";

const aliases: Record<string, string> = {
  ts: "typescript", js: "javascript", jsx: "tsx", rs: "rust", sh: "shellscript", bash: "shellscript", shell: "shellscript",
  zsh: "shellscript", ps1: "powershell", ps: "powershell", pwsh: "powershell", py: "python", md: "markdown", yml: "yaml",
};

export const languageOf = (lang: string | undefined) => {
  const name = lang?.trim().split(/\s/)[0].toLowerCase() ?? "";
  const known = aliases[name] ?? name;
  return languages[known] ? known : undefined;
};

type Lines = string[] | undefined;
/** Сколько подсвеченных текстов помнить: тот же код не разбирается дважды. */
const KEEP = 500;
const results = new Map<string, Signal<Lines>>();
const waiting = new Map<number, Signal<Lines>>();
let worker: Worker | undefined;
let lastId = 0;

function startWorker() {
  const started = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
  started.onmessage = (event: MessageEvent<Reply>) => {
    waiting.get(event.data.id)?.[1](event.data.lines);
    waiting.delete(event.data.id);
  };
  return started;
}

function ask(code: string, lang: string) {
  const entry = createSignal<Lines>();
  waiting.set(++lastId, entry);
  (worker ??= startWorker()).postMessage({ id: lastId, code, lang } satisfies Request);
  return entry;
}

/** Разметка по строкам. Реактивно: пока код разбирается — undefined. */
export function highlightLines(code: string, lang: string) {
  const key = `${lang}\n${code}`;
  const entry = results.get(key) ?? ask(code, lang);
  results.delete(key);
  results.set(key, entry);
  if (results.size > KEEP) results.delete(results.keys().next().value!);
  return entry[0]();
}

export function highlight(code: string, lang: string) {
  const lines = highlightLines(code, lang);
  return lines && `<pre><code>${lines.join("\n")}</code></pre>`;
}
