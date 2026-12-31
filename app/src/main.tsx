import { NewProjectDialog, RenameProjectDialog } from "./project-dialogs";
import { composerIcons } from "./composer-icons";
import { createSpring } from "./spring";
import { batch, createComputed, createEffect, createMemo, createResource, createSignal, For, on, onCleanup, onMount, Show, untrack, type JSX } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { render } from "solid-js/web";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { applyTheme, importTheme, previewedTheme, previewTheme, themeIds, type ThemeChoice } from "./theme";
import { tr } from "./i18n";
import { applyFonts, installFont, loadCatalog } from "./fonts";
import { preferences, setPreference } from "./preferences";
import { contextUsage, createDemo, demoContextParts, demoUsage, models, type Model, type Project, type Session } from "./data";
import type { Prompt } from "@nabu/protocol";
import { barFraction } from "./usage";
import { providersReady, usageOf, watchProvider } from "./providers";
import { openProviderPage } from "./settings-providers";
import { chosenEffort, chosenFast, chosenModel, contextOf, effortFor, keyOf, modelRef, pickEffort, pickFast, pickModel } from "./composer-model";
import { ChoicePicker, type Choice } from "./pickers/choice";
import { EffortPicker, effortName } from "./pickers/effort";
import { ModelPicker } from "./pickers/model";
import { UsagePicker } from "./pickers/usage";
import { Icon, IconButton, Label, notify, Popup, Toasts } from "./ui";
import { Sidebar, type Removal } from "./sidebar/sidebar";
import { revealProject } from "./sidebar/state";
import { TitleBar, type BarTool } from "./titlebar/titlebar";
import { Press, Ring } from "./controls";
import { shortcutAction, type ShortcutAction, SettingsPanel } from "./settings";
import { SettingsNav, type SettingsTab } from "./sidebar/settings-nav";
import { proxySettings, trafficOff } from "./proxy";
import { chats, ensureChat, unanswered, type Attachment } from "./chat/model";
import { AttachmentTray, DropOverlay, pickFiles, readAttachment, restoreAttachment, readPasted, releaseAttachment, watchFileDrops } from "./attachments";
import { play } from "./chat/engine";
import { demoMode, directServer, stopChat } from "./chat/actions";
import { accepted, cancelSending, isEmpty, nextMessageId, archiveSession, busy as serverBusy, createSession, deleteSession, interruptSession, openChat, toMessage, renameSession, queues, recentCount, send as sendToServer, unqueue, serverPath, sessions as serverSessions, watchDirectories } from "./chat/remote";
import { addProject as addServerProject, listBranches, projectsLoaded, removeProject, renameProject, reorderProjects, samePath, serverProjects, switchBranch } from "./projects";
import type { ScrollbarControl } from "./scrollbar";
import { isHidden, providerIcon, serverModels } from "./catalog";
import { history, nextScript } from "./chat/scenarios";
import { Timeline } from "./chat/timeline";
import { QuestionDock } from "./chat/question";
import { RollbackQuestion, UndoneRow, type RollbackAsk } from "./chat/rollback";
import { LostReply, connectDirectly, onConnected, request, startConnection } from "./server";
import { ServerBanner } from "./server-banner";
import { startUpdates, UpdateDialogs } from "./updates";
import { startAlerts } from "./alerts";
import { error, setError, showFailure } from "./errors";
import { TerminalPanel } from "./terminal-panel";
import { panelMode, PanelHeader, PanelOffline, panelOffline, panelSession, startPanel } from "./panel";
import { BrowserPanel } from "./browser-panel";
import { createPanelShare, edgeInk, panelStyle } from "./panel-motion";
import { ensureBrowser } from "./browsers";
import { ComposerField, type FieldControl } from "./composer-field";
import { hasContent, marksOf, piecesOf, plainText, type Piece } from "./marks";
import { newChatDraft, draftOf, keepDraft, restoreFiles, finishDraft, holdDraft, mergeDraft, moveDraft, recoverDrafts, dropRolled, rollDraft, watchDraft, withDraft } from "./drafts";
import { DiffView, FilePanel, type FilesTab, type OpenedDiff } from "./file-panel";
import { loadTerminals, openTerminal, terminalsOf } from "./terminals";
import "./chat/chat.css";
import "./styles.css";

type Panel = "model" | "project" | "branch" | "usage" | "effort";

// Под шапкой содержимое начинается на её нижней линии. Панель расширения пока со старой шапкой
const barHeight = panelMode ? 36 : 40;

const emptyDemo = (): ReturnType<typeof createDemo> => ({ projects: [], projectChoices: [], sessions: [], recent: [] });
// Без проекта у сервера пустая папка, у начатого чата своя
const noProject = (path = ""): Project => ({ path, name: tr().composer.noProject, branch: "" });
const folderProject = (path: string): Project => ({ path, name: path.split(/[\\/]/).filter(Boolean).at(-1) || path, branch: "" });

function Dot() { return <span class="dot" />; }


