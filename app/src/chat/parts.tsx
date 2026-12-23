import { createEffect, createMemo, createSignal, For, Match, Show, Switch, type JSX } from "solid-js";
import { createStore } from "solid-js/store";
import { Chevron, FlapFold, Icon, IconButton, Label, Pressable } from "../ui";
import { tr } from "../i18n";
import { copyText } from "./copy";
import { CodeLines, Diff, DiffCounts } from "./diff";
import { escapeHtml } from "./languages";
import { highlight } from "./highlight";
import { CANCELLED, DISMISSED } from "./engine";
import { isRunning, type FileChange, type ToolPart } from "./model";
import { changedFiles, fileName, folderOf } from "./tools";

// Open state outlives unmounts: switching chats and back keeps what was expanded
const [opened, setOpened] = createStore<Record<string, boolean>>({});
export const isOpen = (key: string, fallback = false) => opened[key] ?? fallback;
export const toggleOpen = (key: string, fallback = false) => setOpened(key, !isOpen(key, fallback));

/** Блок ленты под своей строкой: ответы на вопросы, изменения хода. */
export function FoldBlock(props: { id: string; title: string; about?: string; tone?: "error"; fixed?: boolean; unfolded?: boolean; mark?: JSX.Element; children: JSX.Element }) {
  const open = () => !props.fixed && isOpen(props.id, props.unfolded);
  return <div>
    <Pressable class={`steps-head ${props.tone ?? ""}`} expanded={props.fixed ? undefined : open()} disabled={props.fixed} onClick={() => toggleOpen(props.id, props.unfolded)}>
      <Show when={!props.fixed}><Chevron open={open()} /></Show>
      <Label class="step-title" text={props.title} />
      <Show when={props.about}>{about => <Label class="step-about" text={about()} />}</Show>
      {props.mark}
    </Pressable>
    <FlapFold open={open()}><div class="step-body">{props.children}</div></FlapFold>
  </div>;
}

export function CopyButton(props: { text: () => string; label: string; class?: string }) {
  const [copied, setCopied] = createSignal(false);
  const copy = async () => {
    if (!await copyText(props.text())) return;
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return <span class={`copy-button ${props.class ?? ""}`}><IconButton size="small" keepSelection icon={copied() ? "grid/check" : "grid/copy"} label={copied() ? tr().chat.copied : props.label} onClick={() => void copy()} /></span>;
}

export const agentName = (type: unknown) => typeof type === "string" && type ? `${tr().chat.tool.agent} ${type[0].toUpperCase()}${type.slice(1)}` : tr().chat.tool.agent;

const agentColors = ["var(--agent-build)", "var(--agent-plan)", "var(--agent-docs)", "var(--agent-ask)", "var(--syntax-type)", "var(--syntax-string)"];
export function agentColor(name: string) {
  let hash = 0;
  for (const char of name) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return agentColors[hash % agentColors.length];
}

const stripAnsi = (text: string) => text.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "").replace(/\r\n?/g, "\n");

export function Output(props: { text: string }) {
  return <div class="tool-output">
    <div class="tool-scroll"><pre><code>{props.text}</code></pre></div>
  </div>;
}

export function FilePanel(props: { file: FileChange; id: string; defaultOpen?: boolean }) {
  const fallback = () => props.defaultOpen ?? props.file.type !== "delete";
  const change = () => props.file.type === "add" ? tr().chat.created : props.file.type === "delete" ? tr().chat.deleted : undefined;
  return <div class="file-panel">
    <Pressable label={props.file.relativePath} class="file-head" expanded={isOpen(props.id, fallback())} onClick={() => toggleOpen(props.id, fallback())}>
      <span class="file-path"><Show when={folderOf(props.file.relativePath)}><span class="file-folder">{`‪${folderOf(props.file.relativePath)}/‬`}</span></Show>{fileName(props.file.relativePath)}</span>
      <Show when={change()} fallback={<DiffCounts additions={props.file.additions} deletions={props.file.deletions} />}><span class="file-change" data-type={props.file.type}>{change()}</span></Show>
    </Pressable>
    <FlapFold open={isOpen(props.id, fallback())}><Diff patch={props.file.patch} path={props.file.relativePath} /></FlapFold>
  </div>;
}

