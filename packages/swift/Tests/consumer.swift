import Polymark

_ = try Polymark.version
let converted = try Polymark.cast("**a**", from: .markdown, to: .html)
precondition(converted.result == "<p><strong>a</strong></p>")
let cleaned = try Polymark.clean("<p>a<br>b</p><p>c</p>")
precondition(cleaned.plain == "a\nb\n\nc" && cleaned.warnings.isEmpty)
