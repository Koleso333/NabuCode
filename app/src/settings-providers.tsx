import { createMemo, createSignal, For, on, createEffect, onCleanup, Show, type JSX } from "solid-js";
import type { Account, ProviderEntry } from "@nabu/protocol";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { tr } from "./i18n";
import { ConfirmDialog } from "./confirm";
import { FilterField, TextRow, ToggleRow, type Text } from "./settings-parts";
import { Button, Card, CardNote, CardRow, Dialog, DialogActions, Icon, IconButton, lasting, Menu, Page, Popup, Spinner, Tag, TextBox, TextButton, Toggle, type Point } from "./ui";
import { Quota } from "./pickers/usage";
import { toneOf } from "./account-tone";
import "./settings-providers.css";
import { accountsOf, catalog, entryOf, onLoginFailed, usageOf, watchProvider } from "./providers";
import { CopyButton } from "./chat/parts";
import { isHidden, providerIcon, serverModels, setModelsHidden } from "./catalog";
import { onServerEvent, request } from "./server";
import { showFailure } from "./errors";
import { CustomProviderPage, newCustomProvider } from "./settings-custom";
import { ProxyChoice } from "./settings-proxy";
import { loadProxy, profilesMode, proxySettings, shownStatus } from "./proxy";
import type { Model } from "./data";

const isConnected = (entry: ProviderEntry) => entry.accounts > 0;
// Accounts seen checked in this run; until then their details are empty and don't open
const checkedAccounts = new Set<string>();

type Tag = { name: keyof ReturnType<typeof tr>["settings"]["providers"]["tags"]; color?: string };

const unstable: Tag = { name: "unstable", color: "var(--warning)" };

// Extra labels next to a provider's name; without a color a tag looks like the auth one
const extraTags: Record<string, Tag[]> = {
  "deepai-account": [unstable],
  nvidiabuild: [unstable],
  clauden: [unstable],
};

const extraTagsOf = (entry: ProviderEntry) => <For each={extraTags[entry.id]}>{tag =>
  <Tag text={tr().settings.providers.tags[tag.name]} color={tag.color} />}</For>;

