import type { Tone } from "./ui";

/** Цвет состояния аккаунта или ключа. */
export const toneOf = (state: string): Tone =>
  state === "work" ? "good" : state === "limit" || state === "verification" ? "warning" : state === "error" ? "bad" : "muted";
