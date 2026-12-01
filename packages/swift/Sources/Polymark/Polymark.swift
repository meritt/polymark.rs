import Foundation
import PolymarkFFI

public enum Polymark {
    private static let expectedVersion = "0.2.0"
    private static let binaryVersion = polymark_version().map { String(cString: $0) }

    public static var version: String {
        get throws(PolymarkError) { try checkedVersion(binaryVersion) }
    }

    static func checkedVersion(_ actual: String?) throws(PolymarkError) -> String {
        guard let actual, actual == expectedVersion else { throw .version }
        return actual
    }

    public static func cast(_ text: String, from: Input, to: Output) throws(PolymarkError) -> Converted {
        try report(text) { input, count, out in
            polymark_cast(input, count, from.rawValue, to.rawValue, out)
        }
    }

    public static func clean(_ html: String) throws(PolymarkError) -> Cleaned {
        try report(html, polymark_clean)
    }

    private static func report<T: Decodable>(
        _ text: String,
        _ call: (UnsafePointer<UInt8>?, Int, UnsafeMutablePointer<polymark_report>) -> Void
    ) throws(PolymarkError) -> T {
        _ = try version
        var input = text
        var out = polymark_report()
        input.withUTF8 { bytes in call(bytes.baseAddress, bytes.count, &out) }
        defer { polymark_report_free(&out) }
        switch out.status {
        case UInt32(POLYMARK_OK):
            guard let data = out.data, out.len > 0 else { throw .internal }
            let json = Data(bytes: data, count: out.len)
            guard let report = try? JSONDecoder().decode(Report<T>.self, from: json) else { throw .internal }
            switch report {
            case .success(let value): return value
            case .failure(let error): throw error
            }
        case UInt32(POLYMARK_INVALID_UTF8): throw .unicode
        case UInt32(POLYMARK_INVALID_ARGUMENT): throw .invalidArgument
        default: throw .internal
        }
    }
}

public enum Input: UInt32, CaseIterable, Sendable {
    case plain, markdown, html, rich
}

public enum Output: UInt32, CaseIterable, Sendable {
    case plain, markdown, html, rich, telegram
}

public struct Converted: Decodable, Equatable, Sendable {
    public let result: String
    public let plain: String?
    public let warnings: [String: Int]
}

public struct Cleaned: Decodable, Equatable, Sendable {
    public let result: String
    public let plain: String
    public let warnings: [String: Int]
}

public enum PolymarkError: String, Error, Decodable, Sendable {
    case tooLarge = "too_large"
    case tooComplex = "too_complex"
    case htmlLimit, table, output, unicode, format
    case invalidArgument = "invalid_argument"
    case representation, unsupported, version, `internal`

    public var code: String { rawValue }
}

private enum Report<T: Decodable>: Decodable {
    case success(T)
    case failure(PolymarkError)

    private enum CodingKeys: String, CodingKey { case error }

    init(from decoder: any Decoder) throws {
        let keys = try decoder.container(keyedBy: CodingKeys.self)
        if keys.contains(.error) {
            self = .failure(try keys.decode(PolymarkError.self, forKey: .error))
        } else {
            self = .success(try T(from: decoder))
        }
    }
}
