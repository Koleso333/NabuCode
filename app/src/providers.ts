import { createSignal } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import type { Account, CustomProvider, ProviderEntry, UsageBar } from "@nabu/protocol";
import { onConnected, onServerEvent, request } from "./server";

const [entries, setEntries] = createStore<ProviderEntry[]>([]);
const [accounts, setAccounts] = createStore<Record<string, Account[]>>({});
const [usage, setUsage] = createStore<Record<string, UsageBar[]>>({});
// Settings of custom providers, kept ahead so their page opens filled in
const [customs, setCustoms] = createStore<Record<string, CustomProvider>>({});
// Providers whose accounts and usage are on screen, refreshed on every change
const watched = new Set<string>();
const loginListeners = new Set<(provider: string, message: string) => void>();
// Until the server has checked its providers, quotas are not final and are not shown
const [ready, setReady] = createSignal(false);
export const providersReady = ready;
const waiting = new Set<() => void>();

/** Resolves once the server has checked its providers. */
export const providersLoaded = () => ready() ? Promise.resolve() : new Promise<void>(resolve => void waiting.add(resolve));

export function setProvidersReady(value: boolean) {
  if (ready() === value) return;
  setReady(value);
  if (!value) return;
  watched.forEach(id => void refresh(id));
  waiting.forEach(resolve => resolve());
  waiting.clear();
}

// Entries keep their identity across reloads, so rows are not rebuilt
export const catalog = () => entries;
export const accountsOf = (id: string) => accounts[id] ?? [];
export const usageOf = (id: string) => ready() ? usage[id] ?? [] : [];
export const entryOf = (id: string) => catalog().find(entry => entry.id === id);
export const customOf = (id: string): CustomProvider | undefined => customs[id];

export async function loadCustom(id: string) {
  const provider = await request("customProvider", { id }).catch(() => undefined);
  if (provider) setCustoms(id, reconcile(provider));
}

async function loadCatalog() {
  const list = await request("providerCatalog").catch(() => undefined);
  if (!list) return;
  setEntries(reconcile(list, { key: "id" }));
  list.filter(entry => entry.auth === "custom").forEach(entry => void loadCustom(entry.id));
}

async function refresh(id: string) {
  if (entryOf(id)?.auth === "custom") return;
  const [list, bars] = await Promise.all([request("providerAccounts", { provider: id }), request("providerUsage", { provider: id })]).catch(() => []);
  // Kept by key, so rows and their open dialogs survive an update
  if (list) setAccounts(id, reconcile(list, { key: "key" }));
  if (bars) setUsage(id, bars);
}

/** Loads a provider's accounts and usage and keeps them current. */
export function watchProvider(id: string) {
  watched.add(id);
  void refresh(id);
}

/** Calls back when a browser sign-in fails; returns the unsubscribe function. */
export function onLoginFailed(listener: (provider: string, message: string) => void) {
  loginListeners.add(listener);
  return () => void loginListeners.delete(listener);
}

onConnected(() => {
  setProvidersReady(false);
  void loadCatalog();
  watched.forEach(id => void refresh(id));
});
onServerEvent(event => {
  if (event.type === "providersChanged") void loadCatalog();
  if (event.type === "providerUpdated") {
    void loadCatalog();
    if (watched.has(event.provider)) void refresh(event.provider);
  }
  if (event.type === "providerLoginFailed") loginListeners.forEach(listener => listener(event.provider, event.message));
});
