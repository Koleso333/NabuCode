// Следит, чтобы экраны собирались из src/ui и брали значения из scale.css.
// LEGACY — ещё не перенесённое. Файл уходит отсюда вместе с переносом экрана, новые сюда не добавляются
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const src = join(dirname(fileURLToPath(import.meta.url)), "../src");
const LEGACY = new Set(["controls.tsx", "panel.tsx", "styles.css", "chat/markdown.tsx"]);

const SCREEN = [
  [/<(button|svg|dialog)\b/, "своя кнопка, окно или рисунок: взять из src/ui"],
  [/<Portal\b/, "свой слой: взять Popup, Menu или Dialog"],
  [/\battachHover\b/, "своя подсветка: взять Pressable"],
  [/from "motion"/, "своя анимация: взять Collapse, List или Popup"],
  [/icons\/[\w-]+\.svg/, "иконка файлом: взять Icon"],
];
const STYLE = [
  [/font-size:|font: (?!var\(|inherit)/, "кегль не из шкалы"],
  [/border-radius: (?!var\(|inherit)/, "скругление не из шкалы"],
  [/transition:.*\d(ms|s)\b/, "длительность не из шкалы"],
  [/(color|background|box-shadow|border)[\w-]*:[^;]*(#[0-9a-f]{3,8}\b|\brgba?\((?!0 0 0))/i, "цвет не из темы"],
];
const SCREEN_STYLE = [[/:hover.*(background|box-shadow|filter)/, "своя подсветка: её ведёт Pressable"], [/url\(/, "картинка файлом: первый кадр будет пустым"]];

const files = readdirSync(src, { recursive: true }).map(name => name.replaceAll("\\", "/")).filter(name => /\.(tsx|css)$/.test(name));
const problems = [];
for (const name of files) {
  if (LEGACY.has(name) || name === "ui/scale.css") continue;
  const kit = name.startsWith("ui/");
  const rules = name.endsWith(".css") ? [...STYLE, ...kit ? [] : SCREEN_STYLE] : kit ? [] : SCREEN;
  readFileSync(join(src, name), "utf8").split("\n").forEach((line, index) => {
    for (const [pattern, text] of rules) if (pattern.test(line)) problems.push(`${relative(process.cwd(), join(src, name))}:${index + 1} ${text}`);
  });
}
for (const name of LEGACY) if (!files.includes(name)) problems.push(`${name}: файла нет, убрать из LEGACY`);
if (problems.length) { console.error(problems.join("\n")); process.exit(1); }
console.log(`Стили в порядке. Ещё не перенесено файлов: ${LEGACY.size}`);
