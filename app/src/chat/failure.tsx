import { createSignal, For, Show } from "solid-js";
import type { ErrorDetails, RefusedAccount } from "@nabu/protocol";
import { tr } from "../i18n";
import { entryOf } from "../providers";
import { Button, Collapse, Dialog } from "../ui";
import { copyText } from "./copy";
import type { Message, MessageFailure } from "./model";
import { CopyButton } from "./parts";
import "./failure.css";

const text = () => tr().chat.failure;
export const failureTitle = (failure: MessageFailure) => text().reasons[failure.details?.reason ?? "other"];

/** An answer the model really gave, even an empty one: errors before it are history. */
export const answered = (message: Message) =>
  !!message.completed && !message.error && !(message.parts.length && message.parts.every(part => part.type === "retry"));

const capital = (line: string) => line.charAt(0).toUpperCase() + line.slice(1);

/** "Лимит: 3, нет кредитов: 1": one line for the card, the accounts themselves are in the window. */
function refusalSummary(accounts: RefusedAccount[]) {
  const counts = new Map<RefusedAccount["why"], number>();
  for (const { why } of accounts) counts.set(why, (counts.get(why) ?? 0) + 1);
  const line = [...counts].map(([why, count]) => accounts.length > 1 ? `${text().refusals[why]}: ${count}` : text().refusals[why]).join(", ");
  return capital(line);
}

function cardMessage(failure: MessageFailure) {
  const details = failure.details;
  return details?.reason === "noAccount" && details.accounts?.length ? refusalSummary(details.accounts) : failure.message;
}

const refusalText = (account: RefusedAccount) => capital([text().refusals[account.why], account.message].filter(Boolean).join(": "));

function factsOf(message: Message, failure: MessageFailure): [string, string][] {
  const names = text().facts;
  const details: Partial<ErrorDetails> = failure.details ?? {};
  const facts: [string, string | number | undefined][] = [
    [names.provider, failure.provider && (entryOf(failure.provider)?.name ?? failure.provider)],
    [names.model, message.model],
    [names.account, details.account],
    [names.status, details.status],
    [names.code, details.code],
    [names.request, details.requestID],
    [names.attempts, details.attempts],
    [names.elapsed, details.elapsed === undefined ? undefined : text().elapsed(details.elapsed)],
  ];
  return facts.flatMap(([name, value]): [string, string][] => value === undefined || value === "" ? [] : [[name, String(value)]]);
}

function bodyOf(details?: ErrorDetails) {
  if (!details?.body) return undefined;
  const label = details.reason === "cut" || details.reason === "network" ? text().last : text().body;
  try { return { label, text: JSON.stringify(JSON.parse(details.body), null, 2) }; }
  catch { return { label, text: details.body }; }
}

/** The whole error as one text; emails are shortened, since it goes to other people. */
function report(message: Message, failure: MessageFailure) {
  const body = bodyOf(failure.details);
  const lines = [failureTitle(failure), failure.message ?? "", "", ...factsOf(message, failure).map(([name, value]) => `${name}: ${value}`)];
  const accounts = failure.details?.accounts;
  if (accounts?.length) lines.push("", `${text().accounts}:`, ...accounts.map(account => `${account.name}: ${refusalText(account)}`));
  if (body) lines.push("", `${body.label}:`, body.text);
  return lines.join("\n").replace(/([\w.+-])[\w.+-]*@(?=[\w-]+\.)/g, "$1…@");
}

export function FailureDialog(props: { message: Message; failure: MessageFailure; open: boolean; onClose: () => void }) {
  const [copied, setCopied] = createSignal(false);
  const copy = async () => {
    if (!await copyText(report(props.message, props.failure))) return;
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return <Dialog open={props.open} width={520} title={failureTitle(props.failure)} closeLabel={tr().common.close} onClose={props.onClose}
    actions={<Button label={copied() ? tr().chat.copied : tr().chat.copy} look="primary" onClick={() => void copy()} />}>
    <div class="failure-message">{props.failure.message}</div>
    <dl class="failure-facts"><For each={factsOf(props.message, props.failure)}>{([name, value]) => <><dt>{name}</dt><dd>{value}</dd></>}</For></dl>
    <Show when={props.failure.details?.accounts?.length}>
      <div class="failure-label">{text().accounts}</div>
      <div class="failure-accounts"><For each={props.failure.details?.accounts}>{account => <div><div>{account.name}</div><div>{refusalText(account)}</div></div>}</For></div>
    </Show>
    <Show when={bodyOf(props.failure.details)}>{body => <>
      <div class="failure-label">{body().label}</div>
      <div class="tool-output"><div class="tool-scroll"><pre>{body().text}</pre></div></div>
    </>}</Show>
  </Dialog>;
}

/** The error under the answer; `past` closes it once the model has answered again. */
export function FailureCard(props: { message: Message; failure: MessageFailure; past: boolean }) {
  const [open, setOpen] = createSignal(false);
  return <div class="failure">
    <Collapse open={!props.past}>
      <div class="failure-space">
        <div class="failure-card">
          <div class="failure-title">{failureTitle(props.failure)}</div>
          <div class="failure-message short">{cardMessage(props.failure)}</div>
          <div class="failure-foot">
            <Show when={props.failure.details} fallback={<span />}><Button label={text().details} onClick={() => setOpen(true)} /></Show>
            <CopyButton text={() => report(props.message, props.failure)} label={tr().chat.copyError} />
          </div>
        </div>
      </div>
    </Collapse>
    <FailureDialog message={props.message} failure={props.failure} open={open()} onClose={() => setOpen(false)} />
  </div>;
}
