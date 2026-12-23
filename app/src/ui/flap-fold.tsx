import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { animate, type AnimationPlaybackControls } from "motion";
import { angleAt, calmMotion, fadeOf, FOLD_SPRING, PERSPECTIVE, shareOf } from "./flap";
import "./flap-fold.css";

// На сколько складки изменили высоту с прошлого вопроса: их ход уже плавный, лента его не сглаживает
let folded = 0;
let moving = 0;
export const takeFolded = () => { const size = folded; folded = 0; return size; };
export const foldsMoving = () => moving > 0;

/** Створка вниз: петля сверху, всё нижнее едет вместе с её краем. Закрывается обратно вверх. appear — раскрыться при появлении. */
export function FlapFold(props: { open: boolean; appear?: boolean; hinge?: "left" | "center"; children: JSX.Element }) {
  let box!: HTMLDivElement;
  let sheet!: HTMLDivElement;
  let motion: AnimationPlaybackControls | undefined;
  let progress = props.open && !props.appear ? 1 : 0;
  let shown = 0;
  const [mounted, setMounted] = createSignal(props.open);
  const mark = (on: boolean) => { if (box.classList.contains("moving") !== on) { box.classList.toggle("moving", on); moving += on ? 1 : -1; } };
  const resize = (height: number) => {
    // Складка внутри другой складки: высоту ленты ведёт внешняя
    if (!box.parentElement?.closest(".flap-fold.moving")) folded += height - shown;
    shown = height;
    box.style.height = `${height}px`;
  };
  const place = (value: number) => {
    progress = value;
    const full = sheet.offsetHeight, angle = angleAt(value);
    resize(Math.round(full * shareOf(angle, full, PERSPECTIVE)));
    sheet.style.opacity = String(fadeOf(value));
    sheet.style.transformOrigin = props.hinge === "center" ? "50% 0" : "0 0";
    sheet.style.transform = `perspective(${PERSPECTIVE}px) rotateX(${-angle}rad)`;
  };
  const run = (open: boolean) => {
    if (open) setMounted(true);
    motion?.stop();
    shown = box.offsetHeight;
    mark(true);
    place(progress);
    const current = motion = animate(progress, open ? 1 : 0, { ...calmMotion() ? { duration: 0 } : FOLD_SPRING, onUpdate: place });
    void current.finished.then(() => {
      if (motion !== current) return;
      mark(false);
      box.style.height = sheet.style.opacity = sheet.style.transform = "";
      if (!open) setMounted(false);
    });
  };
  onMount(() => { if (props.open && props.appear) run(true); });
  createEffect(on(createMemo(() => props.open), run, { defer: true }));
  onCleanup(() => { mark(false); motion?.stop(); motion = undefined; });
  return <div ref={box} class="flap-fold"><div ref={sheet} class="flap-sheet"><Show when={mounted()}>{props.children}</Show></div></div>;
}
