import { For, Show } from "solid-js";
import type { Window } from "@tauri-apps/api/window";
import { tr } from "../i18n";
import { Icon, IconButton, Pressable } from "../ui";
import "./titlebar.css";

/** Объект кнопки живёт всё время, меняются его поля: новый объект — это новая кнопка, и её анимация обрывается */
export type BarTool = { icon: string; label: string; active: boolean; disabled?: boolean; onClick: () => void };

type TitleBarProps = {
  title: string;
  inChat: boolean;
  sidebarOpen: boolean;
  /** Под окном диалога: шапка темнеет вместе с остальным */
  covered: boolean;
  trafficOff: boolean;
  maximized: boolean;
  window: Window | null;
  tools: BarTool[];
  onSidebar: () => void;
  onNewChat: () => void;
};

function Caption(props: { icon: string; label: string; close?: boolean; onClick: () => void }) {
  return <Pressable label={props.label} title={props.label} class={props.close ? "caption alarm" : "caption"} onClick={props.onClick}><Icon name={props.icon} size={12} /></Pressable>;
}

export function TitleBar(props: TitleBarProps) {
  const drag = (event: PointerEvent) => {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button")) return;
    event.preventDefault();
    if (event.detail === 2) void props.window?.toggleMaximize();
    else void props.window?.startDragging();
  };
  return <header class="bar" classList={{ covered: props.covered }} onPointerDown={drag}>
    <div class="bar-left">
      <IconButton size="bar" icon="bar/sidebar" label={tr().window.sidebar} active={props.sidebarOpen} onClick={props.onSidebar} />
      <IconButton size="bar" icon="bar/new-chat" label={tr().window.newChat} active={!props.inChat} onClick={props.onNewChat} />
      <Show when={props.trafficOff}><span class="bar-alert">{tr().window.trafficOff}</span></Show>
    </div>
    <div class="bar-title ellipsis" classList={{ active: props.inChat }}>{props.title}</div>
    <div class="bar-tools">
      <For each={props.tools}>{tool => <IconButton size="bar" icon={tool.icon} label={tool.label} active={tool.active} disabled={tool.disabled} onClick={tool.onClick} />}</For>
    </div>
    <div class="bar-captions">
      <Caption icon="window-minimize" label={tr().window.minimize} onClick={() => void props.window?.minimize()} />
      <Caption icon={props.maximized ? "window-restore" : "window-maximize"} label={props.maximized ? tr().window.restore : tr().window.maximize} onClick={() => void props.window?.toggleMaximize()} />
      <Caption icon="window-close" label={tr().common.close} close onClick={() => void props.window?.close()} />
    </div>
  </header>;
}
