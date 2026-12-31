import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { MessageWithParts, QuestionRequest } from "@nabu/protocol";
import { preferences, type Preferences } from "./preferences";
import { onTurnEnd, sessions } from "./chat/remote";
import { onServerEvent, request } from "./server";

type AlertEvent = keyof Preferences["notifications"];

const soundFiles = import.meta.glob("./sounds/*.aac", { query: "?url", import: "default", eager: true }) as Record<string, string>;

/** «Staplebops 01» is ./sounds/staplebops-01.aac */
export function playSound(name: string) {
  const url = soundFiles[`./sounds/${name.toLowerCase().replace(/ /g, "-")}.aac`];
  if (url) void new Audio(url).play().catch(() => undefined);
}

let watching: (sessionId: string) => boolean = () => false;

function alert(event: AlertEvent, title: string, body: string, session: string) {
  if (preferences.soundsOn && preferences.sounds[event] !== "none") playSound(preferences.sounds[event]);
  if (preferences.notifications[event] && isTauri()) void invoke("notify", { title, body, session, watching: watching(session) }).catch(() => undefined);
}

// Markdown marks dropped, then the first two sentences; a heading or list line counts as one
function excerpt(text: string) {
  const plain = text
    .replace(/```[\s\S]*?(```|$)/g, " ")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^\s*(#+|[-*+>]|\d+\.)\s+/gm, "")
    .replace(/[*_`~|]/g, "")
    .split("\n")
    .map(line => line.trim())
    .filter(Boolean)
    .map(line => /[.!?…:;,]$/.test(line) ? line : line + ".")
    .join(" ")
    .replace(/\s+/g, " ");
  const short = plain.split(/(?<=[.!?…])\s+/).slice(0, 2).join(" ");
  return short.length > 200 ? short.slice(0, 199).trimEnd() + "…" : short;
}

// The last text the model wrote this turn, after all its tool calls
function lastText(messages: MessageWithParts[]) {
  for (const message of [...messages].reverse()) {
    if (message.info.role === "user") return "";
    const part = message.parts.findLast(part => part.type === "text" && !part.synthetic && part.text.trim());
    if (part?.type === "text") return part.text;
  }
  return "";
}

async function turnEnded(sessionId: string) {
  const session = sessions[sessionId] ?? await request("sessionGet", { sessionID: sessionId }).catch(() => undefined);
  if (!session || session.parentID || session.temporary) return;
  const page = await request("sessionPage", { sessionID: sessionId, limit: 5 }).catch(() => undefined);
  const last = page?.messages.at(-1)?.info;
  const error = last?.role === "assistant" ? last.error : undefined;
  if (error?.name === "MessageAbortedError") return;
  const title = session.title || "NabuCode";
  if (error) return alert("errors", title, excerpt(error.data.message), sessionId);
  alert("agent", title, excerpt(lastText(page?.messages ?? [])), sessionId);
}

// A subagent's question is shown under the chat it works for
async function questionAsked(question: QuestionRequest) {
  let session = sessions[question.sessionID] ?? await request("sessionGet", { sessionID: question.sessionID }).catch(() => undefined);
  while (session?.parentID) session = sessions[session.parentID] ?? await request("sessionGet", { sessionID: session.parentID }).catch(() => undefined);
  if (!session || session.temporary) return;
  alert("questions", session.title || "NabuCode", excerpt(question.questions[0]?.question ?? ""), session.id);
}

/**
 * Sound and Windows notification when a chat finishes or asks; the notification's click opens that chat.
 * `watchingChat`: that chat is on screen, so no notification while the window is in front.
 */
export function startAlerts(openSession: (sessionId: string) => void, watchingChat: (sessionId: string) => boolean) {
  watching = watchingChat;
  onTurnEnd(sessionId => void turnEnded(sessionId));
  onServerEvent(event => { if (event.type === "questionAsked") void questionAsked(event.request); });
  if (isTauri()) void listen<string>("notification-open", event => openSession(event.payload));
}
