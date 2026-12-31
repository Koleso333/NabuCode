import { batch } from "solid-js";
import { createStore, produce, reconcile } from "solid-js/store";
import type { AssistantMessage, CompactionPhase, FilePart, SessionStatus, Message as WireMessage, MessageWithParts, ModelRef, Part as WirePart, Prompt, QuestionRequest, Session as WireSession } from "@nabu/protocol";
import { showFailure } from "../errors";
import { LostReply, ServerError, fileUrl, onConnected, onServerEvent, request, uploadFile } from "../server";
import { iconOf, releaseAttachment } from "../attachments";
import { markOf, piecesOf, plainText, promptParts, type Piece } from "../marks";
import { appendPartText, chats, ensureChat, putMessage, putMessages, putPart, removeMessage, replaceMessages, setChat, type Attachment, type Message, type Part } from "./model";

// Chats filled from the server: history by pages, then its events; the timeline reads the same store as the demo
const pageSize = 30;

type Sessions = Record<string, WireSession>;
const [sessions, setSessions] = createStore<Sessions>({});
const [busy, setBusy] = createStore<Record<string, boolean>>({});
const [compacting, setCompacting] = createStore<Record<string, CompactionPhase | undefined>>({});
/** Messages sent while their session answers, oldest first. */
const [queues, setQueues] = createStore<Record<string, Prompt[]>>({});
export { sessions, busy, queues, compacting };

const turnEndListeners = new Set<(sessionId: string) => void>();
/** A session went from working to idle. */
export function onTurnEnd(listener: (sessionId: string) => void) {
  turnEndListeners.add(listener);
}

export const compactionsOf = (id: string) => sessions[id]?.compactions ?? [];

const loaded = new Set<string>();
const questions = new Map<string, QuestionRequest>();
const versions = new Map<string, number>();
const refreshes = new Map<string, number>();
const queueVersions = new Map<string, number>();
let directoryVersion = 0;
const directoryLoads = new Map<string, number>();
let directories: string[] = [];
let modelName: (ref: { providerID: string; modelID: string }) => string | undefined = () => undefined;

/** The names the assistant messages show come from the model catalog. */
export function nameModels(lookup: typeof modelName) {
  modelName = lookup;
}

/** The server keys sessions by the folder written with forward slashes, as the old GUI sends it. */
export const serverPath = (path: string) => path.replace(/\\/g, "/");

/** The project folders whose sessions are listed; asks the server for the new ones. */
export function watchDirectories(paths: string[]) {
  const next = paths.map(serverPath);
  const added = next.filter(directory => !directories.includes(directory));
  directories = next;
  added.forEach(directory => void loadDirectory(directory));
}

async function loadDirectory(directory: string) {
  const revision = directoryVersion;
  const serial = (directoryLoads.get(directory) ?? 0) + 1;
  directoryLoads.set(directory, serial);
  const snapshot = await Promise.all([
    request("sessionList", { directory }),
    request("sessionStatuses", { directory }),
    request("questionList", { directory }),
  ]).catch(() => undefined);
  if (!snapshot || directoryLoads.get(directory) !== serial) return;
  if (revision !== directoryVersion) return void loadDirectory(directory);
  const [list, statuses, pending] = snapshot;
  batch(() => {
    setSessions(produce(all => {
      for (const [id, session] of Object.entries(all)) if (session.directory === directory) delete all[id];
      for (const session of list) all[session.id] = session;
    }));
    for (const session of list) markStatus(session.id, statuses[session.id] ?? { type: "idle" });
    for (const session of list) {
      questions.delete(session.id);
      if (chats[session.id]?.ask && !pending.some(item => item.id === chats[session.id].ask?.requestId))
        setChat(session.id, { ask: undefined });
    }
    for (const question of pending) showQuestion(question);
  });
}

/** Sessions of every folder for «Недавние»; events keep them current afterwards. */
export const recentCount = 50;
async function loadRecent() {
  const revision = directoryVersion;
  const list = await request("sessionRecent", { limit: recentCount }).catch(() => []);
  if (revision !== directoryVersion) return void loadRecent();
  setSessions(produce(all => { for (const session of list) all[session.id] = session; }));
}

/** Opens a chat of a session, loading its newest page the first time. */
export function openChat(id: string) {
  const session = sessions[id];
  ensureChat(id, session?.title ?? "", { parentId: session?.parentID, busy: !!busy[id] });
  const question = questions.get(id);
  if (question) showQuestion(question);
  if (loaded.has(id) && chats[id].ready) return;
  loaded.add(id);
  void loadPage(id);
  void loadQueue(id);
}

