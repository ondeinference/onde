import Foundation
import SpeechBench

// speech-bench --backend parakeet|kbwhisper-base|kbwhisper-small|apple
//              --manifest clips/manifest.json --out results/m4-2026-12-14-parakeet.jsonl
//              [--model-dir convert/out] [--locales]

func arg(_ name: String) -> String? {
    guard let i = CommandLine.arguments.firstIndex(of: name), i + 1 < CommandLine.arguments.count else { return nil }
    return CommandLine.arguments[i + 1]
}

if CommandLine.arguments.contains("--locales") {
    for id in await AppleSpeechBackend.supportedLocaleIdentifiers() { print(id) }
    exit(0)
}

guard let backendName = arg("--backend"), let manifestPath = arg("--manifest"), let outPath = arg("--out") else {
    FileHandle.standardError.write(Data("usage: speech-bench --backend NAME --manifest FILE --out FILE [--model-dir DIR] | --locales\n".utf8))
    exit(2)
}

let manifestURL = URL(fileURLWithPath: manifestPath)
let manifest = try Manifest.load(manifestURL)
let backend = try makeBackend(backendName, modelDir: arg("--model-dir").map { URL(fileURLWithPath: $0) })
let cleaner = RuleCleanup()

let footprintBefore = Metrics.footprintBytes()
let l0 = Metrics.now()
try await backend.load()
let loadSeconds = Metrics.now() - l0
let footprintLoaded = Metrics.footprintBytes()

FileManager.default.createFile(atPath: outPath, contents: nil)
let out = try FileHandle(forWritingTo: URL(fileURLWithPath: outPath))
let encoder = JSONEncoder()
encoder.outputFormatting = [.sortedKeys]

for clip in manifest.clips {
    guard await backend.supports(lang: clip.lang) else {
        FileHandle.standardError.write(Data("skip \(clip.id): \(backendName) does not support \(clip.lang)\n".utf8))
        continue
    }
    let url = URL(fileURLWithPath: clip.path, relativeTo: manifestURL.deletingLastPathComponent())
    do {
        let wall0 = Metrics.now()
        let t = try await backend.transcribe(url: url, lang: clip.lang)
        let c0 = Metrics.now()
        let cleaned = cleaner.clean(t.text, lang: clip.lang)
        let cleanSeconds = Metrics.now() - c0
        let row: [String: JSONValue] = [
            "backend": .s(backendName), "id": .s(clip.id), "lang": .s(clip.lang),
            "raw": .s(t.text), "clean": .s(cleaned),
            "model_s": .n(t.modelSeconds), "vad_s": .n(t.vadSeconds), "clean_s": .n(cleanSeconds),
            // end of audio -> cleaned text, the number the "within 1 s" target is about
            "stop_to_text_s": .n(Metrics.now() - wall0),
            "load_s": .n(loadSeconds),
            "footprint_before_mb": .n(Double(footprintBefore) / 1_048_576),
            "footprint_loaded_mb": .n(Double(footprintLoaded) / 1_048_576),
            "peak_mb": .n(Double(Metrics.peakFootprintBytes()) / 1_048_576),
            "resident_mb": .n(Double(Metrics.residentBytes()) / 1_048_576),
            "footprint_now_mb": .n(Double(Metrics.footprintBytes()) / 1_048_576),
            "duration_s": .n(clip.durationS ?? 0),
        ]
        out.write(try encoder.encode(row))
        out.write(Data("\n".utf8))
        print("\(clip.id): \(cleaned)")
    } catch {
        FileHandle.standardError.write(Data("fail \(clip.id): \(error)\n".utf8))
    }
}
try out.close()

enum JSONValue: Encodable {
    case s(String), n(Double)
    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self { case .s(let v): try c.encode(v); case .n(let v): try c.encode(v) }
    }
}
