//! Test5: a fake model that plays one fixed reply through the real turn, so every piece of the chat shows up without a provider.

use std::time::Duration;

use nabu_protocol::{Model, Part, Provider, Span, ToolState};
use nabu_route::{CancelToken, RunStop};
use serde_json::{Value, json};

use super::{CANCELLED, Turn, id};

pub(crate) const PROVIDER: &str = "test";

pub(crate) fn provider() -> Provider {
    Provider {
        id: PROVIDER.into(),
        name: "Test".into(),
        models: vec![Model {
            id: "test-5".into(),
            name: "Test5".into(),
            family: "test".into(),
            efforts: Vec::new(),
            context: 200_000,
            output: 32_000,
            images: true,
            fast: false,
            older: false,
        }],
        custom: false,
    }
}

/// How a fake call ends.
enum Outcome {
    Done(String, Value),
    Failed(&'static str),
    Stopped,
}

struct Player<'t, 'a> {
    turn: &'t mut Turn<'a>,
    cancel: CancelToken,
}

/// Plays the reply; a stop during it ends the turn as cancelled.
pub(super) async fn play(turn: &mut Turn<'_>, cancel: CancelToken) -> RunStop {
    let mut player = Player { turn, cancel };
    match player.reply().await {
        Some(()) => RunStop::Finished(Default::default()),
        None => RunStop::Cancelled,
    }
}

impl Player<'_, '_> {
    async fn wait(&self, ms: u64) -> Option<()> {
        nabu_route::or_cancel(&self.cancel, tokio::time::sleep(Duration::from_millis(ms))).await
    }

    /// Streams `text` in small pieces, as a model would.
    async fn say(&mut self, text: &str, reasoning: bool) -> Option<()> {
        self.turn.open_text(reasoning);
        let chars: Vec<char> = text.chars().collect();
        for piece in chars.chunks(6) {
            self.turn.append(piece.iter().collect());
            self.wait(12).await?;
        }
        self.turn.close_text();
        Some(())
    }

    async fn call(&mut self, tool: &str, input: Value, ms: u64, outcome: Outcome) -> Option<()> {
        let call_id = id::ascending("call");
        self.turn.open_tool(call_id, tool.into());
        if let Some(part) = self.turn.tool.as_mut() {
            part.args = input.to_string();
        }
        self.turn.close_tool();
        self.wait(150).await?;
        let start = id::now();
        self.set(ToolState::Running { input: input.clone(), time: Span { start, end: None }, metadata: Value::Null });
        self.wait(ms).await?;
        let time = Span { start, end: Some(id::now()) };
        self.set(match outcome {
            Outcome::Done(output, metadata) => {
                ToolState::Completed { input, output, attachments: Vec::new(), title: String::new(), metadata, time }
            }
            Outcome::Failed(error) => ToolState::Error { input, error: error.into(), time },
            Outcome::Stopped => ToolState::Error { input, error: CANCELLED.into(), time },
        });
        Some(())
    }

    fn set(&mut self, state: ToolState) {
        let Some(part) = self.turn.tools.last_mut() else { return };
        part.state = state;
        self.turn.sessions.put_part(self.turn.directory, Part::Tool(part.clone()));
    }

    /// Ends the current step, as a model's step that called tools ends.
    fn step(&mut self) {
        self.turn.finish(None);
    }

    async fn retry(&mut self, attempt: u32) -> Option<()> {
        let next = id::now() + 2000;
        self.turn.show_retry(attempt, Some(6), "503: The model is overloaded. Please try again later.".into(), next);
        self.wait(2000).await
    }

