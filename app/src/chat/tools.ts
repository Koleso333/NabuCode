import { tr } from "../i18n";
import { CANCELLED } from "./engine";
import { isRunning, type FileChange, type ToolPart } from "./model";

// Всё, что строка тула говорит словами: глагол, о чём вызов, значок и общая фраза группы
export type ToolLabel = { about?: string; args?: string[]; mono?: boolean };

const icons: Record<string, string> = {
  read: "file", list: "folder", glob: "search", grep: "search", search: "search", fetch: "globe", tools: "plug", bash: "terminal", powershell: "terminal", task: "terminal",
  wait: "clock", edit: "pencil", write: "pencil", skill: "bolt",
};
export const toolIcon = (tool: string) => `grid/${icons[tool] ?? (tool.startsWith("browser_") ? "globe" : "plug")}`;

/** «Читаю», пока идёт или если остановлен, и «Прочитал» после; у незнакомого тула — его имя. */
export function toolVerb(part: ToolPart) {
  const verbs = tr().chat.verbs;
  const pair = part.tool === "browser_logs" && part.state.input.kind === "network" ? verbs.browser_network : verbs[part.tool];
  return pair?.[isRunning(part) || part.state.error === CANCELLED ? 0 : 1] ?? part.tool;
}

export const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
export const folderOf = (path: string) => path.split(/[\\/]/).slice(0, -1).join("/");
const oneLine = (value: unknown, separator = " · ") => typeof value === "string" ? value : Array.isArray(value) ? value.filter(item => typeof item === "string").join(separator) : "";

function shellAbout(input: Record<string, any>) {
  if (typeof input.description === "string" && input.description) return input.description;
  return typeof input.command === "string" ? input.command.trim().split("\n")[0] : "";
}

// «1–120», «40–»; файл целиком — без пометки
function lineRange({ offset, limit }: Record<string, any>) {
  if (!offset && !limit) return [];
  const from = offset || 1;
  return [`${from}–${limit ? from + limit - 1 : ""}`];
}

/** О чём вызов: файл, запрос или команда, и его условия мельче. */
export function toolLabel(part: ToolPart): ToolLabel {
  const input = part.state.input;
  // Вызов ещё пишется: о чём он, пока неизвестно
  if (isRunning(part) && !Object.keys(input).length) return {};
  const args = (...entries: [string, unknown][]) => entries.filter(([, value]) => value !== undefined && value !== "").map(([key, value]) => `${key}=${value}`);
  switch (part.tool) {
    case "read": return { about: input.path ? fileName(input.path) : "", args: lineRange(input) };
    case "list": return { about: input.path || "/" };
    case "glob": case "grep": return { about: input.pattern, args: [input.path === "." ? "" : input.path, input.include].filter(Boolean) };
    case "fetch": return { about: input.url };
    case "search": return { about: oneLine(input.query) };
    case "tools": return { about: oneLine(input.load, ", ") };
    case "bash": case "powershell": return { about: shellAbout(input), mono: !input.description, args: input.background ? [tr().chat.background] : [] };
    case "task": return { about: input.id };
    case "wait": return waitLabel(input);
    case "edit": case "write": {
      const files = changedFiles(part);
      return { about: files.length > 1 ? tr().chat.files(files.length) : fileName(files[0]?.relativePath ?? input.path ?? "") };
    }
    case "skill": return { about: input.name };
    case "browser_open": return { about: input.url };
    case "browser_state": case "browser_read": return { about: browser().tab(input.tab), args: args(["find", input.find]) };
    case "browser_act": return { about: actsAbout(input.actions) };
    case "browser_js": return { about: typeof input.code === "string" ? input.code.trim().split("\n")[0] : "", mono: true };
    case "browser_logs": return { about: browser().tab(input.tab), args: args(["find", input.find]) };
    case "browser_tabs": return { about: Array.isArray(input.close) && input.close.length ? browser().closed(input.close.length) : "" };
    default: return {};
  }
}

const browser = () => tr().chat.browser;

