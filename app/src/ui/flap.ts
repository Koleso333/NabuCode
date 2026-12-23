// Створка: слой поворачивается вокруг петли с перспективой, петля у того, что его открыло.
// В покое transform снят: текст стоит на целых пикселях
const OMEGA = 13;
const START_SPEED = 0.6 * OMEGA;
export const PERSPECTIVE = 900;
// Прозрачность доходит до 1 на этой доле раскрытия
const FADE_UNTIL = 0.8;

export type FlapSide = "up" | "down" | "corner" | "left" | "right";
const AXES = { up: [1, 0], down: [-1, 0], corner: [-Math.SQRT1_2, Math.SQRT1_2], left: [0, 1], right: [0, -1] } as const;
const HINGES = { up: "50% 100%", down: "50% 0", corner: "0 0", left: "0 50%", right: "100% 50%" } as const;

// Пружина с критическим затуханием: без перелёта
const ease = (t: number) => t <= 0 ? 0 : 1 - Math.exp(-OMEGA * t) * (1 + (OMEGA - START_SPEED) * t);
export const fadeOf = (progress: number) => { const t = Math.min(1, progress / FADE_UNTIL); return t * t * (3 - 2 * t); };

export const calmMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
export const angleAt = (progress: number) => Math.PI / 2 * (1 - progress);
export const progressAt = (angle: number) => 1 - angle / (Math.PI / 2);
/** Ход складки и панели: дольше, чем у попапа, без перелёта. */
export const FOLD_SPRING = { type: "spring", visualDuration: 0.34, bounce: 0, restDelta: 0.0005, restSpeed: 0.01 } as const;
/** Какую долю своей высоты size занимает на экране створка, повёрнутая на angle. */
export const shareOf = (angle: number, size: number, depth: number) => Math.cos(angle) * depth / (depth + size * Math.sin(angle));
/** Обратное: угол, при котором створка занимает долю share. */
export function angleOf(share: number, size: number, depth: number) {
  const lean = Math.atan2(share * size, depth);
  return Math.acos(Math.min(1, share * Math.cos(lean))) - lean;
}

/** Створка, повёрнутая вокруг своей петли. */
export function tilt(side: FlapSide, angle: number, depth: number) {
  const [x, y] = AXES[side];
  return { "transform-origin": HINGES[side], transform: `perspective(${depth}px) rotate3d(${x}, ${y}, 0, ${angle}rad)` };
}

/** depth — перспектива: у мелкого блока она ближе, иначе наклон не виден. */
export function createFlap(element: HTMLElement, side: () => FlapSide, depth = PERSPECTIVE) {
  let progress = 0, from = 0, target = 0, startedAt = 0, frame = 0;
  let closed: (() => void) | undefined;

  const paint = () => {
    const { style } = element;
    style.opacity = progress === 1 ? "" : String(fadeOf(progress));
    if (progress === 1) { style.transform = ""; style.removeProperty("--shade"); return; }
    const theta = angleAt(progress);
    const place = tilt(side(), theta, depth);
    style.transformOrigin = place["transform-origin"];
    style.transform = place.transform;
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
    if (calmMotion()) { progress = target = next; paint(); if (!next) closed?.(); return; }
    target = next;
    from = progress;
    startedAt = performance.now();
    paint();
    if (!frame) frame = requestAnimationFrame(step);
  };

  // Меню переставили в другое место: раскрывается заново
  const restart = () => { progress = 0; move(1); };

  // Блок уже был показан: стоит раскрытым
  const stay = () => { progress = target = 1; };

  return { open: () => move(1), stay, restart, close: (onClosed: () => void) => move(0, onClosed), stop: () => cancelAnimationFrame(frame) };
}