function App() {
  applyFonts();
  const [demo, setDemo] = createSignal(demoMode ? createDemo("C:\\src\\NabuCode") : emptyDemo());
  const [addedProjects, setAddedProjects] = createSignal<Project[]>([]);
  // Проект нового чата: null — выбрано «Без проекта», undefined — ещё не выбирали, берётся прошлый
  const [chosenProject, setProject] = createSignal<Project | null | undefined>();
  const lastProjectKey = "alwaysend-project";
  const lastProject = localStorage.getItem(lastProjectKey);
  createEffect(() => { if (!demoMode && chosenProject() !== undefined) localStorage.setItem(lastProjectKey, chosenProject()?.path ?? ""); });
  const project = () => {
    const chosen = chosenProject();
    if (chosen) return chosen;
    if (chosen === null || lastProject === "") return noProject();
    return projectChoices().find(item => lastProject !== null && samePath(item.path, lastProject)) ?? projectChoices()[0] ?? noProject();
  };
  const availableModels = () => demoMode ? models : serverModels();
  // The server compacts by these; without a chosen model it refuses a custom compaction with a clear error
  const sendCompaction = () => {
    if (demoMode) return;
    const { auto, threshold, custom, model, effort } = preferences.compaction;
    const slash = model.indexOf("/");
    const listed = availableModels().find(item => keyOf(item) === model);
    const variant = listed ? effortFor(listed, effort) : effort || undefined;
    const ref = slash > 0 ? { providerID: model.slice(0, slash), modelID: model.slice(slash + 1), variant } : undefined;
    void request("setCompaction", { auto, threshold: Math.min(99, threshold), customModel: custom, model: ref }).catch(() => undefined);
  };
  onCleanup(onConnected(sendCompaction));
  // The panel's chat is temporary: the server dropped it with the connection that made it
  if (panelMode) onCleanup(onConnected(() => { if (session()) newSession(); }));
  createEffect(on(() => ({ ...preferences.compaction }), sendCompaction, { defer: true }));
  const [localSessions, setLocalSessions] = createSignal<Session[]>([]);
  const [activeChat, setActiveChat] = createSignal<{ session: Session } | null>(null);
  const session = () => activeChat()?.session ?? null;
  const [agentChat, setAgentChat] = createSignal<string | null>(null);
  const [dockHeight, setDockHeight] = createSignal(0);
  const viewedChat = () => agentChat() ?? session()?.id ?? null;
  // The chat's own title follows renames; the session picked from the list keeps the one it had then
  const viewTitle = () => chats[viewedChat() ?? ""]?.title || session()?.title || "";
  const chatBusy = () => !!session() && !!chats[session()!.id]?.busy;
  const viewedBusy = () => !!viewedChat() && !!chats[viewedChat()!]?.busy;
  const queued = () => session() && !agentChat() ? queues[session()!.id] ?? [] : [];
  // Rows of 28px with 4px between and after them, under a 5px top inset; more than three scroll
  const queueHeight = () => {
    const room = Math.floor((roomHeight() - 150) / 32), asked = rollback();
    if (asked) return 5 + Math.max(narrow() ? 3 : 2, Math.min(room, 7, asked.files.length + (narrow() ? 2 : 1))) * 32;
    const rows = queued().length + (undone() ? 1 : 0);
    return rows && 5 + Math.min(rows, Math.max(1, Math.min(3, room))) * 32;
  };
  const narrow = () => workspaceWidth() <= 490;
  const [rollback, setRollback] = createSignal<RollbackAsk>();
  const undone = () => session() && !agentChat() && !chatBusy() ? serverSessions[session()!.id]?.undone : undefined;
  // A subagent runs on its parent's model; the composer shows it read-only
  const shownModel = () => {
    if (!historyReady()) return { ...noModel(), name: tr().common.loading };
    const name = agentChat() && chats[agentChat()!]?.messages.findLast(message => message.model)?.model;
    return availableModels().find(item => item.name === name) ?? model();
  };
  const pendingAsk = () => agentChat() || !session() ? undefined : chats[session()!.id]?.ask;
  const [sidebarOpen, setSidebarOpen] = createSignal(false);
  const [preferredSidebar, setPreferredSidebar] = createSignal(258);
  const [windowSize, setWindowSize] = createSignal({ width: innerWidth, height: innerHeight });
  const [maximized, setMaximized] = createSignal(false);
  const [panel, setPanel] = createSignal<Panel | null>(null);
  const [branches, setBranches] = createSignal<string[]>([]);
  const [branchError, setBranchError] = createSignal("");
  const [newProjectOpen, setNewProjectOpen] = createSignal(false);
  const [renaming, setRenaming] = createSignal<Project | null>(null);
  const [settingsOpen, setSettingsOpen] = createSignal(false);
  const [terminalOpen, setTerminalOpen] = createSignal(false);
  const [browserOpen, setBrowserOpen] = createSignal(false);
  const [filesTab, setFilesTab] = createSignal<FilesTab | null>(null);
  const [openedDiff, setOpenedDiff] = createSignal<OpenedDiff | null>(null);
  const [settingsTab, setSettingsTab] = createSignal<SettingsTab>("general");
  const chatId = () => session()?.id ?? null;
  // No cached list and the providers are not checked yet: the model button waits
  const modelLoading = () => !historyReady() || !demoMode && !availableModels().length && !providersReady();
  // Shown while the list is empty: nothing from the server yet, or no models at all
  const noModel = (): Model => ({
    id: "", name: providersReady() ? tr().composer.noModel : tr().common.loading, provider: { id: "", name: "", icon: providerIcon("") },
    efforts: [], fast: false, context: 0, images: true,
  });
  const model = createMemo(() => chosenModel(chatId(), chatId() ? availableModels() : availableModels().filter(item => !isHidden(item))) ?? noModel());
  const effort = () => historyReady() ? chosenEffort(chatId(), model()) : undefined;
  const fast = () => chosenFast(chatId(), model());
  const [contextEstimate] = createResource(() => {
    const id = chatId();
    if (demoMode || !id || !chats[id]?.messages.length || (contextOf(id, availableModels())?.used ?? 0) > 0) return false;
    const chat = chats[id];
    const last = chat.messages.at(-1);
    return { id, model: keyOf(model()), count: chat.messages.length, completed: last?.completed, busy: chat.busy };
  }, async source => {
    try {
      const parts = await request("sessionContext", { sessionID: source.id });
      return { id: source.id, model: source.model, parts, used: parts.messages + parts.tools + parts.system };
    } catch { return undefined; }
  });
  const context = createMemo(() => {
    const id = chatId();
    if (!id) return undefined;
    if (demoMode) return contextUsage;
    const actual = contextOf(id, availableModels());
    if (actual && actual.used > 0) return actual;
    const estimate = contextEstimate();
    const matches = estimate?.id === id && estimate.model === keyOf(model());
    // The session's own window, unless it was counted for the model picked before
    const own = matches && `${estimate.parts.model?.providerID}/${estimate.parts.model?.modelID}` === estimate.model;
    return { used: matches ? estimate.used : 0, limit: own && estimate.parts.limit || model().context, estimated: true };
  });
  const contextParts = createMemo(() => {
    const id = chatId();
    if (!id) return undefined;
    return demoMode ? () => Promise.resolve(demoContextParts) : () => {
      const estimate = contextEstimate();
      return estimate?.id === id && estimate.model === keyOf(model())
        ? Promise.resolve(estimate.parts) : request("sessionContext", { sessionID: id });
    };
  });
  const usageBars = () => demoMode ? demoUsage[model().provider.id] ?? [] : usageOf(model().provider.id);
  const hasUsage = () => usageBars().length > 0 || !!context();
  // Keep the selected provider's quotas current even before a chat is created.
  createEffect(() => { if (!demoMode && availableModels().length) watchProvider(model().provider.id); });
  createEffect(() => { if (!hasUsage() && panel() === "usage") setPanel(null); });
  const usageRing = () => {
    const window = context();
    const contextFraction = window && window.limit > 0 ? window.used / window.limit : 0;
    return Math.max(contextFraction, ...usageBars().map(barFraction));
  };
  const providerPage = () => panelMode ? undefined : () => {
    openSettings();
    setSettingsTab("providers");
    openProviderPage(model().provider.id);
  };
  const [draft, setDraft] = createSignal<Piece[]>([]);
  const [attachments, setAttachments] = createSignal<Attachment[]>([]);
  const [dragging, setDragging] = createSignal(false);
  const [textHeight, setTextHeight] = createSignal(21);
  const fieldHeight = createSpring(() => 18 + textHeight(), .24);
  if (demoMode) demo().projects.slice(0, 2).forEach(item => revealProject(item.path));
  let localSession = 0;
  let composerField!: FieldControl;
  let filePicker!: HTMLInputElement;
  let composerScroll: ScrollbarControl | undefined;
  let workspace!: HTMLDivElement;
  let themeKey = false;
  const appWindow = "__TAURI_INTERNALS__" in window ? getCurrentWindow() : null;
  const filesShown = () => !!filesTab() && !settingsOpen() && !demoMode && !!activeProject().path;
  const browserShown = () => browserOpen() && !!chatId() && !settingsOpen() && !demoMode;
  const wantedBrowser = () => Math.max(360, preferences.browserWidth);
  const wantedFiles = () => Math.max(300, Math.min(640, preferences.filesWidth));
  // While a panel moves, everything beside it is laid out for the part of it that stands there now
  const filesShare = createPanelShare(filesShown, wantedFiles, .24);
  const browserShare = createPanelShare(browserShown, wantedBrowser, .24);
  const limit = createMemo(() => {
    const reserve = 450 + 90 * filesShare() * browserShare();
    return Math.round(Math.max(244, Math.min(480, windowSize().width - reserve)));
  });
  const sidebarWidth = createMemo(() => Math.min(limit(), Math.max(244, preferredSidebar())));
  const sidebarShare = createPanelShare(sidebarOpen, sidebarWidth, .2);
  const visibleSidebar = createMemo(() => Math.round(sidebarWidth() * sidebarShare()));
  // The panels on the right, each open by its share, squeezed when the chat has no room left
  const rightPanels = (filesPart: number, browserPart: number) => {
    const available = windowSize().width - visibleSidebar();
    const minimum = 160 * filesPart + 180 * browserPart;
    const room = Math.max(0, available - 420, Math.min(minimum, available - 300));
    const wanted = { files: wantedFiles() * filesPart, browser: wantedBrowser() * browserPart };
    const scale = Math.min(1, room / Math.max(1, wanted.files + wanted.browser));
    const least = 120 * filesPart * browserPart;
    const browser = Math.min(room - least, Math.max(least, wanted.browser * scale));
    return { room, browser, files: scale < 1 ? room - browser : wanted.files };
  };
  const panels = createMemo(() => rightPanels(filesShare(), browserShare()));
  const visibleBrowser = () => Math.round(panels().browser);
  const visibleFiles = () => Math.round(panels().files + panels().browser) - visibleBrowser();
  // The size a moving panel is drawn at: its own once it is fully open
  const openFiles = createMemo(() => rightPanels(1, browserShare()));
  const openBrowser = createMemo(() => rightPanels(filesShare(), 1));
  const filesWidth = () => Math.round(openFiles().files + openFiles().browser) - Math.round(openFiles().browser);
  const browserWidth = () => Math.round(openBrowser().browser);
  const fitBrowser = (width: number) => Math.round(Math.max(360, Math.min(width, panels().room - visibleFiles())));
  const fitFiles = (width: number) => Math.round(Math.max(300, Math.min(width, 640, panels().room - visibleBrowser())));
  const workspaceWidth = createMemo(() => windowSize().width - visibleSidebar() - visibleFiles() - visibleBrowser());
  const composerWidth = createMemo(() => Math.min(706, workspaceWidth() - (panelMode || workspaceWidth() < 560 ? 24 : 50)));
  const projectChoices = createMemo(() => demoMode
    ? [...demo().projectChoices, ...addedProjects().filter(item => !demo().projectChoices.some(project => project.path === item.path))]
    : serverProjects());
  // The listed entry carries the branch the server last reported
  const activeProject = createMemo(() => {
    const chosen = session()?.project ?? project();
    return projectChoices().find(item => samePath(item.path, chosen.path)) ?? chosen;
  });
  // Newest first; subagents' sessions open from their cards, archived ones are not listed
  // A row keeps its object while the list reorders, so its spinner is not rebuilt by every server update
  const [listed, setListed] = createStore<Session[]>([]);
  createComputed(() => setListed(reconcile(demoMode ? [...demo().sessions, ...localSessions()] : Object.values(serverSessions)
    .filter(item => !item.parentID && !item.time.archived && !item.temporary)
    .sort((a, b) => b.time.updated - a.time.updated)
    .map(item => ({
      id: item.id, title: item.title, busy: !!serverBusy[item.id],
      project: item.noProject ? noProject(item.directory) : projectChoices().find(choice => samePath(choice.path, item.directory)) ?? folderProject(item.directory),
    })), { key: "id" })));
  const listedSessions = () => listed;
  const recentSessions = createMemo(() => demoMode ? demo().recent : listedSessions().slice(0, recentCount));
  const projectSessions = createMemo(() => listedSessions().filter(entry => projectChoices().some(item => samePath(item.path, entry.project.path))));
  createEffect(() => { if (!demoMode) watchDirectories(projectChoices().map(item => item.path).filter(Boolean)); });
  const sessionsByProject = createMemo(() => {
    const groups = new Map<string, Session[]>();
    for (const entry of projectSessions()) {
      const entries = groups.get(entry.project.path);
      if (entries) entries.push(entry);
      else groups.set(entry.project.path, [entry]);
    }
    return groups;
  });
  const sidebarProjects = createMemo(() => projectChoices().filter(item => sessionsByProject().has(item.path)));

  const showBranch = () => !session() && !!activeProject().branch;
  createEffect(() => { document.documentElement.dataset.marks = preferences.markStyle; });
  const terminalShown = () => terminalOpen() && !settingsOpen() && !demoMode && !!activeProject().path;
  // The chat keeps at least 220px under the title bar
  const fitTerminal = (height: number) => Math.round(Math.max(120, Math.min(height, windowSize().height - barHeight + 1 - (attachments().length ? 284 : 220))));
  const terminalHeight = createMemo(() => fitTerminal(preferences.terminalHeight));
  const terminalShare = createPanelShare(terminalShown, terminalHeight, .2);
  const visibleTerminal = createMemo(() => Math.round(terminalHeight() * terminalShare()));
  function roomHeight() { return windowSize().height - barHeight + 1 - visibleTerminal(); }
  const sidebarEdge = createMemo(() => edgeInk(sidebarWidth() * sidebarShare()));
  // The line over the terminal takes a pixel of its own
  const overTerminal = () => visibleTerminal() && visibleTerminal() + 1;
  // A panel on its way out keeps showing what it had
  const panelFolder = createMemo<string>(last => activeProject().path || last, "");
  const panelFilesTab = createMemo<FilesTab>(last => filesTab() ?? last, "files");
  const panelChat = createMemo<string | null>(last => chatId() ?? last, null);
  // A chat switched to or created with the panel open gets a tab, as opening the panel would give
  createEffect(on(chatId, id => { if (id && browserShown()) openFirstBrowserTab(id); }));
  createEffect(on(() => activeProject().path, path => {
    setOpenedDiff(null);
    if (!path || demoMode) return;
    // A project switched to with the panel open gets a terminal, as opening the panel would give
    void loadTerminals(path).then(() => {
      if (terminalShown() && activeProject().path === path && !terminalsOf(path).length) newTerminal();
    }).catch(() => {});
  }));
  // Up to 15 whole lines, fewer in a low window; the text past them scrolls
  const maxTextHeight = createMemo(() => {
    const space = roomHeight() - (attachments().length ? 206 : 95) - queueHeight();
    const available = session() ? roomHeight() / 2 : roomHeight() / 2 + 28 - (workspaceWidth() <= 490 ? 68 : 40);
    const lines = Math.floor((Math.min(space, available) - 18) / 21);
    return 21 * Math.max(1, Math.min(15, lines));
  });

  function newSession(target?: Project) {
    closeSettings();
    setOpenedDiff(null);
    setAgentChat(null);
    if (!session()) {
      if (target) setProject(target);
      requestAnimationFrame(() => composerField.focus());
      return;
    }
    setProject(target ?? (serverSessions[session()!.id]?.noProject ? null : session()!.project));
    setActiveChat(null);
    setPanel(null);
    setError(null);
    requestAnimationFrame(() => composerField.focus());
  }
  function openSession(next: Session) {
    if (!demoMode) openChat(next.id);
    setAgentChat(null);
    setActiveChat({ session: next });
    setPanel(null);
    setError(null);
  }
  async function addAttachments(pending: Promise<Attachment[]>, key = draftKey()) {
    const read = await pending.catch(error => { showFailure(error); return []; });
    if (!read.length) return;
    if (key === draftKey()) setAttachments(list => [...list, ...read]);
    else {
      mergeDraft(key, [], read);
      read.forEach(releaseAttachment);
    }
  }
  function removeAttachment(id: string) {
    const removed = attachments().find(item => item.id === id);
    if (removed) releaseAttachment(removed);
    setAttachments(list => list.filter(item => item.id !== id));
  }
  function clearAttachments() {
    attachments().forEach(releaseAttachment);
    setAttachments([]);
  }
  let pickerKey = "";
  const attachFiles = () => void addAttachments(pickFiles(() => {
    pickerKey = draftKey();
    filePicker.click();
  }));
  // Each chat keeps what was typed in it; the new chat has one draft for any project, so choosing one leaves the text. They live through restarts
  const draftKey = createMemo(() => session()?.id ?? newChatDraft);
  const [restoring, setRestoring] = createSignal(false);
  const [editedId, setEditedId] = createSignal<string>();
  let restoreVersion = 0;
  function restoreDraft(key: string) {
    if (key !== draftKey()) return;
    const version = ++restoreVersion;
    const saved = draftOf(key);
    batch(() => {
      clearAttachments();
      setEditedId(saved?.editedId);
      setRestoring(!!saved?.files.length);
      setDraft(saved?.pieces ?? []);
    });
    if (saved?.files.length) void restoreFiles(saved.files).then(files => {
      if (version !== restoreVersion) return files.forEach(releaseAttachment);
      batch(() => {
        setRestoring(false);
        setAttachments(list => [...files, ...list]);
      });
    });
  }
  createEffect(on(draftKey, restoreDraft));
  onCleanup(watchDraft(draftKey, () => restoreDraft(draftKey())));
  createEffect(on([draft, attachments, editedId, restoring], () => {
    try { keepDraft(draftKey(), draft(), restoring() ? undefined : attachments(), editedId()); }
    catch (error) { showFailure(error); }
  }, { defer: true }));
  const recover = () => recoverDrafts(accepted, restoreDraft);
  onCleanup(onConnected(recover));
  createEffect(on(chatId, () => setOpenedDiff(null)));
  createEffect(() => {
    const id = chatId();
    if (!demoMode && id && (!serverSessions[id] || serverSessions[id].time.archived)) untrack(() => newSession());
  });
  function historyReady() { return demoMode || !chatId() || !!chats[chatId()!]?.ready; }
  const composerVisible = () => !settingsOpen() && !agentChat() && !pendingAsk() && !openedDiff() && !panelOffline() && !document.querySelector('[aria-modal="true"]');
  const attachmentProblem = (file: Attachment) => file.image && !model().images ? tr().attachments.unsupported : undefined;
  const canSend = () => historyReady() && !!model().id && !restoring() && !agentChat() && (hasContent(draft()) || attachments().length > 0) && !attachments().some(attachmentProblem);
  // A command runs on a chat that exists and is quiet; otherwise its mark turns red and nothing is sent
  const commandsWork = () => !!session() && !viewedBusy();
  const [commandRefused, setCommandRefused] = createSignal(false);
  const stopping = () => viewedBusy() && (demoMode || !canSend());
  function send() {
    const pieces = draft();
    const text = plainText(pieces).trim();
    const files = attachments();
    // The server queues what is sent while the chat answers; the demo has no queue
    if (!composerVisible() || !canSend() || (demoMode && chatBusy())) return;
    if (!commandsWork() && marksOf(pieces).some(mark => mark.kind === "command")) return void setCommandRefused(true);
    // Refused before a new chat opens, so nothing is left empty and the text stays in the composer
    if (!demoMode && trafficOff()) return void showFailure(new Error(tr().window.trafficOffError));
    // Taken before a new session opens: opening one releases the files left in the composer
    if (!demoMode) return sendRemote(pieces, files);
    setAttachments([]);
    let target = session();
    if (!target) {
      const next = { id: `local-${++localSession}`, project: project(), title: text.split("\n")[0] || files[0].name };
      setLocalSessions(entries => [...entries, next]);
      if (next.project.path) revealProject(next.project.path);
      openSession(next);
      target = next;
    }
    ensureChat(target.id, target.title);
    setDraft([]);
    void play(target.id, text, nextScript(), { model: model().name, attachments: files });
  }
  const creating = new Map<string, Promise<Session>>();
  function startSession(key: string, origin: Project) {
    const pending = creating.get(origin.path);
    if (pending) return pending;
    const creation = (panelMode ? createSession("", panelSession()) : createSession(origin.path)).then(created => {
      if (!panelMode && origin.path && !samePath(created.directory, origin.path)) throw new Error(created.directory);
      const target = { id: created.id, title: created.title, project: origin.path ? origin : noProject(created.directory) };
      if (draftKey() === key) {
        const typed = draft();
        const files = attachments();
        if (hasContent(typed) || files.length) {
          keepDraft(created.id, typed, files);
          keepDraft(key, [], []);
        }
        if (origin.path) revealProject(origin.path);
        openSession(target);
      }
      return target;
    }).finally(() => creating.delete(origin.path));
    creating.set(origin.path, creation);
    return creation;
  }

  function sendRemote(pieces: Piece[], files: Attachment[]) {
    const key = draftKey();
    const origin = { ...activeProject() };
    const current = session();
    const ref = modelRef(chatId(), model());
    const messageId = editedId() ?? nextMessageId();
    let update: ReturnType<typeof holdDraft>;
    try { update = holdDraft(messageId, key, pieces, files, editedId()); }
    catch (error) { showFailure(error); return; }
    batch(() => {
      setEditedId(undefined);
      setAttachments([]);
      setDraft([]);
    });
    void withDraft(messageId, async () => {
      let submitted = false;
      try {
        const target = current ?? await startSession(key, origin);
        update(target.id);
        await sendToServer(target.id, { pieces, files, model: ref, messageId, submitting: parts => {
          update(target.id, parts);
          submitted = true;
        } });
        finishDraft(messageId, false);
      } catch (error) {
        files.forEach(releaseAttachment);
        if (!submitted || !(error instanceof LostReply)) {
          const savedKey = finishDraft(messageId, true);
          if (savedKey && savedKey !== key && isEmpty(savedKey)) leaveEmptyChat(savedKey);
          else if (savedKey) restoreDraft(savedKey);
        }
        if (!(error instanceof DOMException && error.name === "AbortError")) showFailure(error);
      }
    }).catch(showFailure);
  }

  /** A chat that never got going: its text goes back to the new chat's composer. */
  function leaveEmptyChat(id: string) {
    moveDraft(id, newChatDraft);
    if (session()?.id === id) newSession();
    else restoreDraft(newChatDraft);
    void deleteSession(id).catch(showFailure);
  }

  async function filesOf(key: string, parts: readonly { type: string }[], files: Attachment[]) {
    for (const part of parts as Prompt["parts"]) if (part.type === "file") {
      const url = part.url.startsWith("attachment:") ? "/file?session=" + encodeURIComponent(key) + "&name=" + encodeURIComponent(part.url.slice(11)) : part.url;
      files.push(await restoreAttachment({ ...part, url }));
    }
  }

  const takingBack = new Set<string>();
  // Stopped before the first token of a new chat, the message is taken back instead of leaving an empty chat
  function stop() {
    const id = viewedChat()!;
    if (demoMode || agentChat() || queued().length || !unanswered(chats[id].messages)) return stopChat(id);
    if (takingBack.has(id)) return;
    takingBack.add(id);
    void takeBack(id).catch(cause => { stopChat(id); showFailure(cause); }).finally(() => takingBack.delete(id));
  }
  async function takeBack(id: string) {
    await cancelSending(id);
    // A message that didn't reach the server has already brought its text back
    if (session()?.id !== id) return;
    const history = await request("sessionMessages", { sessionID: id });
    const files: Attachment[] = [];
    try {
      await filesOf(id, history[0]?.parts ?? [], files);
      const quiet = history.length > 0 && !queued().length && unanswered(history.map(toMessage)) && unanswered(chats[id].messages);
      if (session()?.id !== id || !quiet) return stopChat(id);
      mergeDraft(id, piecesOf(history[0].parts), files);
      leaveEmptyChat(id);
    } finally { files.forEach(releaseAttachment); }
  }

  createEffect(on([viewedChat, viewedBusy], () => setRollback(undefined), { defer: true }));
  let rollingBack = false;
  async function rollingOnce(action: () => Promise<unknown>) {
    if (rollingBack) return;
    rollingBack = true;
    await action().catch(showFailure);
    rollingBack = false;
  }
  const askRollback = (messageId: string) => rollingOnce(async () => {
    const chatId = session()!.id;
    const files = await request("sessionRollbackFiles", { sessionID: chatId, messageID: messageId });
    if (!files.some(file => !file.kept)) return rollBack({ chatId, messageId, files }, false);
    if (viewedChat() === chatId && !viewedBusy()) setRollback({ chatId, messageId, files });
  });
  async function rollBack(asked: RollbackAsk, withFiles: boolean) {
    const taken = await request("sessionRollback", { sessionID: asked.chatId, messageID: asked.messageId, files: withFiles });
    setRollback(undefined);
    const files: Attachment[] = [];
    await filesOf(asked.chatId, taken.parts, files).catch(showFailure);
    rollDraft(asked.chatId, piecesOf(taken.parts), files);
    files.forEach(releaseAttachment);
    restoreDraft(asked.chatId);
    if (draftKey() === asked.chatId) composerField?.focus();
  }
  const restoreRolled = (id: string) => rollingOnce(async () => {
    const kept = await request("sessionRestore", { sessionID: id });
    dropRolled(id);
    restoreDraft(id);
    if (kept.length) showFailure(tr().rollback.notRestored(kept.join(", ")));
  });

  async function editQueued(prompt: Prompt) {
    const key = prompt.sessionID;
    const files: Attachment[] = [];
    try {
      await filesOf(key, prompt.parts, files);
      const taken = await unqueue(key, prompt.messageID);
      if (!taken) return;
      mergeDraft(key, piecesOf(taken.parts), files, taken.messageID);
      if (draftKey() === key) {
        restoreDraft(key);
        composerField?.focus();
      }
    } catch (error) { showFailure(error); }
    finally { files.forEach(releaseAttachment); }
  }
  function openAgentChat(id: string) {
    if (!demoMode) openChat(id);
    setAgentChat(id);
  }
  // Only the projects shown in the sidebar move; the hidden ones keep their places in the full list
  function moveProject(from: number, to: number) {
    if (demoMode) return;
    const shown = sidebarProjects().map(item => item.path);
    const moved = [...shown];
    moved.splice(to, 0, ...moved.splice(from, 1));
    let next = 0;
    reorderProjects(projectChoices().map(item => shown.includes(item.path) ? moved[next++] : item.path)).catch((cause: Error) => setError(cause.message));
  }
  function saveProjectName(path: string, name: string) {
    setRenaming(null);
    if (!demoMode) renameProject(path, name).catch((cause: Error) => setError(cause.message));
  }
  function renameChat(target: Session, title: string) {
    if (!demoMode) renameSession(target.id, title).catch((cause: Error) => setError(cause.message));
  }
  function removeChat(target: Session, removal: Removal) {
    if (session()?.id === target.id) newSession();
    const remove = removal === "deleteChat" ? deleteSession : archiveSession;
    if (!demoMode) remove(target.id).catch((cause: Error) => setError(cause.message));
  }
  function forgetProject(path: string) {
    if (demoMode) return;
    if (chosenProject() && samePath(chosenProject()!.path, path)) setProject(undefined);
    removeProject(path).catch((cause: Error) => setError(cause.message));
  }
  // Settings show the sidebar; leaving them brings back what was there before
  let sidebarBeforeSettings = false;
  function openSettings() {
    setOpenedDiff(null);
    setPanel(null);
    if (!settingsOpen()) sidebarBeforeSettings = sidebarOpen();
    setSidebarOpen(true);
    setSettingsOpen(true);
  }
  function closeSettings() {
    if (!settingsOpen()) return;
    setSettingsOpen(false);
    setSidebarOpen(sidebarBeforeSettings);
  }
  // The panel has only the intro, the chat and the offline screen: any other view closes at once
  if (panelMode) createEffect(() => {
    if (settingsOpen()) closeSettings();
    if (openedDiff()) setOpenedDiff(null);
    if (filesTab()) setFilesTab(null);
    if (browserOpen()) setBrowserOpen(false);
    if (terminalOpen()) setTerminalOpen(false);
    if (newProjectOpen()) setNewProjectOpen(false);
    if (renaming()) setRenaming(null);
  });
  function togglePanel(next: Panel) { setPanel(panel() === next ? null : next); }
  function openEffort() { togglePanel("effort"); }
  const panelButton = (kind: Panel) => () => document.querySelector<HTMLElement>(`button[data-panel-trigger="${kind}"]`) ?? undefined;
  // The list opens once it is loaded: the popup takes its height from the first rows it shows
  let branchPath = "";
  createEffect(on(() => activeProject().path, () => {
    branchPath = "";
    if (panel() === "branch") closePanel();
  }));
  async function openBranches() {
    if (panel() === "branch") return closePanel();
    const path = branchPath = activeProject().path;
    const list = await listBranches(path).catch((cause: Error) => void setError(cause.message));
    if (!list || path !== branchPath || settingsOpen() || session()) return;
    setBranches(list);
    setBranchError("");
    setPanel("branch");
  }
  // A failed switch leaves the branch as it was and the list open with git's message
  async function chooseBranch(branch: string) {
    if (branchPath !== activeProject().path || branch === activeProject().branch) return closePanel();
    try {
      await switchBranch(branchPath, branch);
      closePanel();
    } catch (cause) {
      setBranchError(cause instanceof Error ? cause.message : String(cause));
    }
  }
  function openNewProject() { setPanel(null); setNewProjectOpen(true); }
  async function addProject(next: Project) {
    if (!demoMode) {
      const added = await addServerProject(next.path, next.name).then(list => list.find(item => samePath(item.path, next.path))).catch((cause: Error) => void setError(cause.message));
      if (!added) return;
      setProject(added);
    } else {
      const existing = projectChoices().find(item => samePath(item.path, next.path));
      if (!existing) setAddedProjects([...addedProjects(), next]);
      setProject(existing ?? next);
    }
    setActiveChat(null);
    setNewProjectOpen(false);
  }
  function closePanel() { setPanel(null); }
  async function openProject(path = activeProject().path) {
    try {
      await invoke("open_project", { path });
      setError(null);
    } catch (cause) {
      setError(tr().errors.openFolder(path));
    }
  }
  function toggleFiles(tab: FilesTab) {
    setFilesTab(filesShown() && filesTab() === tab ? null : tab);
  }
  function toggleBrowser() {
    if (browserShown()) return setBrowserOpen(false);
    setBrowserOpen(true);
    const id = chatId();
    if (id) openFirstBrowserTab(id);
  }
  // The browser of a chat without tabs starts an empty one
  function openFirstBrowserTab(id: string) {
    void ensureBrowser(id).catch(showFailure);
  }
  function toggleTerminal() {
    if (!activeProject().path) return;
    if (terminalShown()) return setTerminalOpen(false);
    setTerminalOpen(true);
    if (!terminalsOf(activeProject().path).length) newTerminal();
  }
  function newTerminal() {
    if (!activeProject().path) return;
    setTerminalOpen(true);
    void openTerminal(activeProject().path).catch(showFailure);
  }
  const commands: Record<ShortcutAction, () => void> = {
    openSettings, toggleSidebar: () => setSidebarOpen(value => !value), openProject: openNewProject,
    newSession: () => newSession(), toggleChanges: () => toggleFiles("changes"), toggleFileTree: () => toggleFiles("files"),
    chooseModel: () => { if (composerVisible() && !modelLoading()) togglePanel("model"); },
    nextEffort: () => {
      const levels = model().efforts;
      if (composerVisible() && !modelLoading() && levels.length) pickEffort(chatId(), model(), levels[(levels.indexOf(effort() ?? "") + 1) % levels.length]);
    },
    toggleTerminal, newTerminal,
    focusInput: () => { if (composerVisible()) composerField.focus(); },
    attachFile: () => { if (composerVisible()) attachFiles(); },
  };
  function keyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || panelOffline()) return;
    if (document.querySelector('[aria-modal="true"]')) {
      if (event.key === "Escape") { setNewProjectOpen(false); setRenaming(null); }
      return;
    }
    if (settingsOpen() && event.key !== "Escape") return;
    if (event.code === "KeyT" && !event.repeat && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && !event.isComposing && !newProjectOpen() && !renaming()) {
      const active = document.activeElement;
      const typed = active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement ? !active.readOnly && !active.disabled : active instanceof HTMLElement && active.isContentEditable;
      if (typed) return;
      themeKey = true;
      return;
    }
    if (themeKey && (event.key === "ArrowRight" || event.key === "ArrowLeft") && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
      event.preventDefault();
      const current = themeIds.indexOf(previewedTheme());
      previewTheme({ theme: themeIds[(current + (event.key === "ArrowRight" ? 1 : themeIds.length - 1)) % themeIds.length] });
      return;
    }
    if (themeKey && event.code === "KeyD" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      previewTheme({ theme: "oc-2" });
      return;
    }
    if (themeKey && !event.repeat) finishThemeKey();
    const action = shortcutAction(event);
    if (action && (!panelMode || ["focusInput", "attachFile", "chooseModel", "nextEffort", "newSession"].includes(action))) {
      if (demoMode && ["toggleChanges", "toggleFileTree", "toggleTerminal", "newTerminal"].includes(action)) return;
      event.preventDefault();
      if (!event.repeat) commands[action]();
      return;
    }
    if (event.key === "Escape" && newProjectOpen()) { setNewProjectOpen(false); event.preventDefault(); }
    if (event.key === "Escape" && renaming()) { setRenaming(null); event.preventDefault(); }
    else if (event.key === "Escape" && panel()) { closePanel(); event.preventDefault(); }
    else if (event.key === "Escape" && settingsOpen()) { closeSettings(); event.preventDefault(); }
    else if (event.key === "Escape" && rollback()) { setRollback(undefined); event.preventDefault(); }
    if (event.key === "Tab") document.documentElement.classList.add("keyboard-focus");
  }
  function finishThemeKey() { themeKey = false; }
  function keyUp(event: KeyboardEvent) {
    if (event.code === "KeyT") finishThemeKey();
  }
  function startResize(event: PointerEvent) {
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = sidebarWidth();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const move = (next: PointerEvent) => setPreferredSidebar(Math.min(limit(), Math.max(244, startWidth + next.clientX - startX)));
    const stop = () => { handle.removeEventListener("pointermove", move); handle.removeEventListener("pointerup", stop); handle.removeEventListener("pointercancel", stop); };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", stop);
    handle.addEventListener("pointercancel", stop);
  }
  if (demoMode) for (const entry of history) {
    const known = demo().sessions.find(item => item.id === entry.chatId);
    ensureChat(entry.chatId, known?.title ?? entry.text);
    void play(entry.chatId, entry.text, entry.script, { instant: true, model: models[0].name });
  }

  onMount(() => {
    applyTheme();
    const updateSize = () => setWindowSize({ width: innerWidth, height: innerHeight });
    const updateTheme = () => applyTheme();
    const dropKeyboardFocus = () => document.documentElement.classList.remove("keyboard-focus");
    const colorScheme = matchMedia("(prefers-color-scheme: dark)");
    window.addEventListener("resize", updateSize);
    window.addEventListener("keydown", keyDown);
    window.addEventListener("keyup", keyUp);
    window.addEventListener("pointerdown", dropKeyboardFocus);
    colorScheme.addEventListener("change", updateTheme);
    const stopDrops = watchFileDrops({ enabled: composerVisible, onDragging: setDragging, onDrop: pending => void addAttachments(pending) });
    let projectReady: Promise<void> = Promise.resolve();
    const direct = directServer();
    if (direct) connectDirectly(direct);
    else if (panelMode) startPanel();
    if ((appWindow || demoMode) && !panelMode) void startUpdates().catch(() => {});
    if (!demoMode && !panelMode) startAlerts(id => { const target = listedSessions().find(item => item.id === id); if (target) openSession(target); },
      id => session()?.id === id && !settingsOpen() && !agentChat() && !openedDiff());
    if (appWindow) {
      void startConnection();
      projectReady = demoMode ? invoke<string>("project_root").then(root => {
        const next = createDemo(root);
        setDemo(next);
        next.projects.slice(0, 2).forEach(item => revealProject(item.path));
      }).catch(() => {}) : invoke<{ path: string; name: string } | null>("start_folder").then(folder => {
        if (folder) setProject({ path: serverPath(folder.path), name: folder.name, branch: "" });
      }).catch(() => {});
    }
    // A server that doesn't answer shouldn't hold the start screen: its banner says what went wrong
    if (!demoMode) {
      const listed = Promise.race([projectsLoaded, new Promise<void>(resolve => setTimeout(resolve, 4000))]);
      projectReady = Promise.all([projectReady, listed]).then(() => {});
    }
    if (appWindow) {
      void appWindow?.isMaximized().then(setMaximized);
      void appWindow?.onResized(async () => setMaximized(await appWindow.isMaximized()));
    }
    const startup = document.getElementById("startup");
    const finish = async () => {
      if (appWindow) {
        importTheme(await invoke<ThemeChoice | null>("theme_choice").catch(() => null));
      }
      void loadCatalog();
      await Promise.all([projectReady, installFont(preferences.fonts.ui), document.fonts.ready, document.fonts.load("12px Inter"), new Promise<void>(resolve => {
        const watermark = new Image();
        watermark.onload = () => resolve();
        watermark.onerror = () => resolve();
        watermark.src = `${import.meta.env.BASE_URL}watermark.png`;
      }), new Promise(resolve => setTimeout(resolve, 300))]);
      requestAnimationFrame(() => requestAnimationFrame(() => {
        startup?.classList.add("leaving");
        setTimeout(() => startup?.remove(), 300);
      }));
    };
    void finish();
    onCleanup(() => {
      window.removeEventListener("resize", updateSize);
      window.removeEventListener("keydown", keyDown);
      window.removeEventListener("keyup", keyUp);
      window.removeEventListener("pointerdown", dropKeyboardFocus);
      colorScheme.removeEventListener("change", updateTheme);
      stopDrops();
    });
  });

  // Уведомления живут в наборе, старый сигнал ошибки только передаёт им текст
  createEffect(() => {
    const text = error();
    if (!text) return;
    notify("error", text);
    setError(null);
  });
  const noFolder = () => !activeProject().path;
  const browserTool: BarTool = { icon: "bar/globe", get label() { return tr().window.browser; }, get active() { return browserShown(); }, onClick: () => { if (!demoMode) toggleBrowser(); } };
  const folderTools: BarTool[] = [
    { icon: "bar/terminal", get label() { return tr().window.terminal; }, get active() { return terminalShown(); }, get disabled() { return noFolder(); }, onClick: () => { if (!demoMode) toggleTerminal(); } },
    { icon: "bar/files", get label() { return tr().window.fileTree; }, get active() { return filesShown() && filesTab() === "files"; }, get disabled() { return noFolder(); }, onClick: () => { if (!demoMode) toggleFiles("files"); } },
    { icon: "bar/review", get label() { return tr().window.changes; }, get active() { return filesShown() && filesTab() === "changes"; }, get disabled() { return noFolder(); }, onClick: () => { if (!demoMode) toggleFiles("changes"); } },
  ];
  const tools = () => settingsOpen() ? [] : session() ? [browserTool, ...folderTools] : folderTools;
  const chooseProject = (item: Project | null) => { if (!session()) setProject(item); closePanel(); };
  const projectList = (): Choice[] => {
    const sameName = (item: Project) => projectChoices().some(other => other !== item && other.name === item.name);
    return projectChoices().map(item => ({ key: item.path, label: item.name, icon: "grid/folder", hint: sameName(item) ? item.path : undefined, picked: item === activeProject(), onPick: () => chooseProject(item) }));
  };
  const withoutProject = (): Choice => ({ key: "", label: tr().composer.noProject, icon: "grid/folder", picked: !activeProject().path, onPick: () => chooseProject(null) });
  const branchList = (): Choice[] => branches().map(name => ({ key: name, label: name, icon: "grid/branch", picked: name === activeProject().branch, onPick: () => void chooseBranch(name) }));

  return <div class="app-shell" style={{ "--height-bar": `${barHeight}px`, "--sidebar-content-width": `${sidebarWidth()}px` }}>
    <Show when={!panelMode} fallback={<PanelHeader intro={!session()} onNewChat={() => newSession()} />}>
      <TitleBar title={viewTitle() || tr().window.newChat} inChat={!!session()} sidebarOpen={sidebarOpen()} covered={newProjectOpen() || !!renaming()} trafficOff={!!proxySettings()?.blocked}
        maximized={maximized()} window={appWindow} tools={tools()} onSidebar={() => setSidebarOpen(!sidebarOpen())} onNewChat={() => newSession()} />
    </Show>

    <Show when={!panelMode}>
    <aside class="sidebar" classList={{ collapsed: !visibleSidebar() }} inert={!sidebarOpen()} style={panelStyle("left", sidebarShare(), visibleSidebar(), sidebarWidth())}>
      <Show when={!settingsOpen()} fallback={<SettingsNav tab={settingsTab()} onTab={setSettingsTab} onBack={closeSettings} />}>
        <Sidebar projects={sidebarProjects()} chatsOf={path => sessionsByProject().get(path) ?? []} recent={recentSessions()} openChat={session()?.id}
          onNewChat={newSession} onOpen={openSession} onAddProject={openNewProject} onMoveProject={moveProject}
          onRevealProject={item => void openProject(item.path)} onRenameProject={setRenaming} onForgetProject={item => forgetProject(item.path)}
          onRenameChat={renameChat} onRemoveChat={removeChat} onSettings={openSettings} />
      </Show>
    </aside>
    <Show when={visibleSidebar() === sidebarWidth()}><div class="sidebar-resize" style={{ left: `${sidebarWidth() - 3}px` }} onPointerDown={startResize} /></Show>
    </Show>

    <main ref={workspace} class="workspace panel-frame" classList={{ home: !session(), "compact-footer": !agentChat() && !panelMode && workspaceWidth() <= 490, "sidebar-open": visibleSidebar() > 0, "files-open": visibleFiles() > 0, "terminal-open": visibleTerminal() > 0 }}
      style={{ "--left-edge": sidebarEdge(), "--right-edge": edgeInk(panels().files), left: `${visibleSidebar()}px`, right: `${visibleFiles() + visibleBrowser()}px`, bottom: `${visibleTerminal()}px`, "border-radius": `${Math.min(10, visibleSidebar())}px ${Math.min(10, visibleFiles())}px 0 0`, "--composer-width": `${composerWidth()}px`, "--field-height": `${Math.round(fieldHeight()) + queueHeight()}px`, "--queue-height": `${queueHeight()}px`, "--dock-height": `${dockHeight()}px`, "--tray-height": attachments().length && !agentChat() ? "122px" : "0px" }}>
      <Show when={!settingsOpen()} fallback={<SettingsPanel tab={settingsTab()} directory={activeProject().path} />}>
      <Show when={!session()}><div class="watermark"><Show when={panelMode} fallback={<img src={`${import.meta.env.BASE_URL}watermark.png`} width="312" height="74" alt="" draggable={false} />}>
        <img class="watermark-ring" src={`${import.meta.env.BASE_URL}logo.png`} width="77" height="77" alt="" /></Show></div></Show>
      <Show when={viewedChat()} keyed>{id => <Timeline chatId={id} onOpen={openAgentChat} onBack={() => setAgentChat(null)}
        onRollback={demoMode || agentChat() ? undefined : id => void askRollback(id)} />}</Show>
      <Show when={viewedChat()}><div class="chat-fade" /></Show>
      <Show when={pendingAsk()} keyed>{ask => <div class="question-anchor" style={{ "--room": `${roomHeight()}px` }}><QuestionDock chatId={session()!.id} ask={ask} onHeight={setDockHeight} /></div>}</Show>
      <div class="composer-area" inert={!!pendingAsk() || panelOffline()} classList={{ hidden: !!pendingAsk(), agent: !!agentChat() }}>
      <Show when={attachments().length && !agentChat()}><AttachmentTray files={attachments()} onRemove={removeAttachment}
        problem={attachmentProblem} /></Show>
      <div class="composer panel-frame">
        <Show when={rollback()}>{asked => <RollbackQuestion files={asked().files} narrow={narrow()} onClose={() => setRollback(undefined)}
          onPick={withFiles => void rollingOnce(() => rollBack(asked(), withFiles))} />}</Show>
        <Show when={!rollback() && (undone() || queued().length)}><div class="queue-rows">
          <Show when={undone()}>{taken => <UndoneRow undone={taken()} onRestore={() => void restoreRolled(session()!.id)} />}</Show>
          <For each={queued()}>{prompt =>
          <div class="queue-row">
            <Icon name="queued" />
            <span class="queue-text">{[plainText(piecesOf(prompt.parts)), ...prompt.parts.map(part => part.type === "file" ? part.filename ?? "" : "")].filter(Boolean).join(" · ")}</span>
            <IconButton size="small" icon="grid/skip" label={tr().chat.interruptQueued} onClick={() => void interruptSession(prompt.sessionID, prompt.messageID).catch(showFailure)} />
            <IconButton size="small" icon="grid/pencil" label={tr().chat.editQueued} onClick={() => void editQueued(prompt)} />
            <IconButton size="small" icon="grid/close" label={tr().chat.removeQueued} onClick={() => void unqueue(prompt.sessionID, prompt.messageID)} />
          </div>}</For></div></Show>
        <Show when={!agentChat()}><Press class="icon-button" label={tr().composer.attach} onClick={attachFiles}><span innerHTML={composerIcons.plus} /></Press></Show>
        <input ref={filePicker} type="file" multiple hidden onChange={event => { void addAttachments(Promise.all([...event.currentTarget.files ?? []].map(readAttachment)), pickerKey || draftKey()); pickerKey = ""; event.currentTarget.value = ""; }} />
        <div class="composer-editor">
          <ComposerField value={agentChat() ? [] : draft()} disabled={!!agentChat()} label={tr().composer.message}
            placeholder={agentChat() ? tr().chat.agentLocked : tr().composer.placeholder} directory={activeProject().path}
            refused={commandRefused() && !commandsWork()} control={control => composerField = control} onScroll={control => composerScroll = control}
            maxHeight={maxTextHeight()} onHeight={setTextHeight}
            onChange={pieces => { setDraft(pieces); setCommandRefused(false); requestAnimationFrame(() => composerScroll?.show()); }}
            onEnter={send} onPasteFiles={data => void addAttachments(readPasted(data))} />
        </div>
        <Press label={stopping() ? tr().chat.stop : viewedBusy() ? tr().chat.enqueue : session() ? tr().chat.send : tr().composer.send}
          class={stopping() ? "send-button stopping" : "send-button"}
          onClick={stopping() ? stop : canSend() ? send : undefined}>
          <span innerHTML={composerIcons.send} /><span innerHTML={composerIcons.stop} />
        </Press>
      </div>
      <Popup open={panel() === "model"} anchor={panelButton("model")} label={tr().composer.model(model().name)} width={300} maxHeight={452} onClose={closePanel}>
        <ModelPicker models={availableModels().filter(item => !isHidden(item))} selected={model()} onPick={item => { pickModel(chatId(), item); closePanel(); }}
          onManage={panelMode ? undefined : () => { openSettings(); setSettingsTab("models"); }} /></Popup>
      <Popup open={panel() === "effort"} anchor={panelButton("effort")} label={tr().composer.effortTitle} width={170} onClose={closePanel}>
        <EffortPicker levels={model().efforts} value={effort() ?? ""} fast={fast()} onFast={model().fast ? () => pickFast(chatId(), model(), !fast()) : undefined}
          onPick={level => { pickEffort(chatId(), model(), level); closePanel(); }} /></Popup>
      <Popup open={panel() === "usage"} anchor={panelButton("usage")} label={tr().composer.usage} width={320} onClose={closePanel}>
        <UsagePicker bars={usageBars()} context={context()} onOpen={providerPage()} loadParts={contextParts()} /></Popup>
      <Popup open={panel() === "project"} anchor={panelButton("project")} label={tr().composer.project(activeProject().name)} width={300} maxHeight={380} onClose={closePanel}>
        <ChoicePicker choices={projectList()} last={withoutProject()} search={tr().selector.searchProjects} action={{ icon: "grid/plus", label: tr().selector.addProject, onClick: openNewProject }} /></Popup>
      <Popup open={panel() === "branch"} anchor={panelButton("branch")} label={tr().composer.branch(activeProject().branch)} width={300} maxHeight={340} onClose={closePanel}>
        <ChoicePicker choices={branchList()} search={tr().selector.searchBranches} error={branchError()} /></Popup>
      <div class="composer-controls">
        <Show when={!agentChat() && !panelMode}>
        <div class="project-chip">
          <Press label={tr().composer.project(activeProject().name)} class="project-chip-name" panelTrigger="project" selected={panel() === "project"} onClick={session() ? undefined : () => togglePanel("project")}>
            <Icon name="grid/folder" /><Label text={activeProject().name} />
          </Press>
          <Show when={showBranch()}><Dot /><Press label={tr().composer.branch(activeProject().branch)} class="project-chip-branch" panelTrigger="branch" selected={panel() === "branch"} onClick={demoMode ? undefined : () => void openBranches()}><Icon name="grid/branch" /><Label text={activeProject().branch} /></Press></Show>
        </div>
        </Show>
        <div class="controls-right">
          <Press label={tr().composer.model(shownModel().name)} class={`model-trigger ${modelLoading() ? "loading" : ""}`} panelTrigger="model" selected={panel() === "model"} onClick={agentChat() || modelLoading() ? undefined : () => togglePanel("model")}><Icon name={shownModel().provider.icon} /><Label text={shownModel().name} /></Press>
          <Show when={effort()}>{level => <>
            <Dot />
            <Press label={tr().composer.effort(effortName(level()))} class="effort-trigger" panelTrigger="effort" selected={panel() === "effort"}
              onClick={agentChat() ? undefined : openEffort}><Label text={effortName(level())} /></Press>
          </>}</Show>
          <Show when={model().fast && !effort()}>
            <Dot />
            <Press label="Fast" class="fast-trigger" selected={fast()} onClick={agentChat() ? undefined : () => pickFast(chatId(), model(), !fast())}>
              <Icon name={fast() ? "bolt-filled" : "bolt"} /></Press>
          </Show>
          <Show when={hasUsage()}><Dot /><Press label={tr().composer.usage} class="usage-trigger" panelTrigger="usage" selected={panel() === "usage"} onClick={() => togglePanel("usage")}>
            <Ring size={16} fraction={usageRing()} /></Press></Show>
        </div>
      </div>
      </div>
      </Show>
      <Show when={dragging()}><DropOverlay /></Show>
      <Show when={panelMode && panelOffline()}><PanelOffline /></Show>
      <Show when={openedDiff()}>{diff => <DiffView diff={diff()} directory={activeProject().path} onClose={() => setOpenedDiff(null)} />}</Show>
    </main>
    <Show when={filesShown() || filesShare()}><FilePanel directory={panelFolder()} onOpenFolder={openProject} tab={panelFilesTab()} onTab={setFilesTab} width={filesWidth()} right={visibleBrowser()}
      bottom={overTerminal()} leaving={!filesShown()} motion={panelStyle("right", panels().files / openFiles().files, visibleFiles(), filesWidth())} onWidth={width => setPreference("filesWidth", fitFiles(width))}
      sessionId={session()?.id} messages={session() ? chats[session()!.id]?.messages : undefined} onExpand={setOpenedDiff} /></Show>
    <Show when={browserShown() || browserShare()}><BrowserPanel session={panelChat()} width={browserWidth()} visible={visibleBrowser()} edge={edgeInk(panels().browser)} bottom={overTerminal()}
      leaving={!browserShown()} motion={panelStyle("right", panels().browser / openBrowser().browser, visibleBrowser(), browserWidth())}
      onWidth={width => setPreference("browserWidth", fitBrowser(width))} onHide={() => setBrowserOpen(false)} /></Show>
    <Show when={terminalShown() || terminalShare()}><TerminalPanel directory={panelFolder()} left={visibleSidebar()} height={terminalHeight()} visible={visibleTerminal()}
      edge={edgeInk(terminalHeight() * terminalShare())} sidebarEdge={sidebarEdge()}
      leaving={!terminalShown()} motion={panelStyle("up", terminalShare(), visibleTerminal(), terminalHeight())}
      onHeight={height => setPreference("terminalHeight", fitTerminal(height))} onHide={() => setTerminalOpen(false)} /></Show>
    <NewProjectDialog open={newProjectOpen()} onClose={() => setNewProjectOpen(false)} onAdd={project => void addProject(project)} onError={setError} />
    <RenameProjectDialog project={renaming()} onClose={() => setRenaming(null)} onSave={saveProjectName} />
    <Show when={!panelMode}><ServerBanner /><UpdateDialogs /></Show>
    <Toasts closeLabel={tr().common.close} />
  </div>;
}

render(() => <App />, document.getElementById("root")!);
