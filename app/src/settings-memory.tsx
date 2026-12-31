import { tr } from "./i18n";
import { demoMode } from "./chat/actions";
import { panelMode } from "./panel";
import { preferences, setPreference } from "./preferences";
import { onConnected, request } from "./server";
import { SourceCards, sourcesOf, type Place } from "./settings-sources";
import { Page } from "./ui";

// In the order the model sees them
const places: Place[] = [
  { harness: "claude", scope: "project", folders: "~\\.claude\\projects\\…\\memory" },
  { harness: "nabucode", scope: "project", folders: "~\\.nabucode\\memory\\…" },
  { harness: "nabucode", scope: "global", folders: "~\\.nabucode\\memory\\global" },
  { harness: "codex", scope: "global", folders: "~\\.codex\\memories" },
];

const sendSources = () => request("setMemorySources", { sources: sourcesOf(places, preferences.memory) });

// The panel leaves the sources to alwaysend
if (!demoMode && !panelMode) onConnected(() => void sendSources().catch(() => undefined));

export function MemoryPage() {
  const toggle = (place: Place, on: boolean) => {
    setPreference("memory", place.harness, place.scope as never, on as never);
    if (!demoMode) void sendSources().catch(() => undefined);
  };
  return <Page title={tr().settings.tabs.memory}><SourceCards places={places} switches={preferences.memory} onToggle={toggle} /></Page>;
}
