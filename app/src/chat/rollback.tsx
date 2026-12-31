import { For, Show } from "solid-js";
import type { RolledFile, Session } from "@nabu/protocol";
import { Icon, IconButton, TextButton } from "../ui";
import { tr } from "../i18n";
import { DiffCounts } from "./diff";

export type RollbackAsk = { chatId: string; messageId: string; files: RolledFile[] };

/** The question about the agent's files, asked in the composer above the text. */
export function RollbackQuestion(props: { files: RolledFile[]; narrow: boolean; onPick: (withFiles: boolean) => void; onClose: () => void }) {
  const buttons = () => <>
    <TextButton label={tr().rollback.chatOnly} onClick={() => props.onPick(false)} />
    <TextButton tone="strong" label={tr().rollback.withFiles} onClick={() => props.onPick(true)} />
  </>;
  return <div class="queue-rows rollback-question" role="group" aria-label={tr().rollback.ask}>
    <div class="queue-row"><Icon name="grid/undo" /><span class="queue-text">{tr().rollback.ask}</span>
      <Show when={!props.narrow}>{buttons()}</Show>
      <IconButton size="small" icon="grid/close" label={tr().common.cancel} onClick={props.onClose} />
    </div>
    <div class="rollback-files"><For each={props.files}>{file => <div class="rollback-file" classList={{ kept: file.kept }}>
      <span class="queue-text" title={file.filePath}>{file.relativePath}</span>
      <Show when={file.kept || file.type === "add"} fallback={<DiffCounts additions={file.additions} deletions={file.deletions} />}>
        <span class="rollback-state">{file.kept ? tr().rollback.kept : tr().rollback.deleted}</span></Show>
    </div>}</For></div>
    <Show when={props.narrow}><div class="rollback-buttons">{buttons()}</div></Show>
  </div>;
}

export function UndoneRow(props: { undone: NonNullable<Session["undone"]>; onRestore: () => void }) {
  return <div class="queue-row"><Icon name="grid/undo" />
    <span class="queue-text">{tr().rollback.done(props.undone.messages, props.undone.files)}</span>
    <TextButton tone="strong" label={tr().rollback.restore} onClick={props.onRestore} />
  </div>;
}
