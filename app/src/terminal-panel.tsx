import { createEffect, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { tr } from "./i18n";
import { IconButton, Menu, Tab, TabStrip, type MenuEntry, type Point } from "./ui";
import { showFailure } from "./errors";
import { openingTerminal, activeTerminal, closeTerminal, openTerminal, setTerminalScreen, shells, showTerminal, terminalsOf } from "./terminals";
import { terminalView } from "./terminal-view";

/** The bottom panel of a project's terminals: tabs over the screen of the shown one. */
export function TerminalPanel(props: { directory: string; left: number; height: number; visible: number; edge: number; sidebarEdge: number; leaving: boolean; motion: JSX.CSSProperties; onHeight: (height: number) => void; onHide: () => void }) {
  const text = () => tr().terminal;
  const list = () => terminalsOf(props.directory);
  const active = () => activeTerminal(props.directory);
  // The ⋮ menu, or the shells menu of a right click on «+»
  const [menu, setMenu] = createSignal<Point & { shells?: boolean }>();
  let screen!: HTMLDivElement;

  createEffect(on(() => props.directory, () => {
    onCleanup(() => screen.replaceChildren());
  }));
  createEffect(on(() => active()?.id, id => {
    if (!id) return;
    const view = terminalView(id);
    view.show(screen);
    onCleanup(() => view.hide());
  }));

  onMount(() => setTerminalScreen(screen));

  const add = (shell?: string) => void openTerminal(props.directory, shell).catch(showFailure);
  const close = (id: string) => void closeTerminal(id).catch(showFailure);
  const closeAll = (keep?: string) => {
    for (const item of list()) if (item.id !== keep) close(item.id);
  };
  // The panel hides when the last terminal of its project is gone, closed here or exited
  createEffect(on(() => [props.directory, list().length] as const, ([directory, count], previous) => {
    if (!count && previous?.[0] === directory && previous[1]) props.onHide();
  }));

  function startResize(event: PointerEvent) {
    event.preventDefault();
    const start = event.clientY, height = props.height;
    const move = (next: PointerEvent) => props.onHeight(height + start - next.clientY);
    const stop = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", stop); };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
  }

  const entries = (): MenuEntry[] => menu()?.shells
    ? shells().map(shell => ({ icon: "grid/terminal", label: shell.name, run: () => add(shell.id) }))
    : [
      { icon: "grid/plus", label: text().new, run: () => add() },
      ...list().length > 1 ? [{ icon: "grid/close", label: text().closeOthers, run: () => closeAll(active()?.id) }] : [],
      "separator",
      { icon: "grid/trash", label: text().closeAll, danger: true, run: () => closeAll() },
    ];
  const openMenu = (button: HTMLElement) => {
    if (menu()) return void setMenu(undefined);
    const box = button.getBoundingClientRect();
    setMenu({ x: box.right - 234, y: box.bottom + 4, owner: button });
  };

  return <section class="terminal-panel" classList={{ "beside-sidebar": props.left > 0 }} inert={props.leaving} style={{ "--top-edge": props.edge, "--left-edge": props.sidebarEdge, left: `${props.left}px`, height: `${props.visible}px` }}>
    <div class="terminal-sheet" style={{ height: `${props.height}px`, ...props.motion }}>
    <div class="terminal-resize" onPointerDown={startResize} />
    <div class="terminal-bar">
      <TabStrip class="terminal-tabs" selected={active()?.id}>
        <For each={list()}>{item => <Tab id={item.id} label={text().title(item.number)} selected={item.id === active()?.id} closeLabel={text().close}
          onClick={() => showTerminal(props.directory, item.id)} onClose={() => close(item.id)} />}</For>
      </TabStrip>
      <Show when={openingTerminal(props.directory)}><span role="status">{tr().common.loading}</span></Show>
      <IconButton icon="grid/plus" label={text().new} disabled={openingTerminal(props.directory)} onClick={() => add()}
        onMenu={event => { event.preventDefault(); setMenu({ x: event.clientX, y: event.clientY, shells: true }); }} />
      <span class="terminal-bar-space" />
      <IconButton icon="grid/dots" label={text().more} selected={!!menu() && !menu()!.shells} onClick={event => openMenu(event.currentTarget)} />
      <IconButton icon="grid/minus" label={text().hide} onClick={props.onHide} />
    </div>
    <div ref={screen} class="terminal-screens" />
    </div>
    <Menu at={menu()} label={text().more} entries={entries()} onClose={() => setMenu(undefined)} />
  </section>;
}
