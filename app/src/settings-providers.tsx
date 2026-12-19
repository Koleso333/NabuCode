import { createMemo, createSignal, For, on, createEffect, onCleanup, Show, type JSX } from "solid-js";
import type { Account, ProviderEntry } from "@nabu/protocol";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { tr } from "./i18n";
import { Dialog, ConfirmDialog, ContextMenu, Glyph, IconButton, MenuItem, Popover, Press } from "./controls";
import { Button, Empty, FilterField, Page, Row, Section, TextBox, TextRow, Toggle, ToggleRow, type Text } from "./settings-parts";
import { accountsOf, catalog, entryOf, onLoginFailed, providersReady, usageOf, watchProvider } from "./providers";
import { demoMode } from "./chat/actions";
import { CopyButton } from "./chat/parts";
import { isHidden, providerIcon, serverModels, setModelsHidden } from "./catalog";
import { UsageLine } from "./usage";
import { onServerEvent, request } from "./server";
import { showFailure } from "./errors";
import { CustomProviderPage, newCustomProvider } from "./settings-custom";
import { ProxyChoice } from "./settings-proxy";
import { loadProxy, profilesMode, proxySettings, shownStatus } from "./proxy";
import type { Model } from "./data";

const isConnected = (entry: ProviderEntry) => entry.accounts > 0;

type Tag = { name: keyof ReturnType<typeof tr>["settings"]["providers"]["tags"]; color?: string };

const unstable: Tag = { name: "unstable", color: "var(--warning)" };

// Extra labels next to a provider's name; without a color a tag looks like the auth one
const extraTags: Record<string, Tag[]> = {
  "deepai-account": [unstable],
  nvidiabuild: [unstable],
  clauden: [unstable],
};

const extraTagsOf = (entry: ProviderEntry) => <For each={extraTags[entry.id]}>{tag =>
  <span class="tag" classList={{ colored: !!tag.color }} style={tag.color ? { "--tag-color": tag.color } : undefined}>{tr().settings.providers.tags[tag.name]}</span>}</For>;

const providerName = (entry: ProviderEntry, tag?: JSX.Element) =>
  <span class="provider-name"><Glyph name={providerIcon(entry.id)} size={20} /><span class="provider-title">{entry.name}</span>{tag}</span>;

function setEnabled(entry: ProviderEntry, enabled: boolean) {
  void request("setProviderEnabled", { provider: entry.id, enabled }).catch(showFailure);
}

function removeProvider(entry: ProviderEntry) {
  const removing = entry.auth === "custom" ? request("removeCustomProvider", { id: entry.id }) : request("providerRemoveAll", { provider: entry.id });
  void removing.catch(showFailure);
}

// A provider page asked for from outside the settings, e.g. by its quota in the chat
const [requested, setRequested] = createSignal<string | null>(null);
export const openProviderPage = (id: string) => setRequested(id);

export function ProvidersPage() {
  const text = () => tr().settings.providers;
  const [opened, setOpened] = createSignal<string | null>(null);
  createEffect(() => {
    const id = requested();
    if (id) { setOpened(id); setRequested(null); }
  });
  const [menu, setMenu] = createSignal<{ x: number; y: number; entry: ProviderEntry } | null>(null);
  const [removing, setRemoving] = createSignal<ProviderEntry | null>(null);
  const connected = () => catalog().filter(isConnected);
  const available = () => catalog().filter(entry => !isConnected(entry) && entry.auth !== "custom");
  return <Show when={demoMode || providersReady()} fallback={<div class="settings-loading">{tr().common.loading}</div>}>
  <Show when={opened()} keyed fallback={<Page title={tr().settings.tabs.providers}>
    <Show when={connected().length}>
      <Section title={text().connected}>
        <For each={connected()}>{entry => <Row class={`provider ${entry.enabled ? "" : "disabled"} ${entry.failed ? "failed" : ""}`}
          onContextMenu={event => setMenu({ x: event.clientX, y: event.clientY, entry })}
          title={providerName(entry, <>
            <Toggle label={text().enabled(entry.name)} on={entry.enabled} onChange={on => setEnabled(entry, on)} />
            <span class="tag">{text().auth[entry.auth]}</span>
            {extraTagsOf(entry)}
          </>)}>
          <Button label={text().settings} variant="ghost" onClick={() => setOpened(entry.id)} />
        </Row>}</For>
      </Section>
    </Show>
    <Section title={text().all}>
      <For each={available()}>{entry => <Row class="provider" description={text().notes[entry.id]} title={providerName(entry, extraTagsOf(entry))}>
        <Button label={text().connect} icon="plus-small" onClick={() => setOpened(entry.id)} />
      </Row>}</For>
      <Row class="provider" description={text().custom.note}
        title={providerName({ id: "custom", name: text().custom.title, auth: "custom", accounts: 0, enabled: true, failed: false })}>
        <Button label={text().connect} icon="plus-small" onClick={() => setOpened(newCustomProvider)} />
      </Row>
    </Section>
    <Show when={menu()}>{opened => <ContextMenu x={opened().x} y={opened().y} label={text().menu} onClose={() => setMenu(null)}>
      <MenuItem icon="trash" label={text().remove} onClick={() => { setRemoving(opened().entry); setMenu(null); }} />
    </ContextMenu>}</Show>
    <Show when={removing()}>{entry => <ConfirmDialog title={text().removeTitle(entry().name)} description={text().removeDescription}
      action={text().removeConfirm} onConfirm={() => removeProvider(entry())} onClose={() => setRemoving(null)} />}</Show>
  </Page>}>{id => <Show when={id === newCustomProvider || entryOf(id)?.auth === "custom"} fallback={<ProviderPage id={id} onBack={() => setOpened(null)} />}>
    <CustomProviderPage id={id} onBack={() => setOpened(null)} />
  </Show>}</Show>
  </Show>;
}

