import { createSignal, For, Show } from "solid-js";
import { chats } from "../chat/model";
import type { Project, Session } from "../data";
import { tr } from "../i18n";
import { createReorder } from "../reorder";
import { Chevron, Collapse, FoldRows, IconButton, Menu, Row, RowField, Scroller, Section, type MenuEntry, type Point } from "../ui";
import { ConfirmDialog } from "../confirm";
import { ModeMenu } from "./mode-menu";
import { closedSections, openedProjects, type SectionName } from "./state";
import "./sidebar.css";

// Сколько чатов списка видно сразу и сколько добавляет «Ещё чаты»
const FIRST_CHATS = 10;
const MORE_CHATS = 10;
// Строка 30px и зазор 2px
const ROW_STEP = 32;

export type Removal = "deleteChat" | "archiveChat";
type SidebarProps = {
  projects: Project[];
  chatsOf: (path: string) => Session[];
  recent: Session[];
  openChat?: string;
  /** Без проекта чат ни к чему не привязан */
  onNewChat: (project?: Project) => void;
  onOpen: (chat: Session) => void;
  onAddProject: () => void;
  onMoveProject: (from: number, to: number) => void;
  onRevealProject: (project: Project) => void;
  onRenameProject: (project: Project) => void;
  onForgetProject: (project: Project) => void;
  onRenameChat: (chat: Session, title: string) => void;
  onRemoveChat: (chat: Session, removal: Removal) => void;
  onSettings: () => void;
};

type ChatItem = { key: string; height: number; chat?: Session };
type OpenMenu = { row: string; at: Point; label: string; entries: MenuEntry[] };

const isBusy = (chat: Session) => !!(chat.busy || chats[chat.id]?.busy);

