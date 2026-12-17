import FluidAudio
import Foundation

// The C ABI that src/speech.rs declares. Every call blocks its thread, so Rust calls them
// from a blocking pool. Returned strings are malloc'd and freed by onde_speech_string_free.

private final class Engine: Sendable {
    let manager: AsrManager
    init(manager: AsrManager) { self.manager = manager }
}

private final class Outcome<Value>: @unchecked Sendable {
    var result: Result<Value, Error>?
}

private func wait<Value>(_ operation: @escaping @Sendable () async throws -> Value) -> Result<Value, Error> {
    let outcome = Outcome<Value>()
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        do { outcome.result = .success(try await operation()) }
        catch { outcome.result = .failure(error) }
        done.signal()
    }
    done.wait()
    return outcome.result!
}

@_cdecl("onde_speech_load")
public func ondeSpeechLoad(_ errorOut: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> UnsafeMutableRawPointer? {
    let loaded = wait {
        let models = try await AsrModels.downloadAndLoad(version: .v3)
        let manager = AsrManager(config: .default)
        try await manager.loadModels(models)
        return Engine(manager: manager)
    }
    switch loaded {
    case .success(let engine):
        return Unmanaged.passRetained(engine).toOpaque()
    case .failure(let error):
        errorOut.pointee = strdup("\(error)")
        return nil
    }
}

@_cdecl("onde_speech_transcribe")
public func ondeSpeechTranscribe(
    _ handle: UnsafeMutableRawPointer,
    _ samples: UnsafePointer<Float>,
    _ count: Int,
    _ errorOut: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> UnsafeMutablePointer<CChar>? {
    let engine = Unmanaged<Engine>.fromOpaque(handle).takeUnretainedValue()
    let audio = Array(UnsafeBufferPointer(start: samples, count: count))
    let transcribed = wait {
        var state = TdtDecoderState.make(decoderLayers: await engine.manager.decoderLayerCount)
        return try await engine.manager.transcribe(audio, decoderState: &state).text
    }
    switch transcribed {
    case .success(let text):
        return strdup(text)
    case .failure(let error):
        errorOut.pointee = strdup("\(error)")
        return nil
    }
}

@_cdecl("onde_speech_unload")
public func ondeSpeechUnload(_ handle: UnsafeMutableRawPointer) {
    Unmanaged<Engine>.fromOpaque(handle).release()
}

@_cdecl("onde_speech_string_free")
public func ondeSpeechStringFree(_ string: UnsafeMutablePointer<CChar>) {
    free(string)
}