    async fn reply(&mut self) -> Option<()> {
        self.say(THOUGHT, true).await?;
        self.say("Сначала посмотрю на проект, потом покажу всё, что умеет чат.", false).await?;
        self.call("read", json!({ "path": "src/app.ts" }), 500, done(READ, Value::Null)).await?;
        self.step();

        self.say(MARKDOWN, false).await?;
        self.step();

        self.say("Нужно найти, где сообщение пишется с опечаткой, и поправить его.", true).await?;
        self.call("glob", json!({ "pattern": "**/*.ts", "path": "src" }), 400, done(GLOB, Value::Null)).await?;
        self.call("grep", json!({ "pattern": "mesage", "path": "src", "include": "*.ts" }), 400, done(GREP, Value::Null)).await?;
        self.call("list", json!({ "path": "src" }), 300, done(LIST, Value::Null)).await?;
        self.call("read", json!({ "path": "src/app.ts", "offset": 1, "limit": 8 }), 300, done(READ, Value::Null)).await?;
        self.call("edit", json!({ "path": "src/app.ts" }), 600, done("Edited src/app.ts", files(&[EDIT_FILE]))).await?;
        self.call("write", json!({ "path": "src/hello.ts" }), 500, done("Created src/hello.ts", files(&[NEW_FILE]))).await?;
        self.call("bash", json!({ "command": "npm test -- --run", "description": "Запускаю тесты" }), 1200, done(TESTS, Value::Null)).await?;
        let log: Vec<String> = (1..=150).map(|n| format!("[{n:03}] building module_{n}.rs ... ok")).collect();
        self.call("bash", json!({ "command": "cargo build --verbose" }), 900, done(log.join("\n"), Value::Null)).await?;
        self.call("powershell", json!({ "command": "Get-ChildItem src | Select-Object Name, Length" }), 600, done(PS, Value::Null)).await?;
        self.call("bash", json!({ "command": "cat missing.txt" }), 300, Outcome::Failed("cat: missing.txt: No such file or directory\nexit code 1")).await?;
        self.call("search", json!({ "query": "solidjs createMemo equals" }), 900, done(SEARCH, Value::Null)).await?;
        self.call("fetch", json!({ "url": "https://docs.solidjs.com/reference/basic-reactivity/create-memo" }), 700, done(FETCH, Value::Null)).await?;
        self.call("skill", json!({ "name": "review" }), 300, done(SKILL, Value::Null)).await?;
        self.call("browser_open", json!({ "url": "http://localhost:5173" }), 600, done("Tab 1: http://localhost:5173 — Vite App", Value::Null)).await?;
        self.call("browser_act", json!({ "tab": 1, "actions": [{ "do": "click", "target": 3 }, { "do": "type", "target": 4, "text": "привет" }, { "do": "key", "keys": "Enter" }] }), 700, done("Done: 3 actions", Value::Null)).await?;
        self.call("wait", json!({ "seconds": 2 }), 2000, done("Waited 2 s", Value::Null)).await?;
        self.call("bash", json!({ "command": "npm run dev", "background": true }), 400, Outcome::Stopped).await?;
        self.step();

        self.say("Опечатку поправил, тесты проходят. Дальше субагент и вопросы.", false).await?;
        self.call("agent", json!({ "subagent_type": "explore", "description": "Ищу похожие опечатки" }), 1500, done("No other typos found.", json!({ "sessionId": "ses_test" }))).await?;
        self.step();

        self.call("ask", json!({ "questions": [
            { "question": "Переименовать файл hello.ts?", "header": "Файл", "options": [{ "label": "Да" }, { "label": "Нет" }] },
            { "question": "Какие проверки запускать?", "header": "Проверки", "options": [{ "label": "Тесты" }, { "label": "Линтер" }], "multiple": true },
        ] }), 300, done("Answers received", json!({ "answers": [["Нет"], ["Тесты", "Линтер"]] }))).await?;
        self.step();

        self.retry(1).await?;
        self.retry(2).await?;
        self.say("Связь восстановилась. Правка сразу в двух файлах:", false).await?;
        self.call("edit", json!({ "path": "src/app.ts" }), 700, done("Edited 2 files", files(&[EDIT_FILE, DELETED_FILE]))).await?;
        self.step();

        let code: Vec<String> = (1..=90).map(|n| format!("    println!(\"строка {n}\");")).collect();
        self.say(&format!("{FINAL}\n\n```rust\nfn main() {{\n{}\n}}\n```", code.join("\n")), false).await
    }
}

fn done(output: impl Into<String>, metadata: Value) -> Outcome {
    Outcome::Done(output.into(), metadata)
}

/// A changed file as edit and write tools describe it.
struct Change(&'static str, &'static str, &'static str, u32, u32);

const EDIT_FILE: Change = Change("src/app.ts", "update", "@@ -1,8 +1,8 @@\n import { greet } from \"./greet\";\n \n-const mesage = \"Hello\";\n+const message = \"Hello\";\n \n export function main() {\n-  console.log(greet(mesage));\n+  console.log(greet(message));\n   return 0;\n }\n@@ -20,3 +20,4 @@\n export const version = \"1.0.0\";\n+export const name = \"test\";\n main();", 3, 2);
const NEW_FILE: Change = Change("src/hello.ts", "add", "@@ -0,0 +1,3 @@\n+export function hello(name: string) {\n+  return `Привет, ${name}!`;\n+}", 3, 0);
const DELETED_FILE: Change = Change("src/old.ts", "delete", "@@ -1,2 +0,0 @@\n-// старый файл\n-export {};", 0, 2);

fn files(changes: &[Change]) -> Value {
    let list: Vec<Value> = changes
        .iter()
        .map(|Change(path, kind, patch, additions, deletions)| {
            json!({ "filePath": format!("C:/project/{path}"), "relativePath": path, "type": kind, "patch": patch, "additions": additions, "deletions": deletions })
        })
        .collect();
    json!({ "files": list })
}

const THOUGHT: &str = "Пользователь хочет увидеть все части чата. Покажу **рассуждения**, текст с разметкой, тулы по одному и группой, ошибки, повторы и правки.";

const READ: &str = "1\timport { greet } from \"./greet\";\n2\t\n3\tconst mesage = \"Hello\";\n4\t\n5\texport function main() {\n6\t  console.log(greet(mesage));\n7\t  return 0;\n8\t}";

const MARKDOWN: &str = "## Заголовок второго уровня\n\nОбычный абзац с **жирным**, *курсивом*, `кодом в строке` и [ссылкой](https://example.com). Длинная строка, чтобы проверить перенос: съешь же ещё этих мягких французских булок, да выпей чаю, съешь же ещё этих мягких французских булок.\n\n### Списки\n\n- первый пункт\n- второй пункт с `кодом`\n  - вложенный пункт\n- третий\n\n1. раз\n2. два\n3. три\n\n> Цитата: короткая мысль, которую стоит выделить.\n\n```ts\nexport function sum(a: number, b: number) {\n  // складывает два числа\n  return a + b;\n}\n```\n\n| Файл | Строк | Статус |\n|---|---:|---|\n| app.ts | 24 | изменён |\n| hello.ts | 3 | новый |\n| old.ts | 2 | удалён |\n\n---\n\nИ ещё абзац после разделителя.";

const GLOB: &str = "src/app.ts\nsrc/greet.ts\nsrc/old.ts";
const GREP: &str = "src/app.ts:3: const mesage = \"Hello\";\nsrc/app.ts:6:   console.log(greet(mesage));";
const LIST: &str = "src/\n  app.ts\n  greet.ts\n  old.ts";
const TESTS: &str = "\u{1b}[32m✓\u{1b}[0m src/app.test.ts (3 tests) 12ms\n\u{1b}[32m✓\u{1b}[0m src/greet.test.ts (2 tests) 4ms\n\n Test Files  2 passed (2)\n      Tests  5 passed (5)\n   Duration  412ms";
const PS: &str = "Name     Length\n----     ------\napp.ts      412\ngreet.ts    118\nold.ts       31";
const SEARCH: &str = "1. createMemo — SolidJS Docs\nhttps://docs.solidjs.com/reference/basic-reactivity/create-memo\nMemos let you efficiently use a derived value in many reactive computations. The equals option decides when dependents update.\n\n2. Fine-grained reactivity\nhttps://docs.solidjs.com/advanced-concepts/fine-grained-reactivity\nHow signals, memos and effects track their dependencies.";
const FETCH: &str = "# createMemo\n\nfunction createMemo<T>(fn: (v: T) => T, value?: T, options?: { equals?: false | ((prev: T, next: T) => boolean) }): () => T;";
const SKILL: &str = "<skill-content name=\"review\" dir=\"C:/Users/me/.claude/skills/review\">\n---\nname: review\n---\n\n# Review\n\nCheck the diff for bugs first, then style.\n</skill-content>";

const FINAL: &str = "Готово. Что сделал:\n\n1. Нашёл опечатку `mesage` и поправил её в `src/app.ts`.\n2. Добавил `src/hello.ts`, удалил `src/old.ts`.\n3. Запустил тесты: все **5** прошли.\n\nДлинный блок кода, чтобы проверить прокрутку и деление на куски:";