export function Sidebar(props: SidebarProps) {
  const [menu, setMenu] = createSignal<OpenMenu>();
  // Чат бывает и в проекте, и в «Последних»: правится строка своего списка
  const [renaming, setRenaming] = createSignal("");
  const [shownCounts, setShownCounts] = createSignal<Record<string, number>>({});
  const [removal, setRemoval] = createSignal<{ chat: Session; kind: Removal }>();
  const [asking, setAsking] = createSignal(false);
  const drag = createReorder({ keys: () => props.projects.map(project => project.path), onMove: (from, to) => props.onMoveProject(from, to) });

  const menuFor = (row: string, label: string, entries: MenuEntry[]) => ({
    held: menu()?.row === row,
    atCursor: (event: MouseEvent) => { event.preventDefault(); setMenu({ row, label, entries, at: { x: event.clientX, y: event.clientY } }); },
    atButton: (button: HTMLElement) => {
      if (menu()?.row === row) return void setMenu(undefined);
      const box = button.getBoundingClientRect();
      setMenu({ row, label, entries, at: { x: box.left, y: box.bottom + 4, owner: button } });
    },
  });
  const ask = (chat: Session, kind: Removal) => { setRemoval({ chat, kind }); setAsking(true); };
  const chatEntries = (chat: Session, row: string): MenuEntry[] => [
    { icon: "grid/pencil", label: tr().chatMenu.rename, run: () => setRenaming(row) },
    { icon: "grid/archive", label: tr().chatMenu.archive, run: () => ask(chat, "archiveChat") },
    "separator",
    { icon: "grid/trash", label: tr().chatMenu.delete, danger: true, run: () => ask(chat, "deleteChat") },
  ];
  const projectEntries = (project: Project): MenuEntry[] => [
    { icon: "grid/files", label: tr().projectMenu.reveal, run: () => props.onRevealProject(project) },
    { icon: "grid/pencil", label: tr().projectMenu.rename, run: () => props.onRenameProject(project) },
    "separator",
    { icon: "grid/trash", label: tr().projectMenu.remove, danger: true, run: () => props.onForgetProject(project) },
  ];

  function ChatRow(row: { chat: Session; list: string }) {
    const key = () => `${row.list} ${row.chat.id}`;
    const inProject = () => row.list !== "recent";
    const own = () => menuFor(key(), tr().chatMenu.label, chatEntries(row.chat, key()));
    return <Show when={renaming() !== key()} fallback={<RowField value={row.chat.title} label={tr().chatMenu.rename} indent={inProject()} onDone={title => {
      setRenaming("");
      if (title?.trim() && title.trim() !== row.chat.title) props.onRenameChat(row.chat, title.trim());
    }} />}>
      <Row size="side" label={row.chat.title} indent={inProject()} busy={isBusy(row.chat)} selected={props.openChat === row.chat.id || own().held}
        actions={[{ icon: "grid/dots", label: tr().chatMenu.label, onClick: button => own().atButton(button) }]}
        onClick={() => props.onOpen(row.chat)} onMenu={event => own().atCursor(event)} />
    </Show>;
  }

  function ChatRows(list: { name: string; chats: Session[] }) {
    const shown = () => shownCounts()[list.name] ?? FIRST_CHATS;
    const items = (): ChatItem[] => [
      ...list.chats.slice(0, shown()).map(chat => ({ key: chat.id, height: ROW_STEP, chat })),
      ...list.chats.length > shown() ? [{ key: "more", height: ROW_STEP }] : [],
    ];
    return <FoldRows items={items()}>{item => <Show when={item().chat} fallback={
      <Row size="side" minor indent={list.name !== "recent"} label={tr().sidebar.moreChats} onClick={() => setShownCounts({ ...shownCounts(), [list.name]: shown() + MORE_CHATS })} />
    }>{chat => <ChatRow chat={chat()} list={list.name} />}</Show>}</FoldRows>;
  }

  function ProjectGroup(group: { project: Project }) {
    const path = group.project.path;
    const open = () => openedProjects.has(path);
    const own = () => menuFor(path, tr().projectMenu.label, projectEntries(group.project));
    // Тащится только строка проекта, не его чаты и не кнопки в ней
    const grab = (event: PointerEvent & { currentTarget: HTMLElement }) => {
      const row = event.currentTarget.firstElementChild as HTMLElement;
      if (row.firstElementChild!.contains(event.target as Node)) drag.press(path, event, row);
    };
    return <div ref={drag.ref(path)} class="project-group" classList={{ "drag-slot": drag.isDragged(path) }} style={drag.style(path)} onPointerDown={grab}>
      <Row size="side" icon="grid/folder" label={group.project.name} expanded={open()} selected={own().held} busy={!open() && props.chatsOf(path).some(isBusy)}
        tail={<Chevron open={open()} />} actions={[{ icon: "grid/plus", label: tr().sidebar.newChatIn(group.project.name), onClick: () => props.onNewChat(group.project) }]}
        onClick={() => openedProjects.toggle(path)} onMenu={event => own().atCursor(event)} />
      <Show when={!drag.isDragged(path)}><Collapse open={open()}><ChatRows name={path} chats={props.chatsOf(path)} /></Collapse></Show>
    </div>;
  }

  const section = (name: SectionName) => ({ title: tr().sidebar[name], open: !closedSections.has(name), onToggle: () => closedSections.toggle(name) });
  const question = () => { const target = removal(); return target && { ...tr()[target.kind], title: tr()[target.kind].title, text: tr()[target.kind].description(target.chat.title) }; };

  return <div class="side">
    <ModeMenu />
    <Row size="side" icon="grid/new-chat" label={tr().sidebar.newChat} selected={!props.openChat} onClick={() => props.onNewChat()} />
    <Row size="side" icon="grid/search" label={tr().sidebar.search} />
    <Scroller>
      <Section {...section("projects")} action={<IconButton size="side" icon="grid/plus" label={tr().sidebar.addProject} onClick={props.onAddProject} />}>
        <For each={props.projects}>{project => <ProjectGroup project={project} />}</For>
      </Section>
      <Section {...section("recent")}><ChatRows name="recent" chats={props.recent} /></Section>
    </Scroller>
    <div class="side-foot"><Row size="side" icon="grid/settings" label={tr().sidebar.settings} onClick={props.onSettings} /></div>

    <Menu at={menu()?.at} label={menu()?.label ?? ""} entries={menu()?.entries ?? []} onClose={() => setMenu(undefined)} />
    <ConfirmDialog open={asking()} title={question()?.title ?? ""} description={question()?.text ?? ""} action={question()?.action ?? ""} danger={removal()?.kind === "deleteChat"}
      onConfirm={() => { const target = removal(); if (target) props.onRemoveChat(target.chat, target.kind); }} onClose={() => setAsking(false)} />
  </div>;
}
