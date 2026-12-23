import { createEffect, createMemo, createResource, createSignal, on, onCleanup, Show, type JSX } from "solid-js";
import type { FileEntry, GitChange } from "@nabu/protocol";
import { Button, Icon, IconButton, Label, Menu, Pressable, Spinner, type MenuEntry, type Point } from "./ui";
import { VirtualList } from "./virtual-list";
import { tr } from "./i18n";
import { iconOf } from "./attachments";
import { Scrollbar } from "./scrollbar";
import { localServer, request } from "./server";
import { toMessage } from "./chat/remote";
import { showFailure } from "./errors";
import { Diff, DiffCounts } from "./chat/diff";
import { changedFiles } from "./chat/tools";
import type { Message } from "./chat/model";
import { childPath, collapseAll, fileTree, fullPath, nativePath, openInEditor, revealInExplorer, refreshFiles, showFiles, toggleFolder } from "./files";

export type FilesTab = "changes" | "files";
export type ChangesSource = "git" | "session";
/** A file's diff opened over the chat. */
export type OpenedDiff = { path: string; patch: string; change: Change };

/** A changed file in either source; a session file's patch comes with it, a git one is asked for when opened. */
type Change = { path: string; status: GitChange["status"]; additions: number; deletions: number; patch?: string };

const statusColor: Record<GitChange["status"], string> = { M: "var(--warning)", R: "var(--warning)", A: "var(--success)", U: "var(--success)", D: "var(--critical)" };
const fileName = (path: string) => path.split("/").at(-1)!;
const folderOf = (path: string) => path.includes("/") ? path.slice(0, path.lastIndexOf("/") + 1) : "";
/** Diff lines an inline card shows; the expanded view has all of them. */
const CARD_LINES = 200;
const ROW_HEIGHT = 28;

/** A line of the flattened tree: an entry, or the note in an open empty folder. */
type TreeRow = { path: string; depth: number; dim: boolean; entry?: FileEntry };

/** What the session's edit and write calls changed, one entry per file with their patches in order. */
function sessionChanges(messages: Message[]) {
  const byPath = new Map<string, Change>();
  for (const message of messages) for (const part of message.parts) {
    if (part.type !== "tool") continue;
    for (const file of changedFiles(part)) {
      const known = byPath.get(file.relativePath);
      if (known) Object.assign(known, { additions: known.additions + file.additions, deletions: known.deletions + file.deletions, patch: `${known.patch}\n${file.patch}` });
      else byPath.set(file.relativePath, { path: file.relativePath, status: file.type === "add" ? "A" : file.type === "delete" ? "D" : "M", additions: file.additions, deletions: file.deletions, patch: file.patch });
    }
  }
  return [...byPath.values()];
}