function ProviderPage(props: { id: string; onBack: () => void }) {
  const text = () => tr().settings.providers.page;
  const entry = () => entryOf(props.id);
  const keys = () => entry()?.auth === "key";
  const accounts = () => accountsOf(props.id);
  const bars = () => usageOf(props.id);
  const busy = () => accounts().some(account => account.status.state === "checking");
  const [filter, setFilter] = createSignal("");
  const found = createMemo(() => {
    const words = filter().trim().toLowerCase().split(/\s+/).filter(Boolean);
    return accounts().filter(account => {
      const content = `${account.email} ${account.tier ?? ""} ${text().status[account.status.state]}`.toLowerCase();
      return words.every(word => content.includes(word));
    });
  });
  const [signingIn, setSigningIn] = createSignal(false);
  // Claude's sign-in page shows a code that is pasted back here
  const [code, setCode] = createSignal<string | null>(null);
  const [key, setKey] = createSignal("");
  const [cookieInput, setCookieInput] = createSignal<string | null>(null);
  const [importingCookies, setImportingCookies] = createSignal(false);
  let cookieFile!: HTMLInputElement;
  async function sendCookies(cookie: string) {
    if (!cookie.trim() || importingCookies()) return false;
    setImportingCookies(true);
    try { await request("providerImportCookies", { provider: props.id, cookie }); return true; }
    catch (cause) { showFailure(cause); return false; }
    finally { setImportingCookies(false); }
  }
  async function importCookies() {
    if (await sendCookies(cookieInput() ?? "")) setCookieInput(null);
  }
  async function importCookieFile(file?: File) {
    cookieFile.value = "";
    if (file) await sendCookies(await file.text());
  }
  watchProvider(props.id);
  if (!proxySettings()) loadProxy().catch(() => {});
  onCleanup(onLoginFailed((provider, message) => {
    if (provider !== props.id) return;
    setSigningIn(false);
    showFailure(message);
  }));
  // Accounts added by this sign-in; the verification QR opens by itself after their first check
  const [fresh, setFresh] = createSignal<string[]>([]);
  createEffect(on(() => accounts().map(account => account.email), (now, before) => {
    if (!signingIn() || !before || now.length === before.length) return;
    setFresh([...fresh(), ...now.filter(email => !before.includes(email))]);
    setSigningIn(false);
  }, { defer: true }));

  async function signIn() {
    setSigningIn(true);
    const zone = Intl.DateTimeFormat().resolvedOptions();
    const started = await request("providerLogin", props.id === "zcode-account"
      ? { provider: props.id, language: zone.locale, timezone: zone.timeZone } : { provider: props.id })
      .catch(cause => { setSigningIn(false); showFailure(cause); });
    if (!started) return;
    if (props.id === "claude-account") {
      setSigningIn(false);
      setCode("");
    }
    // An empty link: the server opened the sign-in window itself
    if (started.url) await openUrl(started.url).catch(showFailure);
  }

  function finishSignIn() {
    if (!code()?.trim()) return;
    void request("providerLoginFinish", { provider: props.id, code: code()!.trim() }).then(() => setCode(null), showFailure);
  }

  async function importAuth() {
    const path = await open({ filters: [{ name: "auth.json", extensions: ["json"] }] }).catch(showFailure);
    if (typeof path === "string") await request("chatGptImportAuth", { path }).catch(showFailure);
  }

  function addKey() {
    if (!key().trim() || busy()) return;
    void request("providerAddKeys", { provider: props.id, keys: [key().trim()] }).then(() => setKey(""), showFailure);
  }

  const title = () => <span class="provider-heading">
    <IconButton name="arrow-left" label={text().back} size={16} width={24} onClick={props.onBack} />
    <Glyph name={providerIcon(props.id)} size={20} /><span>{entry()?.name}</span>
  </span>;
  return <Page title={title()} action={<Show when={entry()}>{current =>
    <Toggle label={tr().settings.providers.enabled(current().name)} on={current().enabled} onChange={on => setEnabled(current(), on)} />}</Show>}>
    <Show when={keys()} fallback={<Section title={text().signIn}>
      <Show when={props.id === "claudeaccchat"} fallback={<Row title={text().browser.title} description={props.id === "aistudio" ? text().browser.closeAfter : text().browser.description}>
        <Button label={signingIn() ? text().waiting : text().login} icon="plus-small" onClick={() => void signIn()} />
      </Row>}>
        <Row title={text().cookies.title} description={text().cookies.description}>
          <Button label={text().login} icon="plus-small" onClick={() => setCookieInput("")} />
        </Row>
        <Row title={text().cookieFile.title} description={text().cookieFile.description}>
          <input ref={cookieFile} type="file" accept=".txt" hidden onChange={event => void importCookieFile(event.currentTarget.files?.[0])} />
          <Button label={importingCookies() ? text().checking : text().chooseFile} disabled={importingCookies()} onClick={() => cookieFile.click()} />
        </Row>
      </Show>
      <Show when={cookieInput() !== null}>
        <Dialog title="Claude Chat — Cookies" onClose={() => { if (!importingCookies()) setCookieInput(null); }}>
          <input class="text-box grow" type="password" autocomplete="off" aria-label="Cookie header" placeholder="sessionKey=…" value={cookieInput()!} onInput={event => setCookieInput(event.currentTarget.value)} onKeyDown={event => { if (event.key === "Enter") void importCookies(); }} />
          <Button label={importingCookies() ? text().checking : text().code.connect} disabled={importingCookies() || !cookieInput()?.trim()} onClick={() => void importCookies()} />
        </Dialog>
      </Show>
      <Show when={code() !== null}>
        <Row title={text().code.title} class="key-row">
          <TextBox label={text().code.title} placeholder={text().code.placeholder} value={code()!} class="grow" onInput={setCode} onEnter={finishSignIn} />
          <Button label={text().code.connect} disabled={!code()!.trim()} onClick={finishSignIn} />
        </Row>
      </Show>
      <Show when={props.id === "chatgpt-account"}>
        <Row title={text().importAuth.title} description={text().importAuth.description}>
          <Button label={text().chooseFile} onClick={() => void importAuth()} />
        </Row>
      </Show>
    </Section>}>
      <Section title={text().addKey} class="key-card">
        <TextBox label={text().keyPlaceholder} placeholder={text().keyPlaceholder} value={key()} class="grow" onInput={setKey} onEnter={addKey} />
        <Button label={text().add} icon="plus-small" disabled={!key().trim() || busy()} onClick={addKey} />
      </Section>
    </Show>
    <Show when={bars().length}>
      <Section title={text().usage} class="usage-card">
        <For each={bars()}>{bar => <UsageLine bar={bar} />}</For>
        <Show when={bars().some(bar => bar.partial)}><div class="usage-note">{text().partial}</div></Show>
        <Show when={props.id === "grok-account" && accounts().some(account => account.tier?.toLowerCase() === "free")}>
          <div class="usage-note">{text().grokEstimate}</div>
        </Show>
      </Section>
    </Show>
    <Section head={<h3 class="section-head">
      <span>{keys() ? text().keys(accounts().length) : text().accounts(accounts().length)}</span>
      <span class="section-search">
        <Show when={accounts().length}>
          <FilterField class="compact" value={filter()} placeholder={keys() ? text().searchKeys : text().searchAccounts} onInput={setFilter} />
        </Show>
      </span>
      <span class="section-tools">
        <Show when={props.id === "antigravity"}>
          <Button label={text().refresh} variant="ghost" disabled={busy() || !accounts().length} onClick={() => void request("antigravityRefresh").catch(showFailure)} />
        </Show>
        <Button label={busy() ? text().checking : text().checkAll} variant="ghost" disabled={busy() || !accounts().length}
          onClick={() => void request("providerCheckAll", { provider: props.id }).catch(showFailure)} />
        <RemoveAllButton disabled={!accounts().length} onConfirm={() => void request("providerRemoveAll", { provider: props.id }).catch(showFailure)} />
      </span>
    </h3>}>
      <For each={found()} fallback={<div class="settings-row empty-row">{!accounts().length ? (keys() ? text().noKeys : text().noAccounts) : text().notFound}</div>}>
        {account => <AccountRow account={account} number={accounts().indexOf(account) + 1} provider={entry()?.name ?? props.id} providerId={props.id}
          fresh={fresh().includes(account.email)} onChecked={() => setFresh(fresh().filter(email => email !== account.email))}
          onToggle={enabled => void request("providerSetAccountEnabled", { provider: props.id, email: account.email, id: account.id, enabled }).catch(showFailure)}
          onRemove={() => void request("providerRemove", { provider: props.id, email: account.email, id: account.id }).catch(showFailure)} />}
      </For>
    </Section>
    <Show when={profilesMode()}>
      <Section title={tr().settings.proxy.choice}>
        <TextRow text={text().proxy}><ProxyChoice scope={props.id} label={text().proxy.title} /></TextRow>
      </Section>
    </Show>
    <Show when={["chatgpt-account", "antigravity", "aistudio", "claudeaccchat"].includes(props.id)}>
      <Section title={text().options}>
        <OptionRow text={text().preferFree} load={() => request("providerPreferFree", { provider: props.id })}
          save={enabled => request("setProviderPreferFree", { provider: props.id, enabled })} />
        <Show when={props.id === "claudeaccchat"}>
          <OptionRow text={text().freeContextLimit} load={() => request("claudeChatFreeLimit")}
            save={enabled => request("setClaudeChatFreeLimit", { enabled })} />
        </Show>
      </Section>
    </Show>
    <Show when={props.id === "coarena"}>
      <Section title={text().options}>
        <OptionRow text={text().experimentalContext} load={() => request("coArenaExperimentalContext")}
          save={enabled => request("setCoArenaExperimentalContext", { enabled })} />
      </Section>
    </Show>
  </Page>;
}

