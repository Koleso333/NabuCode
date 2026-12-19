import { createSignal, For, onMount, Show } from "solid-js";
import type { ProxyMode, ProxyProfile } from "@nabu/protocol";
import { tr } from "./i18n";
import { ConfirmDialog, Dialog, IconButton, Press } from "./controls";
import { Button, Page, Row, Section, TextBox, TextRow, Toggle, ToggleRow } from "./settings-parts";
import { Choice } from "./settings";
import { request } from "./server";
import { showFailure } from "./errors";
import { changeProxy, choiceName, effectiveChoice, loadProxy, MAIN, parentScope, proxySettings } from "./proxy";

/** Profile picker of "*", a provider or an account; an empty value takes the wider scope's choice. */
export function ProxyChoice(props: { scope: string; label: string }) {
  const text = () => tr().settings.proxy;
  const options = () => [...(props.scope === "*" ? [] : [""]), ...(proxySettings()?.profiles.map(profile => profile.id) ?? [])];
  const value = () => proxySettings()?.assignments[props.scope] ?? (props.scope === "*" ? MAIN : "");
  const name = (id: string) => id ? choiceName(id) : text().inherit(choiceName(effectiveChoice(parentScope(props.scope))));
  return <Choice label={props.label} options={options()} value={value()} name={name}
    onChange={id => void changeProxy(request("proxyAssign", { scope: props.scope, id }))} />;
}

export function ProxyPage() {
  const text = () => tr().settings.proxy;
  const [failed, setFailed] = createSignal(false);
  const [editing, setEditing] = createSignal<ProxyProfile | "new" | null>(null);
  async function load() {
    setFailed(false);
    await loadProxy().catch(error => { setFailed(true); showFailure(error); });
  }
  onMount(load);
  const setMode = (next: { mode?: ProxyMode; host?: string; port?: number }) => {
    const current = proxySettings()!;
    void changeProxy(request("proxySetMode", { mode: next.mode ?? current.mode, host: next.host ?? current.host, port: next.port ?? current.port }));
  };
  return <Page title={tr().settings.tabs.proxy}>
    <Show when={proxySettings()} fallback={<div role="status">{failed() ? <Button label={tr().server.retry} onClick={load} /> : tr().common.loading}</div>}>{settings => <>
      <Section note={settings().mode === "manual" ? text().manualNote : undefined}>
        <TextRow text={text().mode}>
          <Choice<ProxyMode> label={text().mode.title} options={["auto", "manual", "profiles"]} value={settings().mode}
            name={id => text().modes[id]} onChange={mode => setMode({ mode })} />
        </TextRow>
        <Show when={settings().mode === "manual"}>
          <Row title={text().host}><TextBox label={text().host} placeholder="127.0.0.1" value={settings().host} width={200}
            onChange={value => setMode({ host: value.trim() })} /></Row>
          <Row title={text().port}><TextBox label={text().port} type="number" placeholder="16400" value={settings().port ? String(settings().port) : ""} width={100}
            onChange={value => setMode({ port: Math.min(65535, Math.max(0, Math.round(Number(value) || 0))) })} /></Row>
        </Show>
        <Show when={settings().mode === "profiles"}>
          <TextRow text={text().everything}><ProxyChoice scope="*" label={text().everything.title} /></TextRow>
        </Show>
      </Section>
      <Show when={settings().mode === "profiles"}>
        <Section head={<h3 class="section-head"><span>{text().profiles}</span><span class="section-tools">
          <Button label={text().addProfile} icon="plus-small" variant="ghost" onClick={() => setEditing("new")} />
        </span></h3>}>
          <For each={settings().profiles}>
            {profile => <ProfileRow profile={profile} onEdit={() => setEditing(profile)} />}
          </For>
        </Section>
      </Show>
      <Section>
        <ToggleRow text={text().blocked} on={settings().blocked} onChange={blocked => void changeProxy(request("proxySetBlocked", { blocked }))} />
      </Section>
    </>}</Show>
    <Show when={editing()}>{profile => <ProfileDialog profile={profile() === "new" ? undefined : profile() as ProxyProfile} onClose={() => setEditing(null)} />}</Show>
  </Page>;
}

