import { createMemo, createSignal, Show } from "solid-js";
import { keyOf } from "../composer-model";
import type { Model } from "../data";
import { tr } from "../i18n";
import { Field, IconButton, List, ListHead, ListNote, Row } from "../ui";

// Сколько моделей провайдера видно сразу и сколько добавляет «Ещё»
const CHUNK = 10;
type Group = { id: string; name: string; models: Model[] };
type Item = { key: string; height: number; group?: Group; model?: Model; rest?: number };

// Поиск, раскрытые группы и прокрутка живут, пока открыто приложение: попап открывается как был
const [search, setSearch] = createSignal("");
const [shownCounts, setShownCounts] = createSignal<Record<string, number>>({});
let savedScroll = 0;

// Старые модели идут после новых своего провайдера
function groupsOf(models: Model[]): Group[] {
  const groups = new Map<string, Group>();
  for (const model of [...models.filter(item => !item.older), ...models.filter(item => item.older)]) {
    const { id, name } = model.provider;
    if (!groups.has(id)) groups.set(id, { id, name, models: [] });
    groups.get(id)!.models.push(model);
  }
  const order = [...new Set(models.map(model => model.provider.id))];
  return order.map(id => groups.get(id)!);
}

export function ModelPicker(props: { models: Model[]; selected?: Model; onPick: (model: Model) => void; onManage?: () => void }) {
  const words = () => search().trim().toLowerCase();
  const groups = createMemo(() => groupsOf(props.models.filter(model => `${model.name} ${model.provider.name}`.toLowerCase().includes(words()))));
  // В поиске видны все совпадения, без «Ещё»
  const shownOf = (group: Group) => words() ? group.models.length : shownCounts()[group.id] ?? CHUNK;
  const showMore = (group: Group) => setShownCounts({ ...shownCounts(), [group.id]: shownOf(group) + CHUNK });

  const items = createMemo(() => groups().flatMap((group): Item[] => {
    const rest = group.models.length - shownOf(group);
    return [
      { key: `head ${group.id}`, height: 28, group },
      ...group.models.slice(0, shownOf(group)).map(model => ({ key: `model ${keyOf(model)}`, height: 30, model })),
      ...rest > 0 ? [{ key: `more ${group.id}`, height: 30, group, rest }] : [],
    ];
  }));
  const pickFirst = () => { const first = groups()[0]?.models[0]; if (first) props.onPick(first); };
  const isPicked = (model: Model) => !!props.selected && keyOf(model) === keyOf(props.selected);

  return <>
    <div class="popup-head">
      <Field icon="grid/search" value={search()} placeholder={tr().selector.searchModels} autofocus onInput={setSearch} onEnter={pickFirst} />
      <Show when={props.onManage}><IconButton size="field" icon="grid/sliders" label={tr().selector.filterModels} onClick={props.onManage} /></Show>
    </div>
    <List items={items().length ? items() : [{ key: "empty", height: 30 }]} scroll={savedScroll} onScroll={top => { savedScroll = top; }}>{item => {
      const { model, group, rest } = item();
      if (model) return <Row icon={model.provider.icon} label={model.name} picked={isPicked(model)} onClick={() => props.onPick(model)} />;
      if (rest) return <Row minor label={`${tr().selector.more} (${item().rest})`} onClick={() => showMore(item().group!)} />;
      return group ? <ListHead title={group.name} /> : <ListNote text={tr().common.nothingFound} />;
    }}</List>
  </>;
}
