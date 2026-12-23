import { createMemo, createSignal, For, onCleanup, Show, type Accessor } from "solid-js";
import { tr } from "../i18n";
import { escapeHtml } from "./languages";
import { highlightLines, languageOf } from "./highlight";

/** Rows drawn per step of a big diff; the steps go one per task, so the window keeps responding. */
const CHUNK = 300;
/** Text above this many characters per step is shown without colors: highlighting it would take seconds. */
const HIGHLIGHT_LIMIT = 100_000;
/** Characters shown of one line: laying out a megabyte-long line (minified JSON) freezes the window for seconds. */
const LINE_LIMIT = 2000;

type Row = { kind: "add" | "del" | "ctx" | "skip"; number: number | ""; text: string; html?: string; cut?: number };

function parsePatch(patch: string) {
  const rows: Row[] = [];
  let old = 0;
  let next = 0;
  let hunks = 0;
  let oldLeft = 0;
  let newLeft = 0;
  for (const line of patch.split("\n")) {
    const hunk = line.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/);
    if (hunk) {
      if (hunks++ > 0) rows.push({ kind: "skip", number: "", text: "⋯" });
      old = Number(hunk[1]);
      next = Number(hunk[3]);
      oldLeft = Number(hunk[2] ?? 1);
      newLeft = Number(hunk[4] ?? 1);
      continue;
    }
    if (line[0] === "+" && newLeft > 0) {
      rows.push({ kind: "add", number: next++, text: line.slice(1) });
      newLeft--;
    } else if (line[0] === "-" && oldLeft > 0) {
      rows.push({ kind: "del", number: old++, text: line.slice(1) });
      oldLeft--;
    } else if (line[0] === " " && oldLeft > 0 && newLeft > 0) {
      rows.push({ kind: "ctx", number: next++, text: line.slice(1) });
      old++;
      oldLeft--;
      newLeft--;
    }
  }
  return rows;
}

// Old and new sides are highlighted apart, so each one reads as valid code; both are asked for at once
function paint(rows: Row[], lang: string) {
  const sides = (["del", "add"] as const).map(side => {
    const lines = rows.filter(row => row.kind === side || row.kind === "ctx");
    return { side, lines, html: lines.length ? highlightLines(lines.map(row => row.text).join("\n"), lang) : [] };
  });
  if (sides.some(({ html }) => !html)) return;
  for (const { side, lines, html } of sides) lines.forEach((row, index) => { if (row.kind === side || side === "add") row.html = html![index]; });
}

function cutLongLines(rows: Row[]) {
  for (const row of rows) if (row.text.length > LINE_LIMIT) {
    row.cut = row.text.length - LINE_LIMIT;
    row.text = row.text.slice(0, LINE_LIMIT);
  }
  return rows;
}

function rowsHtml(rows: Row[], lang: string | undefined) {
  const size = rows.reduce((sum, row) => sum + row.text.length, 0);
  if (lang && size <= HIGHLIGHT_LIMIT) paint(rows, lang);
  const cut = (row: Row) => row.cut ? `<span class="diff-cut">${escapeHtml(tr().files.longLine(row.cut))}</span>` : "";
  return rows.map(row => `<div class="diff-row ${row.kind}"><span class="diff-num">${row.number}</span><span class="diff-code">${row.html ?? escapeHtml(row.text)}${cut(row)}</span></div>`).join("");
}

// Lines as the read tool returns them: "number<tab>text"; its notes for the model are dropped
function parseNumbered(text: string) {
  return text.split("\n").flatMap((line): Row[] => {
    const numbered = line.match(/^(\d+)\t(.*)$/);
    return numbered ? [{ kind: "ctx", number: Number(numbered[1]), text: numbered[2] }] : [];
  });
}

const chunksOf = (rows: Row[]) => Array.from({ length: Math.ceil(rows.length / CHUNK) }, (_, index) => rows.slice(index * CHUNK, (index + 1) * CHUNK));

// The first chunk is there at once, the rest follow one per task
function gradually<T>(items: T[]): Accessor<T[]> {
  const [count, setCount] = createSignal(1);
  const more = () => { if (count() < items.length) timer = setTimeout(() => { setCount(count() + 1); more(); }); };
  let timer: ReturnType<typeof setTimeout> | undefined;
  more();
  onCleanup(() => clearTimeout(timer));
  return () => items.slice(0, count());
}

/** Lines as plain text at once, with colors as soon as they are ready; one chunk is one DOM write. */
function Lines(props: { rows: Row[]; path: string }) {
  const lang = () => languageOf(props.path.split(".").at(-1));
  const chunks = createMemo(() => gradually(chunksOf(cutLongLines(props.rows))));
  return <div class="diff"><For each={chunks()()}>{rows => {
    const html = createMemo(() => rowsHtml(rows, lang()));
    return <div class="diff-part" innerHTML={html()} />;
  }}</For></div>;
}

/** A patch's lines; with `limit` only the first ones and a note how many there are. */
export function Diff(props: { patch: string; path: string; limit?: number }) {
  const rows = createMemo(() => {
    const all = parsePatch(props.patch);
    if (!props.limit || all.length <= props.limit) return all;
    return [...all.slice(0, props.limit), { kind: "skip", number: "", text: tr().files.shownLines(props.limit, all.length) } satisfies Row];
  });
  return <Lines rows={rows()} path={props.path} />;
}

export function CodeLines(props: { text: string; path: string }) {
  const rows = createMemo(() => parseNumbered(props.text));
  return <Lines rows={rows()} path={props.path} />;
}

export function DiffCounts(props: { additions: number; deletions: number }) {
  return <span class="diff-counts">
    <Show when={props.additions}><span class="diff-add">+{props.additions}</span></Show>
    <Show when={props.deletions}><span class="diff-del">−{props.deletions}</span></Show>
  </span>;
}
