import { createResource, For, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { tr, type Dictionary } from "../i18n";
import { IconButton, Row, Scroller } from "../ui";
import "./sidebar.css";

export type SettingsTab = "general" | "personalization" | "shortcuts" | "compaction" | "skills" | "memory" | "browser" | "providers" | "models" | "proxy";

const tabs: { group?: keyof Dictionary["settings"]["groups"]; items: { id: SettingsTab; icon: string }[] }[] = [
  { items: [{ id: "general", icon: "sliders" }, { id: "personalization", icon: "brush" }, { id: "shortcuts", icon: "keyboard" }] },
  { group: "agent", items: [{ id: "compaction", icon: "archive" }, { id: "skills", icon: "bolt" }, { id: "memory", icon: "files" }, { id: "browser", icon: "globe" }] },
  { group: "server", items: [{ id: "providers", icon: "plug" }, { id: "models", icon: "models" }, { id: "proxy", icon: "branch" }] },
];

/** Разделы настроек на месте сайдбара чатов. */
export function SettingsNav(props: { tab: SettingsTab; onTab: (tab: SettingsTab) => void; onBack: () => void }) {
  const [version] = createResource(() => invoke<string>("app_version").catch(() => ""));
  return <div class="side">
    <div class="side-head"><IconButton icon="grid/back" label={tr().common.back} onClick={props.onBack} /><span>{tr().settings.title}</span></div>
    <Scroller><For each={tabs}>{block => <>
      <Show when={block.group}>{group => <div class="side-group">{tr().settings.groups[group()]}</div>}</Show>
      <For each={block.items}>{item => <Row size="side" icon={`grid/${item.icon}`} label={tr().settings.tabs[item.id]} selected={props.tab === item.id} onClick={() => props.onTab(item.id)} />}</For>
    </>}</For></Scroller>
    <div class="side-version"><span>{tr().settings.version}</span><Show when={version()}><span>v{version()}</span></Show></div>
  </div>;
}
