import { createSignal } from "solid-js";
import { tr } from "./i18n";

// The one error toast of the window
const [error, setError] = createSignal<string | null>(null);
export { error, setError };

export const showFailure = (cause: unknown) => setError(translated(cause instanceof Error ? cause.message : String(cause)));

// The server and its gateway refuse in English while traffic is off
const translated = (message: string) => /traffic is turned off in NabuCode/i.test(message) ? tr().window.trafficOffError : message;