const providerMark = (id: string) => <Icon name={providerIcon(id)} size={20} />;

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
  const [menu, setMenu] = createSignal<Point & { entry: ProviderEntry }>();
  const [removing, setRemoving] = createSignal<ProviderEntry | null>(null);
  const connected = () => catalog().filter(isConnected);
  const available = () => catalog().filter(entry => !isConnected(entry) && entry.auth !== "custom");
  return <Show when={opened()} keyed fallback={<Page title={tr().settings.tabs.providers}>
    <Show when={connected().length}>
      <Card title={text().connected}>
        <For each={connected()}>{entry => <CardRow off={!entry.enabled} failed={entry.failed} icon={providerMark(entry.id)} title={entry.name}
          onMenu={event => { event.preventDefault(); setMenu({ x: event.clientX, y: event.clientY, entry }); }}
          marks={<>
            <Toggle label={text().enabled(entry.name)} on={entry.enabled} onChange={on => setEnabled(entry, on)} />
            <Tag text={text().auth[entry.auth]} />
            {extraTagsOf(entry)}
            <Spinner on={!!entry.loading} />
          </>}>
          <Button label={text().settings} look="plain" onClick={() => setOpened(entry.id)} />
        </CardRow>}</For>
      </Card>
    </Show>
    <Card title={text().all}>
      <For each={available()}>{entry => <CardRow icon={providerMark(entry.id)} title={entry.name} description={text().notes[entry.id]} marks={<>{extraTagsOf(entry)}<Spinner on={!!entry.loading} /></>}>
        <Button label={text().connect} icon="grid/plus" onClick={() => setOpened(entry.id)} />
      </CardRow>}</For>
      <CardRow icon={providerMark("custom")} title={text().custom.title} description={text().custom.note}>
        <Button label={text().connect} icon="grid/plus" onClick={() => setOpened(newCustomProvider)} />
      </CardRow>
    </Card>
    <Menu at={menu()} label={text().menu} onClose={() => setMenu(undefined)}
      entries={menu() ? [{ icon: "grid/trash", label: text().remove, danger: true, run: ((entry: ProviderEntry) => () => setRemoving(entry))(menu()!.entry) }] : []} />
    <ConfirmDialog open={!!removing()} title={text().removeTitle(removing()?.name ?? "")} description={text().removeDescription} danger
      action={text().removeConfirm} onConfirm={() => removeProvider(removing()!)} onClose={() => setRemoving(null)} />
  </Page>}>{id => <Show when={id === newCustomProvider || entryOf(id)?.auth === "custom"} fallback={<ProviderPage id={id} onBack={() => setOpened(null)} />}>
    <CustomProviderPage id={id} onBack={() => setOpened(null)} />
  </Show>}</Show>;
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
  // The sign-in popup; no url yet while the server prepares the link
  const [login, setLogin] = createSignal<{ url?: string } | null>(null);
  // AI Studio signs in through its own Chrome window, without a link
  const withPopup = () => props.id !== "aistudio";
  // Claude's sign-in page shows a code that is pasted back here
  const [code, setCode] = createSignal("");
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
    stopSignIn();
    showFailure(message);
  }));
  onCleanup(() => { if (login()) cancelSignIn(); });
  // Accounts added by this sign-in; the verification QR opens by itself after their first check
  const [fresh, setFresh] = createSignal<string[]>([]);
  createEffect(on(() => accounts().map(account => account.email), (now, before) => {
    if (!signingIn() || !before || now.length === before.length) return;
    setFresh([...fresh(), ...now.filter(email => !before.includes(email))]);
    stopSignIn();
  }, { defer: true }));

  async function signIn() {
    setSigningIn(true);
    if (withPopup()) setLogin({});
    const zone = Intl.DateTimeFormat().resolvedOptions();
    const theme = getComputedStyle(document.documentElement);
    const colors = { background: theme.getPropertyValue("--workspace").trim(), text: theme.getPropertyValue("--strong").trim() };
    const started = await request("providerLogin", props.id === "zcode-account"
      ? { provider: props.id, language: zone.locale, timezone: zone.timeZone, colors } : { provider: props.id, colors })
      .catch(cause => { stopSignIn(); showFailure(cause); });
    if (!started || !withPopup()) return;
    // The popup was closed while the server was still preparing the link
    if (!login()) return void request("providerLoginCancel", { provider: props.id }).catch(() => {});
    setLogin({ url: started.url });
  }

  function stopSignIn() {
    setSigningIn(false);
    setLogin(null);
    setCode("");
  }

  function cancelSignIn() {
    stopSignIn();
    void request("providerLoginCancel", { provider: props.id }).catch(() => {});
  }

  function finishSignIn() {
    if (!code().trim()) return;
    void request("providerLoginFinish", { provider: props.id, code: code().trim() }).then(stopSignIn, showFailure);
  }

  async function importAuth() {
    const path = await open({ filters: [{ name: "auth.json", extensions: ["json"] }] }).catch(showFailure);
    if (typeof path === "string") await request("chatGptImportAuth", { path }).catch(showFailure);
  }

  function addKey() {
    if (!key().trim() || busy()) return;
    void request("providerAddKeys", { provider: props.id, keys: [key().trim()] }).then(() => setKey(""), showFailure);
  }

  // Закрываясь, окно входа держит последнюю ссылку
  const loginUrl = createMemo<string | undefined>(last => login() ? login()!.url : last);
  return <Page title={entry()?.name ?? props.id} icon={providerIcon(props.id)} back={{ label: text().back, onClick: props.onBack }} action={<Show when={entry()}>{current =>
    <Toggle label={tr().settings.providers.enabled(current().name)} on={current().enabled} onChange={on => setEnabled(current(), on)} />}</Show>}>
    <Show when={keys()} fallback={<Card title={text().signIn}>
      <Show when={props.id === "claudeaccchat"} fallback={<CardRow title={text().browser.title} description={props.id === "aistudio" ? text().browser.closeAfter : text().browser.description}>
        <Button label={signingIn() ? text().waiting : text().login} icon="grid/plus" onClick={() => void signIn()} />
      </CardRow>}>
        <CardRow title={text().cookies.title} description={text().cookies.description}>
          <Button label={text().login} icon="grid/plus" onClick={() => setCookieInput("")} />
        </CardRow>
        <CardRow title={text().cookieFile.title} description={text().cookieFile.description}>
          <input ref={cookieFile} type="file" accept=".txt" hidden onChange={event => void importCookieFile(event.currentTarget.files?.[0])} />
          <Button label={importingCookies() ? text().checking : text().chooseFile} disabled={importingCookies()} onClick={() => cookieFile.click()} />
        </CardRow>
      </Show>
      <Dialog open={cookieInput() !== null} title="Claude Chat — Cookies" firm={importingCookies()} onClose={() => { if (!importingCookies()) setCookieInput(null); }}
        actions={<Button look="primary" label={importingCookies() ? text().checking : text().code.connect} disabled={importingCookies() || !cookieInput()?.trim()} onClick={() => void importCookies()} />}>
        <div class="dialog-line"><TextBox focus type="password" label="Cookie header" placeholder="sessionKey=…" value={cookieInput() ?? ""} onInput={setCookieInput} onEnter={() => void importCookies()} /></div>
      </Dialog>
      <Dialog open={!!login()} title={text().popup.title(entry()?.name ?? props.id)} width={440} closeLabel={tr().common.close} onClose={cancelSignIn}>
          <Show when={loginUrl()} fallback={text().popup.preparing}>{url => <>
            <div class="login-link">
              <span class="login-url ellipsis" title={url()}>{url()}</span>
              <CopyButton text={url} label={text().popup.copy} />
            </div>
            <Show when={props.id === "claude-account"}>
              <div class="dialog-line">
                <TextBox label={text().code.title} placeholder={text().code.placeholder} value={code()} onInput={setCode} onEnter={finishSignIn} />
                <Button label={text().code.connect} disabled={!code().trim()} onClick={finishSignIn} />
              </div>
            </Show>
            <DialogActions note={text().waiting}><Button look="primary" label={text().popup.open} onClick={() => void openUrl(url()).catch(showFailure)} /></DialogActions>
          </>}</Show>
      </Dialog>
      <Show when={props.id === "chatgpt-account"}>
        <CardRow title={text().importAuth.title} description={text().importAuth.description}>
          <Button label={text().chooseFile} onClick={() => void importAuth()} />
        </CardRow>
      </Show>
    </Card>}>
      <Card title={text().addKey}>
        <CardRow wide>
          <TextBox label={text().keyPlaceholder} placeholder={text().keyPlaceholder} value={key()} onInput={setKey} onEnter={addKey} />
          <Button label={text().add} icon="grid/plus" disabled={!key().trim() || busy()} onClick={addKey} />
        </CardRow>
      </Card>
    </Show>
    <Show when={bars().length}>
      <Card title={text().usage} note={[bars().some(bar => bar.partial) && text().partial, props.id === "grok-account" && accounts().some(account => account.tier?.toLowerCase() === "free") && text().grokEstimate].filter(Boolean).join(" ") || undefined}>
        <div class="provider-usage"><For each={bars()}>{bar => <Quota bar={bar} />}</For></div>
      </Card>
    </Show>
    <Card title={keys() ? text().keys(accounts().length) : text().accounts(accounts().length)}
      search={<Show when={accounts().length}><FilterField value={filter()} placeholder={keys() ? text().searchKeys : text().searchAccounts} onInput={setFilter} /></Show>}
      tools={<>
        <Show when={props.id === "antigravity"}>
          <Button label={text().refresh} look="plain" disabled={busy() || !accounts().length} onClick={() => void request("antigravityRefresh").catch(showFailure)} />
        </Show>
        <Button label={busy() ? text().checking : text().checkAll} look="plain" disabled={busy() || !accounts().length}
          onClick={() => void request("providerCheckAll", { provider: props.id }).catch(showFailure)} />
        <RemoveAllButton disabled={!accounts().length} onConfirm={() => void request("providerRemoveAll", { provider: props.id }).catch(showFailure)} />
      </>}>
      <For each={found()} fallback={<CardNote text={!accounts().length ? (keys() ? text().noKeys : text().noAccounts) : text().notFound} />}>
        {account => <AccountRow account={account} number={accounts().indexOf(account) + 1} provider={entry()?.name ?? props.id} providerId={props.id}
          fresh={fresh().includes(account.email)} onChecked={() => setFresh(fresh().filter(email => email !== account.email))}
          onCheck={() => void request("providerCheckAccount", { provider: props.id, email: account.email, id: account.id }).catch(showFailure)}
          onToggle={enabled => void request("providerSetAccountEnabled", { provider: props.id, email: account.email, id: account.id, enabled }).catch(showFailure)}
          onRemove={() => void request("providerRemove", { provider: props.id, email: account.email, id: account.id }).catch(showFailure)} />}
      </For>
    </Card>
    <Show when={profilesMode()}>
      <Card title={tr().settings.proxy.choice}>
        <TextRow text={text().proxy}><ProxyChoice scope={props.id} label={text().proxy.title} /></TextRow>
      </Card>
    </Show>
    <Show when={["chatgpt-account", "antigravity", "aistudio", "claudeaccchat"].includes(props.id)}>
      <Card title={text().options}>
        <OptionRow text={text().preferFree} load={() => request("providerPreferFree", { provider: props.id })}
          save={enabled => request("setProviderPreferFree", { provider: props.id, enabled })} />
        <Show when={props.id === "claudeaccchat"}>
          <OptionRow text={text().freeContextLimit} load={() => request("claudeChatFreeLimit")}
            save={enabled => request("setClaudeChatFreeLimit", { enabled })} />
        </Show>
      </Card>
    </Show>
    <Show when={props.id === "coarena"}>
      <Card title={text().options}>
        <OptionRow text={text().experimentalContext} load={() => request("coArenaExperimentalContext")}
          save={enabled => request("setCoArenaExperimentalContext", { enabled })} />
      </Card>
    </Show>
  </Page>;
}

