// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "AtticBar",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "AtticBar", path: "Sources/AtticBar")
    ]
)
