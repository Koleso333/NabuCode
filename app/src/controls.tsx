import { attachHover } from "./hover";
import { createEffect, createSignal, untrack, onCleanup, onMount, Show, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { tr } from "./i18n";

// Оставляем содержимое до конца затухания, но сразу отключаем ввод.
export function createPicker<T>(active: () => T | null) {
  const [shown, setShown] = createSignal<T | null>(null);
  createEffect(() => {
    const next = active();
    if (next !== null || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      setShown(() => next);
      return;
    }
    if (untrack(shown) === null) return;
    const timer = window.setTimeout(() => setShown(null), 140);
    onCleanup(() => clearTimeout(timer));
  });
  return shown;
}

export function Glyph(props: { name: string; size?: number; color?: string }) {
  const size = () => props.size ?? 18;
  return props.name === "explorer"
    ? <img class="glyph" src={`${import.meta.env.BASE_URL}icons/explorer.svg`} width={size()} height={size()} alt="" draggable={false} />
    : <span class="glyph glyph-mask" style={{ width: `${size()}px`, height: `${size()}px`, color: props.color, "mask-image": `url('${import.meta.env.BASE_URL}icons/${props.name}.svg')`, "-webkit-mask-image": `url('${import.meta.env.BASE_URL}icons/${props.name}.svg')` }} aria-hidden="true" />;
}

export function Press(props: {
  label: string; children: JSX.Element; onClick?: () => void; class?: string;
  selected?: boolean; disabled?: boolean; title?: string; style?: JSX.CSSProperties; panelTrigger?: string;
  variant?: "primary"; onContextMenu?: JSX.EventHandlerUnion<HTMLButtonElement, MouseEvent>; onPointerEnter?: () => void;
}) {
  let button!: HTMLButtonElement;
  onMount(() => {
    if (button.closest(".coder-menu") || !button.closest(".composer-area, .chat-sidebar, .picker")) return;
    button.classList.add("animated-press");
    onCleanup(attachHover(button));
  });
  return <button ref={button} type="button" class={`press ${props.class || ""}`} classList={{ selected: props.selected }}
    aria-label={props.label} title={props.title ?? props.label} disabled={props.disabled || !props.onClick}
    data-panel-trigger={props.panelTrigger} data-variant={props.variant} style={props.style} onClick={() => props.onClick?.()}
    onContextMenu={props.onContextMenu} onPointerEnter={() => props.onPointerEnter?.()}>{props.children}</button>;
}

export function IconButton(props: {
  name: string; label: string; onClick?: () => void; size?: number; width?: number; class?: string; selected?: boolean;
  onContextMenu?: JSX.EventHandlerUnion<HTMLButtonElement, MouseEvent>;
}) {
  return <Press label={props.label} class={`icon-button ${props.class ?? ""}`} onClick={props.onClick} selected={props.selected} onContextMenu={props.onContextMenu}
    style={{ width: `${props.width ?? 31}px` }}><Glyph name={props.name} size={props.size ?? 18} /></Press>;
}

export function SidebarRow(props: {
  title: string; onClick?: () => void; icon?: string; tail?: JSX.Element; selected?: boolean; large?: boolean;
  onContextMenu?: JSX.EventHandlerUnion<HTMLButtonElement, MouseEvent>;
}) {
  return <Press label={props.title} onClick={props.onClick} class={`sidebar-row ${props.large ? "large" : ""}`} selected={props.selected} onContextMenu={props.onContextMenu}>
    <Show when={props.icon}><span class="sidebar-row-icon"><Glyph name={props.icon!} size={props.large ? 20 : 18} /></span></Show>
    <span class="truncate">{props.title}</span>{props.tail}
  </Press>;
}

export function SearchField(props: { value: string; placeholder: string; onInput: (value: string) => void; onEnter?: () => void; inputRef?: (input: HTMLInputElement) => void; class?: string }) {
  return <div class={`selector-search ${props.class ?? ""}`}><Glyph name="magnifying-glass" size={16} />
    <input ref={props.inputRef} type="search" aria-label={props.placeholder} placeholder={props.placeholder}
      value={props.value} onInput={event => props.onInput(event.currentTarget.value)}
      onKeyDown={event => { if (event.key === "Enter") props.onEnter?.(); }} />
  </div>;
}

// loading: a partial ring spins clockwise as a busy indicator
export function Ring(props: { fraction: number; size?: number; loading?: boolean }) {
  const size = () => props.size ?? 17;
  const center = () => size() / 2;
  const radius = () => center() - 1;
  const circumference = () => 2 * Math.PI * radius();
  return <svg class="ring" classList={{ loading: props.loading }} width={size()} height={size()} viewBox={`0 0 ${size()} ${size()}`} aria-hidden="true">
    <circle cx={center()} cy={center()} r={radius()} fill="none" stroke="var(--input-outline)" stroke-width="2" />
    <circle cx={center()} cy={center()} r={radius()} fill="none" stroke="var(--text)" stroke-width="2"
      stroke-dasharray={`${Math.min(1, Math.max(0, props.fraction)) * circumference()} ${circumference()}`}
      transform={`rotate(-90 ${center()} ${center()})`} />
  </svg>;
}

// Call inside onMount: closes on outside click, Escape, outer scroll and resize
// Open popups, newest last: a popup opened over another (a choice in a dialog) is part of it for clicks, and Escape closes only the top one
const layers: HTMLElement[] = [];

export function closeOnOutside(menu: HTMLElement, trigger: HTMLElement | undefined, onClose: () => void) {
  layers.push(menu);
  const inside = (target: Node) => menu.contains(target) || layers.slice(layers.indexOf(menu) + 1).some(layer => layer.contains(target));
  const outside = (event: PointerEvent) => { if (!inside(event.target as Node) && !trigger?.contains(event.target as Node)) onClose(); };
  const escape = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || layers.findLast(layer => !layer.inert) !== menu) return;
    event.stopImmediatePropagation();
    onClose();
  };
  const scroll = (event: Event) => { if (!inside(event.target as Node)) onClose(); };
  window.addEventListener("pointerdown", outside, true);
  window.addEventListener("keydown", escape, true);
  window.addEventListener("scroll", scroll, true);
  window.addEventListener("resize", onClose);
  onCleanup(() => {
    layers.splice(layers.indexOf(menu), 1);
    window.removeEventListener("pointerdown", outside, true);
    window.removeEventListener("keydown", escape, true);
    window.removeEventListener("scroll", scroll, true);
    window.removeEventListener("resize", onClose);
  });
}