/** Email, plan and status of one account or key; a status with a message opens it on click. */
function AccountRow(props: {
  account: Account; number: number; provider: string; providerId: string; fresh: boolean
  onChecked: () => void; onToggle: (enabled: boolean) => void; onRemove: () => void
}) {
  const text = () => tr().settings.providers.page;
  const [message, setMessage] = createSignal<HTMLElement | null>(null);
  const [removing, setRemoving] = createSignal(false);
  const [showQr, setShowQr] = createSignal(false);
  const [details, setDetails] = createSignal(false);
  const status = () => shownStatus(props.account.status);
  const verifying = () => status().state === "verification";
  createEffect(() => {
    if (!props.fresh || ["unchecked", "checking"].includes(status().state)) return;
    if (verifying()) setShowQr(true);
    props.onChecked();
  });
  const tier = () => props.account.tier && props.account.tier.charAt(0).toUpperCase() + props.account.tier.slice(1);
  const credits = (value: number) => new Intl.NumberFormat(undefined, { maximumFractionDigits: 5 }).format(value);
  return <Row class={`account-row ${props.account.enabled ? "" : "disabled"}`} title={<span class="account-name">
    <span class="account-index">{props.number}.</span>
    <button type="button" class="account-open truncate" title={text().details} onClick={() => setDetails(true)}>{props.account.email || "…"}</button>
    <Show when={props.account.maxCredits !== undefined}><span class="tag">Max: {credits(props.account.maxCredits!)}</span></Show>
    <Show when={tier()}><span class="tag">{tier()}</span></Show>
    <Toggle label={tr().settings.providers.enabled(props.account.email)} on={props.account.enabled} onChange={props.onToggle} />
  </span>}>
    <Show when={"message" in status() || verifying()} fallback={<span class={`account-status ${status().state}`}>{text().status[status().state]}</span>}>
      <button type="button" class={`account-status with-message ${status().state}`}
        onClick={event => verifying() ? setShowQr(true) : setMessage(message() ? null : event.currentTarget)}>{text().status[status().state]}</button>
    </Show>
    <IconButton name="trash" label={text().removeAccount} size={15} width={26} onClick={() => setRemoving(true)} />
    <Show when={message()}>{anchor => <Popover anchor={anchor()} title={props.account.email} onClose={() => setMessage(null)}>
      <StatusMessage text={"message" in status() ? (status() as { message: string }).message : ""} />
    </Popover>}</Show>
    <Show when={showQr() && verifying()}>
      <VerificationDialog provider={props.providerId} email={props.account.email} onClose={() => setShowQr(false)} />
    </Show>
    <Show when={removing()}><ConfirmDialog title={text().removeAccountTitle} description={text().removeAccountDescription(props.account.email, props.provider)}
      action={text().removeAccount} onConfirm={props.onRemove} onClose={() => setRemoving(false)} /></Show>
    <Show when={details()}>
      <AccountDialog account={props.account} provider={props.provider} providerId={props.providerId} tier={tier()}
        onQr={() => setShowQr(true)} onRemove={() => setRemoving(true)} onClose={() => setDetails(false)} />
    </Show>
  </Row>;
}

