# polymark-core

Convert plain text, Markdown, HTML and rich clipboard fragments through a shared
document model. Output formats also include Telegram `MarkdownV2`. The core runs
without I/O and returns the result and counted losses from each conversion.

```rust
use polymark_core::{cast, clean, Failure, Input, Output, LIMIT};

let rich = cast("**Hello**", Input::Markdown, Output::Rich).unwrap();
assert_eq!(rich.result, "<p><strong>Hello</strong></p>");
assert_eq!(rich.plain.as_deref(), Some("Hello"));

let pasted = clean("<p>Hello<img alt='!' src='badge.png'></p>").unwrap();
assert_eq!(pasted.result, "<p>Hello!</p>");
assert_eq!(pasted.plain.as_deref(), Some("Hello!"));
assert!(pasted.warnings.has("images"));

let oversized = "x".repeat(LIMIT + 1);
assert_eq!(cast(&oversized, Input::Plain, Output::Html), Err(Failure::Length));
```

Input limits use UTF-16 code units. Ordinary input and the decoded text of a
rich editor fragment can contain up to 30,000 units. Clipboard cleaning and
rich input accept up to 2,000,000 units of raw HTML. Structural limits apply
while reading a document. A conversion can produce up to 150,000 units per
representation. Empty input succeeds. Use `Failure::code` for the error code
used by the JavaScript and Swift packages.
