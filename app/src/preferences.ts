import { createStore, type SetStoreFunction } from "solid-js/store";

export type EffortPickerKind = "list" | "slider" | "buttons";
export type MarkStyle = "classic" | "difference";
export type PanelMotion = "flap" | "classic";
export type SearchEngine = "google" | "bing" | "duckduckgo" | "brave" | "ecosia" | "startpage";

const defaults = {
  // A shell id of the server; empty or unknown means the server's default
  shell: "",
  terminalHeight: 280,
  filesWidth: 300,
  browserWidth: 560,
  searchEngine: "duckduckgo" as SearchEngine,
  // Empty path: the program Windows has for the file
  editor: { path: "", name: "", icon: "" },
  syntax: true,
  checkOnStartup: true,
  releaseNotes: true,
  // Empty: the channel of the installed version
  updateChannel: "" as "" | "stable" | "beta" | "nightly",
  fonts: { ui: "", code: "", terminal: "" },
  effortPicker: "list" as EffortPickerKind,
  markStyle: "classic" as MarkStyle,
  panelMotion: "flap" as PanelMotion,
  chat: { responseStages: true, reasoning: true, expandCommands: false, diffSummary: false, expandEdits: false, progressBar: true },
  notifications: { agent: true, questions: true, errors: false },
  soundsOn: true,
  sounds: { agent: "Staplebops 01", questions: "Staplebops 02", errors: "Nope 03" },
  compaction: { auto: true, threshold: 75, custom: false, model: "", effort: "" },
  // Where the agent takes skills from; the earlier source wins a name
  skills: { nabucode: { project: true, global: true }, claude: { project: true, global: true, synced: false }, codex: { project: false, global: false } },
  // Whose notes from earlier sessions the agent sees
  memory: { nabucode: { project: true, global: true }, claude: { project: true }, codex: { global: false } },
  // Files of the skills turned off one by one
  disabledSkills: [] as string[],
};

export type Preferences = typeof defaults;

const key = "alwaysend-settings";

// Saved values are laid over defaults so new settings appear without a migration
function merge<T>(base: T, saved: unknown): T {
  if (Array.isArray(base)) return (Array.isArray(saved) ? saved : base) as T;
  if (typeof base !== "object" || base === null) return typeof saved === typeof base ? saved as T : base;
  const result = { ...base } as Record<string, unknown>;
  const source = (typeof saved === "object" && saved !== null ? saved : {}) as Record<string, unknown>;
  for (const name of Object.keys(result)) result[name] = merge(result[name], source[name]);
  return result as T;
}

function readSaved() {
  try {
    return merge(defaults, JSON.parse(localStorage.getItem(key) || "null"));
  } catch {
    return defaults;
  }
}

const [preferences, setStore] = createStore<Preferences>(readSaved());
export { preferences };

export const setPreference: SetStoreFunction<Preferences> = ((...args: unknown[]) => {
  (setStore as (...args: unknown[]) => void)(...args);
  localStorage.setItem(key, JSON.stringify(preferences));
}) as SetStoreFunction<Preferences>;
