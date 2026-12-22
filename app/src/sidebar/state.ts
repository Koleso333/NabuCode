import { createSignal } from "solid-js";

// Набор имён, который живёт между запусками
function createSaved(key: string) {
  const [names, setNames] = createSignal(new Set<string>(JSON.parse(localStorage.getItem(key) ?? "[]")));
  const put = (name: string, on: boolean) => {
    const next = new Set(names());
    if (on) next.add(name); else next.delete(name);
    setNames(next);
    localStorage.setItem(key, JSON.stringify([...next]));
  };
  return { has: (name: string) => names().has(name), put, toggle: (name: string) => put(name, !names().has(name)) };
}

export type SectionName = "projects" | "recent";
export const openedProjects = createSaved("alwaysend-sidebar-opened");
export const closedSections = createSaved("alwaysend-sidebar-closed");

/** Показывает чаты проекта: после отправки новый чат должен быть виден. */
export function revealProject(path: string) {
  closedSections.put("projects", false);
  openedProjects.put(path, true);
}
