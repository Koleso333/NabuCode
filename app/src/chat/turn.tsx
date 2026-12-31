import { createMemo, For, Match, onMount, Show, Switch, untrack, type Accessor } from "solid-js";
import type { SessionCompaction } from "@nabu/protocol";
import { Arrive, Chevron, FlapFold, IconButton, Label, Pressable, staggered, wholeWidth } from "../ui";
import { AttachmentTile } from "../attachments";
import { tr } from "../i18n";
import { markText, piecesOf } from "../marks";
import { preferences } from "../preferences";
import { tokenCount } from "../usage";
import { DiffCounts } from "./diff";
import { answered, FailureCard } from "./failure";
import type { Chat, FileChange, Message, Part, TextPart, ToolPart } from "./model";
import { AgentCard, AskBlock, CopyButton, FilePanel, FoldBlock, isOpen, toggleOpen } from "./parts";
import { compacting, compactionsOf } from "./remote";
import { clock, createStatus } from "./status";
import { sameKeys, StepsGroup, type Item } from "./steps";
import { changedFiles, diffTotal } from "./tools";
import { Words } from "./words";

export type Turn = { user: Message; assistants: Message[] };
type Block = { key: string; kind: "steps" | "text" | "agent" | "ask" | "compaction"; items: Item[]; record?: SessionCompaction };

const timeOf = (moment: number) => new Intl.DateTimeFormat(undefined, { timeStyle: "short" }).format(moment);

// Reads ids, kinds and statuses, and whether a text is empty: streamed text regroups the turn only once, when it starts
function visible(part: Part) {
  if (part.type === "text" && !part.text.trim()) return false;
  if (part.type === "reasoning") return preferences.chat.reasoning;
  if (part.type === "tool" && part.tool === "ask") return part.state.status !== "running" && part.state.status !== "pending";
  return true;
}

const kindOf = (part: Part): Block["kind"] =>
  part.type === "text" ? "text" : part.type === "tool" && part.tool === "agent" ? "agent" : part.type === "tool" && part.tool === "ask" ? "ask" : "steps";

// Tools, retries, reasoning and past errors between two texts make one group
function blocksOf(items: Item[]) {
  const blocks: Block[] = [];
  for (const item of items) {
    const kind = kindOf(item.part), last = blocks.at(-1);
    if (kind === "steps" && last?.kind === "steps") last.items.push(item);
    else blocks.push({ key: `${kind}:${item.part.id}`, kind, items: [item] });
  }
  return blocks;
}

/** Сколько шёл ход, считая от отправки; пусто, пока он не закончен. */
function duration(turn: Turn) {
  const end = turn.assistants.at(-1)?.completed;
  return end ? clock(Math.max(0, Math.floor((end - turn.user.created) / 1000))) : "";
}

const Divider = (props: { text: string }) => <div class="turn-divider"><i /><Label text={props.text} /><i /></div>;

function CompactionDivider(props: { record: SessionCompaction }) {
  const saved = () => tokenCount(Math.max(0, props.record.tokensBefore - props.record.tokensAfter));
  return <Divider text={props.record.stopped ? tr().chat.compactionStopped : tr().chat.compacted(saved(), tokenCount(props.record.tokensBefore))} />;
}

function UserMessage(props: { message: Message; still: boolean; onRollback?: () => void }) {
  // A message from the demo or still on its way has only its text
  const pieces = createMemo(() => props.message.parts.some(part => part.type === "mark") ? piecesOf(props.message.parts) : [props.message.text ?? ""]);
  return <Arrive side="right" still={props.still} class="user-message">
    <Show when={props.message.attachments?.length}><div class="user-files"><For each={props.message.attachments}>{file => <AttachmentTile file={file} />}</For></div></Show>
    <Show when={props.message.text}><div ref={wholeWidth} class="user-text"><For each={pieces()}>{piece =>
      typeof piece === "string" ? piece : <span class="mark">{markText(piece)}</span>}</For></div></Show>
    <div class="chat-meta"><span>{timeOf(props.message.created)}</span><CopyButton text={() => props.message.text ?? ""} label={tr().chat.copyMessage} />
      <Show when={props.onRollback}><IconButton size="small" icon="grid/undo" label={tr().rollback.to} onClick={props.onRollback} /></Show></div>
  </Arrive>;
}

