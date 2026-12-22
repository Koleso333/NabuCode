import type { JSX } from "solid-js";
import { iconMarkup } from "./ui/icon";
import { closeOnOutside } from "./ui/layers";
import { Pressable } from "./ui";

export { closeOnOutside };

export function Glyph(props: { name: string; size?: number; color?: string }) {
  const size = () => `${props.size ?? 18}px`;
  return <span class="glyph" style={{ width: size(), height: size(), color: props.color }} innerHTML={iconMarkup(props.name)} aria-hidden="true" />;
}

export function Press(props: {
  label: string; children: JSX.Element; onClick?: () => void; class?: string;
  selected?: boolean; disabled?: boolean; title?: string; style?: JSX.CSSProperties; panelTrigger?: string;
  onContextMenu?: (event: MouseEvent) => void;
}) {
  return <Pressable label={props.label} title={props.title ?? props.label} class={`press ${props.class ?? ""}`} selected={props.selected} disabled={props.disabled || !props.onClick}
    style={props.style} panel={props.panelTrigger} onClick={() => props.onClick?.()} onMenu={props.onContextMenu}>{props.children}</Pressable>;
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