export function FilePanel(props: {
  directory: string; tab: FilesTab; onTab: (tab: FilesTab) => void; width: number; bottom: number; right: number;
  leaving: boolean; motion: JSX.CSSProperties;
  onOpenFolder: () => void;
  onWidth: (width: number) => void; sessionId?: string; messages?: Message[]; onExpand: (diff: OpenedDiff) => void;
}) {
  const text = () => tr().files;
  const [selectedSource, setSource] = createSignal<ChangesSource>("git");
  const source = () => props.sessionId ? selectedSource() : "git";
  const [menu, setMenu] = createSignal<Point & { path: string; dir?: boolean; deleted?: boolean }>();
  const [more, setMore] = createSignal<Point>();
  // Paths, so a card stays open when git reports the file again
  const [expanded, setExpanded] = createSignal(new Set<string>());
  let list!: HTMLDivElement;
  // The path as a value: a new project object with the same path is no project change
  const directory = createMemo(() => props.directory);
  createEffect(on(directory, path => onCleanup(showFiles(path))));

  const tree = () => fileTree(directory());
  const gitChanges = createMemo((): Change[] => tree()?.changes ?? []);
  const [history, { refetch }] = createResource(() => {
    const id = props.sessionId;
    if (!id || source() !== "session" || props.tab !== "changes") return false;
    const tail = props.messages?.at(-1);
    return { id, last: tail?.id, completed: tail?.completed };
  }, async ({ id }) => {
    try {
      const messages = await request("sessionMessages", { sessionID: id });
      return { id, messages: messages.map(toMessage) };
    } catch (error) { return { id, messages: [], error: String(error) }; }
  });
  const changes = createMemo(() => {
    if (source() === "git") return gitChanges();
    const snapshot = history();
    const all = new Map((snapshot?.id === props.sessionId ? snapshot?.messages : [])?.map(message => [message.id, message]));
    for (const message of props.messages ?? []) all.set(message.id, message);
    return sessionChanges([...all.values()]);
  });
  const changeOf = createMemo(() => new Map(gitChanges().map(change => [change.path, change])));
  const changedFolders = createMemo(() => {
    const folders = new Set<string>();
    for (const change of gitChanges()) for (let end = change.path.indexOf("/"); end > 0; end = change.path.indexOf("/", end + 1)) folders.add(change.path.slice(0, end));
    return folders;
  });
  const changedFolder = (path: string) => changedFolders().has(path);
  // Open folders laid out as one list, so only the visible rows are drawn.
  // An unchanged row is the same object as before, so opening a folder doesn't redraw the others.
  let knownRows = new Map<string, TreeRow>();
  const treeRows = createMemo(() => {
    const current = tree();
    const rows: TreeRow[] = [];
    const fresh = new Map<string, TreeRow>();
    const add = (path: string, depth: number, dim: boolean, entry?: FileEntry) => {
      const known = knownRows.get(path);
      const row = known && known.depth === depth && known.dim === dim && known.entry === entry ? known : { path, depth, dim, entry };
      fresh.set(path, row);
      rows.push(row);
    };
    const walk = (folder: string, depth: number, dim: boolean) => {
      const entries = current?.folders[folder];
      if (!entries) return;
      if (!entries.length && folder) add(`${folder}/`, depth, dim);
      for (const entry of entries) {
        const path = childPath(folder, entry.name);
        const dimmed = dim || entry.ignored;
        add(path, depth, dimmed, entry);
        if (entry.dir && current!.open[path]) walk(path, depth + 1, dimmed);
      }
    };
    walk("", 0, false);
    knownRows = fresh;
    return rows;
  });
  const retry = () => {
    if (props.tab === "changes" && source() === "session") void refetch();
    else refreshFiles(directory());
  };
  const failure = () => props.tab === "files" ? tree()?.folderError : source() === "git" ? tree()?.gitError : history()?.error;
  const loading = () => props.tab === "files" ? !tree()?.folders[""] : source() === "git" ? !tree()?.ready : history.loading;
  createEffect(on([() => props.tab, source, directory], () => { list.scrollTop = 0; }, { defer: true }));

  const full = (path: string) => fullPath(props.directory, path);
  const open = (path: string) => { if (localServer()) void openInEditor(full(path)).catch(() => {}); };
  const showMenu = (event: MouseEvent, path: string, dir?: boolean, deleted?: boolean) => {
    event.preventDefault();
    setMenu({ x: event.clientX, y: event.clientY, path, dir, deleted });
  };
  const menuEntries = (): MenuEntry[] => {
    const target = menu();
    if (!target) return [];
    const entry = (icon: string, label: string, action: () => Promise<unknown>) => ({ icon, label, run: () => void action().catch(() => {}) });
    return [
      ...localServer() && !target.deleted ? [
        ...target.dir ? [] : [entry("grid/open", text().open, async () => openInEditor(full(target.path)))],
        entry("explorer", text().reveal, async () => revealInExplorer(full(target.path))),
        "separator" as const,
      ] : [],
      entry("grid/copy", text().copyPath, () => navigator.clipboard.writeText(full(target.path))),
      entry("grid/copy", text().copyRelative, () => navigator.clipboard.writeText(nativePath(props.directory, target.path))),
    ];
  };

  function resize(event: PointerEvent) {
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = props.width;
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const move = (next: PointerEvent) => props.onWidth(startWidth - (next.clientX - startX));
    const stop = () => { handle.removeEventListener("pointermove", move); handle.removeEventListener("pointerup", stop); handle.removeEventListener("pointercancel", stop); };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", stop);
    handle.addEventListener("pointercancel", stop);
  }

  function TreeLine(row: { row: TreeRow }) {
    const { path, depth, dim, entry } = row.row;
    if (!entry) return <div class="file-empty" style={{ "padding-left": `${30 + depth * 14}px` }}>{text().empty}</div>;
    const opened = () => !!tree()?.open[path];
    const change = () => changeOf().get(path);
    const color = () => dim ? "var(--muted)" : change() ? statusColor[change()!.status] : undefined;
    const nameColor = () => color() ?? (entry.dir && changedFolder(path) ? "var(--strong)" : undefined);
    return <Pressable label={entry.name} class="file-row" style={{ "padding-left": `${6 + depth * 14}px` }}
      onClick={() => entry.dir ? void toggleFolder(props.directory, path) : open(path)} onMenu={event => showMenu(event, path, entry.dir)}>
      <span class="file-chevron" classList={{ closed: !opened() }}><Show when={entry.dir}><Icon name="grid/chevron" /></Show></span>
      <span class="file-icon" style={{ color: color() }}><Icon name={entry.dir ? "grid/folder" : iconOf(entry.name, "")} /></span>
      <span class="file-name truncate" style={{ color: nameColor() }}>{entry.name}</span>
      <Show when={!dim && change()}><span class="file-status" style={{ color: color() }}>{change()!.status}</span></Show>
      <Show when={!dim && entry.dir && changedFolder(path)}><span class="file-dot" /></Show>
    </Pressable>;
  }

  function ChangeRow(row: { change: Change }) {
    const open = () => expanded().has(row.change.path);
    const toggle = () => setExpanded(paths => { const next = new Set(paths); if (!next.delete(row.change.path)) next.add(row.change.path); return next; });
    const [patch] = createResource(() => open() && [row.change.path, row.change.patch, tree()?.revision, directory()] as const,
      ([path, patch, , directory]) => patch ?? request("gitDiff", { directory, path }).catch(error => {
        showFailure(error);
        return "";
      }));
    const color = () => statusColor[row.change.status];
    return <>
      <Pressable label={row.change.path} class="file-row change-row" selected={open()} onClick={toggle}
        onMenu={event => showMenu(event, row.change.path, false, row.change.status === "D")}>
        <span class="file-icon" style={{ color: color() }}><Icon name={iconOf(row.change.path, "")} /></span>
        <span class="file-name truncate"><span style={{ color: color(), "text-decoration": row.change.status === "D" ? "line-through" : undefined }}>{fileName(row.change.path)}</span> <span class="file-folder">{nativePath(props.directory, folderOf(row.change.path))}</span></span>
        <DiffCounts additions={row.change.additions} deletions={row.change.deletions} />
      </Pressable>
      <Show when={open() && patch.loading}><div class="diff-card file-loading"><Spinner on /></div></Show>
      <Show when={open() && !patch.loading && patch() !== undefined}>
        <div class="diff-card">
          <Show when={patch()!.includes("@@")} fallback={<div class="diff-card-empty">{patch()!.includes("rename from ") ? patch()!.split("\n").filter(line => line.startsWith("rename ")).join(" → ") : text().binary}</div>}><Diff patch={patch()!} path={row.change.path} limit={CARD_LINES} /></Show>
          <span class="diff-card-expand"><IconButton size="small" icon="grid/expand" label={text().expand} onClick={() => props.onExpand({ path: row.change.path, patch: patch()!, change: row.change })} /></span>
        </div>
      </Show>
    </>;
  }

  return <aside class="files-panel" inert={props.leaving} style={{ width: `${props.width}px`, bottom: `${props.bottom}px`, right: `${props.right}px`, ...props.motion }}>
    <div class="files-panel-resize" onPointerDown={resize} />
    <div class="files-panel-head">
      <Pressable label={text().changes} class="file-tab" selected={props.tab === "changes"} onClick={() => props.onTab("changes")}>
        <Label text={text().changes} />
        <Show when={gitChanges().length}><Label class="file-tab-count" text={String(gitChanges().length)} /></Show>
      </Pressable>
      <Pressable label={text().all} class="file-tab" selected={props.tab === "files"} onClick={() => props.onTab("files")}>
        <Label text={text().all} />
      </Pressable>
      <span class="files-panel-space" />
      <Show when={props.tab === "files"}>
        <IconButton icon="explorer" label={tr().window.openProjectFolder} onClick={props.onOpenFolder} />
        <IconButton icon="grid/dots" label={text().more} selected={!!more()} onClick={event => {
          if (more()) return void setMore(undefined);
          const box = event.currentTarget.getBoundingClientRect();
          setMore({ x: box.right - 234, y: box.bottom + 4, owner: event.currentTarget });
        }} />
      </Show>
    </div>
    <Show when={props.tab === "changes" && props.sessionId}>
      <div class="file-switch">
        <Pressable label={text().git} class="file-choice" selected={source() === "git"} onClick={() => setSource("git")}>{text().git}</Pressable>
        <Pressable label={text().session} class="file-choice" selected={source() === "session"} onClick={() => setSource("session")}>{text().session}</Pressable>
      </div>
    </Show>
    <div class="file-list-frame">
      <div ref={list} class="files-scroller">
        <Show when={!failure()} fallback={<div class="file-error" role="alert">
          <span>{failure()}</span>
          <Button label={tr().server.retry} onClick={retry} />
        </div>}>
        <Show when={!loading()} fallback={<div class="file-loading"><Spinner on /></div>}>
          <Show when={props.tab === "files"}>
            <Show when={treeRows().length} fallback={<div class="file-empty centered">{text().empty}</div>}>
              <VirtualList items={treeRows()} key={row => row.path} rowHeight={ROW_HEIGHT} scroller={() => list}>{row => <TreeLine row={row} />}</VirtualList>
            </Show>
          </Show>
          <Show when={props.tab === "changes"}>
            <Show when={changes().length} fallback={<div class="file-empty centered">{source() === "git" ? text().noChanges : props.messages ? text().noSessionChanges : text().noSession}</div>}>
              <VirtualList items={changes()} key={change => change.path} rowHeight={ROW_HEIGHT} scroller={() => list}>{change => <ChangeRow change={change} />}</VirtualList>
            </Show>
          </Show>
        </Show>
        </Show>
      </div>
      <Scrollbar target={() => list} class="file-scroll" />
    </div>
    <Menu at={menu()} label={menu()?.path ?? ""} entries={menuEntries()} onClose={() => setMenu(undefined)} />
    <Menu at={more()} label={text().more} entries={[{ icon: "grid/minus", label: text().collapseAll, run: () => collapseAll(props.directory) }]} onClose={() => setMore(undefined)} />
  </aside>;
}

/** A file's diff in full size over the chat. */
export function DiffView(props: { diff: OpenedDiff; directory: string; onClose: () => void }) {
  const color = () => statusColor[props.diff.change.status];
  return <section class="diff-view">
    <div class="diff-view-head">
      <span class="file-icon" style={{ color: color() }}><Icon name={iconOf(props.diff.path, "")} /></span>
      <span class="diff-view-name">{fileName(props.diff.path)}</span>
      <span class="file-folder">{nativePath(props.directory, folderOf(props.diff.path))}</span>
      <DiffCounts additions={props.diff.change.additions} deletions={props.diff.change.deletions} />
      <span class="files-panel-space" />
      <IconButton icon="grid/close" label={tr().files.close} onClick={props.onClose} />
    </div>
    <div class="diff-view-body"><Diff patch={props.diff.patch} path={props.diff.path} /></div>
  </section>;
}
