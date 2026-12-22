import { createSignal } from "solid-js";
import { Icon, Label, Popup, Pressable, Row } from "../ui";

const modes = ["Coder"];

/** Режим над списком чатов. Пока один. */
export function ModeMenu() {
  const [open, setOpen] = createSignal(false);
  const [mode, setMode] = createSignal(modes[0]);
  let box!: HTMLDivElement;
  return <div ref={box} class="side-mode">
    <Pressable label={mode()} class="side-mode-button" expanded={open()} selected={open()} onClick={() => setOpen(!open())}>
      <Label text={mode()} /><Icon name="grid/chevron" size={12} />
    </Pressable>
    <Popup open={open()} anchor={() => box} label={mode()} width={200} onClose={() => setOpen(false)}>
      {modes.map(name => <Row label={name} picked={name === mode()} onClick={() => { setMode(name); setOpen(false); }} />)}
    </Popup>
  </div>;
}
