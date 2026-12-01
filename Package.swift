// swift-tools-version: 6.4
import Foundation
import PackageDescription

let release: (url: String, checksum: String)? = (url: "https://github.com/meritt/polymark.rs/releases/download/v0.2.0/polymark-v0.2.0-xcframework.zip", checksum: "3542fce93ad6986f109c2f61301d44732950c8d999443c3f768d900d363f60ad")

let local = "packages/swift/PolymarkFFI.xcframework"
let ffi: Target
if FileManager.default.fileExists(atPath: Context.packageDirectory + "/" + local) {
    ffi = .binaryTarget(name: "PolymarkFFI", path: local)
} else if let release {
    ffi = .binaryTarget(name: "PolymarkFFI", url: release.url, checksum: release.checksum)
} else {
    fatalError("no released PolymarkFFI yet: build \(local) with `cargo xtask xcframework`")
}

let package = Package(
    name: "Polymark",
    platforms: [.macOS(.v27)],
    products: [
        .library(name: "Polymark", targets: ["Polymark"]),
    ],
    targets: [
        ffi,
        .target(name: "Polymark", dependencies: ["PolymarkFFI"], path: "packages/swift/Sources/Polymark"),
        .testTarget(name: "PolymarkTests", dependencies: ["Polymark"], path: "packages/swift/Tests/PolymarkTests"),
    ]
)
