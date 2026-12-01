# Polymark

Polymark переводит текст между обычным текстом, Markdown, HTML, форматированным текстом редактора и Telegram MarkdownV2. Полезняшка «Текст» на simonenko.su использует этот движок в Web Worker. Все преобразования выполняются локально.

## JavaScript

Установите точную версию пакета командой `pnpm add --save-exact @meritt/polymark-wasm@0.2.0`. Поставляемые файлы `polymark.js` и `polymark.wasm` можно разместить на своём сайте. Клиент загружает и компилирует бинарник один раз. Для Worker можно передать уже скомпилированный модуль через `postMessage`.

```js
import { load } from '@meritt/polymark-wasm';

const module = await WebAssembly.compileStreaming(fetch('/js/text/polymark.wasm'));
const p = await load(module);

p.cast('**Жирный**', 'markdown', 'html');
// { result: '<p><strong>Жирный</strong></p>', warnings: {} }

p.clean('<p>a<br>b</p><p>c</p>');
// { result: '<p>a<br>b</p>\n<p>c</p>', plain: 'a\nb\n\nc', warnings: {} }
```

`load` сверяет версии JS и Wasm. Строка `p.version` позволяет странице проверить версию комплекта. Методы экземпляра работают синхронно. Для результата `rich` и для любой очистки поле `plain` содержит текстовое представление. Счётчики в `warnings` описывают потери исходного документа и выбранного формата. Пустой ввод допустим.

Имена входных форматов — `plain`, `markdown`, `html`, `rich`. На выходе доступен также `telegram`. При отказе JavaScript бросает `Error` со строковым `code`. Например, неизвестное имя формата даёт `format`, а неверный тип аргумента — `invalid_argument`. После ошибки ввода можно продолжать на том же экземпляре. Условия отказов и лимиты приведены в [описании архитектуры](docs/architecture.md).

## Rust

Добавьте библиотеку командой `cargo add polymark-core@0.2.0`.

```rust
use polymark_core::{Input, Output, cast};

let report = cast("**текст**", Input::Markdown, Output::Html)?;
assert_eq!(report.result, "<p><strong>текст</strong></p>");
```

## Swift

Добавьте пакет `.package(url: "https://github.com/meritt/polymark.rs", exact: "0.2.0")` и продукт `Polymark`. XCFramework поддерживает macOS 27.0 на arm64 и x86_64.

```swift
import Polymark

let report = try Polymark.cast("**текст**", from: .markdown, to: .html)
let paste = try Polymark.clean("<p>a<br>b</p>")
```

## Автор

[Алексей Симоненко](https://simonenko.xyz)

## Лицензия

MIT. Смотрите файл `LICENSE`.