/** Everything known about one account: status, plan, quotas and its own proxy. */
function AccountDialog(props: {
  account: Account; provider: string; providerId: string; tier: string | null
  onQr: () => void; onRemove: () => void; onClose: () => void
}) {
  const text = () => tr().settings.providers.page;
  const status = () => shownStatus(props.account.status);
  const message = () => "message" in status() ? (status() as { message: string }).message : "";
  const [refreshing, setRefreshing] = createSignal(false);
  async function refreshQuota() {
    setRefreshing(true);
    await request("providerRefreshQuota", { provider: props.providerId, id: props.account.key }).catch(showFailure);
    setRefreshing(false);
  }
  const line = (label: string, value: JSX.Element) => <div class="account-detail"><span>{label}</span><span>{value}</span></div>;
  return <Dialog title={props.account.email || props.provider} class="account-dialog" onClose={props.onClose}
    titleExtra={<Show when={props.account.email}><CopyButton text={() => props.account.email} label={text().copyEmail} /></Show>} onCloseButton={props.onClose}>
    <div class="account-details">
      {line(props.provider, <span class={`account-status ${status().state}`}>{text().status[status().state]}</span>)}
      <Show when={props.tier}>{line(text().tier, props.tier)}</Show>
      <Show when={props.account.maxCredits !== undefined}>
        {line(text().creditLimit, new Intl.NumberFormat(undefined, { maximumFractionDigits: 5 }).format(props.account.maxCredits!))}
      </Show>
      <Show when={message()}><div class="account-message"><StatusMessage text={message()} /></div></Show>
      <Show when={status().state === "verification"}><Button label={text().verification.title} onClick={() => { props.onQr(); props.onClose(); }} /></Show>
      <Show when={props.account.usage?.length}>
        <div class="account-usage"><For each={props.account.usage}>{bar => <UsageLine bar={bar} />}</For></div>
      </Show>
      <Show when={props.providerId === "chatgpt-account" && props.account.enabled}>
        {line(text().quota, <Button label={refreshing() ? text().checking : text().refreshQuota} disabled={refreshing()} onClick={() => void refreshQuota()} />)}
      </Show>
      <Show when={profilesMode() && props.account.key}>
        {line(tr().settings.proxy.choice, <ProxyChoice scope={`${props.providerId}/${props.account.key}`} label={tr().settings.proxy.choice} />)}
      </Show>
    </div>
    <div class="confirm-actions">
      <button type="button" class="press confirm-button" data-variant="danger" onClick={() => { props.onRemove(); props.onClose(); }}>{text().removeAccount}</button>
      <Press label={text().done} class="confirm-button" onClick={props.onClose}>{text().done}</Press>
    </div>
  </Dialog>;
}