// Net changes of the turn, one entry per file
function DiffSummary(props: { id: string; tools: ToolPart[] }) {
  const files = createMemo(() => {
    const byPath = new Map<string, FileChange>();
    for (const tool of props.tools) {
      for (const file of changedFiles(tool)) {
        const known = byPath.get(file.relativePath);
        byPath.set(file.relativePath, known
          ? { ...known, patch: `${known.patch}\n${file.patch}`, additions: known.additions + file.additions, deletions: known.deletions + file.deletions }
          : file);
      }
    }
    return [...byPath.values()];
  });
  const total = () => diffTotal(files());
  return <Show when={files().length}>
    <FoldBlock id={props.id} title={tr().chat.changed(files().length)} mark={<DiffCounts additions={total().additions} deletions={total().deletions} />}>
      <div class="file-list"><For each={files()}>{file => <FilePanel file={file} id={`${props.id}:${file.relativePath}`} defaultOpen={false} />}</For></div>
    </FoldBlock>
  </Show>;
}

function BlockView(props: { block: Block; last: boolean; busy: boolean; still: boolean; onOpen: (chatId: string) => void }) {
  const item = () => props.block.items[0];
  return <Switch>
    <Match when={props.block.kind === "steps"}><StepsGroup id={props.block.key} items={props.block.items} over={!props.busy || !props.last} still={props.still} /></Match>
    <Match when={props.block.kind === "text"}><Arrive side="left" still={props.still}><Words text={(item().part as TextPart).text} live={props.busy && props.last && !item().message.completed} /></Arrive></Match>
    <Match when={props.block.kind === "agent"}><Arrive side="left" still={props.still}><AgentCard part={item().part as ToolPart} onOpen={props.onOpen} /></Arrive></Match>
    <Match when={props.block.kind === "ask"}><Arrive side="left" still={props.still}><AskBlock part={item().part as ToolPart} /></Arrive></Match>
    <Match when={props.block.record}>{record => <Arrive side="left" still={props.still}><CompactionDivider record={record()} /></Arrive>}</Match>
  </Switch>;
}

/** «Работал 12 с»: после ответа под этой строкой лежит всё, что было до него. */
function WorkedLine(props: { id: string; shown: boolean; time: string }) {
  return <FlapFold open={props.shown}><div class="worked"><Pressable class="steps-head" expanded={isOpen(props.id)} onClick={() => toggleOpen(props.id)}>
    <Label text={tr().chat.worked(props.time)} /><Chevron open={isOpen(props.id)} />
  </Pressable></div></FlapFold>;
}

type TurnProps = { chat: Chat; turn: Accessor<Turn | undefined>; last: boolean; recovered: boolean; /** Ход начат сейчас, а не загружен из истории */ fresh: boolean; height?: number; watch: (turn: HTMLElement) => void; onOpen: (chatId: string) => void; /** Нет, пока откатывать нельзя */ onRollback?: (messageId: string) => void };