// "Жду 5 мин", "Жду до 15:30", "Жду task1, sub1", "Жду вкладка 3 text=Saved"
function waitLabel(input: Record<string, any>): ToolLabel {
  const text = tr().chat.wait;
  const flags = input.background ? [tr().chat.background] : [];
  const time = typeof input.at === "string" ? text.until(input.at) : typeof input.seconds === "number" ? duration(input.seconds) : "";
  if (typeof input.tab === "number") {
    const conditions = ["text", "gone", "selector", "url"].filter(key => typeof input[key] === "string").map(key => `${key}=${input[key]}`);
    return { about: browser().tab(input.tab), args: [...conditions, ...(time ? [time] : []), ...flags] };
  }
  const tasks = oneLine(input.tasks, ", ");
  if (tasks) return { about: tasks, args: [...(time ? [time] : []), ...flags] };
  return { about: time, args: flags };
}

function duration(seconds: number) {
  const text = tr().chat.wait;
  const s = Math.round(seconds);
  if (s < 60) return text.seconds(s);
  if (s < 3600) return text.minutes(Math.floor(s / 60), s % 60);
  return text.hours(Math.floor(s / 3600), Math.floor(s % 3600 / 60));
}

// "клик [3] · ввод «привет» · клавиши Enter"
function actsAbout(actions: unknown) {
  if (!Array.isArray(actions)) return "";
  const target = (value: unknown) => typeof value === "number" ? `[${value}]` : Array.isArray(value) ? `(${value.join(", ")})` : "";
  const detail = (action: Record<string, any>) => {
    switch (action.do) {
      case "type": return typeof action.text === "string" ? `«${action.text}»` : "";
      case "key": return typeof action.keys === "string" ? action.keys : "";
      case "goto": return action.url ?? "";
      case "viewport": return action.width && action.height ? `${action.width}×${action.height}` : action.width ?? "";
      case "drag": return `${target(action.from)} → ${target(action.to)}`;
      default: return target(action.target);
    }
  };
  return actions.map(action => [browser()[action?.do] ?? action?.do, detail(action ?? {})].filter(Boolean).join(" ")).join(" · ");
}

export const changedFiles = (part: ToolPart): FileChange[] => Array.isArray(part.state.metadata?.files) ? part.state.metadata.files : [];
export const diffTotal = (files: FileChange[]) => files.reduce((sum, file) => ({ additions: sum.additions + file.additions, deletions: sum.deletions + file.deletions }), { additions: 0, deletions: 0 });

type StepKind = "read" | "search" | "edit" | "shell" | "browser" | "other";

const stepKinds: Record<string, StepKind> = {
  read: "read", list: "read", grep: "search", glob: "search", search: "search", fetch: "search",
  edit: "edit", write: "edit", bash: "shell", powershell: "shell", task: "shell",
  browser_open: "browser", browser_state: "browser", browser_act: "browser", browser_read: "browser", browser_js: "browser", browser_logs: "browser", browser_tabs: "browser",
};

const kindOf = (part: ToolPart) => stepKinds[part.tool] ?? "other";
// A call stopped by the user is not an error of the model
export const failed = (part: ToolPart) => part.state.status === "error" && part.state.error !== CANCELLED;

// "Посмотрел 2 файла, искал 2 раза, изменил 1 файл, переподключался 3 раза"; edits count unique files
export function stepsPhrase(tools: ToolPart[], retries: number) {
  const counts: Record<StepKind, number> = { read: 0, search: 0, edit: 0, shell: 0, browser: 0, other: 0 };
  const edited = new Set<string>();
  for (const part of tools) {
    const kind = kindOf(part);
    if (kind !== "edit") counts[kind]++;
    else {
      const files = changedFiles(part);
      if (files.length) files.forEach(file => edited.add(file.relativePath));
      else edited.add(part.state.input.path ?? part.id);
    }
  }
  counts.edit = edited.size;
  const parts = (Object.keys(counts) as StepKind[]).filter(kind => counts[kind] > 0).map(kind => tr().chat.steps[kind](counts[kind]));
  if (retries) parts.push(tr().chat.steps.retried(retries));
  const phrase = parts.join(", ");
  return phrase.charAt(0).toUpperCase() + phrase.slice(1);
}
