import Foundation
import Testing
@testable import SpeechBench

@Suite struct CleanupTests {
    let cleaner = RuleCleanup(customWords: ["onde": "Onde", "sigit": "siGit"])

    @Test func removesEnglishFillers() {
        #expect(cleaner.clean("um so i went to the uh store", lang: "en") == "So i went to the store")
    }

    @Test func removesSwedishFillersAndCapitalises() {
        #expect(cleaner.clean("eh jag tänkte typ gå hem. alltså nu", lang: "sv") == "Jag tänkte gå hem. Nu")
    }

    @Test func doesNotTouchWordsContainingAFiller() {
        #expect(cleaner.clean("the umbrella is up", lang: "en") == "The umbrella is up")
    }

    @Test func appliesCustomWords() {
        #expect(cleaner.clean("open onde and sigit", lang: "en") == "Open Onde and siGit")
    }

    @Test func fixesSpaceBeforePunctuation() {
        #expect(cleaner.clean("hello , world .", lang: "en") == "Hello, world.")
    }
}

@Suite struct ManifestTests {
    @Test func decodesExample() throws {
        let json = #"{"clips":[{"id":"sv-001","lang":"sv","path":"sv/001.wav","reference":"hej","duration_s":3.2}]}"#
        let m = try JSONDecoder().decode(Manifest.self, from: Data(json.utf8))
        #expect(m.clips.first?.durationS == 3.2)
        #expect(m.clips.first?.lang == "sv")
    }
}
