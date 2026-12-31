import { createEffect, createMemo, For, on, onCleanup, onMount, Show } from "solid-js";
import { Button, foldsMoving, takeFolded } from "../ui";
import { tr } from "../i18n";
import { answered } from "./failure";
import { createGlide } from "./glide";
import { chats } from "./model";
import { agentColor, agentName } from "./parts";
import { loadOlder } from "./remote";
import { sameKeys } from "./steps";
import { TurnView, type Turn } from "./turn";

// Where each chat was left (null: at the bottom) and how tall its turns were. Turns off screen are not laid out,
// so a chat opened again would guess their heights and shift; with the sizes it had, it opens where it was.
const views = new Map<string, { turn: string; offset: number } | null>();
const turnHeights = new Map<string, number>();

export function Timeline(props: { chatId: string; onOpen: (chatId: string) => void; onBack: () => void; onRollback?: (messageId: string) => void }) {
  const chat = () => chats[props.chatId];
  const turns = createMemo(() => {
    const list: Turn[] = [];
    for (const message of chat()?.messages ?? []) {
      if (message.role === "user") list.push({ user: message, assistants: [] });
      else list.at(-1)?.assistants.push(message);
    }
    return list;
  });
  const keys = createMemo(() => turns().map(turn => turn.user.id), [], { equals: sameKeys });
  const byKey = createMemo(() => new Map(turns().map(turn => [turn.user.id, turn])));
  const lastAnswered = createMemo(() => turns().findLastIndex(turn => turn.assistants.some(answered)));
  let scroller!: HTMLDivElement;
  let content!: HTMLDivElement;
  // At the end of the chat: the view goes along with the answer
  let stick = true;
  // A press stopped the view on its way: it goes on once the end is near again or what was opened is closed
  let paused = false;
  let opened = 0;
  // Empty room under the messages, left by what the user closed: the answer fills it before the view moves
  let blank = 0;
  let top = 0;
  let clicked = 0;
  let leftAt = 0;
  // Высота ленты со сменой хода меняется скачком, а не ростом ответа
  let jumped = true;
  let foot: HTMLElement | undefined;
  let width = 0;
  let natural = 0;
  let bottomPad = 0;

  const near = 60;
  const padding = () => parseFloat(getComputedStyle(content).paddingBottom);
  const viewEnd = () => scroller.scrollTop + scroller.clientHeight;
  // How far the view can still go down
  const room = () => scroller.scrollHeight - scroller.clientHeight;
  const below = () => room() - scroller.scrollTop;
  // The room for the composer stays outside the floor, so a composer or a question shrinking frees it at once
  const setFloor = (height: number) => { content.style.minHeight = `calc(${height - padding()}px + var(--chat-pad))`; };
  const setBlank = (height: number) => {
    blank = Math.max(0, height);
    if (blank) setFloor(natural + blank);
    else content.style.minHeight = "";
  };
  // Where the messages and the room under them end, whatever the floor holds
  const naturalHeight = () => {
    const last = content.lastElementChild as HTMLElement | null;
    return (last ? last.offsetTop + last.offsetHeight : 0) + padding();
  };
  const follow = () => {
    scroller.scrollTop = room() - glide.page();
    top = scroller.scrollTop;
  };
  const paint = () => {
    if (foot) foot.style.transform = glide.foot() ? `translateY(${-glide.foot()}px)` : "";
    if (stick) follow();
  };
  const glide = createGlide(paint);
  onCleanup(() => glide.stop());
  // Scroll anchoring fights the view that follows the answer; away from the bottom it keeps what is being read in place
  const setStick = (next: boolean) => {
    stick = next;
    paused = false;
    scroller.style.overflowAnchor = next ? "none" : "";
    glide.stopPage();
  };
  // From this far above the end the view goes down smoothly, with the next words
  const comeBack = (gap: number) => {
    setStick(true);
    glide.holdPage(Math.max(0, gap));
  };
  // The answer grew: the line under it catches up smoothly, and so does the view by the part that went past its end
  const growBy = (grown: number, past: number) => {
    const line = content.lastElementChild?.querySelector<HTMLElement>(".turn-foot") ?? undefined;
    if (line !== foot || jumped) {
      if (foot) foot.style.transform = "";
      glide.stopFoot();
      glide.stopPage();
    } else if (chat()?.busy) {
      glide.grow(grown, Math.min(grown, past), stick ? room() : 0);
      // Right away, before the frame is drawn: the jump itself never reaches the screen
      paint();
    }
    foot = line;
    jumped = false;
  };
  // What a press opens or closes moves only what is under it, never the view
  let handledAt = 0;
  const byHand = () => {
    const now = performance.now();
    // The same fold is still moving: its frames follow one another, even slow ones
    if (now - clicked >= 300 && !(foldsMoving() && now - handledAt < 300)) return false;
    handledAt = now;
    return true;
  };
  const pause = () => {
    setStick(false);
    paused = true;
    opened = 0;
  };
  const onPress = () => {
    clicked = performance.now();
    if (stick && below()) pause();
    // Before anything closes: the browser would pull the view up on the very first frame
    setFloor(Math.max(natural + blank, viewEnd()));
  };
  const keepView = () => {
    setBlank(viewEnd() - natural);
    if (blank && !stick) setStick(true);
    else if (stick && below()) pause();
  };
  // Scrolling inside a tool's output leaves the chat where it is
  const scrollsInside = (event: WheelEvent) => {
    for (let element = event.target as Element | null; element && element !== scroller; element = element.parentElement) if (element.scrollTop > 0) return true;
    return false;
  };
  const onWheel = (event: WheelEvent) => {
    if (event.deltaY >= 0 || !scroller.scrollTop || scrollsInside(event)) return;
    leftAt = performance.now();
    setStick(false);
  };
  const onScroll = () => {
    // Leaving the chat scrolls the detached list to its top; that is not where the user was
    if (!scroller.isConnected) return;
    const from = top;
    top = scroller.scrollTop;
    if (top !== from) paused = false;
    // Up is the user leaving; down to the end is the user coming back. Our own scroll has already moved top
    if (top < from && below() > 1) setStick(false);
    else if (!stick && performance.now() - leftAt > 300 && (below() <= 1 || top > from && below() < near)) comeBack(below());
    if (blank) setBlank(Math.min(blank, viewEnd() - natural));
    remember();
    if (top < 400) showOlder();
  };
  function remember() {
    if (stick) return void views.set(props.chatId, null);
    const top = scroller.scrollTop;
    const first = [...content.querySelectorAll<HTMLElement>(".turn")].find(turn => turn.offsetTop + turn.offsetHeight > top);
    if (first) views.set(props.chatId, { turn: first.dataset.turn!, offset: first.offsetTop - top });
  }
  // Older messages go above what is on screen: the turn that was first stays where it was on screen
  const showOlder = () => loadOlder(props.chatId, () => {
    const first = content.querySelector(".turn");
    const top = first?.getBoundingClientRect().top ?? 0;
    return () => { if (first) scroller.scrollTop += first.getBoundingClientRect().top - top; };
  });

  // Follows the bottom while the user stays there; what the user expands stays where it is
  const observer = new ResizeObserver(entries => {
    rememberLast(entries);
    // Text reflows when the column width changes: the old empty room means nothing there
    const reflowed = content.clientWidth !== width;
    width = content.clientWidth;
    const before = natural, under = padding(), hand = byHand();
    natural = naturalHeight();
    const grown = natural - before;
    const folded = takeFolded();
    if (hand) {
      keepView();
      opened += folded;
    } else if (!stick && performance.now() - leftAt > 300) {
      const gap = before + blank - viewEnd();
      if (gap <= 1 || paused && (gap < near || opened <= 0)) comeBack(gap);
    }
    const past = Math.max(0, grown - blank);
    if (!hand) setBlank(reflowed ? 0 : grown > 0 ? blank - grown : blank);
    // A taller composer moves the bottom too, but that is not the answer growing
    growBy(grown - folded - (under - bottomPad), hand ? 0 : past);
    bottomPad = under;
    if (stick && !hand) follow();
    // A page shorter than the screen gives nothing to scroll, so the next one comes right away
    if (scroller.scrollTop < 400) showOlder();
  });
  // Under the floor the column keeps its size, so the turns are watched one by one
  const watchTurn = (turn: HTMLElement) => {
    observer.observe(turn);
    onCleanup(() => observer.unobserve(turn));
  };
  // The last turn is laid out in full; once settled off screen it would shrink to a guess, so it takes this height
  const rememberLast = (entries: ResizeObserverEntry[]) => {
    for (const { target } of entries) {
      const turn = target as HTMLElement;
      if (turn.dataset.turn && !turn.classList.contains("settled")) turnHeights.set(turn.dataset.turn, turn.offsetHeight);
    }
  };

  onMount(() => {
    width = content.clientWidth;
    scroller.addEventListener("click", onPress, { capture: true });
    // The border box also changes with the room under the messages, so a growing composer keeps the bottom in view
    observer.observe(content, { box: "border-box" });
    observer.observe(scroller);
    const view = views.get(props.chatId);
    const anchor = view && content.querySelector<HTMLElement>(`[data-turn="${CSS.escape(view.turn)}"]`);
    setStick(!(view && anchor));
    if (view && anchor) {
      scroller.scrollTop = anchor.offsetTop - view.offset;
    } else follow();
    natural = naturalHeight();
    bottomPad = padding();
    onCleanup(() => {
      observer.disconnect();
      for (const turn of content.querySelectorAll<HTMLElement>(".turn")) if (turn.offsetHeight) turnHeights.set(turn.dataset.turn!, turn.offsetHeight);
    });
  });
  // A new turn at the bottom brings the view down to it, not to an old floor; older ones loaded above do not
  const lastKey = createMemo(() => keys().at(-1));
  createEffect(on(lastKey, () => {
    jumped = true;
    setBlank(0);
    setStick(true);
  }, { defer: true }));
  // Turns that come with the history are shown as they are, a message sent just now arrives
  let loaded = false;
  createEffect(() => { keys(); loaded = !!chat()?.ready; });
  const isFresh = (key: string) => !!byKey().get(key)?.user.pending || loaded && key === keys().at(-1);

  return <>
    <Show when={chat()?.parentId}>
      <div class="agent-head">
        <Button icon="grid/back" label={tr().chat.backToChat} onClick={props.onBack} />
        <span class="agent-title" style={{ color: agentColor(chat()?.agent ?? "") }}>{agentName(chat()?.agent)}</span>
      </div>
    </Show>
    <div ref={scroller} class="chat-scroll" classList={{ agent: !!chat()?.parentId }} onScroll={onScroll} onWheel={onWheel}
     >
      <div ref={content} class="chat-column">
        <Show when={chat()}>{current => <For each={keys()}>{(key, index) =>
          <TurnView chat={current()} turn={() => byKey().get(key)} last={index() === keys().length - 1} recovered={index() < lastAnswered()} fresh={isFresh(key)} height={turnHeights.get(key)} watch={watchTurn} onOpen={props.onOpen} onRollback={props.onRollback} />}</For>}</Show>
      </div>
    </div>
  </>;
}
