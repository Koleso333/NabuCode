import { createEffect, createMemo, createSignal, on, onMount, Show, type JSX } from "solid-js";
import { wholeWidth } from "./label";
import { Portal } from "solid-js/web";
import { animate, type AnimationPlaybackControls } from "motion";
import { IconButton } from "./button";
import { closeOnOutside } from "./layers";
import { Shadow } from "./shadow";
import "./dialog.css";

type DialogProps = {
  open: boolean; title: string; width?: number;
  /** Рядом с заголовком: скопировать почту */
  extra?: JSX.Element;
  /** Подпись крестика справа сверху, без неё его нет */
  closeLabel?: string;
  /** Щелчок мимо не закрывает: идёт установка */
  firm?: boolean;
  onClose: () => void; actions?: JSX.Element; children: JSX.Element;
};

/** Последнее непустое значение: окно доигрывает закрытие с прежним содержимым. */
export function lasting<T>(value: () => T | null | undefined | false) {
  return createMemo<T | undefined>(last => value() || last);
}

/** Кнопки окна: тихие слева, главная последняя. */
export function DialogActions(props: { note?: string; children: JSX.Element }) {
  return <div class="dialog-actions"><Show when={props.note}><span class="dialog-note">{props.note}</span></Show>{props.children}</div>;
}

/** Окно по центру с затемнением. */
export function Dialog(props: DialogProps) {
  const [shown, setShown] = createSignal(false);
  createEffect(() => { if (props.open) setShown(true); });
  return <Show when={shown()}><Portal><DialogLayer {...props} onClosed={() => setShown(false)} /></Portal></Show>;
}

function DialogLayer(props: DialogProps & { onClosed: () => void }) {
  let back!: HTMLDivElement;
  let card!: HTMLDivElement;
  let motion: AnimationPlaybackControls | undefined;
  let progress = 0;
  const paint = (value: number) => {
    progress = value;
    back.style.opacity = String(value);
    card.style.scale = value === 1 ? "" : String(0.97 + 0.03 * value);
  };
  onMount(() => {
    card.querySelector<HTMLElement>(".dialog-actions .pressable:last-child")?.focus();
    closeOnOutside(card, undefined, () => { if (!props.firm) props.onClose(); }, true);
    createEffect(on(() => props.open, open => {
      motion?.stop();
      back.inert = !open;
      card.inert = !open;
      const current = motion = animate(progress, open ? 1 : 0, { duration: 0.2, ease: [0.22, 1, 0.36, 1], onUpdate: paint });
      void current.finished.then(() => { if (motion === current && !open) props.onClosed(); });
    }));
  });
  return <div ref={back} class="dialog-back" style={{ opacity: 0 }}>
    <div ref={card} class="dialog-card" role="dialog" aria-modal="true" aria-label={props.title} style={{ width: `${props.width ?? 360}px` }}>
      <Shadow />
      <h2><span ref={wholeWidth}>{props.title}</span>{props.extra}</h2>
      <Show when={props.closeLabel}>{label => <IconButton icon="grid/close" label={label()} onClick={() => props.onClose()} />}</Show>
      <div class="dialog-body">{props.children}</div>
      <Show when={props.actions}><DialogActions>{props.actions}</DialogActions></Show>
    </div>
  </div>;
}
