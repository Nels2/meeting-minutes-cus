import AVFoundation
import Speech

enum MeetingSpeech {
    static func transcribe(_ url: URL) async throws -> String {
        let authorization = await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
        }
        guard authorization == .authorized else {
            throw CompanionError.message("Allow Speech Recognition in Settings to transcribe.")
        }
        guard let recognizer = SFSpeechRecognizer(locale: .current),
              recognizer.supportsOnDeviceRecognition else {
            throw CompanionError.message("On-device speech recognition is unavailable for this iPhone language.")
        }

        let file = try AVAudioFile(forReading: url)
        // Recognize the saved recording in short pieces using Apple's on-device recognizer.
        let framesPerChunk = AVAudioFrameCount(file.processingFormat.sampleRate * 30)
        guard file.length > 0,
              let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: framesPerChunk) else {
            throw CompanionError.message("The recording contains no audio.")
        }
        var parts: [String] = []
        while file.framePosition < file.length {
            try Task.checkCancellation()
            try file.read(into: buffer, frameCount: framesPerChunk)
            guard buffer.frameLength > 0 else { break }
            let text = try await recognize(buffer, with: recognizer)
            if !text.isEmpty {
                parts.append(text)
            }
        }
        guard !parts.isEmpty else {
            throw CompanionError.message("No speech was recognized. You can enter a transcript manually.")
        }
        return parts.joined(separator: "\n\n")
    }

    private static func recognize(_ buffer: AVAudioPCMBuffer, with recognizer: SFSpeechRecognizer) async throws -> String {
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = false
        request.addsPunctuation = true

        let results = AsyncThrowingStream<String, Error> { continuation in
            let task = recognizer.recognitionTask(with: request) { result, error in
                if let result, result.isFinal {
                    continuation.yield(result.bestTranscription.formattedString)
                    continuation.finish()
                } else if let error {
                    let speechError = error as NSError
                    if speechError.domain == "kAFAssistantErrorDomain" && speechError.code == 1110 {
                        continuation.finish()
                    } else {
                        continuation.finish(throwing: error)
                    }
                }
            }
            continuation.onTermination = { @Sendable termination in
                if case .cancelled = termination {
                    task.cancel()
                }
            }
            request.append(buffer)
            request.endAudio()
        }

        return try await withThrowingTaskGroup(of: String.self) { group in
            group.addTask {
                for try await result in results { return result }
                return ""
            }
            group.addTask {
                try await Task.sleep(for: .seconds(90))
                throw CompanionError.message("Speech recognition timed out. Try transcribing again.")
            }
            defer { group.cancelAll() }
            return try await group.next() ?? ""
        }
    }
}
