import { createSignal, Show } from "solid-js";
import { open } from "@tauri-apps/plugin-dialog";
import type { Project } from "./data";
import { tr } from "./i18n";
import { Button, Dialog, DialogActions, Icon, lasting, Pressable, TextBox } from "./ui";
import "./project-dialogs.css";

type NewProjectProps = { onClose: () => void; onAdd: (project: Project) => void; onError: (message: string) => void };

export function NewProjectDialog(props: NewProjectProps & { open: boolean }) {
  return <Dialog open={props.open} title={tr().newProject.title} onClose={props.onClose}><NewProjectForm {...props} /></Dialog>;
}

function NewProjectForm(props: NewProjectProps) {
  const [name, setName] = createSignal("");
  const [path, setPath] = createSignal("");
  const [suggestedName, setSuggestedName] = createSignal("");
  const ready = () => !!name().trim() && !!path();

  async function chooseFolder() {
    try {
      const selected = await open({ directory: true, multiple: false, title: tr().newProject.folder });
      if (!selected) return;
      const folderName = selected.split(/[\\/]/).filter(Boolean).at(-1) || "";
      if (!name().trim() || name() === suggestedName()) setName(folderName);
      setSuggestedName(folderName);
      setPath(selected);
    } catch (cause) {
      props.onError(typeof cause === "string" ? cause : tr().newProject.chooseFailed);
    }
  }
  const add = () => { if (ready()) props.onAdd({ name: name().trim(), path: path(), branch: "Main" }); };

  return <>
    <div class="project-form">
      <TextBox focus label={tr().newProject.name} placeholder={tr().newProject.name} value={name()} onInput={setName} onEnter={add} />
      <Pressable label={tr().newProject.chooseFolder} class="folder-button" onClick={() => void chooseFolder()}>
        <Icon name="grid/folder" /><span class="ellipsis" classList={{ chosen: !!path() }}>{path() || tr().newProject.clickToAdd}</span>
      </Pressable>
    </div>
    <DialogActions>
      <Button look="plain" label={tr().common.cancel} onClick={props.onClose} />
      <Button look="primary" label={tr().newProject.add} disabled={!ready()} onClick={add} />
    </DialogActions>
  </>;
}

export function RenameProjectDialog(props: { project: Project | null; onClose: () => void; onSave: (path: string, name: string) => void }) {
  const target = lasting(() => props.project);
  return <Dialog open={!!props.project} title={tr().renameProject.title} onClose={props.onClose}>
    <Show when={target()} keyed>{project => <RenameForm name={project.name} onClose={props.onClose} onSave={name => props.onSave(project.path, name)} />}</Show>
  </Dialog>;
}

function RenameForm(props: { name: string; onClose: () => void; onSave: (name: string) => void }) {
  const [name, setName] = createSignal(props.name);
  const save = () => { if (name().trim()) props.onSave(name().trim()); };
  return <>
    <div class="project-form"><TextBox focus label={tr().newProject.name} placeholder={tr().newProject.name} value={name()} onInput={setName} onEnter={save} /></div>
    <DialogActions>
      <Button look="plain" label={tr().common.cancel} onClick={props.onClose} />
      <Button look="primary" label={tr().renameProject.save} disabled={!name().trim()} onClick={save} />
    </DialogActions>
  </>;
}