export function TurnView(props: TurnProps) {
  const turn = () => props.turn()!;
  const busy = createMemo(() => props.last && props.chat.busy);
  // Ответ уже дан, а чат занят другим: сжатием контекста по просьбе
  const over = () => { const last = turn().assistants.at(-1); return !!last?.completed && !last.error && items().at(-1)?.part.type === "text"; };
  const working = () => busy() && !over();
  // Ход по уведомлению сервера начат не человеком: возвращать в поле нечего
  const canRollBack = () => !!props.onRollback && !props.chat.busy && !turn().user.pending && !!(turn().user.text || turn().user.attachments?.length);
  const fresh = untrack(() => props.fresh);
  // Что нарисовано вместе с ходом или после его конца, появляется без анимации
  let mounted = false;
  onMount(() => { mounted = true; });
  const isStill = () => untrack(() => !mounted && !fresh || !working());

  // An error the model has answered after leaves its card for the steps
  const past = (message: Message) => props.recovered || turn().assistants.slice(turn().assistants.indexOf(message) + 1).some(answered);
  const itemsOf = (message: Message): Item[] => {
    const items: Item[] = message.parts.filter(visible).map(part => ({ part, message }));
    if (message.error?.kind === "failed" && past(message)) items.push({ part: { id: `failure:${message.id}`, type: "failure" }, message });
    return items;
  };
  const items = createMemo(() => turn().assistants.flatMap(itemsOf));
  const compactions = createMemo(() => compactionsOf(props.chat.id), [], { equals: (a, b) => a.length === b.length && a.every((record, index) => record.id === b[index].id) });
  const dividersAfter = (messageId: string): Block[] => compactions().filter(record => record.afterMessageID === messageId)
    .map(record => ({ key: `compaction:${record.id}`, kind: "compaction", items: [], record }));
  // A compaction splits the groups: tools before and after it never fold into one
  const blocks = createMemo(() => {
    const result = dividersAfter(turn().user.id);
    let run: Item[] = [];
    const flush = () => { result.push(...blocksOf(run)); run = []; };
    for (const message of turn().assistants) {
      run.push(...itemsOf(message));
      const dividers = dividersAfter(message.id);
      if (!dividers.length) continue;
      flush();
      result.push(...dividers);
    }
    flush();
    return result;
  });
  const keys = createMemo(() => blocks().map(block => block.key), [], { equals: sameKeys });
  const byKey = createMemo(() => new Map(blocks().map(block => [block.key, block])));
  const shown = staggered(keys, !fresh);

  // После хода остаётся последний блок, остальное складывается в «Работал». Ошибки и сжатия после ответа его не вытесняют
  const isSide = (block: Block) => block.kind === "compaction" || block.items.every(item => item.part.type === "failure");
  const lastBlock = createMemo(() => blocks().findLastIndex(block => !isSide(block)));
  const workedKey = () => `worked:${turn().user.id}`;
  const work = createMemo(() => {
    const before = blocks().slice(0, Math.max(0, lastBlock()));
    return new Set(before.some(block => block.kind !== "compaction") ? before.map(block => block.key) : []);
  });
  const folded = () => !working() && work().size > 0;
  const isShown = (key: string) => !folded() || isOpen(workedKey()) || !work().has(key);

  const failed = () => turn().assistants.findLast(message => message.error?.kind === "failed");
  const interrupted = () => turn().assistants.some(message => message.error?.kind === "aborted");
  const reply = createMemo(() => { const block = blocks()[lastBlock()]; return block?.kind === "text" ? block.items[0].part as TextPart : undefined; });
  const meta = () => {
    const last = turn().assistants.at(-1);
    return [last?.model, duration(turn()), interrupted() ? tr().chat.interrupted : "", last && timeOf(last.completed ?? last.created)].filter(Boolean).join(" · ");
  };
  const stage = () => {
    const phase = compacting[props.chat.id];
    if (phase) return tr().chat.stage[phase === "waiting" ? "waiting" : "compacting"];
    const last = turn().assistants.flatMap(message => message.parts).at(-1);
    if (!preferences.chat.responseStages) return tr().chat.stage.thinking;
    return tr().chat.stage[!last ? "waiting" : last.type === "reasoning" ? "thinking" : "working"];
  };
  // Счёт идёт от отправки до конца хода. Сжатие готового хода считается само по себе, с его начала
  const since = createMemo<number>(last => !busy() ? last : untrack(() => over() ? Date.now() : turn().user.created), turn().user.created);
  const counted = () => turn().assistants.filter(message => !message.completed || message.completed >= since());
  const status = createStatus(createMemo(() => busy() && !props.chat.ask), !fresh);
  const edits = createMemo(() => busy() || !preferences.chat.diffSummary ? [] : items().flatMap(item => item.part.type === "tool" && (item.part.tool === "edit" || item.part.tool === "write") ? [item.part] : []));

  // Read again when the turn settles, so it takes the height it had as the last one
  return <div ref={props.watch} class="turn" classList={{ settled: !props.last }} data-turn={turn().user.id}
    style={!props.last && props.height ? { "contain-intrinsic-size": `auto ${props.height}px` } : undefined}>
    <UserMessage message={turn().user} still={!fresh} onRollback={canRollBack() ? () => props.onRollback!(turn().user.id) : undefined} />
    <WorkedLine id={workedKey()} shown={folded()} time={duration(turn())} />
    <div class="turn-reply"><For each={shown()}>{key => {
      const still = isStill();
      return <FlapFold open={isShown(key)}><div class="turn-block"><Show when={byKey().get(key)}>{block =>
        <BlockView block={block()} last={keys().at(-1) === key} busy={working() && !props.chat.ask} still={still || isStill()} onOpen={props.onOpen} />}</Show></div></FlapFold>;
    }}</For></div>
    <FlapFold open={busy() || !!reply()}><div class="turn-foot">
      <status.View stage={stage()} start={since()} ended={over() && counted().length > 0} assistants={counted()} />
      <Show when={!busy() && !status.shown() && reply()}>{part => <div class="chat-meta"><CopyButton text={() => part().text} label={tr().chat.copyResponse} /><span>{meta()}</span></div>}</Show>
    </div></FlapFold>
    <DiffSummary id={`diffs:${turn().user.id}`} tools={edits()} />
    <Show when={failed()}>{message => <Show when={message().error}>{failure =>
      <Arrive side="left" still={!mounted}><FailureCard message={message()} failure={failure()} past={past(message())} /></Arrive>}</Show>}</Show>
    <Show when={interrupted() && !busy()}><Arrive side="left" still={!mounted}><Divider text={tr().chat.interrupted} /></Arrive></Show>
  </div>;
}
