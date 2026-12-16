import { createEffect, createSignal, on, onCleanup, untrack } from "solid-js";
import { animate, motionValue } from "motion";

export function createSpring(target: () => number, seconds: number): () => number {
  const motion = motionValue(untrack(target));
  const [value, setValue] = createSignal(motion.get());
  const stop = motion.on("change", setValue);
  let running: ReturnType<typeof animate> | undefined;
  createEffect(on(target, next => {
    running?.stop();
    running = animate(motion, next, { type: "spring", visualDuration: seconds, bounce: 0, restDelta: 0.01, restSpeed: 0.1 });
  }, { defer: true }));
  onCleanup(() => { running?.stop(); stop(); });
  return value;
}
