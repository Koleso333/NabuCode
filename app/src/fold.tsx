import { createEffect, createSignal, on, onCleanup, untrack, type JSX } from "solid-js";
const easeOut = (t: number) => 1 - Math.pow(1 - t, 3);

// Строки появляются и пропадают складкой по высоте, как HUD в Photon
const FOLD_MS = 442;
const unease = (value: number) => 1 - Math.cbrt(1 - value);

export type FoldState<T> = { item: T; weight: number; target: number };

// Ход по ease-out в сторону движения; разворот посреди хода продолжается с того же веса
function advance(weight: number, opening: boolean, delta: number) {
  if (opening) { const phase = unease(weight) + delta; return phase >= 1 ? 1 : easeOut(phase); }
  const phase = unease(1 - weight) + delta;
  return phase >= 1 ? 0 : 1 - easeOut(phase);
}

// Ушедшие строки остаются на своём месте (после ближайшей оставшейся), пока не сложатся
function merge<T extends { key: string }>(folds: FoldState<T>[], items: T[]) {
  const old = new Map(folds.map(fold => [fold.item.key, fold]));
  const keys = new Set(items.map(item => item.key));
  const leaving = new Map<string | undefined, FoldState<T>[]>();
  let anchor: string | undefined;
  for (const fold of folds) {
    if (keys.has(fold.item.key)) { anchor = fold.item.key; continue; }
    fold.target = 0;
    leaving.set(anchor, [...(leaving.get(anchor) ?? []), fold]);
  }
  const next = [...(leaving.get(undefined) ?? [])];
  for (const item of items) {
    const fold = old.get(item.key);
    next.push(fold ? Object.assign(fold, { item, target: 1 }) : { item, weight: 0, target: 1 });
    next.push(...(leaving.get(item.key) ?? []));
  }
  return next;
}

// Список с весами строк 0..1; строки, что были при создании, сразу полные
export function createFolds<T extends { key: string }>(items: () => T[]) {
  let folds: FoldState<T>[] = untrack(items).map(item => ({ item, weight: 1, target: 1 }));
  const [list, setList] = createSignal(folds, { equals: false });
  let frame = 0, last = 0;

  const step = (now: number) => {
    const delta = Math.min(0.1, (now - last) / FOLD_MS);
    last = now;
    let moving = false;
    for (const fold of folds) {
      if (fold.weight === fold.target) continue;
      fold.weight = advance(fold.weight, fold.target === 1, delta);
      moving ||= fold.weight !== fold.target;
    }
    folds = folds.filter(fold => fold.target || fold.weight > 0);
    setList(folds);
    frame = moving ? requestAnimationFrame(step) : 0;
  };

  createEffect(on(items, next => {
    folds = merge(folds, next);
    setList(folds);
    if (!frame) { last = performance.now(); frame = requestAnimationFrame(step); }
  }, { defer: true }));
  onCleanup(() => cancelAnimationFrame(frame));
  return list;
}

// Слот высотой height·weight: содержимое сжато по высоте к верху слота
export function Fold(props: { height: number; weight: number; leaving: boolean; children: JSX.Element }) {
  let inner!: HTMLDivElement;
  createEffect(() => {
    const weight = props.weight;
    inner.style.transform = weight < 1 ? `scaleY(${weight})` : "";
  });
  return (
    <div class="fold" classList={{ leaving: props.leaving }} style={{ height: `${props.height * props.weight}px`, opacity: props.weight < 1 ? props.weight : undefined }}>
      <div ref={inner} class="fold-inner" style={{ height: `${props.height}px` }}>{props.children}</div>
    </div>
  );
}