function ProfileRow(props: { profile: ProxyProfile; onEdit: () => void }) {
  const text = () => tr().settings.proxy;
  const [test, setTest] = createSignal<{ busy: true } | { ip: string; ms: number } | { error: string } | null>(null);
  const [removing, setRemoving] = createSignal(false);
  const uses = () => Object.values(proxySettings()?.assignments ?? {}).filter(id => id === props.profile.id).length;
  const address = () => props.profile.direct ? text().direct.title : `${props.profile.protocol.toUpperCase()} · ${props.profile.host}:${props.profile.port}`;
  const result = () => {
    const state = test();
    if (!state || "busy" in state) return "";
    return "error" in state ? state.error : text().testResult(state.ip, state.ms);
  };
  async function check() {
    setTest({ busy: true });
    try { setTest(await request("proxyTest", { id: props.profile.id })); }
    catch (error) { setTest({ error: error instanceof Error ? error.message : String(error) }); }
  }
  return <Row class="proxy-profile" title={props.profile.name} description={[address(), text().uses(uses()), result()].filter(Boolean).join(" · ")}>
    <IconButton name="play" label={test() && "busy" in test()! ? text().testing : text().test} size={16} width={26} onClick={() => void check()} />
    <IconButton name="pencil-line" label={text().editProfile} size={15} width={26} onClick={props.onEdit} />
    <Show when={props.profile.id !== MAIN}>
      <IconButton name="trash" label={text().deleteProfile} size={15} width={26} onClick={() => setRemoving(true)} />
    </Show>
    <Show when={removing()}><ConfirmDialog title={text().deleteTitle} description={props.profile.name} action={text().deleteProfile} danger
      onConfirm={() => void changeProxy(request("proxyDeleteProfile", { id: props.profile.id }))} onClose={() => setRemoving(false)} /></Show>
  </Row>;
}

type Protocol = ProxyProfile["protocol"];

function ProfileDialog(props: { profile?: ProxyProfile; onClose: () => void }) {
  const text = () => tr().settings.proxy;
  const [name, setName] = createSignal(props.profile?.name ?? "");
  const [protocol, setProtocol] = createSignal<Protocol>(props.profile?.protocol || "http");
  const [direct, setDirect] = createSignal(!!props.profile?.direct);
  const [host, setHost] = createSignal(props.profile?.host || "127.0.0.1");
  const [port, setPort] = createSignal(props.profile?.port ? String(props.profile.port) : "");
  const [username, setUsername] = createSignal(props.profile?.username ?? "");
  const [password, setPassword] = createSignal("");
  const [clearPassword, setClearPassword] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const ready = () => name().trim() && (direct() || host().trim() && Number(port()) > 0 && Number(port()) <= 65535);
  async function save() {
    if (!ready() || saving()) return;
    setSaving(true);
    const keep = !password() && !clearPassword() && props.profile;
    const saved = await changeProxy(request("proxySaveProfile", {
      id: props.profile?.id, name: name().trim(), protocol: protocol(), host: host().trim(), port: Number(port()), username: username().trim(),
      password: keep ? undefined : password(), direct: direct(),
    }));
    setSaving(false);
    if (saved) props.onClose();
  }
  return <Dialog title={props.profile ? text().editProfile : text().newProfile} class="proxy-dialog" onClose={() => { if (!saving()) props.onClose(); }}>
    <div class="proxy-form" onKeyDown={event => { if (event.key === "Enter") void save(); }}>
      <label>{text().name}</label><TextBox label={text().name} placeholder={text().namePlaceholder} value={name()} onInput={setName} />
      <Show when={props.profile?.direct}>
        <div class="proxy-form-wide"><span>{text().direct.title}<small>{text().direct.description}</small></span>
          <Toggle label={text().direct.title} on={direct()} onChange={setDirect} /></div>
      </Show>
      <Show when={!direct()}>
      <label>{text().protocol}</label>
      <span><Choice<Protocol> label={text().protocol} options={["http", "https", "socks5"]} value={protocol()} name={id => id.toUpperCase()} onChange={setProtocol} /></span>
      <label>{text().host}</label><TextBox label={text().host} value={host()} onInput={setHost} />
      <label>{text().port}</label><TextBox label={text().port} type="number" placeholder="1080" value={port()} onInput={setPort} />
      <label>{text().username}</label><TextBox label={text().username} value={username()} onInput={setUsername} />
      <label>{text().password}</label><input class="text-box" type="password" autocomplete="new-password" aria-label={text().password}
        placeholder={props.profile?.hasPassword && !clearPassword() ? "••••••••" : ""} value={password()} onInput={event => setPassword(event.currentTarget.value)} />
      <Show when={props.profile?.hasPassword}>
        <div class="proxy-form-wide"><span>{text().clearPassword}</span><Toggle label={text().clearPassword} on={clearPassword()} onChange={setClearPassword} /></div>
      </Show>
      </Show>
    </div>
    <div class="confirm-actions">
      <Press label={tr().common.cancel} class="confirm-button" onClick={props.onClose}>{tr().common.cancel}</Press>
      <button type="button" class="press confirm-button" data-variant="primary" disabled={!ready() || saving()} onClick={() => void save()}>{text().save}</button>
    </div>
  </Dialog>;
}
