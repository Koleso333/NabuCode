import { animate, type AnimationPlaybackControls } from "motion";

// Hover как в Windows: обводка идёт чуть впереди заливки и тонет в ней, при уходе наоборот.
const RING_TIME = 0.1;
const FILL_TIME = 0.15;
const RING_LEAD = 0.05;
const easeOut = [0.22, 1, 0.36, 1] as const;
type Track = "ring" | "fill";

export function attachHover(button: HTMLElement) {
  const value = { ring: 0, fill: 0 };
  const running: Partial<Record<Track, AnimationPlaybackControls>> = {};

  const paint = () => {
    const fill = .21 * value.fill;
    const ringTarget = value.ring * (.3 - .09 * value.fill);
    const ring = fill >= 1 ? 0 : Math.max(0, (ringTarget - fill) / (1 - fill));
    button.style.setProperty("--fa", fill.toFixed(4));
    button.style.setProperty("--ra", ring.toFixed(4));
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

  const enter = () => {
    tween("ring", 1, RING_TIME);
    tween("fill", 1, FILL_TIME, value.fill > 0 ? 0 : RING_LEAD);
  };
  const leave = () => {
    tween("fill", 0, FILL_TIME);
    tween("ring", 0, RING_TIME, value.ring < 1 ? 0 : RING_LEAD);
  };
  button.addEventListener("pointerenter", enter);
  button.addEventListener("pointerleave", leave);
  return () => {
    button.removeEventListener("pointerenter", enter);
    button.removeEventListener("pointerleave", leave);
    Object.values(running).forEach(track => track.stop());
  };
}
