import { createMemo, createResource, createSignal, For, onCleanup, Show } from "solid-js";
import { cancelPreview, previewTheme, saveTheme, themeChoice, themeIds, themeName, type ThemeMode } from "./theme";
import { language, languageNames, setLanguage, tr, type Dictionary, type Language } from "./i18n";
import { models, type Model } from "./data";
import { effortName } from "./pickers/effort";
import { ModelPicker } from "./pickers/model";
import { Button, Card, CardNote, CardRow, IconButton, Page, Popup, Select, SelectButton, Spinner, Tag, TextBox, type SelectItem } from "./ui";
import type { SettingsTab } from "./sidebar/settings-nav";
import { isHidden, serverModels } from "./catalog";
import { effortFor, keyOf } from "./composer-model";
import { demoMode } from "./chat/actions";
import { preferences, setPreference, type MarkStyle, type PanelMotion, type Preferences, type SearchEngine } from "./preferences";
import { catalog, catalogFailed, fontChoices, isDownloading, loadCatalog, previewFont, previewStack, type FontKind } from "./fonts";
import { ConfirmDialog } from "./confirm";
import { searchEngines } from "./browsers";
import { onConnected, request } from "./server";
import type { ChromeExtension } from "@nabu/protocol";
import { showFailure } from "./errors";
import { Choice, FilterField, TextRow, ToggleRow } from "./settings-parts";
import { ModelsPage, ProvidersPage } from "./settings-providers";
import { SkillsPage } from "./settings-skills";
import { MemoryPage } from "./settings-memory";
import { ProxyPage } from "./settings-proxy";
import { shells } from "./terminals";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { describeEditor, findEditors, revealInExplorer, type Editor } from "./files";
import { copyText } from "./chat/copy";
import { channelName, checkUpdates, foundUpdate, installUpdate, releaseName, setUpdateChannel, updateChannel, updateChannels, updatesSupported, type UpdateChannel } from "./updates";
import { playSound } from "./alerts";

export function SettingsPanel(props: { tab: SettingsTab; directory: string }) {
  return <div class="settings-panel">
    <Show when={props.tab === "general"}><GeneralPage /></Show>
    <Show when={props.tab === "personalization"}><PersonalizationPage /></Show>
    <Show when={props.tab === "shortcuts"}><ShortcutsPage /></Show>
    <Show when={props.tab === "compaction"}><CompactionPage /></Show>
    <Show when={props.tab === "skills"}><SkillsPage directory={props.directory} /></Show>
    <Show when={props.tab === "memory"}><MemoryPage /></Show>
    <Show when={props.tab === "browser"}><BrowserPage /></Show>
    <Show when={props.tab === "providers"}><ProvidersPage /></Show>
    <Show when={props.tab === "models"}><ModelsPage /></Show>
    <Show when={props.tab === "proxy"}><ProxyPage /></Show>
  </div>;
}

function FontPicker(props: { kind: FontKind; label: string }) {
  const text = () => tr().settings.personalization.fonts;
  const family = () => preferences.fonts[props.kind];
  const [query, setQuery] = createSignal("");
  const fonts = createMemo(() => fontChoices(props.kind, query()));
  const note = () => catalogFailed() ? text().failed : !catalog() ? text().loading : !fonts().length ? tr().common.nothingFound : undefined;
  const item = (value: string, label: string, cyrillic = true): SelectItem => ({
    value, label, hint: !cyrillic && language() === "ru" ? text().noCyrillic : undefined,
    // Шрифт строки грузится, когда до неё доходит список
    get font() { if (value) previewFont(value); return previewStack(value, props.kind); },
  });
  const items = () => [...query().trim() ? [] : [item("", text().default)], ...fonts().map(font => item(font.family, font.family, font.cyrillic))];
  return <>
    <Spinner on={isDownloading(family())} />
    <Select label={props.label} value={family()} shown={item(family(), family() || text().default)} items={items()} width={280} note={note()}
      search={{ text: query(), placeholder: text().search, onInput: setQuery }} onOpen={() => { setQuery(""); void loadCatalog(); }}
      onPick={value => setPreference("fonts", props.kind, value)} />
  </>;
}

