# Architecture

Polymark converts text for the editor on simonenko.su. The Rust crate implements a closed document model, HTML cleanup, conversion and loss reporting. It performs no I/O. Both the Wasm package and the Swift package call the same C ABI. Expected behaviour across all three clients lives in `testdata/cases.json`.

## Conversion

`cast(text, from, to)` accepts plain text, Markdown, HTML or a rich editor fragment. The output can also be Telegram MarkdownV2. The report contains `result` and `warnings`. Rich output includes its `plain` representation. `clean(html)` produces sanitized HTML, plain text and counts of losses from the original paste in one parse. An empty input yields empty strings and empty warnings. Removing a supported form of decoration counts as a loss whenever the destination cannot represent it.

Markdown uses CommonMark with GFM extensions. HTML uses html5ever fragment parsing. Normalization merges neighbouring runs, collapses nested instances of a mark and moves edge whitespace outside marks. The Markdown writer parses its own output back and compares documents. It retries with stricter escaping, then with the marks removed and an `unmarked` warning. A remaining mismatch returns `representation`.

## Limits

| Input or operation | Inclusive limit | Failure |
|---|---|---|
| Plain, Markdown and ordinary HTML source | 30,000 UTF-16 units | `too_large` |
| Rich editor text | 30,000 UTF-16 units of decoded text nodes before normalization | `too_large` |
| Raw rich input and clipboard HTML for cleanup | 2,000,000 UTF-16 units | `too_large` |
| Literal `<` characters | 2,000 in ordinary HTML, 50,000 in raw HTML | `htmlLimit` |
| HTML parsing | 5,000 DOM nodes in ordinary HTML, 100,000 in raw HTML, depth 64, 50,000,000 units of tree work, 1,000,000,000 attribute pairs | `too_complex` |
| Conversion document | 5,000 nodes, depth 16 | `too_complex` |
| Table | 100 rows, 20 columns | `table` |
| Conversion output | 150,000 UTF-16 units | `output` |

The DOM limit counts the fragment root and leaves out the document and the detached context element. Tree work counts calls from the parser, the nodes they visit and attribute copies with the bytes of their names and values. The parser also clones and sorts the attributes of every open formatting element to compare them with a new one, up to 64 at a time, so each formatting element is charged for the widest one seen. A mismatched end tag copies those attributes without creating an element, so every chunk with a tag is charged for the widest one too. html5ever compares each attribute with the earlier names of its tag and makes no calls to the tree until the tag ends. The source is fed in chunks of at most 512 bytes. A chunk with a possible tag ends at its first `>`. While chunks produce no calls, every `<` is followed as a possible tag through the attribute states of the HTML tokenizer, quotes included, and the longest attribute list is charged. A call to the tree drops the older possibilities, so script, style and ordinary text cost nothing. A mark or link around several blocks is copied into each of them, and Markdown output splits it around multi-line code. Every copy costs 500 units plus the bytes of its address and title, up to 50,000,000 units for each of the two steps. Markdown above the output limit is refused before it is read back.

The rich counter follows the editor's `textContent.length`. Tags and element boundaries add zero, a literal LF counts once and an emoji outside the BMP counts twice. The plain representation still includes line and paragraph breaks. Telegram output above 4,096 visible UTF-16 units succeeds with the `long` warning. The caller sees `unicode` for prohibited input characters and `unsupported` for a construct the engine cannot process.

## ABI and packages

The C library exports `polymark_cast`, `polymark_clean` and `polymark_version`. Text crosses the ABI as UTF-8. The caller owns the outer report storage. It releases the report payload with `polymark_report_free` and any allocation from `polymark_alloc` with `polymark_dealloc`. Swift uses stack storage for the outer report. On wasm32 the report occupies 12 bytes with fields at offsets 0, 4 and 8. The generated C header is checked against the Rust declarations.

The npm package exposes an autonomous ES module and a separate Wasm binary. Its named async `load(compiledModule)` instantiates locally and verifies the embedded version. The instance exposes synchronous `cast` and `clean` and a string `version`. Domain errors throw an `Error` with a stable string `code`. A Wasm trap gives `internal`; the failing input is dropped and the next operation uses a fresh instance from the cached module. A mixed JS/Wasm pair gives `version`. The site's worker separately checks the expected version of the whole package before accepting work.

The Swift package wraps a universal static library with headers under `Headers/PolymarkFFI/`. The directory named after the module keeps its `module.modulemap` apart from other XCFrameworks in the same application. Swift checks the linked FFI version even when SwiftPM selects a locally built XCFramework. Its operations return typed reports or throw `PolymarkError`.

## Distribution

`cargo xtask dist` packages the optimized Wasm and the macOS 27.0 XCFramework. It tests the consumer archives and records their sizes and hashes. Archive entries carry 1 January 2000 UTC because ZIP stores local time and starts in 1980. The Swift consumer directory is named `polymark.rs` because SwiftPM takes the identity of a path dependency from its directory. Xcode 27.2 and Rust 1.100.1 build the Apple binary. The Swift checksum is calculated from the candidate ZIP before merge. CI checks the pin and stores a release set for each successful main commit. A version tag promotes that commit's verified artifacts. The npm tarball is shared by GitHub Packages and the owner's manual npmjs publication. The owner publishes the tagged core crate to crates.io.