/** The QR the site asks to scan with a phone; the server sends a new one whenever the page refreshes it. */
function VerificationDialog(props: { provider: string; email: string; onClose: () => void }) {
  const text = () => tr().settings.providers.page.verification;
  const [qr, setQr] = createSignal("");
  const [error, setError] = createSignal("");
  onCleanup(onServerEvent(event => {
    if (event.type !== "providerVerification" || event.provider !== props.provider || event.email !== props.email) return;
    setQr(event.qr);
    setError(event.error ?? "");
  }));
  void request("providerVerification", { provider: props.provider, email: props.email })
    .then(reply => { if (!qr()) setQr(reply.qr); }, showFailure);
  return <Dialog title={text().title} onClose={props.onClose} onCloseButton={props.onClose}>
    <div class="verification-qr">
      <Show when={qr()} fallback={<span classList={{ "verification-error": !!error() }}>{error() || text().loading}</span>}><img src={`data:image/png;base64,${qr()}`} alt={text().title} draggable={false} /></Show>
    </div>
  </Dialog>;
}

/** A last line that is only a link (the server puts a verification link there) gets its own row with a copy button. */
function StatusMessage(props: { text: string }) {
  const parts = createMemo(() => {
    const cut = props.text.lastIndexOf("\n");
    const link = props.text.slice(cut + 1).trim();
    return cut >= 0 && /^https:\/\/\S+$/.test(link) ? { text: props.text.slice(0, cut), link } : { text: props.text };
  });
  return <>
    {parts().text}
    <Show when={parts().link}>{link => <div class="status-link">
      <a href={link()} class="truncate" title={link()} onClick={event => { event.preventDefault(); void openUrl(link()).catch(showFailure); }}>{link()}</a>
      <CopyButton text={link} label={tr().settings.providers.page.copyLink} />
    </div>}</Show>
  </>;
}