function EditorPicker(props: { label: string }) {
  const text = () => tr().settings.general;
  const [found] = createResource(() => findEditors().catch(() => [] as Editor[]));
  const chosen = () => preferences.editor;
  const standard = (): Editor => ({ path: "", name: text().editorDefault, icon: "" });
  // A program picked by hand stays in the list even when the search doesn't find it
  const editors = () => {
    const list = found() ?? [];
    return [standard(), ...!chosen().path || list.some(item => item.path === chosen().path) ? list : [...list, chosen()]];
  };
  const pick = (editor: Editor) => setPreference("editor", { path: editor.path, name: editor.path ? editor.name : "", icon: editor.icon });
  async function pickProgram() {
    const path = await openDialog({ multiple: false, directory: false, filters: [{ name: text().editorPick, extensions: ["exe"] }] });
    if (typeof path === "string") pick(await describeEditor(path));
  }
  return <Select label={props.label} value={chosen().path} onPick={path => pick(editors().find(item => item.path === path)!)}
    items={editors().map(item => ({ value: item.path, label: item.name, image: item.icon || undefined, icon: item.icon ? undefined : "grid/file" }))}
    action={{ icon: "grid/folder", label: text().editorPick, onClick: () => void pickProgram().catch(() => {}) }} />;
}

// Without a server there is only the default shell
const shellIds = () => shells().length ? shells().map(shell => shell.id) : [""];

function UpdateCard() {
  return <Show when={updatesSupported() && foundUpdate()}>{update => <Card>
    <CardRow title={tr().settings.general.available} description={`NabuCode ${releaseName(update())}`}>
      <Button look="primary" label={tr().updates.install} onClick={() => void installUpdate()} />
    </CardRow>
  </Card>}</Show>;
}

function UpdatesSection() {
  const text = () => tr().settings.general;
  const [checking, setChecking] = createSignal<"idle" | "checking" | "none">("idle");
  async function check() {
    setChecking("checking");
    const next = await checkUpdates().catch(error => { showFailure(error); return undefined; });
    setChecking(next === null ? "none" : "idle");
    if (next === null) setTimeout(() => setChecking("idle"), 2000);
  }
  const label = () => checking() === "checking" ? text().checking : checking() === "none" ? text().upToDate : text().checkNow;
  return <Card title={text().updates} note={"__TAURI_INTERNALS__" in window && !updatesSupported() ? text().portable : undefined}>
    <ToggleRow text={text().checkOnStartup} on={preferences.checkOnStartup} onChange={on => setPreference("checkOnStartup", on)} />
    <ToggleRow text={text().releaseNotes} on={preferences.releaseNotes} onChange={on => setPreference("releaseNotes", on)} />
    <TextRow text={text().checkUpdates}><Button label={label()} disabled={!updatesSupported() || checking() !== "idle"} onClick={() => void check()} /></TextRow>
    <TextRow text={text().channel}>
      <Choice<UpdateChannel> label={text().channel.title} options={updateChannels} value={updateChannel()} name={channelName} onChange={setUpdateChannel} />
    </TextRow>
  </Card>;
}

function GeneralPage() {
  const text = () => tr().settings.general;
  return <Page title={tr().settings.tabs.general}>
    <UpdateCard />
    <Card>
      <TextRow text={text().language}>
        <Choice<Language> label={text().language.title} options={["ru", "en"]} value={language()} name={id => languageNames[id]} onChange={setLanguage} />
      </TextRow>
    </Card>
    <Show when={"__TAURI_INTERNALS__" in window}>
      <Card title={text().files}>
        <TextRow text={text().editor}><EditorPicker label={text().editor.title} /></TextRow>
      </Card>
    </Show>
    <Card title={text().terminal}>
      <TextRow text={text().shell}><Choice label={text().shell.title} options={shellIds()} value={shellIds().includes(preferences.shell) ? preferences.shell : shellIds()[0]}
        name={id => shells().find(shell => shell.id === id)?.name ?? "PowerShell"} onChange={shell => setPreference("shell", shell)} /></TextRow>
      <ToggleRow text={text().syntax} on={preferences.syntax} onChange={on => setPreference("syntax", on)} />
    </Card>
    <UpdatesSection />
  </Page>;
}

