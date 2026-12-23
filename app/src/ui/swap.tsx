import { batch, createEffect, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { animate, type AnimationPlaybackControls } from "motion";
import { angleAt, angleOf, calmMotion, fadeOf, shareOf } from "./flap";
import { fitLine } from "./label";
import "./swap.css";

// У строки малая высота: с дальней перспективой наклон не виден
const DEPTH = 130;
const TURN = { type: "spring", visualDuration: 0.22, bounce: 0 } as const;
const paceOf = (rest: object) => calmMotion() ? { duration: 0 } : { ...TURN, ...rest };

// Ширина из раскладки: рамка на экране у повёрнутой створки сжата
const widthOf = (element: HTMLElement) => parseFloat(getComputedStyle(element).width);
// У строчного куска ширины в раскладке нет, пока он не блок
function inlineWidth(element: HTMLElement) {
  element.style.display = "inline-block";
  const width = widthOf(element);
  element.style.display = "";
  return width;
}

// Ширина строки, какой она станет: сумма её кусков бывает чуть шире, и сосед справа прыгал бы на пиксель
function wholeWidth(line: HTMLElement, text: string) {
  const probe = document.createElement("span");
  probe.className = "swap-probe";
  probe.textContent = text;
  line.append(probe);
  const width = Math.ceil(widthOf(probe));
  probe.remove();
  return width;
}

type Turnover = { from: string; to: string; before: string; after: string };

// Меняются только разные слова, общее начало и конец строки стоят на месте
function turnover(from: string, to: string): Turnover {
  const old = from.match(/\s+|\S+/g) ?? [], next = to.match(/\s+|\S+/g) ?? [];
  let start = 0, end = 0;
  while (start < old.length && start < next.length && old[start] === next[start]) start++;
  while (end < Math.min(old.length, next.length) - start && old.at(-1 - end) === next.at(-1 - end)) end++;
  return {
    before: next.slice(0, start).join(""), after: next.slice(next.length - end).join(""),
    from: old.slice(start, old.length - end).join(""), to: next.slice(start, next.length - end).join(""),
  };
}

/** Строка, чей текст сменяется створками: старый складывается вниз, новый тем же ходом раскрывается сверху. appear — раскрыться при появлении. */
export function Swap(props: { text: string; class?: string; shimmer?: boolean; appear?: boolean }) {
  let line!: HTMLSpanElement, cell!: HTMLSpanElement, old!: HTMLSpanElement, fresh!: HTMLSpanElement;
  const [text, setText] = createSignal(props.appear ? "" : props.text);
  const [turn, setTurn] = createSignal<Turnover>();
  // Блик выключается не сразу: сначала его цвета сходятся к цвету строки
  const [glowing, setGlowing] = createSignal(!!props.shimmer);
  let motion: AnimationPlaybackControls | undefined;
  const place = (sheet: HTMLElement, hinge: "top" | "bottom", angle: number, share: number) => {
    sheet.style.transformOrigin = `50% ${hinge}`;
    sheet.style.transform = `perspective(${DEPTH}px) rotateX(${hinge === "top" ? -angle : angle}rad)`;
    sheet.style.opacity = String(fadeOf(share));
  };
  const start = (next: string) => {
    const oldWidth = line.offsetWidth;
    setTurn(turnover(text(), next));
    const height = cell.offsetHeight, cellFrom = widthOf(old), cellTo = widthOf(fresh), left = cell.offsetLeft;
    const tail = cell.nextElementSibling as HTMLElement | null;
    cell.style.width = `${cellTo}px`;
    const lineTo = wholeWidth(line, next);
    // Место есть — растущая строка не режет новое слово своим краем, но и на соседа справа не наезжает
    line.style.width = `${lineTo}px`;
    if (line.offsetWidth === lineTo) line.style[line.nextElementSibling ? "textOverflow" : "overflowX"] = line.nextElementSibling ? "clip" : "visible";
    cell.style.setProperty("--at", `${left}px`);
    // Повёрнутый слой встаёт на целый пиксель: дробное место слова уходит внутрь, иначе в конце слово сдвинется
    const before = cell.previousElementSibling as HTMLElement | null;
    cell.style.setProperty("--shift", `${before ? inlineWidth(before) % 1 : 0}px`);
    const paint = (progress: number) => {
      // Нижний край нового всё время совпадает с верхним краем старого
      const angle = angleAt(progress), share = shareOf(angle, height, DEPTH), width = cellFrom + (cellTo - cellFrom) * progress;
      place(fresh, "top", angle, share);
      place(old, "bottom", angleOf(1 - share, height, DEPTH), 1 - share);
      cell.style.width = `${width}px`;
      tail?.style.setProperty("--at", `${left + width}px`);
      line.style.width = `${Math.round(oldWidth + (lineTo - oldWidth) * progress)}px`;
    };
    paint(0);
    motion = animate(0, 1, { ...paceOf({ restDelta: 0.004, restSpeed: 0.1 }), onUpdate: paint });
    void motion.finished.then(() => {
      batch(() => { setText(next); setTurn(undefined); });
      line.style.overflowX = line.style.textOverflow = "";
      fit();
      flip();
    });
  };
  // Вне эффекта: внутри него Solid ещё не вставил новый текст в страницу
  const flip = () => { if (line.isConnected && !turn() && props.text !== text()) start(props.text); };
  const measure = fitLine(() => line);
  const fit = () => { if (!turn()) measure(); };
  onMount(() => { fit(); if (props.appear) queueMicrotask(flip); });
  createEffect(on(() => props.text, () => queueMicrotask(flip), { defer: true }));
  createEffect(() => { if (props.shimmer) setGlowing(true); });
  onCleanup(() => motion?.stop());
  const settle = (event: TransitionEvent) => { if (event.propertyName === "--glow-peak" && !props.shimmer) setGlowing(false); };
  return <span ref={line} class={`swap ${props.class ?? ""}`} classList={{ glowing: glowing(), lit: props.shimmer }} onTransitionEnd={settle}>
    <Show when={turn()} fallback={<span class="swap-text">{text()}</span>}>{now => <>
      <Show when={now().before}><span class="swap-text">{now().before}</span></Show>
      <span ref={cell} class="swap-cell"><span ref={old} class="swap-text">{now().from}</span><span ref={fresh} class="swap-text">{now().to}</span></span>
      <Show when={now().after}><span class="swap-text">{now().after}</span></Show>
    </>}</Show>
  </span>;
}

/** Кусок строки, чья ширина меняется плавно: соседи справа едут, а не прыгают. appear — раздвинуть место при появлении. */
export function Stretch(props: { appear?: boolean; class?: string; children: JSX.Element }) {
  let slot!: HTMLSpanElement, content!: HTMLSpanElement;
  let motion: AnimationPlaybackControls | undefined;
  let width = -1, target = -1;
  const place = (value: number) => { width = value; slot.style.width = `${Math.round(value)}px`; };
  onMount(() => {
    const fit = () => {
      const next = Math.ceil(widthOf(content));
      if (next === target) return;
      const first = target < 0;
      target = next;
      motion?.stop();
      if (first && !props.appear) return place(next);
      if (first) { place(0); animate(content, { opacity: [0, 1] }, { duration: 0.24, ease: "easeOut" }); }
      motion = animate(width, next, { ...paceOf({ restDelta: 0.2 }), onUpdate: place });
    };
    fit();
    // До рисования: новая ширина не успевает толкнуть соседей рывком
    const observer = new ResizeObserver(fit);
    observer.observe(content);
    onCleanup(() => { observer.disconnect(); motion?.stop(); });
  });
  return <span ref={slot} class={`stretch ${props.class ?? ""}`}><span ref={content}>{props.children}</span></span>;
}
