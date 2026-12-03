import AVFoundation
import Observation

/// On-device text-to-speech for voice mode (AVSpeechSynthesizer never leaves the phone). Lines
/// queue up; `hold` pauses the queue while the microphone is listening so donut never hears
/// itself.
@MainActor @Observable
final class Speaker: NSObject {
    private(set) var isSpeaking = false
    private var queue: [String] = []
    /// The utterance being spoken. Delegate callbacks for any other (one `stop()` cancelled, whose
    /// callback lands after a newer line started) are ignored.
    private var current: AVSpeechUtterance?
    private let synth = AVSpeechSynthesizer()
    /// Words per minute feel: AVSpeechUtterance's default rate, nudged by the user.
    var rate: Float = AVSpeechUtteranceDefaultSpeechRate
    /// While true, queued lines wait (dictation owns the audio session).
    var hold = false { didSet { if !hold { next() } } }

    var isBusy: Bool { isSpeaking || !queue.isEmpty }

    override init() {
        super.init()
        synth.delegate = self
    }

    func say(_ text: String) {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        queue.append(t)
        if queue.count > 8 { queue.removeFirst(queue.count - 8) }
        next()
    }

    /// Stop now and drop anything queued.
    func stop() {
        queue.removeAll()
        current = nil
        isSpeaking = false
        synth.stopSpeaking(at: .immediate)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func next() {
        guard !hold, current == nil, !queue.isEmpty else { return }
        let line = queue.removeFirst()
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .spokenAudio, options: [.duckOthers])
        try? session.setActive(true)
        let u = AVSpeechUtterance(string: line)
        u.rate = rate
        u.voice = AVSpeechSynthesisVoice(language: Locale.preferredLanguages.first)
        isSpeaking = true
        current = u
        synth.speak(u)
    }

    fileprivate func finished(_ id: ObjectIdentifier) {
        guard let c = current, ObjectIdentifier(c) == id else { return }
        current = nil
        if queue.isEmpty || hold {
            isSpeaking = false
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
        next()
    }
}

extension Speaker: AVSpeechSynthesizerDelegate {
    nonisolated func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) {
        let id = ObjectIdentifier(u)
        Task { @MainActor in self.finished(id) }
    }

    nonisolated func speechSynthesizer(_ s: AVSpeechSynthesizer, didCancel u: AVSpeechUtterance) {
        let id = ObjectIdentifier(u)
        Task { @MainActor in self.finished(id) }
    }
}
