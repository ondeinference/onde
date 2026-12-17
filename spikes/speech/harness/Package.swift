// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "SpeechBench",
    platforms: [.macOS(.v26), .iOS(.v26)],
    products: [
        .library(name: "SpeechBench", targets: ["SpeechBench"]),
        .executable(name: "speech-bench", targets: ["speech-bench"]),
    ],
    dependencies: [
        .package(url: "https://github.com/FluidInference/FluidAudio.git", exact: "0.18.7"),
        .package(url: "https://github.com/argmaxinc/argmax-oss-swift.git", exact: "1.1.1"),
    ],
    targets: [
        .target(
            name: "SpeechBench",
            dependencies: [
                .product(name: "FluidAudio", package: "FluidAudio"),
                .product(name: "WhisperKit", package: "argmax-oss-swift"),
            ]
        ),
        .executableTarget(name: "speech-bench", dependencies: ["SpeechBench"]),
        .testTarget(name: "SpeechBenchTests", dependencies: ["SpeechBench"]),
    ]
)
