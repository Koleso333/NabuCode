import { createMemo, createSignal, For, onMount, Show } from "solid-js";
import { tr } from "./i18n";
import { fitScroll, Glyph, IconButton, Press, SearchField } from "./controls";

export function Selector<T>(props: {
  items: T[]; selected?: T; name: (item: T) => string; details: (item: T) => string;
  icon: string; kind: "project" | "branch";
  onSelect: (item: T) => void; onAction?: () => void; error?: string;
}) {
  const [query, setQuery] = createSignal("");
  const filtered = createMemo(() => props.items.filter(item => `${props.name(item)} ${props.details(item)}`.toLowerCase().includes(query().trim().toLowerCase())));
  let searchInput!: HTMLInputElement;
  const duplicate = (item: T) => props.kind === "project" && props.items.some(other => other !== item && props.name(other) === props.name(item));
  onMount(() => searchInput.focus());
  const placeholder = { project: tr().selector.searchProjects, branch: tr().selector.searchBranches }[props.kind];
  return <div class="popup selector picker panel-frame project-popup">
    <div class="selector-head">
      <SearchField inputRef={input => searchInput = input} value={query()} onInput={setQuery}
        onEnter={() => { if (filtered().length === 1) props.onSelect(filtered()[0]); }} placeholder={placeholder} />
      <Show when={props.onAction}>
        <IconButton name="plus" label={tr().selector.addProject} width={32} onClick={props.onAction} />
      </Show>
    </div>
    <Show when={props.error}><div class="selector-error" title={props.error}>{props.error}</div></Show>
    <div ref={fitScroll} class="selector-list">
      <Show when={filtered().length > 0} fallback={<div class="empty-search">{tr().common.nothingFound}</div>}>
        <For each={filtered()}>{item => <Press label={props.name(item)} title={props.details(item) || props.name(item)} class="selector-row" onClick={() => props.onSelect(item)}>
              <Glyph name={props.icon} size={16} />
              <span class="truncate">{props.name(item)}</span>
              <Show when={duplicate(item)}><span class="project-path truncate">{props.details(item)}</span></Show>
              <Show when={item === props.selected}><Glyph name="check-small" size={15} /></Show>
            </Press>}</For>
      </Show>
    </div>
  </div>;
}
