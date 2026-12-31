import { For } from "solid-js";
import type { SkillHarness, SkillScope, SkillSource } from "@nabu/protocol";
import { tr } from "./i18n";
import { ToggleRow, type Text } from "./settings-parts";
import { Card } from "./ui";

export type Place = { harness: SkillHarness; scope: SkillScope; folders: string };

export const harnessNames: Record<SkillHarness, string> = { nabucode: "NabuCode", claude: "Claude Code", codex: "Codex" };

type Switches = Record<SkillHarness, Partial<Record<SkillScope, boolean>>>;

export const placeEnabled = (switches: Partial<Switches>, place: Place) => !!switches[place.harness]?.[place.scope];

export const sourcesOf = (places: Place[], switches: Partial<Switches>): SkillSource[] =>
  places.map(place => ({ harness: place.harness, scope: place.scope, enabled: placeEnabled(switches, place) }));

/** Папки инструментов с выключателями, карточка на каждый инструмент. */
export function SourceCards(props: { places: Place[]; switches: Partial<Switches>; text?: (place: Place) => Text | undefined; onToggle: (place: Place, on: boolean) => void }) {
  const harnesses = () => [...new Set(props.places.map(place => place.harness))];
  const text = (place: Place) => props.text?.(place) ?? { title: tr().settings.skills.scopes[place.scope], description: place.folders };
  return <For each={harnesses()}>{harness => <Card title={harnessNames[harness]}>
    <For each={props.places.filter(place => place.harness === harness)}>{place =>
      <ToggleRow text={text(place)} on={placeEnabled(props.switches, place)} onChange={on => props.onToggle(place, on)} />}</For>
  </Card>}</For>;
}
