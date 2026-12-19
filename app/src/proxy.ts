import { createSignal } from "solid-js";
import { invoke, isTauri } from "@tauri-apps/api/core";
import type { AccountStatus, ProxySettings } from "@nabu/protocol";
import { onConnected, request } from "./server";
import { showFailure } from "./errors";
import { demoMode } from "./chat/actions";
import { tr } from "./i18n";

const demo: ProxySettings = { mode: "auto", host: "", port: 0, profiles: [], assignments: {}, blocked: false };
export const MAIN = "main";

const [settings, setSettings] = createSignal<ProxySettings | null>(demoMode ? demo : null);
export const proxySettings = settings;

export async function loadProxy() {
  if (demoMode) return;
  setSettings(await request("proxySettings"));
  // The server may have just made the main profile, the window's own traffic follows it
  if (isTauri()) await invoke("proxy_reload");
}

// The title bar shows when traffic is off, so the settings are known from the start
onConnected(() => void loadProxy().catch(() => {}));

/** Sends a change to the server; the window's own traffic takes it right after. */
export async function changeProxy(change: Promise<ProxySettings>) {
  try {
    setSettings(await change);
    if (isTauri()) await invoke("proxy_reload");
    return true;
  } catch (error) {
    showFailure(error);
    return false;
  }
}

export const profilesMode = () => settings()?.mode === "profiles";

export const trafficOff = () => !!settings()?.blocked;

/** While traffic is off no check runs: a status not known yet says so instead of a dash. */
export const shownStatus = (status: AccountStatus): AccountStatus | { state: "off" } =>
  trafficOff() && (status.state === "unchecked" || status.state === "checking") ? { state: "off" } : status;

/** "provider/key" falls back to the provider, the provider to "*", "*" to the main profile. */
export function effectiveChoice(scope: string): string {
  const own = settings()?.assignments[scope];
  if (own) return own;
  return scope === "*" ? MAIN : effectiveChoice(parentScope(scope));
}

export const parentScope = (scope: string) => scope.includes("/") ? scope.slice(0, scope.indexOf("/")) : "*";

export const choiceName = (id: string) => settings()?.profiles.find(profile => profile.id === id)?.name ?? id;
