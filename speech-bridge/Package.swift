// swift-tools-version: 6.1
// Built by ../build.rs when the `speech` feature is on. Not meant to be used on its own.
import PackageDescription

let package = Package(
    name: "SpeechBridge",
    platforms: [.macOS(.v14)],
    products: [.library(name: "SpeechBridge", type: .static, targets: ["SpeechBridge"])],
    dependencies: [
        // `traits: []` leaves out FluidAudio's text normaliser. It is a prebuilt Rust library
        // with its own copy of std, which collides with ours at link time.
        .package(url: "https://github.com/FluidInference/FluidAudio.git", exact: "0.18.7", traits: []),
    ],
    targets: [
        .target(name: "SpeechBridge", dependencies: [.product(name: "FluidAudio", package: "FluidAudio")]),
    ]
)