const sounds = ["none", ...[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(n => `Alert ${String(n).padStart(2, "0")}`), ...[1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(n => `Bip-bop ${String(n).padStart(2, "0")}`),
  ...[1, 2, 3, 4, 5, 6, 7].map(n => `Staplebops 0${n}`), ...[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map(n => `Nope ${String(n).padStart(2, "0")}`), ...[1, 2, 3, 4, 5, 6].map(n => `Yup 0${n}`)];

type AlertEvent = keyof Preferences["notifications"];
type ChatOption = keyof Preferences["chat"];

function PersonalizationPage() {
  const text = () => tr().settings.personalization;
  const soundName = (sound: string) => sound === "none" ? text().noSound : sound;
  const soundRow = (event: AlertEvent) =>
    <TextRow text={text().events[event]}><IconButton icon="grid/play" label={text().play} disabled={preferences.sounds[event] === "none"} onClick={() => playSound(preferences.sounds[event])} />
      <Choice label={text().sound(text().events[event].title)} options={sounds} value={preferences.sounds[event]} name={soundName}
      onChange={sound => { setPreference("sounds", event, sound); playSound(sound); }} /></TextRow>;
  const fontRow = (font: FontKind) => <TextRow text={text()[`${font}Font`]}><FontPicker kind={font} label={text()[`${font}Font`].title} /></TextRow>;
  const chatRow = (option: ChatOption) =>
    <ToggleRow text={text()[option]} on={preferences.chat[option]} onChange={on => setPreference("chat", option, on)} />;
  const notifyRow = (event: AlertEvent) =>
    <ToggleRow text={text().events[event]} on={preferences.notifications[event]} onChange={on => setPreference("notifications", event, on)} />;
  return <Page title={tr().settings.tabs.personalization}>
    <Card title={text().appearance}>
      <TextRow text={text().colorScheme}>
        <Choice<ThemeMode> label={text().colorScheme.title} options={["system", "light", "dark"]} value={themeChoice().mode} name={mode => text().schemes[mode]}
          onChange={mode => saveTheme({ mode })} onPreview={mode => previewTheme({ mode })} onPreviewEnd={cancelPreview} />
      </TextRow>
      <TextRow text={text().theme}>
        <Choice label={text().theme.title} options={themeIds} value={themeChoice().theme} name={themeName}
          onChange={theme => saveTheme({ theme })} onPreview={theme => previewTheme({ theme })} onPreviewEnd={cancelPreview} />
      </TextRow>
      {fontRow("ui")}
      {fontRow("code")}
      {fontRow("terminal")}
      <TextRow text={text().panelMotion}>
        <Choice<PanelMotion> label={text().panelMotion.title} options={["flap", "classic"]} value={preferences.panelMotion}
          name={motion => text().panelMotions[motion]} onChange={motion => setPreference("panelMotion", motion)} />
      </TextRow>
    </Card>
    <Card title={text().chat}>
      {chatRow("responseStages")}
      {chatRow("reasoning")}
      {chatRow("expandCommands")}
      {chatRow("diffSummary")}
      {chatRow("expandEdits")}
      {chatRow("progressBar")}
      <TextRow text={text().markStyle}>
        <Choice<MarkStyle> label={text().markStyle.title} options={["classic", "difference"]} value={preferences.markStyle}
          name={style => text().markStyles[style]} onChange={style => setPreference("markStyle", style)} />
      </TextRow>
    </Card>
    <Card title={text().notifications}>
      {notifyRow("agent")}
      {notifyRow("questions")}
      {notifyRow("errors")}
    </Card>
    <Card title={text().sounds}>
      <ToggleRow text={text().soundsOn} on={preferences.soundsOn} onChange={on => setPreference("soundsOn", on)} />
      {soundRow("agent")}
      {soundRow("questions")}
      {soundRow("errors")}
    </Card>
  </Page>;
}

type ShortcutText = Dictionary["settings"]["shortcuts"];

const shortcuts = [
  { group: "general", items: [["openSettings", "Ctrl+,"], ["toggleSidebar", "Ctrl+B"], ["openProject", "Ctrl+O"]] },
  { group: "session", items: [["newSession", "Ctrl+Shift+S"], ["toggleChanges", "Ctrl+Shift+R"]] },
  { group: "navigation", items: [["toggleFileTree", "Ctrl+\\"]] },
  { group: "modelAndAgent", items: [["chooseModel", "Ctrl+'"], ["nextEffort", "Ctrl+Shift+D"]] },
  { group: "terminal", items: [["toggleTerminal", "Ctrl+`"], ["newTerminal", "Ctrl+Alt+T"]] },
  { group: "prompt", items: [["focusInput", "Ctrl+L"], ["attachFile", "Ctrl+U"]] },
] as const satisfies readonly { group: keyof ShortcutText["groups"]; items: readonly (readonly [keyof ShortcutText["actions"], string])[] }[];

type Shortcut = typeof shortcuts[number]["items"][number];
const bindings: Shortcut[] = shortcuts.flatMap(group => [...group.items] as Shortcut[]);
export type ShortcutAction = Shortcut[0];

function savedKeys(): Record<string, string> {
  try { return JSON.parse(localStorage.getItem("alwaysend-shortcuts") || "{}") ?? {}; } catch { return {}; }
}
const [overrides, setOverrides] = createSignal(savedKeys());
const keysOf = ([action, keys]: readonly [ShortcutAction, string]) => overrides()[action] ?? keys;
function bind(action?: ShortcutAction, keys = "") {
  const next = action ? { ...overrides() } : {};
  if (action) {
    for (const binding of bindings) if (keys && keysOf(binding) === keys) next[binding[0]] = "";
    next[action] = keys;
  }
  localStorage.setItem("alwaysend-shortcuts", JSON.stringify(next));
  setOverrides(next);
}

function chord(event: KeyboardEvent) {
  if (event.isComposing || event.metaKey || !(event.altKey || event.ctrlKey)) return;
  const symbols: Record<string, string> = { Comma: ",", Backslash: "\\", Quote: "'", Backquote: "`" };
  const key = symbols[event.code] ?? (/^(Key[A-Z]|Digit[0-9])$/.test(event.code) ? event.code.slice(-1) : "");
  if (!key) return;
  return [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", key].filter(Boolean).join("+");
}

export function shortcutAction(event: KeyboardEvent) {
  const keys = chord(event);
  return bindings.find(binding => keysOf(binding) === keys)?.[0];
}

function record(event: KeyboardEvent, action: ShortcutAction) {
  if (event.key === "Tab") return;
  event.preventDefault();
  event.stopPropagation();
  const keys = chord(event);
  if (keys) bind(action, keys);
  else if (event.key === "Delete" || event.key === "Backspace") bind(action);
  else if (event.key !== "Escape") return;
  (event.target as HTMLElement).blur();
}

function ShortcutsPage() {
  const text = () => tr().settings.shortcuts;
  const [filter, setFilter] = createSignal("");
  const [active, setActive] = createSignal<string | null>(null);
  const groups = createMemo(() => shortcuts
    .map(group => ({ ...group, items: group.items.filter(([action]) => text().actions[action].toLowerCase().includes(filter().trim().toLowerCase())) }))
    .filter(group => group.items.length));
  return <Page title={tr().settings.tabs.shortcuts} action={<Button look="plain" label={text().reset} disabled={!Object.keys(overrides()).length} onClick={() => bind()} />}
    search={<FilterField value={filter()} placeholder={text().search} onInput={setFilter} />}>
    <For each={groups()}>{group => <Card title={text().groups[group.group]}>
      <For each={group.items}>{([action, keys]) => <CardRow light title={text().actions[action]}>
        <div onKeyDown={event => { if (active() === action) record(event, action); }} onFocusOut={() => setActive(null)}>
          <Button selected={active() === action} label={active() === action ? text().pressKeys : keysOf([action, keys]) || text().unassigned} onClick={() => setActive(action)} />
        </div>
      </CardRow>}</For>
    </Card>}</For>
    <Show when={!groups().length}><CardNote text={tr().common.nothingFound} /></Show>
  </Page>;
}

// The chat's model list, saved as "provider/model"; a model gone from the list shows by its id
function CompactionModel() {
  const text = () => tr().settings.compaction;
  const [open, setOpen] = createSignal(false);
  const list = () => (demoMode ? models : serverModels()).filter(model => !isHidden(model));
  const chosen = () => list().find(model => keyOf(model) === preferences.compaction.model);
  const label = () => chosen()?.name ?? (preferences.compaction.model.split("/").slice(1).join("/") || text().choose);
  let button!: HTMLSpanElement;
  return <>
    <span ref={button} class="select"><SelectButton label={text().selected} text={label()} icon={chosen()?.provider.icon} open={open()} onClick={() => setOpen(!open())} /></span>
    <Popup open={open()} anchor={() => button} label={text().selected} width={300} maxHeight={452} onClose={() => setOpen(false)}>
      <ModelPicker models={list()} selected={chosen()} onPick={model => { setPreference("compaction", "model", keyOf(model)); setOpen(false); }} />
    </Popup>
    <Show when={chosen()?.efforts.length ? chosen() : undefined}>{model => <Choice label={tr().composer.effortTitle} options={model().efforts} value={effortFor(model(), preferences.compaction.effort)!}
      name={effortName} onChange={level => setPreference("compaction", "effort", level)} />}</Show>
  </>;
}

function BrowserPage() {
  const text = () => tr().settings.browser;
  const [confirming, setConfirming] = createSignal(false);
  // The agent may open sites while the page is shown
  const [stored, { refetch }] = createResource(() => request("browserStored").catch(() => ({ cache: false, sites: false })));
  const timer = setInterval(() => void refetch(), 3000);
  onCleanup(() => clearInterval(timer));
  const clear = (sites: boolean) => void request("browserClear", { sites }).then(() => refetch(), showFailure);
  return <Page title={tr().settings.tabs.browser}>
    <Card title={text().builtIn}>
      <TextRow text={text().search}>
        <Choice<SearchEngine> label={text().search.title} options={Object.keys(searchEngines) as SearchEngine[]} value={preferences.searchEngine}
          name={id => searchEngines[id].name} icon={id => `engines/${id}`} onChange={id => setPreference("searchEngine", id)} />
      </TextRow>
      <TextRow text={text().cache}><Button label={text().clear} disabled={!stored.latest?.cache} onClick={() => clear(false)} /></TextRow>
      <TextRow text={text().sites}><Button label={text().clear} disabled={!stored.latest?.sites} onClick={() => setConfirming(true)} /></TextRow>
    </Card>
    <ChromeExtensionSection />
    <ConfirmDialog open={confirming()} title={text().sitesConfirm.title} description={text().sitesConfirm.description} action={text().clear}
      onConfirm={() => clear(true)} onClose={() => setConfirming(false)} />
  </Page>;
}

const extensionsPage = "chrome://extensions";
const demoExtension = { connected: false, version: null, folder: "C:\\Users\\user\\AppData\\Local\\NabuCode\\chrome\\extension" };

const [extension, setExtension] = createSignal<ChromeExtension>();
let extensionRequest: Promise<void> | undefined;
function loadExtension() {
  if (!extensionRequest) extensionRequest = request("chromeExtension").then(value => {
    setExtension(value);
  }, () => {}).finally(() => { extensionRequest = undefined; });
  return extensionRequest;
}
onConnected(loadExtension);

// Chrome opens no chrome:// address given from outside, so the user pastes it
function ChromeExtensionSection() {
  const text = () => tr().settings.browser.extension;
  const state = () => demoMode ? demoExtension : extension();
  if (!demoMode) {
    void loadExtension();
    const timer = setInterval(loadExtension, 3000);
    onCleanup(() => clearInterval(timer));
  }
  const [copied, setCopied] = createSignal(false);
  const copy = () => void copyText(extensionsPage).then(done => { setCopied(done); setTimeout(() => setCopied(false), 1500); });
  const folder = () => state()?.folder ?? "";
  const openFolder = () => void revealInExplorer(folder()).catch(showFailure);
  const step = (number: number, title: string) => `${number}. ${title}`;
  const status = () => <Tag text={state()?.connected ? text().connected : text().disconnected} color={state()?.connected ? "var(--success)" : undefined} />;
  return <Show when={state()} fallback={<Card title={text().title}><CardNote text={tr().common.loading} /></Card>}>
    <Card title={text().title}>
      <Show when={state()?.connected} fallback={<>
        <CardRow title={text().name} marks={status()} description={text().about} />
        <CardRow title={step(1, text().open)} description={extensionsPage}>
          <Button label={copied() ? text().copied : text().copy} onClick={copy} />
        </CardRow>
        <CardRow title={step(2, text().developer.title)} description={text().developer.description} />
        <CardRow title={step(3, text().load)} description={folder()}><Button label={text().folder} onClick={openFolder} /></CardRow>
      </>}>
        <CardRow title={text().name} marks={status()} description={state()?.version ? text().version(state()!.version!) : undefined}>
          <Button label={text().folder} onClick={openFolder} />
        </CardRow>
      </Show>
    </Card>
  </Show>;
}

function CompactionPage() {
  const text = () => tr().settings.compaction;
  return <Page title={tr().settings.tabs.compaction}>
    <Card>
      <ToggleRow text={text().auto} on={preferences.compaction.auto} onChange={on => setPreference("compaction", "auto", on)} />
      <CardRow title={text().threshold}><TextBox label={text().thresholdLabel} type="number" value={String(preferences.compaction.threshold)} width={80}
        onChange={value => setPreference("compaction", "threshold", Math.min(99, Math.max(1, Math.round(Number(value) || 75))))} /></CardRow>
      <CardRow title={text().model}>
        <Choice<"default" | "custom"> label={text().model} options={["default", "custom"]} value={preferences.compaction.custom ? "custom" : "default"}
          name={id => text().models[id]} onChange={value => setPreference("compaction", "custom", value === "custom")} />
      </CardRow>
      <Show when={preferences.compaction.custom}>
        <CardRow title={text().selected}><CompactionModel /></CardRow>
      </Show>
    </Card>
  </Page>;
}
