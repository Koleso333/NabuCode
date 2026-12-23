import { createComputed, createMemo, createSignal, on, onCleanup, untrack, type JSX } from "solid-js";
import { animate, motionValue } from "motion";
import { angleOf, calmMotion, fadeOf, FOLD_SPRING, progressAt, shareOf, angleAt, tilt } from "./ui/flap";
import { preferences } from "./preferences";

/** Край окна, у которого стоит панель; up — нижняя, раскрывается вверх. */
export type PanelSide = "left" | "right" | "up";

const flapping = () => preferences.panelMotion === "flap";

// Панель крупнее попапа: перспектива дальше, иначе край сильно сужается
const DEPTH = 1800;
// На стольких последних пикселях тает линия панели: иначе она стояла бы у края окна и гасла в один кадр
const EDGE_FADE = 24;
const SLIDE_EASE = [.22, 1, .36, 1] as const;

const moving = new Set<object>();
const waiting = new Set<() => void>();
const settle = (panel: object) => {
  moving.delete(panel);
  if (moving.size) return;
  for (const run of waiting) run();
  waiting.clear();
};
/** Дорогая работа по размеру ждёт, пока панели остановятся; без движения делается сразу. */
export const afterPanels = (run: () => void) => { if (moving.size) waiting.add(run); else run(); };

/** Какую долю своего размера панель занимает сейчас: 0 — закрыта, 1 — открыта. seconds — длительность выезда. */
export function createPanelShare(shown: () => boolean, size: () => number, seconds: number) {
  const progress = motionValue(untrack(shown) ? 1 : 0);
  const [value, setValue] = createSignal(progress.get());
  const stop = progress.on("change", next => setValue(Math.min(1, Math.max(0, next))));
  let motion: ReturnType<typeof animate> | undefined;
  createComputed(on(createMemo(shown), next => {
    motion?.stop();
    const target = next ? 1 : 0;
    if (calmMotion()) return void progress.jump(target);
    moving.add(progress);
    const current = motion = animate(progress, target, flapping() ? FOLD_SPRING : { duration: seconds, ease: [...SLIDE_EASE] });
    void current.finished.then(() => { if (motion === current) settle(progress); });
  }, { defer: true }));
  onCleanup(() => { motion?.stop(); motion = undefined; stop(); settle(progress); });
  return createMemo(() => flapping() && value() > 0 ? shareOf(angleAt(value()), size(), DEPTH) : value());
}

/** Яркость линии на краю панели, от которой видно visible пикселей. */
export const edgeInk = (visible: number) => Math.min(1, visible / EDGE_FADE);

/** Место панели размера full, от которой видно current пикселей. share — точная доля: от целых пикселей угол шёл бы ступенями.
    В покое стиля нет: текст стоит на целых пикселях. */
export function panelStyle(side: PanelSide, share: number, current: number, full: number): JSX.CSSProperties {
  if (share >= 1) return {};
  if (!flapping()) {
    const away = full - current;
    return { transform: side === "up" ? `translateY(${away}px)` : `translateX(${side === "left" ? -away : away}px)`, "will-change": "transform" };
  }
  const angle = angleOf(share, full, DEPTH);
  return { ...tilt(side, angle, DEPTH), opacity: fadeOf(progressAt(angle)) };
}