async function loadQueue(id: string) {
  const version = queueVersions.get(id);
  const queue = await request("sessionQueue", { sessionID: id }).catch(() => undefined);
  if (queue && version === queueVersions.get(id)) setQueues(id, reconcile(queue, { key: "messageID" }));
}

// Read through the gap on reconnect. A changing tail must not overwrite newer events.
async function loadPage(id: string, before?: string, keepView?: () => () => void) {
  const serial = (refreshes.get(id) ?? 0) + 1;
  refreshes.set(id, serial);
  const current = () => serial === refreshes.get(id) && loaded.has(id);
  const first = chats[id]?.messages[0]?.id;
  let failures = 0;
  while (current()) {
    const version = versions.get(id);
    try {
      let page = await request("sessionPage", { sessionID: id, before, limit: pageSize });
      if (!current()) return;
      if (!before && versions.get(id) !== version) continue;
      const messages = page.messages.map(toMessage);
      while (!before && first && page.more && messages.length && messages[0].id > first) {
        const cursor = messages[0].id;
        page = await request("sessionPage", { sessionID: id, before: cursor, limit: pageSize });
        if (!current()) return;
        if (!page.messages.length || page.messages[0].info.id >= cursor) throw new Error("Invalid history cursor");
        messages.unshift(...page.messages.map(toMessage));
      }
      if (!before && versions.get(id) !== version) continue;
      const restore = keepView?.();
      batch(() => {
        if (before) putMessages(id, messages);
        else replaceMessages(id, messages);
        setChat(id, { more: page.more, ready: true });
        const question = questions.get(id);
        if (question) showQuestion(question);
      });
      restore?.();
      return;
    } catch (error) {
      if (!current()) return;
      if (++failures <= 2) {
        await new Promise(resolve => setTimeout(resolve, 250 * failures));
        continue;
      }
      if (!before) loaded.delete(id);
      showFailure(error);
      return;
    }
  }
}

// While messages leave or come back, an older page must not take the place of the reading that shows it
const rereads = new Map<string, Promise<void>>();
function reread(id: string) {
  const reading = loadPage(id).finally(() => { if (rereads.get(id) === reading) rereads.delete(id); });
  rereads.set(id, reading);
}

const olderLoading = new Set<string>();
export function loadOlder(id: string, keepView: () => () => void) {
  const first = chats[id]?.messages[0];
  if (!chats[id]?.more || !first || olderLoading.has(id) || rereads.has(id) || !chats[id].ready) return;
  olderLoading.add(id);
  return loadPage(id, first.id, keepView).finally(() => olderLoading.delete(id));
}

// The server answers with `sessionUpdated` / `sessionDeleted`, which update the lists
export const renameSession = (id: string, title: string) => request("sessionRename", { sessionID: id, title });
export const deleteSession = (id: string) => request("sessionDelete", { sessionID: id });
export const archiveSession = (id: string) => request("sessionArchive", { sessionID: id });
/** The queued message goes to the model now: the reply being written is cut off, running tools wrap up; the rest keeps waiting. */
export const interruptSession = (id: string, messageId: string) => request("sessionInterrupt", { sessionID: id, messageID: messageId });

export async function createSession(directory: string, options?: { temporary?: boolean; tools?: string[]; chrome?: string }) {
  const session = await request("sessionCreate", { directory: serverPath(directory), ...options });
  setSessions(session.id, session);
  loaded.add(session.id);
  ensureChat(session.id, session.title, { ready: true });
  return session;
}

type Submission = { pieces: Piece[]; files: Attachment[]; model: ModelRef; messageId: string; submitting: (parts: string[]) => void };
const sending = new Map<string, { controller: AbortController; done: Promise<void> }>();

export const nextMessageId = () => ascendingId("msg");

export function send(sessionId: string, input: Submission) {
  const previous = sending.get(sessionId);
  const controller = previous?.controller ?? new AbortController();
  const done: Promise<void> = (previous?.done.catch(() => {}) ?? Promise.resolve())
    .then(() => submit(sessionId, input, controller.signal))
    .finally(() => {
      if (sending.get(sessionId)?.done === done) sending.delete(sessionId);
    });
  sending.set(sessionId, { controller, done });
  return done;
}

