import { createEffect, createSignal, on, onCleanup, Show, type JSX } from "solid-js";
import { animate, type AnimationPlaybackControls } from "motion";

// Покой — когда до конца меньше 1/10000: даже у высокого блока это меньше четверти пикселя
const SPRING = { type: "spring", visualDuration: 0.3, bounce: 0, restDelta: 0.0001, restSpeed: 0.001 } as const;

/** Раскрывает и сворачивает блок по высоте в целых пикселях; свёрнутый уходит из DOM. */
export function Collapse(props: { open: boolean; children: JSX.Element }) {
  let box!: HTMLDivElement;
  let inner!: HTMLDivElement;
  let motion: AnimationPlaybackControls | undefined;
  let progress = props.open ? 1 : 0;
  const [mounted, setMounted] = createSignal(props.open);
  const place = (value: number) => {
    progress = value;
    box.style.height = `${Math.round(value * inner.offsetHeight)}px`;
    box.style.opacity = `${value}`;
  };
  createEffect(on(() => props.open, open => {
    if (open) setMounted(true);
    motion?.stop();
    // Только по высоте: подсветки строк выходят за край блока
    box.style.overflowY = "clip";
    place(progress);
    const current = motion = animate(progress, open ? 1 : 0, { ...SPRING, onUpdate: place });
    void current.finished.then(() => {
      if (motion !== current) return;
      box.style.overflowY = box.style.height = box.style.opacity = "";
      if (!open) setMounted(false);
    });
  }, { defer: true }));
  onCleanup(() => motion?.stop());
  // flow-root: поля строк не выходят за блок, его высота равна высоте содержимого
  return <div ref={box} style={{ flex: "none" }}><div ref={inner} style={{ display: "flow-root" }}><Show when={mounted()}>{props.children}</Show></div></div>;
}
