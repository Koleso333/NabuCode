import { For, Show } from "solid-js";
import "./meter.css";

export type MeterPart = { weight: number; color: string };

/** Полоса заполнения; parts делит заполненное на цветные доли, marker — отметка 0..1. */
export function Meter(props: { fraction: number; marker?: number; parts?: MeterPart[]; warning?: boolean }) {
  const width = () => `round(${Math.min(1, Math.max(0, props.fraction)) * 100}%, 1px)`;
  return <div class="meter-track">
    <div class="meter-taken" classList={{ warning: props.warning }} style={{ width: width() }}>
      <For each={props.parts}>{part => <i style={{ flex: `${part.weight} 0 0`, background: part.color }} />}</For>
    </div>
    <Show when={props.marker !== undefined}><i class="meter-mark" style={{ left: `${props.marker! * 100}%` }} /></Show>
  </div>;
}
