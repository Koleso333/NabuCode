import { createSignal } from "solid-js";
import type { ModelKey, Provider as ServerProvider } from "@nabu/protocol";
import { onConnected, onServerEvent, request } from "./server";
import { nameModels } from "./chat/remote";
import type { Model } from "./data";
import { providerIcons } from "./provider-icons";
import { setProvidersReady } from "./providers";

const keyOf = (providerID: string, modelID: string) => `${providerID}\n${modelID}`;

export const providerIcon = (id: string) => `providers/${id === "claudeaccchat" ? "claude-account" : providerIcons.has(id) ? id : "synthetic"}`;

// The last list the server gave, so models are on offer before the server has checked its providers
const cacheKey = "alwaysend-models";
type Cache = { providers: ServerProvider[]; hidden: string[] };
let lastProviders: ServerProvider[] = [];

function saveCache() {
  try { localStorage.setItem(cacheKey, JSON.stringify({ providers: lastProviders, hidden: [...hidden()] })); } catch { /* the cache is optional */ }
}

function readCache(): Cache | undefined {
  try {
    const cache = JSON.parse(localStorage.getItem(cacheKey) || "null");
    return Array.isArray(cache?.providers) && Array.isArray(cache?.hidden) ? cache : undefined;
  } catch { return undefined; }
}

const modelsOf = (providers: ServerProvider[]): Model[] => providers.flatMap(provider => {
  const owner = { id: provider.id, name: provider.name, icon: providerIcon(provider.id) };
  return provider.models.map(model => ({
    id: model.id, name: model.name, provider: owner, efforts: model.efforts, fast: model.fast, context: model.context, images: model.images,
    older: model.older,
  }));
});

const hiddenOf = (list: ModelKey[]) => new Set(list.map(model => keyOf(model.providerID, model.modelID)));

// The models of the server's providers, in the shape the composer lists
// An unchanged list after a reload is not set again, so rows are not rebuilt
const cached = readCache();
lastProviders = cached?.providers ?? [];
const [serverModels, setServerModels] = createSignal<Model[]>(modelsOf(lastProviders), { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
const [hidden, setHidden] = createSignal(new Set<string>(cached?.hidden));
export { serverModels };

/** Switched off in the models list: not offered in the composer. */
export const isHidden = (model: Model) => hidden().has(keyOf(model.provider.id, model.id));

export function setModelsHidden(list: Model[], hide: boolean) {
  const next = new Set(hidden());
  for (const model of list) next[hide ? "add" : "delete"](keyOf(model.provider.id, model.id));
  setHidden(next);
  saveCache();
  return request("setModelsHidden", { models: list.map(model => ({ providerID: model.provider.id, modelID: model.id })), hidden: hide });
}

async function load() {
  const [providers, hiddenModels] = await Promise.all([request("providers"), request("hiddenModels")]).catch(() => []);
  if (!providers || !hiddenModels) return;
  // The server answers `providers` only once it has checked them all
  setProvidersReady(true);
  setHidden(hiddenOf(hiddenModels));
  setServerModels(modelsOf(providers));
  lastProviders = providers;
  saveCache();
}

onConnected(() => void load());
onServerEvent(event => { if (event.type === "providersChanged") void load(); });
nameModels(ref => serverModels().find(model => model.id === ref.modelID && model.provider.id === ref.providerID)?.name);
