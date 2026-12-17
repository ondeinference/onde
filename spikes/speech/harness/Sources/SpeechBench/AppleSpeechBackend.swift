import AVFoundation
import Foundation
import Speech

/// Apple's SpeechTranscriber (iOS 26+/macOS 26+). Zero download once the locale asset is installed.
public final class AppleSpeechBackend: SpeechBackend, @unchecked Sendable {
    public let name = "apple"
    public init() {}

    public static func locale(for lang: String) -> Locale { Locale(identifier: lang == "sv" ? "sv-SE" : "en-US") }

    /// Locales the system lists, for findings.md.
    public static func supportedLocaleIdentifiers() async -> [String] {
        await SpeechTranscriber.supportedLocales.map(\.identifier).sorted()
    }

    public func supports(lang: String) async -> Bool {
        let want = Self.locale(for: lang).identifier(.bcp47)
        return await SpeechTranscriber.supportedLocales.contains { $0.identifier(.bcp47) == want }
    }

    public func load() async throws {}

    public func transcribe(url: URL, lang: String) async throws -> Transcription {
        let locale = Self.locale(for: lang)
        let transcriber = SpeechTranscriber(locale: locale, preset: .transcription)
        if let req = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await req.downloadAndInstall()
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let file = try AVAudioFile(forReading: url)
        let t0 = Metrics.now()
        async let collected: String = {
            var text = ""
            for try await r in transcriber.results { text += String(r.text.characters) }
            return text
        }()
        if let last = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        let text = try await collected.trimmingCharacters(in: .whitespaces)
        return Transcription(text: text, modelSeconds: Metrics.now() - t0, vadSeconds: 0)
    }
}