/** Removing everything takes a second click within a few seconds. */
function RemoveAllButton(props: { disabled: boolean; onConfirm: () => void }) {
  const text = () => tr().settings.providers.page;
  const [confirming, setConfirming] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(timer));
  function click() {
    clearTimeout(timer);
    if (confirming()) {
      setConfirming(false);
      return props.onConfirm();
    }
    setConfirming(true);
    timer = setTimeout(() => setConfirming(false), 3000);
  }
  return <Press label={text().removeAll} class="settings-button ghost" disabled={props.disabled} onClick={click}>
    <span>{confirming() ? text().removeAllConfirm : text().removeAll}</span>
  </Press>;
}

/** A provider option kept on the server: read once, saved on every switch. */
function OptionRow(props: { text: Text; load: () => Promise<boolean>; save: (enabled: boolean) => Promise<unknown> }) {
  const [on, setOn] = createSignal<boolean>();
  const [saving, setSaving] = createSignal(false);
  void props.load().then(setOn, showFailure);
  function change(next: boolean) {
    if (saving()) return;
    setSaving(true);
    void props.save(next).then(() => setOn(next), showFailure).finally(() => setSaving(false));
  }
  return <Show when={on() !== undefined} fallback={<Row title={props.text.title}>{tr().common.loading}</Row>}>
    <ToggleRow text={props.text} on={!!on()} onChange={change} />
  </Show>;
}

export function ModelsPage() {
  const text = () => tr().settings.models;
  const [filter, setFilter] = createSignal("");
  // Older models of a provider get their own group after the current ones
  const groups = createMemo(() => {
    const query = filter().trim().toLowerCase();
    const found = serverModels().filter(model => `${model.provider.name} ${model.name} ${model.id}`.toLowerCase().includes(query));
    const providers = [...new Set(found.map(model => model.provider))];
    return providers.flatMap(provider => [false, true].map(older => ({
      title: older ? `${provider.name} · ${text().older}` : provider.name,
      icon: provider.icon,
      items: found.filter(model => model.provider === provider && !!model.older === older),
    }))).filter(group => group.items.length);
  });
  const shown = (items: Model[]) => items.some(model => !isHidden(model));
  const setShown = (items: Model[], on: boolean) => void setModelsHidden(items, !on).catch(showFailure);
  return <Page title={tr().settings.tabs.models} search={<FilterField value={filter()} placeholder={text().search} onInput={setFilter} />}>
    <For each={groups()}>{group => <Section head={<div class="models-head"><Glyph name={group.icon} size={20} /><span>{group.title}</span>
      <Toggle label={group.title} on={shown(group.items)} onChange={on => setShown(group.items, on)} /></div>}>
      <For each={group.items}>{model => <Row title={model.name} class="regular">
        <Toggle label={model.name} on={!isHidden(model)} onChange={on => setShown([model], on)} />
      </Row>}</For>
    </Section>}</For>
    <Show when={!groups().length}><Empty message={text().empty} /></Show>
  </Page>;
}