async function submit(sessionId: string, input: Submission, signal: AbortSignal) {
  signal.throwIfAborted();
  const queued = !!busy[sessionId];
  // A message taken back from the queue keeps its id: the queue is ordered by it
  const messageId = input.messageId;
  const marked = promptParts(input.pieces, () => ascendingId("prt"));
  const files = input.files.map(file => ({ id: ascendingId("prt"), file }));
  // Shown under the ids of their parts, so the server's copies replace them instead of adding to them
  const attachments = files.map(item => ({ ...item.file, id: item.id }));
  // A command runs before the message: what is left of it comes from the server once it waits in the queue
  const command = marked.some(part => part.type === "command");
  const optimisticTime = Date.now();
  if (!queued) batch(() => {
    if (!command) {
      putMessage(sessionId, { id: messageId, role: "user", text: plainText(piecesOf(marked)), attachments, pending: true, created: optimisticTime, sent: input.model });
      for (const part of marked) if (part.type !== "file") putPart(sessionId, messageId, toPart(part));
    }
    markBusy(sessionId, true);
  });
  try {
    // Local files go by path, the rest is uploaded first
    const fileParts = await Promise.all(files.map(async item => ({
      type: "file" as const, id: item.id, mime: item.file.mime || "application/octet-stream", filename: item.file.name,
      url: item.file.path ? localUrl(item.file.path) : await uploadFile(sessionId, item.id, item.file.file!, signal),
    })));
    const parts: Prompt["parts"] = [...marked, ...fileParts];
    signal.throwIfAborted();
    input.submitting(parts.map(part => part.id));
    await request("sessionPrompt", { sessionID: sessionId, messageID: messageId, agent: "build", model: input.model, parts });
    if (!queued && !command && chats[sessionId]?.messages.some(item => item.id === messageId && item.pending)) {
      removeMessage(sessionId, messageId);
      void loadPage(sessionId);
    }
    input.files.forEach(releaseAttachment);
  } catch (cause) {
    if (command && cause instanceof ServerError && await accepted(sessionId, messageId, marked.map(part => part.id)).catch(() => false)) {
      showFailure(cause);
      input.files.forEach(releaseAttachment);
      return;
    }
    if (cause instanceof LostReply) {
      if (chats[sessionId]?.messages.some(item => item.id === messageId && item.pending)) removeMessage(sessionId, messageId);
      throw cause;
    }
    if (!queued) batch(() => {
      removeMessage(sessionId, messageId);
      markBusy(sessionId, false);
    });
    throw cause;
  }
}

export async function accepted(sessionID: string, messageId: string, parts: string[]) {
  try {
    return await request("sessionAccepted", { sessionID, messageID: messageId });
  } catch (error) {
    if (!(error instanceof ServerError) || !error.message.includes("sessionAccepted")) throw error;
  }
  // Older servers have no receipts. A queued message can move into history between the two reads.
  const queue = await request("sessionQueue", { sessionID });
  if (queue.some(item => item.messageID === messageId)) return true;
  const history = await request("sessionMessages", { sessionID });
  return history.some(item => item.info.role === "user" &&
    (item.info.id === messageId || item.parts.some(part => parts.includes(part.id))));
}

/** Takes a message back out of the queue; undefined when it already went to the model. */
export async function unqueue(sessionId: string, messageId: string) {
  const prompt = queues[sessionId]?.find(item => item.messageID === messageId);
  const removed = await request("sessionDequeue", { sessionID: sessionId, messageID: messageId }).then(() => true, showFailure);
  return removed ? prompt : undefined;
}

/** Gives up a message still on its way to the server; resolves once its sending has ended either way. */
export async function cancelSending(id: string) {
  const current = sending.get(id);
  current?.controller.abort();
  await current?.done.catch(() => {});
}

export const isEmpty = (id: string) => !chats[id]?.messages.length && !queues[id]?.length && !sending.has(id);

export function abort(id: string) {
  sending.get(id)?.controller.abort();
  void request("sessionAbort", { sessionID: id }).catch(showFailure);
}

function refreshQuestion(id: string, error: unknown) {
  showFailure(error);
  if (sessions[id]) void loadDirectory(sessions[id].directory);
}

export function answer(id: string, answers: string[][]) {
  const ask = chats[id]?.ask;
  if (ask?.requestId) void request("questionReply", { requestID: ask.requestId, answers }).catch(error => refreshQuestion(id, error));
}

export function dismiss(id: string) {
  const ask = chats[id]?.ask;
  if (ask?.requestId) void request("questionReject", { requestID: ask.requestId }).catch(error => refreshQuestion(id, error));
}

