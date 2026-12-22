// Створка: слой поворачивается вокруг петли с перспективой, петля у того, что его открыло.
// В покое transform снят: текст стоит на целых пикселях
const OMEGA = 13;
const START_SPEED = 0.6 * OMEGA;
const PERSPECTIVE = 900;
// Прозрачность доходит до 1 на этой доле раскрытия
const FADE_UNTIL = 0.8;

export type FlapSide = "up" | "down" | "corner";
const AXES = { up: [1, 0], down: [-1, 0], corner: [-Math.SQRT1_2, Math.SQRT1_2] } as const;

// Пружина с критическим затуханием: без перелёта
const ease = (t: number) => t <= 0 ? 0 : 1 - Math.exp(-OMEGA * t) * (1 + (OMEGA - START_SPEED) * t);
const fadeOf = (progress: number) => { const t = Math.min(1, progress / FADE_UNTIL); return t * t * (3 - 2 * t); };

export function createFlap(element: HTMLElement, side: () => FlapSide) {
  let progress = 0, from = 0, target = 0, startedAt = 0, frame = 0;
  let closed: (() => void) | undefined;

  const paint = () => {
    const { style } = element;
    style.opacity = progress === 1 ? "" : String(fadeOf(progress));
    if (progress === 1) { style.transform = ""; style.removeProperty("--shade"); return; }
    const theta = Math.PI / 2 * (1 - progress);
    const hinge = side() === "up" ? "50% 100%" : side() === "down" ? "50% 0" : "0 0";
    const [x, y] = AXES[side()];
    style.transformOrigin = hinge;
    style.transform = `perspective(${PERSPECTIVE}px) rotate3d(${x}, ${y}, 0, ${theta}rad)`;
    style.setProperty("--shade", (0.35 * Math.sin(theta)).toFixed(4));
  };

  const step = (now: number) => {
    progress = from + (target - from) * ease((now - startedAt) / 1000);
    const settled = Math.abs(target - progress) < 1 / 4096 || (target === 0 && fadeOf(progress) < 1 / 512);
    if (settled) progress = target;
    paint();
    frame = settled ? 0 : requestAnimationFrame(step);
    if (settled && target === 0) closed?.();
  };

  // Прерванная анимация продолжается с текущего раскрытия
  const move = (next: number, onClosed?: () => void) => {
    closed = onClosed;
    element.inert = next === 0;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) { progress = target = next; paint(); if (!next) closed?.(); return; }
    target = next;
    from = progress;
    startedAt = performance.now();
    paint();
    if (!frame) frame = requestAnimationFrame(step);
  };

  // Меню переставили в другое место: раскрывается заново
  const restart = () => { progress = 0; move(1); };

  return { open: () => move(1), restart, close: (onClosed: () => void) => move(0, onClosed), stop: () => cancelAnimationFrame(frame) };
}
