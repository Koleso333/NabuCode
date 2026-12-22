import "./spinner.css";

/** Крутилка работы. Место занимает всегда, поэтому соседи не прыгают. */
export function Spinner(props: { on: boolean }) {
  return <span class="spinner" classList={{ on: props.on }} aria-hidden="true" />;
}
