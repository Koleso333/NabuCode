import { readAttachment, readPaths } from "./attachments";
import type { Attachment } from "./chat/model";
import { showFailure } from "./errors";
import { hasContent, prepend, type Piece } from "./marks";

/** A file kept by its path, or by its bytes in IndexedDB under the attachment's id. */
type SavedFile = { id: string; path?: string; name: string };
type Draft = { pieces: Piece[]; files: SavedFile[]; editedId?: string };
type Pending = Draft & { key: string; session?: string; partIds?: string[] };
const storageKey = "alwaysend-draft:";
const outbox = "alwaysend-pending:";
export const newChatDraft = "new";

function read<T>(key: string): T | undefined {
  try { return JSON.parse(localStorage.getItem(key) ?? "null") ?? undefined; } catch { return undefined; }
}

// Раньше у нового чата был черновик на каждый проект: в общий переходит тот, что от последнего проекта
const sharedKey = "alwaysend-draft-shared";
const lastProject = localStorage.getItem("alwaysend-project");
if (lastProject && !localStorage.getItem(sharedKey)) {
  const old = `${storageKey}new:${lastProject.replace(/\\/g, "/").toLowerCase()}`;
  const text = localStorage.getItem(old);
  if (text && !localStorage.getItem(storageKey + newChatDraft)) localStorage.setItem(storageKey + newChatDraft, text);
  if (text) localStorage.removeItem(old);
}
localStorage.setItem(sharedKey, "1");

export const draftOf = (key: string) => read<Draft>(storageKey + key);

function write(key: string, value: Draft) {
  if (hasContent(value.pieces) || value.files.length) localStorage.setItem(storageKey + key, JSON.stringify(value));
  else localStorage.removeItem(storageKey + key);
}

export function keepDraft(key: string, pieces: Piece[], files?: Attachment[], editedId?: string) {
  const before = draftOf(key)?.files ?? [];
  const saved = files ? files.flatMap(savedFile) : before;
  write(key, { pieces, files: saved, editedId });
  if (!files || sameIds(saved, before)) return;
  for (const file of files) if (!file.path && file.file && !before.some(old => old.id === file.id))
    void run("readwrite", store => store.put(file.file!, file.id)).catch(showFailure);
  if (before.some(file => !saved.some(item => item.id === file.id))) void dropUnused();
}

export function mergeDraft(key: string, pieces: Piece[], files: Attachment[], editedId?: string) {
  const saved = draftOf(key);
  const added = files.flatMap(savedFile);
  for (const file of files) if (file.file) void run("readwrite", store => store.put(file.file!, file.id)).catch(showFailure);
  write(key, { pieces: prepend(pieces, saved?.pieces ?? []), files: [...added, ...saved?.files ?? []], editedId: editedId ?? saved?.editedId });
}

// What the draft of a chat was before a rollback put a message in front of it, and what it became
const rolled = new Map<string, { print: string; before?: Draft }>();
const printOf = (draft?: Draft) => JSON.stringify([draft?.pieces, draft?.files.map(file => file.id)]);

/** Takes the rolled back message out of the draft again, unless it was changed since. */
export function dropRolled(key: string) {
  const known = rolled.get(key);
  rolled.delete(key);
  if (known && printOf(draftOf(key)) === known.print) write(key, known.before ?? { pieces: [], files: [] });
}

/** Puts a rolled back message in front of the draft, in place of the one rolled back before. */
export function rollDraft(key: string, pieces: Piece[], files: Attachment[]) {
  dropRolled(key);
  const before = draftOf(key);
  mergeDraft(key, pieces, files);
  rolled.set(key, { print: printOf(draftOf(key)), before });
}

/** Puts one chat's draft in front of another's. */
export function moveDraft(from: string, to: string) {
  const moved = draftOf(from);
  if (!moved) return;
  const kept = draftOf(to);
  write(to, { pieces: prepend(moved.pieces, kept?.pieces ?? []), files: [...moved.files, ...kept?.files ?? []] });
  localStorage.removeItem(storageKey + from);
}

