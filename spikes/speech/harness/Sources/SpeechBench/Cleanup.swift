import Foundation

/// Rules-only cleanup: fillers, spacing, sentence capitalisation, custom words.
/// No model, so it is safe in the background on iOS.
public struct RuleCleanup: Sendable {
    public var customWords: [String: String]

    public init(customWords: [String: String] = [:]) {
        self.customWords = customWords
    }

    static let fillers: [String: [String]] = [
        "en": ["um", "uh", "uhm", "erm", "you know", "i mean"],
        "sv": ["eh", "öh", "ehm", "liksom", "typ", "alltså"],
    ]

    public func clean(_ raw: String, lang: String) -> String {
        var text = raw
        for filler in Self.fillers[lang] ?? [] {
            let pattern = "(?<![\\p{L}\\p{N}])" + NSRegularExpression.escapedPattern(for: filler) + "(?![\\p{L}\\p{N}])[,]?"
            text = text.replacingOccurrences(of: pattern, with: "", options: [.regularExpression, .caseInsensitive])
        }
        for (from, to) in customWords {
            let pattern = "(?<![\\p{L}\\p{N}])" + NSRegularExpression.escapedPattern(for: from) + "(?![\\p{L}\\p{N}])"
            text = text.replacingOccurrences(of: pattern, with: to, options: [.regularExpression, .caseInsensitive])
        }
        text = text.replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
        text = text.replacingOccurrences(of: "\\s+([,.!?;:])", with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: "^[,;:\\s]+", with: "", options: .regularExpression)
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return capitaliseSentences(text)
    }

    private func capitaliseSentences(_ s: String) -> String {
        var out = ""
        var capitalise = true
        for ch in s {
            if capitalise, ch.isLetter {
                out.append(contentsOf: ch.uppercased())
                capitalise = false
            } else {
                out.append(ch)
                if ".!?".contains(ch) { capitalise = true }
            }
        }
        return out
    }
}
