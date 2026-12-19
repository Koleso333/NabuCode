import { createEffect, createSignal, For, on, onCleanup, Show } from "solid-js";
import { createStore, produce } from "solid-js/store";
import type { AccountStatus, CustomKeyInput, CustomKind, CustomModel, CustomProbe, CustomProvider, ProviderProtocol } from "@nabu/protocol";
import { tr } from "./i18n";
import { ConfirmDialog, Glyph, IconButton, Press } from "./controls";
import { Button, FilterField, Page, Row, Section, TextBox, Toggle } from "./settings-parts";
import { Choice } from "./settings";
import { customOf, entryOf, loadCustom } from "./providers";
import { providerIcon } from "./catalog";
import { request } from "./server";
import { showFailure } from "./errors";
import { tokenCount } from "./usage";
import { shownStatus } from "./proxy";

/** The id the providers page opens for a provider not saved yet. */
export const newCustomProvider = "new:custom";

const kinds: CustomKind[] = ["auto", "standard", "advanced"];
const protocols: ProviderProtocol[] = ["openAiChat", "openAiResponses", "anthropicMessages", "gemini"];

// Long lists open with the first models, the rest come by ten
const firstModels = 20;
const moreModels = 10;

type KeyItem = { id?: string; hint: string; value?: string; status?: AccountStatus };
type Form = {
  name: string; kind: CustomKind; protocol: ProviderProtocol; baseUrl: string; keys: KeyItem[];
  smartRouting: boolean; models: CustomModel[]; headers: [string, string][];
};
type Check = { state: "checking" } | { state: "done"; text: string } | { state: "failed"; message: string };

// "128k", "1.5М" or "200000"
function parseTokens(raw: string) {
  const match = raw.trim().replace(",", ".").match(/^(\d+(?:\.\d+)?)\s*([kкmм]?)$/i);
  if (!match) return 0;
  const scale = { k: 1e3, к: 1e3, m: 1e6, м: 1e6 }[match[2].toLowerCase()] ?? 1;
  return Math.round(Number(match[1]) * scale);
}

const showTokens = (tokens: number) => tokens ? tokenCount(tokens) : "";

/** Models from the server keep what the user typed; `keepOthers` leaves models it doesn't list. */
function mergeModels(current: CustomModel[], fresh: CustomModel[], keepOthers: boolean) {
  const merged = fresh.map(model => {
    const old = current.find(other => other.id === model.id);
    if (!old) return model;
    return {
      ...model, protocol: old.protocol, input: old.input || model.input,
      context: model.context || old.context, output: model.output || old.output,
    };
  });
  return keepOthers ? [...merged, ...current.filter(model => !fresh.some(other => other.id === model.id))] : merged;
}

function formOf(provider?: CustomProvider): Form {
  if (!provider) return { name: "", kind: "auto", protocol: "openAiChat", baseUrl: "", keys: [], smartRouting: true, models: [], headers: [] };
  const copy: CustomProvider = JSON.parse(JSON.stringify(provider));
  return {
    name: copy.name, kind: copy.kind, protocol: copy.protocol, baseUrl: copy.baseUrl, smartRouting: copy.smartRouting, models: copy.models,
    keys: copy.keys.map(key => ({ id: key.id, hint: key.hint, status: key.status })), headers: Object.entries(copy.headers),
  };
}