function markBusy(id: string, value: boolean) {
  setBusy(id, value);
  if (chats[id]) setChat(id, { busy: value });
}

function markStatus(id: string, status: SessionStatus) {
  markBusy(id, status.type !== "idle");
  setCompacting(id, status.type === "busy" ? status.compaction : undefined);
}

function showQuestion(question: QuestionRequest) {
  questions.set(question.sessionID, question);
  if (!chats[question.sessionID]) return;
  const part = chats[question.sessionID].messages.flatMap(message => message.parts).find(item => item.type === "tool" && item.callId === question.tool.callID);
  setChat(question.sessionID, { ask: { partId: part?.id ?? "", questions: question.questions, requestId: question.id } });
}

export function toMessage(entry: MessageWithParts): Message {
  const message: Message = { ...messageInfo(entry.info), parts: [] };
  for (const part of entry.parts) applyPart(message, part);
  return message;
}

function messageInfo(info: WireMessage): Omit<Message, "parts"> {
  if (info.role === "user") return { id: info.id, role: "user", pending: false, created: info.time.created, sent: info.model };
  const error = info.error && (info.error.name === "MessageAbortedError" ? { kind: "aborted" as const } : { kind: "failed" as const, message: info.error.data.message, provider: info.providerID, details: info.error.data.details });
  return {
    id: info.id, role: "assistant", created: info.time.created, completed: info.time.completed,
    model: modelName(info) ?? info.modelID, error, usage: usageOf(info),
    output: info.tokens.output + info.tokens.reasoning || undefined,
  };
}

// What the model saw on this step plus what it wrote: the context the next step starts from
function usageOf(info: AssistantMessage) {
  const { input, output, reasoning, cache } = info.tokens;
  const tokens = input + output + reasoning + cache.read + cache.write;
  return tokens > 0 ? { tokens, model: `${info.providerID}/${info.modelID}` } : undefined;
}

// A user message shows its text parts and marks as its text and its files as attachments; an assistant's parts as they are
function applyPart(message: Message, part: WirePart) {
  if (part.type === "text" && part.synthetic) return;
  if (part.type === "file") {
    const file = toAttachment(part);
    message.attachments = [...(message.attachments ?? []).filter(item => item.id !== file.id), file];
    return;
  }
  const converted = toPart(part);
  const index = message.parts.findIndex(item => item.id === converted.id);
  if (index >= 0) message.parts[index] = converted;
  else message.parts.push(converted);
  if (message.role === "user") message.text = plainText(piecesOf(message.parts));
}

function toPart(part: Exclude<WirePart, FilePart> | Exclude<Prompt["parts"][number], { type: "file" }>): Part {
  if (part.type === "skill" || part.type === "command") return { id: part.id, type: "mark", mark: markOf(part) };
  if (part.type === "retry") return { id: part.id, type: "retry", attempt: part.attempt, max: part.max, error: part.error, next: part.next };
  if (part.type !== "tool") return { id: part.id, type: part.type, text: part.text };
  const state = part.state;
  return {
    id: part.id, type: "tool", tool: part.tool, callId: part.callID,
    state: {
      status: state.status, input: state.input,
      output: state.status === "completed" ? state.output : undefined,
      images: state.status === "completed" ? state.attachments?.filter(file => file.mime.startsWith("image/")).map(file => fileUrl(file.url)) : undefined,
      error: state.status === "error" ? state.error : undefined,
      metadata: state.status === "completed" || state.status === "running" ? state.metadata : undefined,
    },
  };
}

function toAttachment(part: FilePart): Attachment {
  const name = part.filename ?? part.id;
  const url = fileUrl(part.url);
  const size = part.url.startsWith("data:") ? Math.floor((part.url.length - part.url.indexOf(",") - 1) * 3 / 4) : undefined;
  // A file too big to copy stays on the disk by its path: the page can't show it
  const shown = part.mime.startsWith("image/") && !part.url.startsWith("file://");
  return { id: part.id, name, size, mime: part.mime, icon: iconOf(name, part.mime), image: shown ? url : undefined };
}

