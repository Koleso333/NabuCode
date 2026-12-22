import "./icon.css";

// Иконки вшиты в сборку: первый показ не ждёт загрузки и не даёт пустого кадра
const files = import.meta.glob<string>("./icons/**/*.svg", { query: "?raw", import: "default", eager: true });
const COLORED = new Set(["explorer"]);

// Рисунок берёт цвет текста, цвета из файла не нужны
function paintable(svg: string) {
  const painted = svg.replace(/\b(fill|stroke)="(?!none|url)[^"]*"/g, '$1="currentColor"');
  return /<svg[^>]*\sfill=/.test(painted) ? painted : painted.replace("<svg", '<svg fill="currentColor"');
}

const markup = new Map(Object.entries(files).map(([path, svg]) => {
  const name = path.slice("./icons/".length, -".svg".length);
  return [name, COLORED.has(name) ? svg : paintable(svg)] as const;
}));

export const iconMarkup = (name: string) => markup.get(name) ?? "";

export type IconSize = 12 | 16 | 20 | 28;

export function Icon(props: { name: string; size?: IconSize }) {
  return <span class="icon" style={{ width: `${props.size ?? 16}px`, height: `${props.size ?? 16}px` }} innerHTML={iconMarkup(props.name)} aria-hidden="true" />;
}
