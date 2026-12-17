import FluidAudio
import Foundation

/// Parakeet TDT 0.6B v3 through FluidAudio, with FluidAudio's Silero VAD trimming silence first.
public final class ParakeetBackend: SpeechBackend, @unchecked Sendable {
    public let name = "parakeet"
    private var asr: AsrManager?
    private var vad: VadManager?

    public init() {}

    public func supports(lang: String) async -> Bool { true } // v3 auto-detects 25 languages

    public func load() async throws {
        let models = try await AsrModels.downloadAndLoad(version: .v3)
        let manager = AsrManager(config: .default)
        try await manager.loadModels(models)
        asr = manager
        vad = try await VadManager()
    }

    public func transcribe(url: URL, lang: String) async throws -> Transcription {
        guard let asr, let vad else { throw BackendError.unsupported("load() not called") }
        let samples = try AudioConverter().resampleAudioFile(url)

        let v0 = Metrics.now()
        let segments = try await vad.segmentSpeech(samples, config: .default)
        let vadSeconds = Metrics.now() - v0

        // Keep only speech, with the segment boundaries FluidAudio reports (16 kHz samples).
        var trimmed: [Float] = []
        for s in segments {
            let a = max(0, Int(s.startTime * 16_000))
            let b = min(samples.count, Int(s.endTime * 16_000))
            if a < b { trimmed.append(contentsOf: samples[a..<b]) }
        }
        if trimmed.isEmpty { trimmed = samples }

        let t0 = Metrics.now()
        var state = TdtDecoderState.make(decoderLayers: await asr.decoderLayerCount)
        let result = try await asr.transcribe(trimmed, decoderState: &state)
        return Transcription(text: result.text, modelSeconds: Metrics.now() - t0, vadSeconds: vadSeconds)
    }
}