export function watchDraft(key: () => string, restore: () => void) {
  const change = (event: StorageEvent) => { if (event.key === storageKey + key()) restore(); };
  window.addEventListener("storage", change);
  return () => window.removeEventListener("storage", change);
}

export function holdDraft(id: string, key: string, pieces: Piece[], files: Attachment[], editedId?: string) {
  const pending: Pending = { key, pieces, files: files.flatMap(savedFile), editedId };
  const save = () => localStorage.setItem(outbox + id, JSON.stringify(pending));
  save();
  return (session: string, partIds?: string[]) => {
    pending.key = session;
    pending.session = session;
    pending.partIds = partIds;
    save();
  };
}

export function finishDraft(id: string, restore: boolean) {
  const pending = read<Pending>(outbox + id);
  if (!pending) return;
  if (restore) {
    const saved = draftOf(pending.key);
    write(pending.key, {
      pieces: prepend(pending.pieces, saved?.pieces ?? []),
      files: [...pending.files, ...saved?.files ?? []],
      editedId: pending.editedId ?? saved?.editedId,
    });
  }
  localStorage.removeItem(outbox + id);
  if (pending.files.length) void dropUnused();
  return pending.key;
}

// An open window owns its submissions until the RPC finishes or the window closes.
export function recoverDrafts(accepted: (session: string, id: string, parts: string[]) => Promise<boolean>, refresh: (key: string) => void) {
  for (const name of Object.keys(localStorage).filter(key => key.startsWith(outbox))) {
    void navigator.locks.request(name, { ifAvailable: true }, async lock => {
      if (!lock) return;
      const item = read<Pending>(name);
      if (!item) return;
      const id = name.slice(outbox.length);
      const sent = item.session && item.partIds && await accepted(item.session, id, item.partIds);
      finishDraft(id, !sent);
      if (!sent) refresh(item.key);
    }).catch(showFailure);
  }
}

export const withDraft = (id: string, action: () => Promise<void>) => navigator.locks.request(outbox + id, action);

export async function restoreFiles(files: SavedFile[]): Promise<Attachment[]> {
  const read = await Promise.all(files.map(async (saved): Promise<Attachment | undefined> => {
    if (saved.path) {
      const [found] = await readPaths([saved.path]).catch(() => []);
      return found && { ...found, id: saved.id };
    }
    const bytes = await run<File | undefined>("readonly", store => store.get(saved.id)).catch(() => undefined);
    return bytes && { ...await readAttachment(bytes), id: saved.id };
  }));
  return read.filter(file => !!file);
}

const savedFile = (file: Attachment): SavedFile[] =>
  file.path ? [{ id: file.id, path: file.path, name: file.name }] : file.file ? [{ id: file.id, name: file.name }] : [];
const sameIds = (a: SavedFile[], b: SavedFile[]) => a.length === b.length && a.every((file, index) => file.id === b[index].id);

const database = new Promise<IDBDatabase>((resolve, reject) => {
  const opening = indexedDB.open("alwaysend-drafts", 1);
  opening.onupgradeneeded = () => opening.result.createObjectStore("files");
  opening.onsuccess = () => resolve(opening.result);
  opening.onerror = () => reject(opening.error);
});

async function run<T>(mode: IDBTransactionMode, action: (store: IDBObjectStore) => IDBRequest): Promise<T> {
  const db = await database;
  return new Promise((resolve, reject) => {
    const request = action(db.transaction("files", mode).objectStore("files"));
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

// Bytes no draft holds any more
async function dropUnused() {
  const ids = await run<IDBValidKey[]>("readonly", store => store.getAllKeys()).catch(() => []);
  const used = new Set(Object.keys(localStorage).filter(key => key.startsWith(storageKey) || key.startsWith(outbox))
    .flatMap(key => read<Draft>(key)?.files.map(file => file.id) ?? []));
  for (const id of ids) if (!used.has(String(id))) void run("readwrite", store => store.delete(id)).catch(() => {});
}
void dropUnused();
