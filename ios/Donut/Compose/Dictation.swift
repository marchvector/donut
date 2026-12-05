import AVFoundation
import Observation
import Speech

/// Live speech-to-text into the compose box, on the device only: audio of prompts to agents
/// never leaves the phone. Where the device has no on-device recognition for the current
/// language, dictation is off and says why (no fallback to Apple's servers).
@MainActor @Observable
final class Dictation {
    enum State: Equatable { case idle, listening, denied(String), failed(String) }
    private(set) var state: State = .idle
    /// Text recognized in the current utterance (replaced as recognition refines it).
    private(set) var partial = ""
    /// Shown (and the mic disabled) when this device can't recognise speech on the device.
    static let unavailableMessage = "Dictation needs on-device speech recognition for this language, and this device doesn't have it."

    private let engine = AVAudioEngine()
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private let recognizer = SFSpeechRecognizer()
    /// Called with the final text of each utterance.
    var onFinal: ((String) -> Void)?

    var isListening: Bool { state == .listening }

    /// On-device recognition exists for the current language (the mic is disabled otherwise).
    var available: Bool { recognizer?.supportsOnDeviceRecognition == true }

    func toggle() async { if isListening { stop() } else { await start() } }

    func start() async {
        guard await authorized() else { return }
        guard let recognizer, recognizer.supportsOnDeviceRecognition else {
            state = .failed(Self.unavailableMessage)
            return
        }
        guard recognizer.isAvailable else {
            state = .failed("Speech recognition isn't available right now.")
            return
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.record, mode: .measurement, options: .duckOthers)
            try session.setActive(true, options: .notifyOthersOnDeactivation)

            let req = SFSpeechAudioBufferRecognitionRequest()
            req.shouldReportPartialResults = true
            req.addsPunctuation = true
            req.requiresOnDeviceRecognition = true
            request = req

            let input = engine.inputNode
            let format = input.outputFormat(forBus: 0)
            input.removeTap(onBus: 0)
            input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak req] buf, _ in req?.append(buf) }
            engine.prepare()
            try engine.start()
            partial = ""
            state = .listening

            task = recognizer.recognitionTask(with: req) { [weak self] result, error in
                let text = result?.bestTranscription.formattedString
                let done = result?.isFinal == true || error != nil
                Task { @MainActor in
                    guard let self else { return }
                    if let text { self.partial = text }
                    if done { self.finish() }
                }
            }
        } catch {
            state = .failed(error.localizedDescription)
            teardown()
        }
    }

    func stop() {
        request?.endAudio()
        engine.stop()
        engine.inputNode.removeTap(onBus: 0)
    }

    private func finish() {
        let text = partial.trimmingCharacters(in: .whitespacesAndNewlines)
        teardown()
        partial = ""
        if state == .listening { state = .idle }
        if !text.isEmpty { onFinal?(text) }
    }

    private func teardown() {
        if engine.isRunning { engine.stop() }
        engine.inputNode.removeTap(onBus: 0)
        task?.cancel()
        task = nil; request = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func authorized() async -> Bool {
        let speech = await withCheckedContinuation { c in SFSpeechRecognizer.requestAuthorization { c.resume(returning: $0) } }
        guard speech == .authorized else {
            state = .denied("Allow Speech Recognition for donut in Settings.")
            return false
        }
        let mic = await AVAudioApplication.requestRecordPermission()
        guard mic else {
            state = .denied("Allow the microphone for donut in Settings.")
            return false
        }
        return true
    }
}