// Use as ref on a scroller: the bottom padding is dropped while the content fits without it, so it never scrolls by the padding alone;
// "at-end" marks the scroller when nothing is left below
export function fitScroll(scroller: HTMLElement) {
  const check = () => {
    const padding = scroller.classList.contains("fits") ? 0 : parseFloat(getComputedStyle(scroller).paddingBottom);
    scroller.classList.toggle("fits", scroller.scrollHeight - padding <= scroller.clientHeight);
    scroller.classList.toggle("at-end", scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 1);
  };
  const resizes = new ResizeObserver(check);
  const mutations = new MutationObserver(() => {
    for (const child of scroller.children) resizes.observe(child);
    check();
  });
  resizes.observe(scroller);
  for (const child of scroller.children) resizes.observe(child);
  mutations.observe(scroller, { childList: true, subtree: true, characterData: true });
  scroller.addEventListener("scroll", check, { passive: true });
  onMount(check);
  onCleanup(() => { resizes.disconnect(); mutations.disconnect(); });
}

// Opens at the cursor, shifted to stay inside the window; a press on `trigger` is left to the trigger to toggle
export function ContextMenu(props: { x: number; y: number; label: string; onClose: () => void; children: JSX.Element; trigger?: HTMLElement }) {
  const [position, setPosition] = createSignal({ left: props.x, top: props.y });
  let menu!: HTMLDivElement;
  onMount(() => {
    const margin = 8;
    setPosition({
      left: Math.max(margin, Math.min(props.x, innerWidth - menu.offsetWidth - margin)),
      top: Math.max(margin, Math.min(props.y, innerHeight - menu.offsetHeight - margin)),
    });
    closeOnOutside(menu, props.trigger, props.onClose);
  });
  return <Portal><div ref={menu} class="context-menu" role="menu" aria-label={props.label} style={{ left: `${position().left}px`, top: `${position().top}px` }}>
    {props.children}
  </div></Portal>;
}

