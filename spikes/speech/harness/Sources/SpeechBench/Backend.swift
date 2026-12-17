import Foundation

/// One clip from the manifest. See ../../clips/manifest.schema.json.
public struct Clip: Codable, Sendable {
    public let id: String
    public let lang: String        // "sv" or "en"
    public let path: String        // relative to the manifest file
    public let reference: String
    public let durationS: Double?
    public let speaker: String?
    public let device: String?
    public let notes: String?

    enum CodingKeys: String, CodingKey {
        case id, lang, path, reference, speaker, device, notes
        case durationS = "duration_s"
    }
}

public struct Manifest: Codable, Sendable {
    public let clips: [Clip]

    public static func load(_ url: URL) throws -> Manifest {
        try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: url))
    }
}

public struct Transcription: Sendable {
    public let text: String
    /// Seconds spent in the model, excluding VAD.
    public let modelSeconds: Double
    /// Seconds spent trimming silence, 0 when the backend does not use VAD.
    public let vadSeconds: Double
}

public protocol SpeechBackend: Sendable {
    var name: String { get }
    /// Languages this backend can be asked for. Backends skip clips they do not support.
    func supports(lang: String) async -> Bool
    func load() async throws
    func transcribe(url: URL, lang: String) async throws -> Transcription
}

public enum BackendError: Error, CustomStringConvertible {
    case unknown(String)
    case missingModel(String)
    case unsupported(String)

    public var description: String {
        switch self {
        case .unknown(let n): "unknown backend \(n)"
        case .missingModel(let m): "model not found: \(m)"
        case .unsupported(let m): m
        }
    }
}

public func makeBackend(_ name: String, modelDir: URL?) throws -> any SpeechBackend {
    switch name {
    case "parakeet": return ParakeetBackend()
    case "kbwhisper-base": return try WhisperKitBackend(label: name, modelDir: modelDir)
    case "kbwhisper-small": return try WhisperKitBackend(label: name, modelDir: modelDir)
    case "apple": return AppleSpeechBackend()
    default: throw BackendError.unknown(name)
    }
}
