import { onCleanup } from "solid-js";

// Открытые слои, новые в конце: слой над другим считается его частью для щелчков, Escape закрывает только верхний
const layers: HTMLElement[] = [];
type Trigger = HTMLElement | undefined | (() => HTMLElement | undefined);

/** Вызывать в onMount: закрывает слой щелчком мимо и по Escape. `pinned` — слой сам следует за окном и прокруткой, они его не закрывают. */
export function closeOnOutside(layer: HTMLElement, trigger: Trigger, onClose: () => void, pinned = false) {
  layers.push(layer);
  const inside = (target: Node) => layer.contains(target) || layers.slice(layers.indexOf(layer) + 1).some(upper => upper.contains(target));
  const own = (target: Node) => inside(target) || !!(typeof trigger === "function" ? trigger() : trigger)?.contains(target);
  const outside = (event: MouseEvent) => { if (!layer.inert && !own(event.target as Node)) onClose(); };
  // Правая кнопка срабатывает на отпускание, там же открывается новое меню: нажатие само по себе ничего не закрывает
  const press = (event: PointerEvent) => { if (event.button !== 2) outside(event); };
  const escape = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || layers.findLast(item => !item.inert) !== layer) return;
    event.stopImmediatePropagation();
    onClose();
  };
  const scroll = (event: Event) => { if (!inside(event.target as Node)) onClose(); };
  window.addEventListener("pointerdown", press, true);
  window.addEventListener("contextmenu", outside, true);
  window.addEventListener("keydown", escape, true);
  if (!pinned) {
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("resize", onClose);
  }
  onCleanup(() => {
    layers.splice(layers.indexOf(layer), 1);
    window.removeEventListener("pointerdown", press, true);
    window.removeEventListener("contextmenu", outside, true);
    window.removeEventListener("keydown", escape, true);
    window.removeEventListener("scroll", scroll, true);
    window.removeEventListener("resize", onClose);
  });
}