function updatePart(sessionId: string, messageId: string, part: WirePart) {
  const message = chats[sessionId]?.messages.find(item => item.id === messageId);
  if (!message) return;
  if (part.type === "file" || message.role === "user") {
    const copy: Message = { ...message, parts: [...message.parts], attachments: message.attachments };
    applyPart(copy, part);
    putMessage(sessionId, { id: copy.id, role: copy.role, created: copy.created, text: copy.text, attachments: copy.attachments });
    if (part.type !== "file") putPart(sessionId, messageId, toPart(part));
    return;
  }
  const converted = toPart(part);
  putPart(sessionId, messageId, converted);
  // The agent card opens the subagent's chat, which takes its name and type from the call
  if (converted.type === "tool" && converted.tool === "agent" && typeof converted.state.metadata?.sessionId === "string") {
    const input = converted.state.input;
    ensureChat(converted.state.metadata.sessionId, String(input.description ?? ""), { parentId: sessionId, agent: input.subagent_type, busy: !!busy[converted.state.metadata.sessionId] });
  }
}

onServerEvent(event => {
  if (["sessionUpdated", "sessionDeleted", "sessionStatus", "questionAsked", "questionClosed"].includes(event.type)) directoryVersion++;
  const changed = event.type === "messageUpdated" ? event.message.sessionID : event.type === "partUpdated" ? event.part.sessionID : undefined;
  if (changed) versions.set(changed, (versions.get(changed) ?? 0) + 1);
  switch (event.type) {
    case "sessionUpdated":
      // Поле, которого у сессии больше нет, уходит и здесь
      setSessions(event.session.id, reconcile(event.session));
      if (chats[event.session.id]) setChat(event.session.id, { title: event.session.title });
      break;
    case "sessionDeleted":
      loaded.delete(event.session.id);
      questions.delete(event.session.id);
      setSessions(produce(all => { delete all[event.session.id]; }));
      break;
    case "sessionStatus": {
      const ended = busy[event.sessionID] && event.status.type === "idle";
      markStatus(event.sessionID, event.status);
      if (ended) turnEndListeners.forEach(listener => listener(event.sessionID));
      break;
    }
    case "messageUpdated": {
      const id = event.message.sessionID;
      if (chats[id]) putMessage(id, messageInfo(event.message));
      break;
    }
    case "sessionHistory":
      versions.set(event.sessionID, (versions.get(event.sessionID) ?? 0) + 1);
      if (loaded.has(event.sessionID)) reread(event.sessionID);
      break;
    case "sessionWarning":
      if (sessions[event.sessionID]) showFailure(sessions[event.sessionID].title + " · " + event.message);
      break;
    case "queueUpdated":
      queueVersions.set(event.sessionID, (queueVersions.get(event.sessionID) ?? 0) + 1);
      batch(() => {
        setQueues(event.sessionID, reconcile(event.queue, { key: "messageID" }));
        // A message sent just as the answer started was shown in the chat, but the server queued it
        if (chats[event.sessionID]) for (const prompt of event.queue) removeMessage(event.sessionID, prompt.messageID);
      });
      break;
    case "partUpdated":
      updatePart(event.part.sessionID, event.part.messageID, event.part);
      break;
    case "partDelta": {
      const id = Object.keys(chats).find(chat => chats[chat].messages.some(message => message.id === event.messageID));
      if (id) versions.set(id, (versions.get(id) ?? 0) + 1);
      if (id) appendPartText(id, event.messageID, event.partID, event.delta);
      break;
    }
    case "questionAsked":
      showQuestion(event.request);
      break;
    case "questionClosed":
      if (questions.get(event.sessionID)?.id === event.requestID) questions.delete(event.sessionID);
      if (chats[event.sessionID]?.ask?.requestId === event.requestID) setChat(event.sessionID, { ask: undefined });
      break;
  }
});

// After a reconnection anything may have changed: lists, statuses and the open chats are read again
onConnected(() => {
  void loadRecent();
  directories.forEach(directory => void loadDirectory(directory));
  for (const id of loaded) {
    setChat(id, { ready: false });
    void loadPage(id);
    void loadQueue(id);
  }
});

let lastStamp = 0;
let counter = 0;
// Same scheme as the server's ids: 6 bytes of time and counter, then a random tail; they sort by creation
function ascendingId(prefix: string) {
  const now = Date.now();
  if (now !== lastStamp) { lastStamp = now; counter = 0; }
  const stamp = BigInt(now) * 0x1000n + BigInt(++counter);
  const hex = (stamp & 0xffffffffffffn).toString(16).padStart(12, "0");
  const chars = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
  const tail = Array.from(crypto.getRandomValues(new Uint8Array(14)), byte => chars[byte % chars.length]).join("");
  return `${prefix}_${hex}${tail}`;
}

// Local files and folders go by path, the server copies files itself
const localUrl = (path: string) => `file://${path.startsWith("/") ? "" : "/"}${encodeURI(path.replace(/\\/g, "/"))}`;