// Opens under the anchor, right edges aligned; flips above when there is no room below
export function Popover(props: { anchor: HTMLElement; title: string; onClose: () => void; children: JSX.Element }) {
  const [position, setPosition] = createSignal({ left: 0, top: 0 });
  let card!: HTMLDivElement;
  onMount(() => {
    const margin = 8, gap = 4;
    const anchor = props.anchor.getBoundingClientRect();
    const below = anchor.bottom + gap;
    setPosition({
      left: Math.max(margin, Math.min(anchor.right - card.offsetWidth, innerWidth - card.offsetWidth - margin)),
      top: below + card.offsetHeight + margin > innerHeight ? Math.max(margin, anchor.top - gap - card.offsetHeight) : below,
    });
    closeOnOutside(card, props.anchor, props.onClose);
  });
  return <Portal><div ref={card} class="popover" role="dialog" aria-label={props.title} style={{ left: `${position().left}px`, top: `${position().top}px` }}>
    <div class="popover-head"><span class="truncate">{props.title}</span><IconButton name="close" label={tr().common.close} size={14} width={22} onClick={props.onClose} /></div>
    <div class="popover-body">{props.children}</div>
  </div></Portal>;
}

export function MenuItem(props: { icon: string; label: string; onClick: () => void }) {
  return <button type="button" role="menuitem" onClick={() => props.onClick()}><span class="context-menu-icon"><Glyph name={props.icon} size={16} /></span>{props.label}</button>;
}

// Closes on a click outside when onClose is given; a close button is drawn for onCloseButton
export function Dialog(props: {
  title: string; titleExtra?: JSX.Element; role?: "dialog" | "alertdialog"; class?: string; onClose?: () => void; onCloseButton?: () => void; children: JSX.Element
}) {
  let card!: HTMLDivElement;
  onMount(() => {
    if (props.onClose) closeOnOutside(card, undefined, props.onClose);
    card.querySelector<HTMLElement>(".confirm-actions button:last-child")?.focus();
  });
  return <Portal><div class="dialog-backdrop">
    <div ref={card} class={`confirm-dialog panel-frame ${props.class ?? ""}`} role={props.role ?? "dialog"} aria-modal="true" aria-label={props.title}>
      <div class="dialog-head"><div class="dialog-title"><h2>{props.title}</h2>{props.titleExtra}</div>
        <Show when={props.onCloseButton}>{close => <IconButton name="close" label={tr().common.close} size={14} width={22} onClick={close()} />}</Show>
      </div>
      {props.children}
    </div>
  </div></Portal>;
}

export function ConfirmDialog(props: { title: string; description: string; action: string; cancel?: string; danger?: boolean; onConfirm: () => void; onClose: () => void }) {
  const cancel = () => props.cancel ?? tr().common.cancel;
  return <Dialog title={props.title} role="alertdialog" onClose={props.onClose}>
    <p>{props.description}</p>
    <div class="confirm-actions">
      <Press label={cancel()} class="confirm-button" onClick={props.onClose}>{cancel()}</Press>
      <button type="button" class="press confirm-button" data-variant={props.danger ? "danger" : "primary"} onClick={() => { props.onConfirm(); props.onClose(); }}>{props.action}</button>
    </div>
  </Dialog>;
}
