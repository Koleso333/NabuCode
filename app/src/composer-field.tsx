import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { preferences } from "./preferences";
import { knownChoices, loadChoices, markText, marksOf, maxMarks, type Choice, type Mark, type Piece } from "./marks";
import { Scrollbar, type ScrollbarControl } from "./scrollbar";

export type FieldControl = { focus: () => void; element: () => HTMLDivElement };

/** Where the caret types a mark: the sign and what follows it, started at the field's start or after a space. */
type Trigger = { node: Text; start: number; end: number; wordEnd: number; sign: Mark["sign"]; query: string };

const lineHeight = 21;
// The list stands as far above the typed line as it stands above a one-line field
const listGap = 14;

const sameSpot = (a: Pick<Trigger, "node" | "start"> | undefined, b: Pick<Trigger, "node" | "start"> | undefined) => !!a && !!b && a.node === b.node && a.start === b.start;
const escape = (text: string) => text.replace(/[&<>"]/g, char => `&#${char.charCodeAt(0)};`);

/** A mark as the field holds it: one piece the caret and Backspace pass whole. */
function markNode(mark: Mark) {
  const node = document.createElement("span");
  node.className = "mark";
  node.contentEditable = "false";
  node.dataset.kind = mark.kind;
  node.dataset.name = mark.name;
  node.dataset.sign = mark.sign;
  node.textContent = markText(mark);
  return node;
}

function readMark(node: HTMLElement): Mark {
  return { kind: node.dataset.kind === "command" ? "command" : "skill", name: node.dataset.name ?? "", sign: node.dataset.sign === "@" ? "@" : "/" };
}

function addText(pieces: Piece[], text: string) {
  if (!text) return;
  const last = pieces.at(-1);
  if (typeof last === "string") pieces[pieces.length - 1] = last + text;
  else pieces.push(text);
}

/** The field's text and marks. Each block the editor made (a <div> or <p>, or the text around them) is a line of its own;
 *  inside it a break is "\n" or a <br>, and the block's last break only keeps an empty last line open, so it is not text. */
function readPieces(root: HTMLElement): Piece[] {
  const blocks: Piece[][] = [];
  let line: Piece[] | undefined;
  const close = () => {
    if (line) blocks.push(dropLastBreak(line));
    line = undefined;
  };
  const walk = (parent: Node) => parent.childNodes.forEach(node => {
    if (node instanceof Text) {
      if (node.data) addText(line ??= [], node.data.replace(/\u00a0/g, " ").replace(/\u200b/g, ""));
      return;
    }
    if (!(node instanceof HTMLElement)) return;
    if (node.classList.contains("mark")) return void (line ??= []).push(readMark(node));
    if (node.tagName === "BR") return addText(line ??= [], "\n");
    const block = node.tagName === "DIV" || node.tagName === "P";
    if (block) close();
    walk(node);
    if (block) close();
  });
  walk(root);
  close();
  const pieces: Piece[] = [];
  blocks.forEach((block, index) => {
    if (index) addText(pieces, "\n");
    for (const piece of block) {
      if (typeof piece === "string") addText(pieces, piece);
      else pieces.push(piece);
    }
  });
  return pieces;
}

function dropLastBreak(line: Piece[]) {
  const last = line.at(-1);
  if (typeof last === "string" && last.endsWith("\n")) line[line.length - 1] = last.slice(0, -1);
  if (line.at(-1) === "") line.pop();
  return line;
}

function writePieces(root: HTMLElement, pieces: Piece[]) {
  root.replaceChildren(...pieces.map(piece => typeof piece === "string" ? document.createTextNode(piece) : markNode(piece)));
  if (plainEndsWithBreak(pieces)) root.append(document.createElement("br"));
}

const plainEndsWithBreak = (pieces: Piece[]) => { const last = pieces.at(-1); return typeof last === "string" && last.endsWith("\n"); };

function caretToEnd(root: HTMLElement) {
  const range = document.createRange();
  range.selectNodeContents(root);
  range.collapse(false);
  const selection = getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

/** Where the caret's line stands; an empty line has no caret rectangle, so a character next to the caret tells it. */
function caretLine(): { top: number; bottom: number } | undefined {
  const selection = getSelection();
  if (!selection?.isCollapsed || !selection.rangeCount) return;
  const caret = selection.getRangeAt(0);
  const own = caret.getClientRects()[0];
  if (own?.height) return own;
  const node = caret.startContainer;
  if (!(node instanceof Text)) return;
  const at = caret.startOffset;
  const around = document.createRange();
  if (at < node.length) {
    around.setStart(node, at);
    around.setEnd(node, at + 1);
    const next = around.getClientRects()[0];
    if (next?.height) return next;
  }
  if (at === 0) return;
  around.setStart(node, at - 1);
  around.setEnd(node, at);
  const before = around.getClientRects()[0];
  if (!before?.height) return;
  return node.data[at - 1] === "\n" ? { top: before.bottom, bottom: before.bottom + lineHeight } : before;
}

function findTrigger(root: HTMLElement): Trigger | undefined {
  const selection = getSelection();
  if (!selection?.isCollapsed || !(selection.anchorNode instanceof Text) || !root.contains(selection.anchorNode)) return;
  const node = selection.anchorNode;
  const end = selection.anchorOffset;
  let start = end;
  while (start > 0 && !/\s/.test(node.data[start - 1])) start--;
  const sign = node.data[start];
  if (sign !== "/" && sign !== "@") return;
  // Right after a mark or other text there is no space, so it is a path or an address rather than a mark
  if (start === 0) {
    const before = node.previousSibling;
    if (before && !(before instanceof HTMLBRElement) && !(before instanceof Text && /\s$/.test(before.data))) return;
    if (!before && node.parentNode !== root && node.parentNode?.previousSibling) return;
  }
  let wordEnd = end;
  while (wordEnd < node.length && !/\s/.test(node.data[wordEnd])) wordEnd++;
  return { node, start, end, wordEnd, sign, query: node.data.slice(start + 1, end) };
}

export function ComposerField(props: {
  value: Piece[]; onChange: (pieces: Piece[]) => void; onEnter: () => void; onPasteFiles: (data: DataTransfer) => void;
  directory: string; refused: boolean; disabled: boolean; placeholder: string; label: string;
  maxHeight: number; onHeight: (height: number) => void;
  control: (control: FieldControl) => void; onScroll?: (control: ScrollbarControl) => void;
}) {
  let field!: HTMLDivElement;
  let list: HTMLDivElement | undefined;
  // The pieces last sent out, so the value coming back doesn't rewrite the field under the caret
  let emitted = "";
  const [trigger, setTrigger] = createSignal<Trigger>();
  const [opened, setOpened] = createSignal<Pick<Trigger, "node" | "start">>();
  const [dismissed, setDismissed] = createSignal<Pick<Trigger, "node" | "start">>();
  const [choices, setChoices] = createSignal<Choice[]>([]);
  const [active, setActive] = createSignal(0);
  const [hovered, setHovered] = createSignal<{ mark: Mark; box: DOMRect }>();
  const [empty, setEmpty] = createSignal(true);
  // The field scrolling or resizing moves the sign, so the list has to follow
  const [moved, setMoved] = createSignal(0);
  const followSign = () => setMoved(count => count + 1);

  const marked = createMemo(() => { trigger(); return marksOf(readPieces(field ?? document.createElement("div"))); });
  const items = createMemo(() => {
    const current = trigger();
    if (!current) return [];
    const query = current.query.toLowerCase();
    const taken = marked();
    const fits = choices().filter(choice =>
      (choice.kind === "skill" || current.sign === "/")
      && choice.name.toLowerCase().includes(query)
      && !taken.some(mark => mark.kind === choice.kind && mark.name === choice.name));
    // Names that start with the query first, then the ones that only hold it; commands stay ahead of skills
    const rank = (choice: Choice) => (choice.kind === "command" ? 0 : 2) + (choice.name.toLowerCase().startsWith(query) ? 0 : 1);
    return fits.map((choice, index) => ({ choice, index })).sort((a, b) => rank(a.choice) - rank(b.choice) || a.index - b.index).map(item => item.choice);
  });
  const open = createMemo(() => {
    const current = trigger();
    if (!current || props.disabled || sameSpot(current, dismissed()) || marked().length >= maxMarks) return false;
    return (!!current.query || sameSpot(current, opened())) && items().length > 0;
  });
  createEffect(on(() => trigger()?.query, () => setActive(0)));
  createEffect(on(open, shown => { if (shown) void refreshChoices(); }));
  createEffect(on(() => [active(), open()] as const, () => list?.children[active()]?.scrollIntoView({ block: "nearest" })));

  // Opening the list only asks again: showing the cached choices first could close and reopen it in a loop
  async function refreshChoices() {
    const fresh = await loadChoices(props.directory).catch(() => undefined);
    if (fresh) setChoices(fresh);
  }
  createEffect(on(() => props.directory, directory => {
    setChoices(knownChoices(directory));
    void refreshChoices();
  }));

  function emit() {
    const pieces = readPieces(field);
    emitted = JSON.stringify(pieces);
    setEmpty(!pieces.length);
    props.onChange(pieces);
  }
  createEffect(on(() => props.value, value => {
    if (JSON.stringify(value) === emitted) return;
    emitted = JSON.stringify(value);
    writePieces(field, value);
    setEmpty(!value.length);
    if (document.activeElement === field) caretToEnd(field);
    updateTrigger();
  }));

  function updateTrigger() {
    const current = document.activeElement === field ? findTrigger(field) : undefined;
    // Erased back to the bare sign, the mark may be typed anew
    if (current && !current.query && sameSpot(current, dismissed())) setDismissed(undefined);
    if (!sameSpot(current, trigger())) setOpened(undefined);
    setTrigger(current);
  }
  const selectionChanged = () => updateTrigger();
  onMount(() => {
    document.addEventListener("selectionchange", selectionChanged);
    const resizes = new ResizeObserver(() => {
      props.onHeight(field.offsetHeight);
      followSign();
    });
    resizes.observe(field);
    // The frame around the text grows on after it and carries the sign along
    resizes.observe(field.parentElement!);
    onCleanup(() => resizes.disconnect());
  });
  onCleanup(() => document.removeEventListener("selectionchange", selectionChanged));

  function choose(choice: Choice) {
    const current = trigger();
    if (!current) return;
    const range = document.createRange();
    range.setStart(current.node, current.start);
    // A space already after the word goes into the range, so the one the mark brings doesn't double it
    const spaced = /[ \u00a0]/.test(current.node.data[current.wordEnd] ?? "");
    range.setEnd(current.node, current.wordEnd + (spaced ? 1 : 0));
    const selection = getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    const mark: Mark = { kind: choice.kind, name: choice.name, sign: current.sign };
    // Through the editor's own command, so Ctrl+Z takes the mark back
    const html = `<span class="mark" contenteditable="false" data-kind="${mark.kind}" data-name="${escape(mark.name)}" data-sign="${mark.sign}">${escape(markText(mark))}</span> `;
    document.execCommand("insertHTML", false, html);
    emit();
    updateTrigger();
  }

  function keyDown(event: KeyboardEvent) {
    if (event.isComposing) return;
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey;
    const ctrl = event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
    const step = plain && event.key === "ArrowDown" || ctrl && event.code === "KeyS" ? 1 : plain && event.key === "ArrowUp" || ctrl && event.code === "KeyW" ? -1 : 0;
    if (open() && step) {
      const count = items().length;
      event.preventDefault();
      return setActive(index => (index + step + count) % count);
    }
    if (open() && plain) {
      if (!event.shiftKey && (event.key === "Enter" || event.key === "Tab" || event.key === "ArrowRight")) {
        event.preventDefault();
        return choose(items()[active()]);
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        return setDismissed(trigger());
      }
    }
    // Tab or a list step after the bare sign opens the full list
    if ((step || plain && !event.shiftKey && event.key === "Tab") && trigger() && !trigger()!.query) {
      event.preventDefault();
      setDismissed(undefined);
      return setOpened(trigger());
    }
    if (event.key !== "Enter" || event.ctrlKey || event.altKey || event.metaKey) return;
    event.preventDefault();
    if (event.shiftKey) document.execCommand("insertLineBreak");
    else props.onEnter();
  }

  function revealCaret() {
    const line = caretLine();
    if (!line) return;
    const box = field.getBoundingClientRect();
    if (line.bottom > box.bottom) field.scrollTop += line.bottom - box.bottom;
    else if (line.top < box.top) field.scrollTop -= box.top - line.top;
  }

  function input() {
    emit();
    updateTrigger();
    requestAnimationFrame(revealCaret);
  }

  function paste(event: ClipboardEvent) {
    event.preventDefault();
    const data = event.clipboardData;
    if (!data) return;
    // A file or folder copied in Explorer may reach the page without a trace, so only plain text is typed in
    const types = data.types;
    if (types.includes("text/plain") && !types.includes("Files")) insertPlain(data.getData("text/plain"));
    else props.onPasteFiles(data);
  }

  // One text node for the whole text: the editor's insertText makes a block per line, slower with every line
  function insertPlain(text: string) {
    const plain = text.replace(/\r\n?/g, "\n");
    const broken = plain.endsWith("\n");
    document.execCommand("insertHTML", false, escape(broken ? plain.slice(0, -1) : plain));
    // A last line break would stay past the caret; the editor's own one puts the caret on the new line
    if (broken) document.execCommand("insertLineBreak");
  }

  // The classic look shows what a mark does while the pointer is over it
  function pointerOver(event: PointerEvent) {
    const node = (event.target as HTMLElement).closest<HTMLElement>(".mark");
    setHovered(node && preferences.markStyle === "classic" ? { mark: readMark(node), box: node.getBoundingClientRect() } : undefined);
  }
  const description = (mark: Mark) => choices().find(choice => choice.kind === mark.kind && choice.name === mark.name)?.description;

  // The list stands over the sign's line; the description of the active row beside it
  const anchor = createMemo(() => {
    const current = trigger();
    if (!open() || !current) return;
    moved();
    const range = document.createRange();
    range.setStart(current.node, current.start);
    range.setEnd(current.node, current.start + 1);
    const sign = range.getBoundingClientRect();
    const box = field.getBoundingClientRect();
    // A sign scrolled out of the field keeps the list at the field's edge
    const middle = Math.min(Math.max(sign.top + sign.height / 2, box.top), box.bottom);
    return { left: sign.left - 9, bottom: innerHeight - (middle - lineHeight / 2) + listGap };
  });

  props.control({ focus: () => { field.focus(); caretToEnd(field); }, element: () => field });

  return <>
    <div ref={field} class="composer-field" style={{ "max-height": `${props.maxHeight}px` }} contentEditable={!props.disabled} role="textbox" aria-multiline="true" aria-label={props.label}
      classList={{ empty: empty(), refused: props.refused }} data-placeholder={props.placeholder} spellcheck={false}
      onInput={input} onKeyDown={keyDown} onPaste={paste} onScroll={followSign} onBlur={() => setTrigger(undefined)}
      onPointerOver={pointerOver} onPointerLeave={() => setHovered(undefined)} />
    <Scrollbar target={() => field} class="composer-scroll" control={control => props.onScroll?.(control)} />
    <Show when={anchor()}>{place => <MarkList items={items()} active={active()} left={place().left} bottom={place().bottom}
      listRef={element => list = element} onActive={setActive} onChoose={choose} />}</Show>
    <Show when={hovered()}>{hover => <Show when={description(hover().mark)}>{text =>
      <div class="mark-card panel-frame" style={{ left: `${hover().box.left - 8}px`, bottom: `${innerHeight - hover().box.top + 6}px` }}>
        <b>{markText(hover().mark)}</b><span>{text()}</span>
      </div>}</Show>}</Show>
  </>;
}

function MarkList(props: {
  items: Choice[]; active: number; left: number; bottom: number;
  listRef: (element: HTMLDivElement) => void; onActive: (index: number) => void; onChoose: (choice: Choice) => void;
}) {
  let list!: HTMLDivElement;
  let panel!: HTMLDivElement;
  let description: HTMLDivElement | undefined;
  const [row, setRow] = createSignal({ top: 0, right: true, shown: true });
  let pointer = { x: 0, y: 0 };
  let wheelAt = 0;
  // The description goes beside the active row, on the side the window has room on, and rises so it never covers the field
  function place() {
    const element = list.children[props.active] as HTMLElement | undefined;
    if (!element) return;
    panel.style.left = Math.max(8, Math.min(innerWidth - panel.offsetWidth - 8, props.left)) + "px";
    list.style.maxHeight = Math.max(26, Math.min(260, innerHeight - props.bottom - 16)) + "px";
    const rowTop = element.offsetTop - list.scrollTop;
    const top = Math.min(rowTop, panel.clientHeight - (description?.offsetHeight ?? 0));
    const shown = rowTop + element.offsetHeight > 0 && rowTop < list.clientHeight;
    const box = panel.getBoundingClientRect();
    const right = innerWidth - box.right > box.left;
    if (description) description.style.maxWidth = Math.max(0, Math.min(300, (right ? innerWidth - box.right : box.left) - 14)) + "px";
    setRow({ top: Math.max(-box.top + 8, top), right, shown: shown && Math.max(innerWidth - box.right, box.left) > 80 });
  }
  // Wheel scrolling moves the choice to the row under the cursor, as hover would
  function scrolled() {
    if (performance.now() - wheelAt < 400) {
      const element = document.elementFromPoint(pointer.x, pointer.y)?.closest(".mark-row");
      const index = element ? Array.prototype.indexOf.call(list.children, element) : -1;
      if (index >= 0 && index !== props.active) props.onActive(index);
    }
    place();
  }
  createEffect(on(() => [props.active, props.items, props.left, props.bottom], () => requestAnimationFrame(place)));
  return <div ref={panel} class="mark-list panel-frame" style={{ left: `${Math.max(8, props.left)}px`, bottom: `${props.bottom}px` }}
    onPointerDown={event => event.preventDefault()}>
    <div ref={element => { list = element; props.listRef(element); }} class="mark-rows" onScroll={scrolled}
      onWheel={event => { pointer = { x: event.clientX, y: event.clientY }; wheelAt = performance.now(); }}>
      <For each={props.items}>{(item, index) =>
        <div class="mark-row" classList={{ active: index() === props.active }}
          onPointerMove={() => { if (index() !== props.active) props.onActive(index()); }} onClick={() => props.onChoose(item)}>
          <span class="truncate">{item.name}</span>
        </div>}</For>
    </div>
    <Scrollbar target={() => list} class="mark-scroll" />
    <Show when={row().shown && props.items[props.active]?.description}>{text =>
      <div ref={description} class="mark-description panel-frame" classList={{ left: !row().right }} style={{ top: `${row().top}px` }}>{text()}</div>}</Show>
  </div>;
}