function ReadPanel(props: { path: string; text: string }) {
  const range = () => {
    const numbers = [...props.text.matchAll(/^(\d+)\t/gm)].map(match => Number(match[1]));
    return numbers.length ? tr().chat.lines(numbers[0], numbers.at(-1)!) : "";
  };
  return <div class="file-panel">
    <PathHead path={props.path} note={range()} />
    <CodeLines text={props.text} path={props.path} />
  </div>;
}

function PathHead(props: { path: string; note?: string }) {
  return <div class="file-head static">
    <span class="file-path"><Show when={folderOf(props.path)}><span class="file-folder">{`‪${folderOf(props.path)}/‬`}</span></Show>{fileName(props.path)}</span>
    <Show when={props.note}><span class="file-change">{props.note}</span></Show>
  </div>;
}

// What the skill tool gave the model: its folder above, its instructions below
function SkillPanel(props: { output: string }) {
  const parsed = () => props.output.match(/^<skill-content name="[^"]*" dir="([^"]*)">\n([\s\S]*?)\n<\/skill-content>$/);
  const numbered = (text: string) => text.split("\n").map((line, index) => `${index + 1}\t${line}`).join("\n");
  return <Show when={parsed()} fallback={<Output text={props.output} />}>{found => <div class="file-panel">
    <PathHead path={found()[1]} />
    <CodeLines text={numbered(found()[2])} path="SKILL.md" />
  </div>}</Show>;
}

// The command in its own highlighted box, the output plain under it; a running command keeps its latest lines in view
function ShellOutput(props: { command: string; output: string; lang: string; running: boolean }) {
  let scroll: HTMLDivElement | undefined;
  createEffect(() => {
    props.output;
    if (props.running && scroll) scroll.scrollTop = scroll.scrollHeight;
  });
  const html = createMemo(() => highlight(props.command, props.lang) ?? `<pre><code>${escapeHtml(props.command)}</code></pre>`);
  return <div class="tool-output">
    <CopyButton text={() => props.output ? `${props.command}\n\n${props.output}` : props.command} label={tr().chat.copy} class="output-copy" />
    <div class="tool-scroll shell-body" ref={scroll}>
      <div class="shell-command" innerHTML={html()} />
      <Show when={props.output}><pre><code>{props.output}</code></pre></Show>
    </div>
  </div>;
}

type Hit = { title: string; url: string; snippet: string };

// Search output: "1. title", then the url and the snippet indented under it
function searchHits(text: string) {
  const hits: Hit[] = [];
  for (const block of text.split(/\n(?=\d+\. )/)) {
    const [title, url, ...rest] = block.split("\n");
    const head = title?.match(/^\d+\. (.*)$/);
    if (head && url?.trim().startsWith("http")) hits.push({ title: head[1], url: url.trim(), snippet: rest.join(" ").trim() });
  }
  return hits;
}

function SearchResults(props: { text: string }) {
  const hits = () => searchHits(props.text);
  return <Show when={hits().length} fallback={<Output text={props.text} />}>
    <div class="tool-output"><div class="tool-scroll search-hits">
      <For each={hits()}>{hit => <div class="search-hit">
        <a href={hit.url} onClick={event => event.preventDefault()}>{hit.title}</a>
        <span class="search-url">{hit.url}</span>
        <Show when={hit.snippet}><span class="search-snippet">{hit.snippet}</span></Show>
      </div>}</For>
    </div></div>
  </Show>;
}

const isShell = (part: ToolPart) => part.tool === "bash" || part.tool === "powershell";
// A running command has no output yet; the server sends its latest lines in the metadata
function outputOf(part: ToolPart) {
  const { status, error, output, metadata } = part.state;
  const text = isRunning(part) ? metadata?.output : status === "error" ? error?.replace(/^Error: /, "") : output;
  return typeof text === "string" ? stripAnsi(text).trimEnd() : "";
}
// Output of these tools is a note for the model
const silent = new Set(["tools", "edit", "write"]);

/** Whether a tool has something to show under its line. Only shell commands show while running. */
export function hasBody(part: ToolPart) {
  if (isRunning(part)) return isShell(part);
  if (part.state.status === "error") return part.state.error !== CANCELLED && !!outputOf(part);
  return isShell(part) || changedFiles(part).length > 0 || !!part.state.images?.length || !silent.has(part.tool) && !!outputOf(part);
}

export function ToolBody(props: { part: ToolPart }) {
  const text = () => outputOf(props.part);
  const input = () => props.part.state.input;
  return <Switch fallback={<>
    <Show when={text()}><Output text={text()} /></Show>
    <For each={props.part.state.images}>{shot => <img class="tool-shot" src={shot} alt="" draggable={false} />}</For>
  </>}>
    <Match when={isShell(props.part)}><ShellOutput command={input().command ?? ""} output={text()} running={isRunning(props.part)} lang={props.part.tool === "bash" ? "shellscript" : "powershell"} /></Match>
    <Match when={props.part.state.status === "error"}><Output text={text()} /></Match>
    <Match when={changedFiles(props.part).length}><div class="file-list"><For each={changedFiles(props.part)}>{file => <FilePanel file={file} id={`${props.part.id}:${file.relativePath}`} />}</For></div></Match>
    <Match when={props.part.tool === "read"}><ReadPanel path={input().path ?? ""} text={text()} /></Match>
    <Match when={props.part.tool === "skill"}><SkillPanel output={text()} /></Match>
    <Match when={props.part.tool === "search"}><SearchResults text={text()} /></Match>
  </Switch>;
}

export function AgentCard(props: { part: ToolPart; onOpen: (chatId: string) => void }) {
  const chatId = () => props.part.state.metadata?.sessionId as string | undefined;
  const type = () => props.part.state.input.subagent_type ?? "";
  return <Pressable label={tr().chat.openAgent} title={tr().chat.openAgent} class="agent-card" disabled={!chatId()} onClick={() => chatId() && props.onOpen(chatId()!)}>
    <Show when={isRunning(props.part)}><span class="agent-spinner" style={{ color: agentColor(type()) }} /></Show>
    <span class="agent-title" style={{ color: agentColor(type()) }}>{agentName(type())}</span>
    <span class="agent-about ellipsis">{props.part.state.input.description}</span>
    <Show when={props.part.state.status === "error"}><span class="agent-status" classList={{ failed: props.part.state.error !== CANCELLED }}>{props.part.state.error === CANCELLED ? tr().chat.stopped : tr().chat.failed}</span></Show>
    <span class="agent-open"><Icon name="grid/open" /></span>
  </Pressable>;
}

/** Ответы человека на вопросы модели. */
export function AskBlock(props: { part: ToolPart }) {
  const questions = () => (props.part.state.input.questions ?? []) as { question: string }[];
  const answers = () => (props.part.state.metadata?.answers ?? []) as string[][];
  const error = () => props.part.state.status === "error" ? outputOf(props.part) : undefined;
  const dismissed = () => error() === CANCELLED || error() === DISMISSED;
  return <Show when={!dismissed()} fallback={<div class="ask-dismissed">{tr().chat.dismissed}</div>}>
    <Show when={error()} fallback={<FoldBlock id={props.part.id} title={tr().chat.tool.ask} about={tr().chat.answered(questions().length)} unfolded fixed={!answers().length}>
      <div class="answers">
        <For each={questions()}>{(item, index) => <div>
          <div class="answer-question">{item.question}</div>
          <div class="answer-text">{answers()[index()]?.join(", ") || tr().chat.noAnswer}</div>
        </div>}</For>
      </div>
    </FoldBlock>}>
      {text => <FoldBlock id={props.part.id} title={tr().chat.tool.ask} about={text().split("\n")[0]} tone="error"><Output text={text()} /></FoldBlock>}
    </Show>
  </Show>;
}
