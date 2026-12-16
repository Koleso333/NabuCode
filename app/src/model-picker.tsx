import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { Glyph, IconButton, Press, SearchField } from "./controls";
import { createFolds, Fold } from "./fold";
import { tr } from "./i18n";
import { keyOf } from "./composer-model";
import type { Model } from "./data";

const CHUNK = 10;
type Group = { id: string; name: string; models: Model[] };

// Поиск, раскрытые группы и прокрутка живут, пока открыто приложение: попап открывается как был
const [search, setSearch] = createSignal("");
const [shownCounts, setShownCounts] = createSignal<Record<string, number>>({});
let savedScroll = 0;

// Старые модели идут после новых своего провайдера
function groupsOf(list: Model[]): Group[] {
  const groups = new Map<string, Group>();
  for (const model of list) {
    const group = groups.get(model.provider.id) ?? { id: model.provider.id, name: model.provider.name, models: [] };
    group.models.push(model);
    groups.set(group.id, group);
  }
  return [...groups.values()].map(group => ({ ...group, models: [...group.models.filter(model => !model.older), ...group.models.filter(model => model.older)] }));
}

// Строки списка: создаются только видимые, иначе первая буква поиска строит сотни строк за кадр
type Item =
  | { key: string; kind: "head"; group: Group }
  | { key: string; kind: "model"; model: Model }
  | { key: string; kind: "more"; group: Group; rest: number }
  | { key: string; kind: "empty" };
const HEIGHTS = { head: 28, model: 30, more: 30, empty: 30 };
// Запас строк над и под видимой частью, в пикселях
const OVERSCAN = 240;

export function ModelPicker(props: { items: Model[]; selected?: Model; onSelect: (model: Model) => void; onAction?: () => void }) {
  let list!: HTMLDivElement;
  const [scrollTop, setScrollTop] = createSignal(savedScroll);
  const [viewHeight, setViewHeight] = createSignal(0);
  const query = () => search().trim().toLowerCase();
  // Строка поиска модели собирается один раз на список
  const searchable = createMemo(() => props.items.map(model => ({ model, text: `${model.name} ${model.provider.name}`.toLowerCase() })));
  const groups = createMemo(() => {
    const words = query();
    return groupsOf(words ? searchable().filter(entry => entry.text.includes(words)).map(entry => entry.model) : props.items);
  });
  // В поиске видны все совпадения, без «Ещё»
  const shownOf = (group: Group) => query() ? group.models.length : Math.min(group.models.length, shownCounts()[group.id] ?? CHUNK);
  const showMore = (id: string) => setShownCounts({ ...shownCounts(), [id]: (shownCounts()[id] ?? CHUNK) + CHUNK });

  // Те же строки сохраняют объект между пересчётами: For не пересоздаёт их при наборе
  const known = new Map<string, Item>();
  const reuse = <T extends Item>(item: T): T => {
    const old = known.get(item.key);
    if (old && (old.kind !== "model" || (item.kind === "model" && old.model === item.model)) && (old.kind !== "more" || (item.kind === "more" && old.rest === item.rest))) return old as T;
    known.set(item.key, item);
    return item;
  };
  const items = createMemo(() => {
    const items: Item[] = [];
    const add = (item: Item) => items.push(reuse(item));
    for (const group of groups()) {
      add({ key: `head ${group.id}`, kind: "head", group });
      const shown = shownOf(group);
      for (const model of group.models.slice(0, shown)) add({ key: `model ${group.id} ${model.id}`, kind: "model", model });
      if (group.models.length > shown) add({ key: `more ${group.id}`, kind: "more", group, rest: group.models.length - shown });
    }
    if (!items.length) add({ key: "empty", kind: "empty" });
    return items;
  });
  // Высота строки — по её весу складки: высота панели меняется вместе со строками
  const folds = createFolds(items);
  const layout = createMemo(() => {
    const items: { item: Item; top: number; height: number }[] = [];
    const states = new Map<string, { weight: number; target: number }>();
    let top = 0;
    for (const fold of folds()) {
      const height = HEIGHTS[fold.item.kind] * fold.weight;
      items.push({ item: fold.item, top, height });
      states.set(fold.item.key, fold);
      top += height;
    }
    return { items, states, height: top };
  });
  const visible = createMemo(() => {
    const from = scrollTop() - OVERSCAN, to = scrollTop() + viewHeight() + OVERSCAN;
    const { items } = layout();
    let first = items.findIndex(entry => entry.top + entry.height > from);
    if (first < 0) first = items.length;
    let last = first;
    while (last < items.length && items[last].top < to) last++;
    return { items: items.slice(first, last).map(entry => entry.item), before: items[first]?.top ?? layout().height, after: layout().height - (items[last]?.top ?? layout().height) };
  });


  let input!: HTMLInputElement;
  const pickFirst = () => {
    const first = groups()[0]?.models[0];
    if (first) props.onSelect(first);
  };
  const changeSearch = (text: string) => {
    if (text === search()) return;
    setSearch(text);
    list.scrollTop = 0;
    setScrollTop(0);
  };
  const scrolled = () => { savedScroll = list.scrollTop; setScrollTop(list.scrollTop); };

  onMount(() => {
    setViewHeight(list.clientHeight);
    list.scrollTop = savedScroll;
    const observer = new ResizeObserver(() => setViewHeight(list.clientHeight));
    observer.observe(list);
    input.focus();
    onCleanup(() => observer.disconnect());
  });

  function modelRow(model: Model) {
    const current = () => !!props.selected && keyOf(model) === keyOf(props.selected);
    return <Press class="selector-row" label={model.name} title={model.provider.name + " · " + model.name} onClick={() => props.onSelect(model)}>
      <Glyph name={model.provider.icon} size={16} /><span class="truncate">{model.name}</span>
      <Show when={current()}><Glyph name="check-small" size={16} /></Show>
    </Press>;
  }

  return <div class="popup picker selector panel-frame model-popup">
    <div class="selector-head">
      <SearchField inputRef={element => input = element} value={search()} onInput={changeSearch}
        onEnter={pickFirst} placeholder={tr().selector.searchModels} />
      <Show when={props.onAction}><IconButton name="sliders" label={tr().selector.filterModels} width={32} onClick={props.onAction} /></Show>
    </div>
    <div ref={list} class="selector-list" onScroll={scrolled}>
      <div style={{ height: visible().before + "px" }} />
      <For each={visible().items}>{item => {
        const state = () => layout().states.get(item.key);
        return <Fold height={HEIGHTS[item.kind]} weight={state()?.weight ?? 0} leaving={state()?.target === 0}>{
          item.kind === "head" ? <div class="selector-group">{item.group.name}</div>
          : item.kind === "model" ? modelRow(item.model)
          : item.kind === "more" ? <Press class="selector-row more" label={tr().selector.more} onClick={() => showMore(item.group.id)}>
            <span>{tr().selector.more} ({item.rest})</span><Glyph name="chevron-right" size={15} />
          </Press> : <div class="empty-search">{tr().common.nothingFound}</div>
        }</Fold>;
      }}</For>
      <div style={{ height: visible().after + "px" }} />
    </div>
  </div>;
}