export function CustomProviderPage(props: { id: string; onBack: () => void }) {
  const text = () => tr().settings.providers.customPage;
  const saved = () => props.id !== newCustomProvider;
  const entry = () => entryOf(props.id);
  const [form, setForm] = createStore<Form>(formOf(saved() ? customOf(props.id) : undefined));
  const [shown, setShown] = createSignal(firstModels);
  const [filter, setFilter] = createSignal("");
  const [check, setCheck] = createSignal<Check | null>(null);
  const [newKey, setNewKey] = createSignal("");
  const [header, setHeader] = createSignal<[string, string]>(["", ""]);
  const [saving, setSaving] = createSignal(false);
  // Models added by hand open for editing at once
  const [editing, setEditing] = createSignal(new Set<number>());

  // Opened before the cache had it, e.g. right after saving
  const [loaded, setLoaded] = createSignal(!saved() || !!customOf(props.id));
  const [discard, setDiscard] = createSignal(false);
  const snapshot = () => JSON.stringify([form, newKey(), header()], (key, value) => key === "status" ? undefined : value);
  let initial = snapshot();
  function back() {
    if (saving()) return;
    if (loaded() && snapshot() !== initial) setDiscard(true);
    else props.onBack();
  }
  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || event.defaultPrevented || document.querySelector('[aria-modal="true"]')) return;
    event.preventDefault();
    back();
  }
  document.addEventListener("keydown", escape);
  onCleanup(() => document.removeEventListener("keydown", escape));

  const [failed, setFailed] = createSignal(false);
  async function loadForm() {
    setFailed(false);
    await loadCustom(props.id);
    const current = customOf(props.id);
    if (!current) return setFailed(true);
    setForm(formOf(current));
    initial = snapshot();
    setLoaded(true);
  }
  if (!loaded()) void loadForm();
  createEffect(on(() => customOf(props.id)?.keys, keys => {
    if (keys) setForm("keys", key => !!key.id, produce(key => { key.status = keys.find(saved => saved.id === key.id)?.status; }));
  }));

  const savedKeys = () => form.keys.filter(key => key.id);
  const probeKey = () => form.keys.find(key => key.value)?.value ?? (newKey().trim() || undefined);
  const headers = () => Object.fromEntries([...form.headers, header()].filter(([name]) => name.trim()).map(([name, value]) => [name.trim(), value]));

  let revision = 0;
  createEffect(on(() => JSON.stringify([form.kind, form.baseUrl, form.protocol, probeKey(), headers()]), () => {
    revision++;
    setCheck(null);
  }, { defer: true }));

  async function probe(protocol?: ProviderProtocol): Promise<CustomProbe | undefined> {
    const current = ++revision;
    setCheck({ state: "checking" });
    try {
      const result = await request("probeCustomProvider", {
        provider: saved() ? props.id : undefined, baseUrl: form.baseUrl, key: probeKey(), protocol, headers: headers(),
      });
      if (current === revision) return result;
    } catch (cause) {
      if (current !== revision) return;
      setCheck({ state: "failed", message: cause instanceof Error ? cause.message : String(cause) });
    }
  }

  async function checkConnection() {
    const auto = form.kind === "auto";
    const found = await probe(auto ? undefined : form.protocol);
    if (!found) return;
    if (auto) setForm({ protocol: found.protocol, baseUrl: found.baseUrl, models: mergeModels(form.models, found.models, false) });
    setCheck({ state: "done", text: auto ? text().found(text().protocols[found.protocol], found.models.length) : text().reached(found.models.length) });
  }

  async function loadModels() {
    const found = await probe(form.protocol);
    if (!found) return;
    setForm("models", models => mergeModels(models, found.models, true));
    setCheck({ state: "done", text: text().reached(found.models.length) });
  }

  function addModel() {
    setFilter("");
    setForm("models", models => [...models, { id: "", name: "", context: 0, input: 0, output: 0, images: false, efforts: [] }]);
    setEditing(new Set([...editing(), form.models.length - 1]));
    setShown(count => Math.max(count, form.models.length));
    queueMicrotask(() => [...document.querySelectorAll<HTMLInputElement>(".custom-model-names .text-box")].at(-2)?.focus());
  }

  function removeModel(index: number) {
    setForm("models", models => models.filter((_, other) => other !== index));
    setEditing(new Set([...editing()].filter(other => other !== index).map(other => other > index ? other - 1 : other)));
  }

  function toggleEditing(index: number) {
    const next = new Set(editing());
    if (!next.delete(index)) next.add(index);
    setEditing(next);
  }

  function addKey() {
    const value = newKey().trim();
    if (!value || form.keys.some(key => key.value === value)) return;
    setForm("keys", keys => [...keys, { hint: value.length > 12 ? `${value.slice(0, 8)}…${value.slice(-4)}` : `${value.slice(0, 3)}…`, value }]);
    setNewKey("");
  }

  function addHeader() {
    if (!header()[0].trim()) return;
    setForm("headers", list => [...list, header()]);
    setHeader(["", ""]);
  }

  // A key typed but not added yet is saved too
  function keyInputs(): CustomKeyInput[] {
    const keys: CustomKeyInput[] = form.keys.map(key => key.id ? { type: "keep", value: key.id } : { type: "value", value: key.value! });
    return newKey().trim() ? [...keys, { type: "value", value: newKey().trim() }] : keys;
  }

  const models = () => form.models.filter(model => model.id.trim());
  // Real indices of models matching the search, so edits land on the right model
  const matched = () => {
    const words = filter().trim().toLowerCase().split(/\s+/).filter(Boolean);
    return form.models.flatMap((model, index) => words.every(word => `${model.name} ${model.id}`.toLowerCase().includes(word)) ? [index] : []);
  };
  const ready = () => !!form.name.trim() && !!form.baseUrl.trim() && models().length > 0;

  async function save() {
    if (!ready() || saving()) return;
    setSaving(true);
    try {
      await request("saveCustomProvider", {
        id: saved() ? props.id : "", name: form.name, kind: form.kind, protocol: form.protocol, baseUrl: form.baseUrl,
        smartRouting: form.smartRouting, models: models(), headers: headers(), keys: keyInputs(), edit: saved(),
      });
      props.onBack();
    } catch (cause) {
      showFailure(cause);
    } finally {
      setSaving(false);
    }
  }

  const title = () => <span class="provider-heading">
    <IconButton name="arrow-left" label={tr().settings.providers.page.back} size={16} width={24} onClick={back} />
    <Glyph name={providerIcon(props.id)} size={20} /><span>{saved() ? entry()?.name ?? form.name : text().newTitle}</span>
  </span>;
  const enabledToggle = <Show when={entry()}>{current => <Toggle label={tr().settings.providers.enabled(current().name)} on={current().enabled}
    onChange={on => void request("setProviderEnabled", { provider: current().id, enabled: on }).catch(showFailure)} />}</Show>;

  const checkButton = () => <Button label={check()?.state === "checking" ? text().checking : text().check}
    disabled={check()?.state === "checking" || !form.baseUrl.trim()} onClick={() => void checkConnection()} />;
  const modelTools = <span class="section-tools">
    <Show when={form.kind !== "auto"}>
      <Button label={text().load} icon="reload" variant="ghost" disabled={check()?.state === "checking" || !form.baseUrl.trim()} onClick={() => void loadModels()} />
      <Button label={text().addModel} icon="plus-small" variant="ghost" onClick={addModel} />
    </Show>
  </span>;

  return <Page title={title()} action={enabledToggle}>
    <Show when={loaded()} fallback={<div role="status">{failed() ? <Button onClick={loadForm} label={tr().server.retry} /> : tr().common.loading}</div>}>
    <Section title={text().connection}>
      <Row title={text().kind} description={text().kinds[form.kind].description}>
        <Choice<CustomKind> label={text().kind} options={kinds} value={form.kind} name={kind => text().kinds[kind].title}
          onChange={kind => { setForm("kind", kind); setCheck(null); }} />
      </Row>
      <Row class="wide" title={text().name.title} description={text().name.description}>
        <TextBox label={text().name.title} placeholder={text().name.placeholder} value={form.name} class="grow" onInput={name => setForm("name", name)} />
      </Row>
      <Show when={form.kind !== "auto"}>
        <Row class="wide" title={text().protocol}>
          <Choice<ProviderProtocol> label={text().protocol} options={protocols} value={form.protocol} name={protocol => text().protocols[protocol]}
            onChange={protocol => setForm("protocol", protocol)} />
        </Row>
      </Show>
      <Row class="wide" title={text().address.title} description={form.kind === "auto" ? text().address.auto : text().address.manual}>
        <TextBox label={text().address.title} placeholder="https://…" value={form.baseUrl} class="grow" onInput={url => setForm("baseUrl", url)} />
        {checkButton()}
      </Row>
      <Show when={check()?.state === "done" && check() as { text: string }}>{done => <div class="settings-row custom-check">
        <Glyph name="check" size={16} /><span class="custom-check-text">{done().text}</span>
      </div>}</Show>
      <Show when={check()?.state === "failed" && check() as { message: string }}>{failed => <div class="settings-row custom-check failed">
        <Glyph name="circle-x" size={16} />
        <span class="custom-check-text">{failed().message}<Show when={form.kind === "auto"}><span class="custom-check-hint">{text().switchKind}</span></Show></span>
      </div>}</Show>
    </Section>

    <Section head={<h3 class="section-head"><span>{text().keys}</span><span class="section-tools">
        <Button label={text().checkKeys} variant="ghost" disabled={!saved() || !savedKeys().length || savedKeys().some(key => key.status?.state === "checking")}
          onClick={() => void request("checkCustomKeys", { id: props.id }).catch(showFailure)} />
      </span></h3>}>
        <For each={form.keys} fallback={<div class="settings-row empty-row">{text().key.description}</div>}>{(key, index) => <Row class="custom-key" title={key.hint}>
          <Show when={key.status && key.status.state !== "unchecked" && shownStatus(key.status)}>{status => <span class={`account-status ${status().state}`}
            title={"message" in status() ? (status() as { message: string }).message : undefined}>{tr().settings.providers.page.status[status().state]}</span>}</Show>
          <IconButton name="trash" label={text().model.remove} size={15} width={26} onClick={() => setForm("keys", keys => keys.filter((_, other) => other !== index()))} />
        </Row>}</For>
        <div class="settings-row custom-line">
          <input class="text-box grow" type="password" autocomplete="off" aria-label={text().newKey} placeholder={text().newKey} value={newKey()}
            onInput={event => setNewKey(event.currentTarget.value)} onKeyDown={event => { if (event.key === "Enter") addKey(); }} />
          <Button label={text().addKey} icon="plus-small" disabled={!newKey().trim()} onClick={addKey} />
        </div>
        <Row title={text().routing.title} description={form.smartRouting ? text().routing.chats.description : text().routing.order.description}>
          <Choice<"chats" | "order"> label={text().routing.title} options={["chats", "order"]} value={form.smartRouting ? "chats" : "order"}
            name={mode => text().routing[mode].title} onChange={mode => setForm("smartRouting", mode === "chats")} />
        </Row>
    </Section>

    <Section head={<h3 class="section-head"><span>{text().models}</span>
      <span class="section-search">
        <Show when={form.models.length}>
          <FilterField class="compact" value={filter()} placeholder={text().searchModels} onInput={value => { setFilter(value); setShown(firstModels); }} />
        </Show>
      </span>{modelTools}</h3>}>
      <For each={matched().slice(0, shown())} fallback={<div class="settings-row empty-row">{text().noModels}</div>}>{index =>
        <Show when={form.kind !== "auto"} fallback={<FoundModel model={form.models[index]} onChange={(field, value) => setForm("models", index, field, value as never)} />}>
          <ModelEditor model={form.models[index]} advanced={form.kind === "advanced"} protocol={form.protocol} editing={editing().has(index)}
            onChange={(field, value) => setForm("models", index, field, value as never)}
            onEdit={() => toggleEditing(index)} onRemove={() => removeModel(index)} />
        </Show>}
      </For>
      <Show when={matched().length > shown()}>
        <div class="settings-row custom-more">
          <span>{text().shownModels(shown(), matched().length)}</span>
          <Button label={text().moreModels} variant="ghost" onClick={() => setShown(count => count + moreModels)} />
        </div>
      </Show>
    </Section>

    <Show when={form.kind === "advanced"}>
      <Section title={text().headers}>
        <For each={form.headers}>{([name, value], index) => <div class="settings-row custom-line">
          <TextBox label={text().headerName} value={name} width={220} onInput={next => setForm("headers", index(), 0, next)} />
          <TextBox label={text().headerValue} value={value} class="grow" onInput={next => setForm("headers", index(), 1, next)} />
          <IconButton name="trash" label={text().model.remove} size={15} width={26} onClick={() => setForm("headers", list => list.filter((_, other) => other !== index()))} />
        </div>}</For>
        <div class="settings-row custom-line">
          <TextBox label={text().headerName} placeholder={text().headerName} value={header()[0]} width={220} onInput={name => setHeader([name, header()[1]])} onEnter={addHeader} />
          <TextBox label={text().headerValue} placeholder={text().headerValue} value={header()[1]} class="grow" onInput={value => setHeader([header()[0], value])} onEnter={addHeader} />
          <IconButton name="plus-small" label={text().addHeader} size={15} width={26} onClick={addHeader} />
        </div>
      </Section>
    </Show>

    <Show when={discard()}><ConfirmDialog title={text().discardTitle} description={text().discardNote}
      action={text().discard} cancel={text().continueEditing} danger onConfirm={props.onBack} onClose={() => setDiscard(false)} /></Show>
    <div class="custom-actions">
      <Button label={tr().common.cancel} variant="ghost" onClick={props.onBack} />
      <Press label={text().save} class="settings-button custom-save" variant="primary" disabled={!ready() || saving()} onClick={() => void save()}>{text().save}</Press>
    </div>
    </Show>
  </Page>;
}

