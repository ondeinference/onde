import CoreML
import Foundation
import WhisperKit

/// KB-Whisper (Swedish) converted to Core ML. `modelDir` must hold the converted
/// folder (AudioEncoder.mlmodelc, TextDecoder.mlmodelc, MelSpectrogram.mlmodelc, tokenizer).
public final class WhisperKitBackend: SpeechBackend, @unchecked Sendable {
    public let name: String
    private let modelFolder: URL
    private var kit: WhisperKit?

    public init(label: String, modelDir: URL?) throws {
        name = label
        guard let modelDir else { throw BackendError.missingModel("pass --model-dir for \(label)") }
        let folder = modelDir.appendingPathComponent(label)
        guard FileManager.default.fileExists(atPath: folder.path) else {
            throw BackendError.missingModel(folder.path)
        }
        modelFolder = folder
    }

    public func supports(lang: String) async -> Bool { lang == "sv" }

    public func load() async throws {
        // Neural Engine only for audio and text; never the GPU (background rule).
        let compute = ModelComputeOptions(
            melCompute: .cpuAndNeuralEngine,
            audioEncoderCompute: .cpuAndNeuralEngine,
            textDecoderCompute: .cpuAndNeuralEngine
        )
        kit = try await WhisperKit(WhisperKitConfig(
            modelFolder: modelFolder.path,
            computeOptions: compute,
            verbose: false,
            download: false
        ))
    }

    public func transcribe(url: URL, lang: String) async throws -> Transcription {
        guard let kit else { throw BackendError.unsupported("load() not called") }
        let t0 = Metrics.now()
        let results = try await kit.transcribe(
            audioPath: url.path,
            decodeOptions: DecodingOptions(language: lang, detectLanguage: false)
        )
        let text = results.map(\.text).joined(separator: " ").trimmingCharacters(in: .whitespaces)
        return Transcription(text: text, modelSeconds: Metrics.now() - t0, vadSeconds: 0)
    }
}
