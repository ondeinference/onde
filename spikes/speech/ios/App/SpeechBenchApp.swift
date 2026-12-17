import AVFoundation
import SpeechBench
import SwiftUI

/// Minimal device harness. Documents/ is visible in Files (UIFileSharingEnabled):
/// drop `manifest.json` and the wavs there, tap Run, then AirDrop `results-<backend>.jsonl` back.
@main
struct SpeechBenchApp: App {
    var body: some Scene { WindowGroup { ContentView() } }
}

@MainActor
final class Runner: ObservableObject {
    @Published var log = ""
    @Published var running = false
    private var holdAudioSession = false

    let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]

    func append(_ s: String) { log += s + "\n"; print(s) }

    /// `background`: keep an audio session alive and wait 10 s so the user can leave the app
    /// while load and transcription run. Findings go to the `bg` field of each row.
    func run(backend name: String, background: Bool) async {
        running = true
        defer { running = false }
        do {
            if background { try startAudioSession() }
            let manifestURL = docs.appendingPathComponent("manifest.json")
            let manifest = try Manifest.load(manifestURL)
            let backend = try makeBackend(name, modelDir: docs.appendingPathComponent("models"))
            let cleaner = RuleCleanup()
            let before = Metrics.footprintBytes()
            let l0 = Metrics.now()
            try await backend.load()
            let load = Metrics.now() - l0
            append("loaded \(name) in \(String(format: "%.1f", load)) s")
            if background { append("background now: you have 10 s"); try await Task.sleep(for: .seconds(10)) }

            var rows: [String] = []
            for clip in manifest.clips where await backend.supports(lang: clip.lang) {
                let url = URL(fileURLWithPath: clip.path, relativeTo: docs)
                let t0 = Metrics.now()
                let t = try await backend.transcribe(url: url, lang: clip.lang)
                let c0 = Metrics.now()
                let clean = cleaner.clean(t.text, lang: clip.lang)
                let row: [String: Any] = [
                    "backend": name, "id": clip.id, "lang": clip.lang, "raw": t.text, "clean": clean,
                    "model_s": t.modelSeconds, "vad_s": t.vadSeconds, "clean_s": Metrics.now() - c0,
                    "stop_to_text_s": Metrics.now() - t0, "load_s": load,
                    "footprint_before_mb": Double(before) / 1_048_576,
                    "footprint_loaded_mb": Double(Metrics.footprintBytes()) / 1_048_576,
                    "peak_mb": Double(Metrics.peakFootprintBytes()) / 1_048_576,
                    "duration_s": clip.durationS ?? 0, "bg": background,
                    "device": UIDevice.current.model, "os": UIDevice.current.systemVersion,
                ]
                rows.append(String(decoding: try JSONSerialization.data(withJSONObject: row, options: [.sortedKeys]), as: UTF8.self))
                append("\(clip.id): \(clean)")
            }
            try rows.joined(separator: "\n").appending("\n")
                .write(to: docs.appendingPathComponent("results-\(name)\(background ? "-bg" : "").jsonl"), atomically: true, encoding: .utf8)
            append("done, \(rows.count) rows")
        } catch {
            append("error: \(error)")
        }
    }

    private func startAudioSession() throws {
        let s = AVAudioSession.sharedInstance()
        try s.setCategory(.playAndRecord, mode: .default, options: [.mixWithOthers])
        try s.setActive(true)
    }
}

struct ContentView: View {
    @StateObject private var runner = Runner()
    @State private var backend = "parakeet"
    @State private var background = false
    @State private var didAutorun = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Picker("Backend", selection: $backend) {
                ForEach(["parakeet", "kbwhisper-base", "kbwhisper-small", "apple"], id: \.self) { Text($0) }
            }.pickerStyle(.segmented)
            Toggle("Background test (leave app after load)", isOn: $background)
            Button(runner.running ? "Running…" : "Run manifest") {
                Task { await runner.run(backend: backend, background: background) }
            }.disabled(runner.running).buttonStyle(.borderedProminent)
                .task {
                    // Device runs from the command line: launch with `--autorun <backend>`.
                    let a = CommandLine.arguments
                    if !didAutorun, let i = a.firstIndex(of: "--autorun"), i + 1 < a.count {
                        didAutorun = true
                        backend = a[i + 1]
                        await runner.run(backend: backend, background: false)
                    }
                }
            ScrollView { Text(runner.log).font(.system(.caption, design: .monospaced)).frame(maxWidth: .infinity, alignment: .leading) }
        }.padding()
    }
}
