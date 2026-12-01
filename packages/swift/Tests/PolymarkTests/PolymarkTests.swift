import Foundation
import Testing

@testable import Polymark

private struct Want: Decodable {
    let result: String?
    let plain: String?
    let warnings: [String: Int]?
    let error: String?
}

private struct Case: Decodable {
    let name: String
    let from: String?
    let to: String?
    let input: String
    let prefix: String?
    let suffix: String?
    let repeatCount: Int?
    let want: Want
    enum CodingKeys: String, CodingKey {
        case name, from, to, input, prefix, suffix, want
        case repeatCount = "repeat"
    }

    var text: String {
        (prefix ?? "") + String(repeating: input, count: repeatCount ?? 1) + (suffix ?? "")
    }
}

private struct Corpus: Decodable {
    let format: Int
    let cast: [Case]
    let clean: [Case]
}

private let corpusURL: URL = {
    if let path = ProcessInfo.processInfo.environment["POLYMARK_CORPUS"] {
        return URL(fileURLWithPath: path)
    }
    return URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("../../../../testdata/cases.json")
        .standardized
}()

private func loadCorpus() throws -> Corpus {
    let corpus = try JSONDecoder().decode(Corpus.self, from: Data(contentsOf: corpusURL))
    #expect(corpus.format == 2)
    return corpus
}

@Test func castCorpusCases() throws {
    let cases = try loadCorpus().cast
    #expect(!cases.isEmpty)
    for c in cases {
        let from = try #require(Input.allCases.first { String(describing: $0) == c.from }, "\(c.name)")
        let to = try #require(Output.allCases.first { String(describing: $0) == c.to }, "\(c.name)")
        let want = c.want
        do {
            let converted = try Polymark.cast(c.text, from: from, to: to)
            #expect(want.error == nil, "\(c.name)")
            #expect(converted.result == want.result, "\(c.name)")
            #expect(converted.plain == want.plain, "\(c.name)")
            #expect(converted.warnings == want.warnings, "\(c.name)")
        } catch {
            #expect(error.code == want.error, "\(c.name)")
        }
    }
}

@Test func cleanCorpusCases() throws {
    let cases = try loadCorpus().clean
    #expect(!cases.isEmpty)
    for c in cases {
        do {
            let cleaned = try Polymark.clean(c.text)
            #expect(c.want.error == nil, "\(c.name)")
            #expect(cleaned.result == c.want.result, "\(c.name)")
            #expect(cleaned.plain == c.want.plain, "\(c.name)")
            #expect(cleaned.warnings == c.want.warnings, "\(c.name)")
        } catch {
            #expect(error.code == c.want.error, "\(c.name)")
        }
    }
}

@Test func checksTheVersionOfTheLinkedLibrary() {
    #expect(throws: Never.self) { try Polymark.version }
    #expect(throws: PolymarkError.version) { try Polymark.checkedVersion("0.1.0") }
}
