import { createEffect, on, onCleanup, onMount, type JSX } from "solid-js";
import { animate, type AnimationPlaybackControls } from "motion";
import { IconButton } from "./button";
import { Pressable } from "./pressable";
import "./tab.css";

/** Вкладка с крестиком: терминалы, страницы браузера. Средняя кнопка мыши тоже закрывает. */
export function Tab(props: { id: string; label: string; selected: boolean; icon?: JSX.Element; closeLabel: string; onClick: () => void; onClose: () => void }) {
  let box!: HTMLDivElement;
  return <div ref={box} class="tab" classList={{ chosen: props.selected }} data-id={props.id} title={props.label} onAuxClick={event => { if (event.button === 1) props.onClose(); }}>
    <Pressable label={props.label} role="tab" class="tab-face" area={() => box} selected={props.selected} onClick={props.onClick}>
      {props.icon}<span class="tab-label ellipsis">{props.label}</span>
    </Pressable>
    <IconButton size="small" icon="grid/close" label={props.closeLabel} onClick={props.onClose} />
  </div>;
}

const FADE = 16;

/** Ряд вкладок: не влезли — прокручивается колесом, края тают, выбранная вкладка всегда на виду. */
export function TabStrip(props: { selected?: string; class?: string; children: JSX.Element }) {
  let strip!: HTMLDivElement;
  let running: AnimationPlaybackControls | undefined;
  let goal = 0;
  const end = () => strip.scrollWidth - strip.clientWidth;
  const sync = () => {
    strip.style.setProperty("--fade-left", `${Math.min(FADE, strip.scrollLeft)}px`);
    strip.style.setProperty("--fade-right", `${Math.max(0, Math.min(FADE, end() - strip.scrollLeft))}px`);
  };
  const scrollTo = (left: number) => {
    goal = Math.round(Math.max(0, Math.min(left, end())));
    running?.stop();
    running = animate(strip.scrollLeft, goal, { type: "spring", visualDuration: 0.2, bounce: 0, onUpdate: next => { strip.scrollLeft = Math.round(next); }, onComplete: () => { running = undefined; } });
  };
  const wheel = (event: WheelEvent) => {
    // Движение вбок от тачпада браузер прокручивает сам
    if (!event.deltaY || Math.abs(event.deltaX) > Math.abs(event.deltaY) || end() <= 0) return;
    event.preventDefault();
    scrollTo((running ? goal : strip.scrollLeft) + event.deltaY * (event.deltaMode ? 32 : 1));
  };
  const reveal = () => {
    const tab = [...strip.children].find(child => (child as HTMLElement).dataset.id === props.selected) as HTMLElement | undefined;
    if (!tab) return;
    const left = tab.offsetLeft, right = left + tab.offsetWidth;
    if (left - FADE < strip.scrollLeft) scrollTo(left - FADE);
    else if (right + FADE > strip.scrollLeft + strip.clientWidth) scrollTo(right + FADE - strip.clientWidth);
  };
  createEffect(on(() => props.selected, () => requestAnimationFrame(reveal)));
  onMount(() => {
    const sizes = new ResizeObserver(sync);
    sizes.observe(strip);
    const tabs = new MutationObserver(sync);
    tabs.observe(strip, { childList: true });
    strip.addEventListener("wheel", wheel, { passive: false });
    onCleanup(() => { sizes.disconnect(); tabs.disconnect(); running?.stop(); });
  });
  return <div ref={strip} class={`tab-strip ${props.class ?? ""}`} role="tablist" onScroll={sync}>{props.children}</div>;
}