type ModelChange = <K extends keyof CustomModel>(field: K, value: CustomModel[K]) => void;

/** A model the automatic kind found; an unknown context is typed after a click on «?». */
function FoundModel(props: { model: CustomModel; onChange: ModelChange }) {
  const text = () => tr().settings.providers.customPage.model;
  const [typing, setTyping] = createSignal(false);
  return <Row class="custom-model" title={props.model.name} description={props.model.id}>
    <Show when={typing()} fallback={<button type="button" class="tag custom-tag" title={props.model.context ? text().context : text().unknown}
      onClick={() => setTyping(true)}>{showTokens(props.model.context) || "?"}</button>}>
      <TokenBox label={text().context} value={props.model.context} focus onChange={value => props.onChange("context", value)} onBlur={() => setTyping(false)} />
    </Show>
    <Show when={props.model.images}><span class="tag">{text().images}</span></Show>
  </Row>;
}

function ModelEditor(props: {
  model: CustomModel; advanced: boolean; protocol: ProviderProtocol; editing: boolean;
  onChange: ModelChange; onEdit: () => void; onRemove: () => void;
}) {
  const page = () => tr().settings.providers.customPage;
  const text = () => page().model;
  const limit = (field: "context" | "input" | "output", label: string) => <span class="custom-limit">
    <span>{label}</span><TokenBox label={label} value={props.model[field]} onChange={value => props.onChange(field, value)} />
  </span>;
  return <div class="settings-row custom-model editable">
    <Show when={props.editing} fallback={<div class="settings-row-text">
      <span class="settings-row-title">{props.model.name || props.model.id}</span><span class="settings-row-description">{props.model.id}</span>
    </div>}>
      <div class="custom-model-names">
        <TextBox label={text().name} placeholder={text().name} value={props.model.name} class="grow" onInput={name => props.onChange("name", name)} />
        <TextBox label={text().id} placeholder={text().id} value={props.model.id} class="grow" onInput={id => props.onChange("id", id)} />
      </div>
    </Show>
    <div class="settings-row-control">
      <Show when={props.advanced} fallback={limit("context", text().context)}>
        <Choice<ProviderProtocol> label={page().protocol} options={protocols} value={props.model.protocol ?? props.protocol} name={protocol => page().shortProtocols[protocol]}
          onChange={protocol => props.onChange("protocol", protocol === props.protocol ? undefined : protocol)} />
        {limit("context", text().context)}{limit("input", text().input)}{limit("output", text().output)}
      </Show>
      <button type="button" class="tag custom-tag" classList={{ off: !props.model.images }} title={text().imagesHint} aria-pressed={props.model.images}
        onClick={() => props.onChange("images", !props.model.images)}>{text().images}</button>
      <IconButton name={props.editing ? "check-small" : "pencil-line"} label={props.editing ? text().done : text().edit} size={15} width={26} onClick={props.onEdit} />
      <IconButton name="trash" label={text().remove} size={15} width={26} onClick={props.onRemove} />
    </div>
  </div>;
}

function TokenBox(props: { label: string; value: number; focus?: boolean; onChange: (value: number) => void; onBlur?: () => void }) {
  return <input ref={input => props.focus && queueMicrotask(() => input.focus())} class="text-box custom-tokens" aria-label={props.label}
    value={showTokens(props.value)} spellcheck={false} autocomplete="off"
    onChange={event => props.onChange(parseTokens(event.currentTarget.value))} onBlur={() => props.onBlur?.()} onKeyDown={event => { if (event.key === "Enter") event.currentTarget.blur(); }} />;
}