/** Email, plan and status of one account or key; a status with a message opens it on click. */
function AccountRow(props: {
  account: Account; number: number; provider: string; providerId: string; fresh: boolean
  onChecked: () => void; onCheck: () => void; onToggle: (enabled: boolean) => void; onRemove: () => void
}) {
  const text = () => tr().settings.providers.page;
  const [message, setMessage] = createSignal(false);
  let statusBox!: HTMLSpanElement;
  const [removing, setRemoving] = createSignal(false);
  const [showQr, setShowQr] = createSignal(false);
  const [details, setDetails] = createSignal(false);
  const status = () => shownStatus(props.account.status);
  const verifying = () => status().state === "verification";
  const explained = () => "message" in status() || verifying();
  const lastMessage = lasting(() => "message" in status() && (status() as { message: string }).message);
  const openable = () => {
    const key = `${props.providerId}/${props.account.key ?? props.account.email}`;
    if (!["unchecked", "checking"].includes(status().state)) checkedAccounts.add(key);
    return checkedAccounts.has(key);
  };
  createEffect(() => {
    if (!props.fresh || ["unchecked", "checking"].includes(status().state)) return;
    if (verifying()) setShowQr(true);
    props.onChecked();
  });
  const tier = () => props.account.tier && props.account.tier.charAt(0).toUpperCase() + props.account.tier.slice(1);
  const credits = (value: number) => new Intl.NumberFormat(undefined, { maximumFractionDigits: 5 }).format(value);
  return <CardRow light off={!props.account.enabled} icon={<span class="account-number">{props.number}</span>} marks={<>
    <TextButton tone="strong" label={props.account.email || "…"} title={openable() ? text().details : undefined} disabled={!openable()} onClick={() => setDetails(true)} />
    <Show when={props.account.maxCredits !== undefined}><Tag text={`Max: ${credits(props.account.maxCredits!)}`} /></Show>
    <Show when={tier()}>{name => <Tag text={name()} />}</Show>
    <Toggle label={tr().settings.providers.enabled(props.account.email)} on={props.account.enabled} onChange={props.onToggle} />
    <IconButton size="small" icon="grid/reload" label={text().checkAccount} disabled={!entryOf(props.providerId)?.enabled || !props.account.enabled || status().state === "checking"} onClick={props.onCheck} />
    <Spinner on={status().state === "checking"} />
  </>}>
    <span ref={statusBox} class="account-status">
      <TextButton tone={toneOf(status().state)} label={text().status[status().state]} dotted={explained()} disabled={!explained()}
        onClick={() => verifying() ? setShowQr(true) : setMessage(!message())} />
    </span>
    <IconButton icon="grid/trash" label={text().removeAccount} onClick={() => setRemoving(true)} />
    <Popup open={message()} anchor={() => statusBox} label={props.account.email} width={360} maxHeight={320} onClose={() => setMessage(false)}>
      <div class="popup-title ellipsis">{props.account.email}</div>
      <div class="popup-text"><StatusMessage text={lastMessage() ?? ""} /></div>
    </Popup>
    <VerificationDialog open={showQr() && verifying()} provider={props.providerId} email={props.account.email} onClose={() => setShowQr(false)} />
    <ConfirmDialog open={removing()} title={text().removeAccountTitle} description={text().removeAccountDescription(props.account.email, props.provider)} danger
      action={text().removeAccount} onConfirm={props.onRemove} onClose={() => setRemoving(false)} />
    <AccountDialog open={details()} account={props.account} provider={props.provider} providerId={props.providerId} tier={tier()}
      onQr={() => setShowQr(true)} onRemove={() => setRemoving(true)} onClose={() => setDetails(false)} />
  </CardRow>;
}

