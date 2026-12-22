import { animate, type AnimationPlaybackControls } from "motion";

// Hover как в Windows: обводка идёт чуть впереди заливки и тонет в ней, при уходе наоборот
const RING_TIME = 0.1;
const FILL_TIME = 0.15;
const RING_LEAD = 0.05;
const FILL = 0.21;
const RING = 0.3;
const easeOut = [0.22, 1, 0.36, 1] as const;
// Без отскока: кнопка возвращается ровно к своему размеру и не проскакивает его
const pressSpring = { type: "spring", visualDuration: 0.2, bounce: 0, restDelta: 0.0001, restSpeed: 0.001 } as const;
type Track = "ring" | "fill" | "press";

/** Ведёт переменные кнопки: --fa заливка, --ra обводка, --hv наведение 0..1, --press нажатие 0..1. area — где считается наведение, если шире самой кнопки. */
export function attachHover(button: HTMLElement, area = button) {
  const value = { ring: 0, fill: 0, press: 0 };
  const running: Partial<Record<Track, AnimationPlaybackControls>> = {};

  const paint = () => {
    const fill = FILL * value.fill;
    const ringTarget = value.ring * (RING - (RING - FILL) * value.fill);
    const ring = Math.max(0, (ringTarget - fill) / (1 - fill));
    button.style.setProperty("--fa", fill.toFixed(4));
    button.style.setProperty("--ra", ring.toFixed(4));
    button.style.setProperty("--hv", value.fill.toFixed(4));
    button.style.setProperty("--press", value.press.toFixed(4));
  };

  // Длительность пропорциональна оставшемуся пути: прерванная анимация продолжается без скачка
  const tween = (track: Track, target: number, duration: number, delay = 0) => {
    running[track]?.stop();
    const distance = Math.abs(target - value[track]);
    if (distance < 1e-4) { value[track] = target; paint(); return; }
    running[track] = animate(value[track], target, {
      duration: duration * distance,
      delay,
      ease: easeOut,
      onUpdate: next => { value[track] = next; paint(); },
    });
  };

  const press = (target: number) => {
    if (value.press === target && !running.press) return;
    running.press?.stop();
    running.press = animate(value.press, target, { ...pressSpring, onUpdate: next => { value.press = next; paint(); } });
  };
  const enter = () => {
    tween("ring", 1, RING_TIME);
    tween("fill", 1, FILL_TIME, value.fill > 0 ? 0 : RING_LEAD);
  };
  const leave = () => {
    press(0);
    tween("fill", 0, FILL_TIME);
    tween("ring", 0, RING_TIME, value.ring < 1 ? 0 : RING_LEAD);
  };
  const down = (event: PointerEvent) => { if (event.button === 0) press(1); };
  const up = () => press(0);

  area.addEventListener("pointerenter", enter);
  area.addEventListener("pointerleave", leave);
  button.addEventListener("pointerdown", down);
  button.addEventListener("pointerup", up);
  button.addEventListener("pointercancel", up);
  return () => {
    area.removeEventListener("pointerenter", enter);
    area.removeEventListener("pointerleave", leave);
    button.removeEventListener("pointerdown", down);
    button.removeEventListener("pointerup", up);
    button.removeEventListener("pointercancel", up);
    Object.values(running).forEach(track => track.stop());
  };
}