/** Everything known about one account: status, plan, quotas and its own proxy. */
function AccountDialog(props: {
  open: boolean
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
  return <Dialog open={props.open} title={props.account.email || props.provider} width={400} closeLabel={tr().common.close} onClose={props.onClose}
    extra={<Show when={props.account.email}><CopyButton text={() => props.account.email} label={text().copyEmail} /></Show>}
    actions={<>
      <Button look="danger" label={text().removeAccount} onClick={() => { props.onRemove(); props.onClose(); }} />
      <Button label={text().done} onClick={props.onClose} />
    </>}>
      {line(props.provider, <span class={`tone-${toneOf(status().state)}`}>{text().status[status().state]}</span>)}
      <Show when={props.tier}>{line(text().tier, props.tier)}</Show>
      <Show when={props.account.maxCredits !== undefined}>
        {line(text().creditLimit, new Intl.NumberFormat(undefined, { maximumFractionDigits: 5 }).format(props.account.maxCredits!))}
      </Show>
      <Show when={message()}><div class="account-message"><StatusMessage text={message()} /></div></Show>
      <Show when={status().state === "verification"}><Button label={text().verification.title} onClick={() => { props.onQr(); props.onClose(); }} /></Show>
      <Show when={props.account.usage?.length}>
        <div class="provider-usage"><For each={props.account.usage}>{bar => <Quota bar={bar} />}</For></div>
      </Show>
      <Show when={props.providerId === "chatgpt-account" && props.account.enabled}>
        {line(text().quota, <Button label={refreshing() ? text().checking : text().refreshQuota} disabled={refreshing()} onClick={() => void refreshQuota()} />)}
      </Show>
      <Show when={profilesMode() && props.account.key}>
        {line(tr().settings.proxy.choice, <ProxyChoice scope={`${props.providerId}/${props.account.key}`} label={tr().settings.proxy.choice} />)}
      </Show>
  </Dialog>;
}

/** The QR the site asks to scan with a phone; the server sends a new one whenever the page refreshes it. */
function VerificationDialog(props: { open: boolean; provider: string; email: string; onClose: () => void }) {
  return <Dialog open={props.open} title={tr().settings.providers.page.verification.title} closeLabel={tr().common.close} onClose={props.onClose}>
    <VerificationCode provider={props.provider} email={props.email} />
  </Dialog>;
}

function VerificationCode(props: { provider: string; email: string }) {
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
  return <div class="verification-qr">
    <Show when={qr()} fallback={<span>{error() || text().loading}</span>}><img src={`data:image/png;base64,${qr()}`} alt={text().title} draggable={false} /></Show>
  </div>;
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
      <a href={link()} class="ellipsis" title={link()} onClick={event => { event.preventDefault(); void openUrl(link()).catch(showFailure); }}>{link()}</a>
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
  return <Button look="plain" label={confirming() ? text().removeAllConfirm : text().removeAll} disabled={props.disabled} onClick={click} />;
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
  return <Show when={on() !== undefined} fallback={<CardRow title={props.text.title}>{tr().common.loading}</CardRow>}>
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
    <For each={groups()}>{group => <Card title={group.title} icon={group.icon} tools={<Toggle label={group.title} on={shown(group.items)} onChange={on => setShown(group.items, on)} />}>
      <For each={group.items}>{model => <CardRow light title={model.name}>
        <Toggle label={model.name} on={!isHidden(model)} onChange={on => setShown([model], on)} />
      </CardRow>}</For>
    </Card>}</For>
    <Show when={!groups().length}><CardNote text={text().empty} /></Show>
  </Page>;
}
