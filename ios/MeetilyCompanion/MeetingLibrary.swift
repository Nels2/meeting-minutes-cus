import AVFoundation
import Foundation
import Observation

@MainActor
@Observable
final class MeetingLibrary {
    private(set) var meetings: [Meeting] = []
    private(set) var recording: UUID?
    private(set) var storageError: String?
    private var directory: URL?
    private var recorder: AVAudioRecorder?

    init() {
        do {
            let support = try FileManager.default.url(
                for: .applicationSupportDirectory, in: .userDomainMask,
                appropriateFor: nil, create: true
            )
            var folder = support.appendingPathComponent("Meetily", isDirectory: true)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try folder.setResourceValues(values)
            let index = folder.appendingPathComponent("meetings.json")
            if FileManager.default.fileExists(atPath: index.path) {
                meetings = try JSONDecoder().decode([Meeting].self, from: Data(contentsOf: index))
            }
            directory = folder
        } catch {
            storageError = "Could not open the meeting library. \(error.localizedDescription)"
        }
    }

    func meeting(_ id: UUID) -> Meeting? {
        meetings.first { $0.id == id }
    }

    func create() throws -> UUID {
        let meeting = Meeting()
        try persist([meeting] + meetings)
        return meeting.id
    }

    func hasAudio(_ id: UUID) -> Bool {
        guard let url = try? audioURL(id) else { return false }
        return FileManager.default.fileExists(atPath: url.path)
    }

    func startRecording(_ id: UUID) async throws {
        guard recording == nil, !hasAudio(id) else { return }
        guard await AVAudioApplication.requestRecordPermission() else {
            throw CompanionError.message("Allow microphone access in Settings to record.")
        }

        let url = try audioURL(id)
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .default)
        try session.setActive(true)
        do {
            let recorder = try AVAudioRecorder(url: url, settings: [
                AVFormatIDKey: kAudioFormatLinearPCM,
                AVSampleRateKey: 16_000.0,
                AVNumberOfChannelsKey: 1,
                AVLinearPCMBitDepthKey: 16
            ])
            guard recorder.record() else {
                throw CompanionError.message("Could not start the microphone recording.")
            }
            self.recorder = recorder
            recording = id
        } catch {
            try? session.setActive(false)
            try? FileManager.default.removeItem(at: url)
            throw error
        }
    }

    func stopRecording() {
        recorder?.stop()
        recorder = nil
        recording = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    func transcribe(_ id: UUID) async throws -> String {
        let transcript = try await MeetingSpeech.transcribe(audioURL(id))
        try update(id) { $0.transcript = transcript }
        return transcript
    }

    func saveDetails(_ id: UUID, title: String, transcript: String) throws {
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, title.unicodeScalars.count <= 200,
              !title.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else {
            throw CompanionError.message("Use a meeting title between 1 and 200 characters.")
        }
        guard let current = meeting(id), current.title != title || current.transcript != transcript else {
            return
        }
        try update(id) {
            $0.title = title
            $0.transcript = transcript
        }
    }

    func generate(_ id: UUID, with provider: SummaryProvider) async throws {
        guard let meeting = meeting(id), !meeting.transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw CompanionError.message("Add or transcribe meeting text before generating a summary.")
        }
        let summary = try await provider.summarize(meeting.transcript)
        try update(id) { $0.summary = summary }
    }

    func transferFile(_ id: UUID) throws -> URL {
        guard let meeting = meeting(id), let summary = meeting.summary else {
            throw CompanionError.message("Generate a summary before sharing.")
        }
        let transfer = SummaryTransfer(
            meetingId: id, title: meeting.title, meetingDate: meeting.meetingDate,
            updatedAt: meeting.updatedAt, summary: summary
        )
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .custom { date, encoder in
            let formatter = ISO8601DateFormatter()
            formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            var container = encoder.singleValueContainer()
            try container.encode(formatter.string(from: date))
        }
        let data = try encoder.encode(transfer)
        guard data.count <= 256 * 1024 else {
            throw CompanionError.message("The summary exceeds the 256 KiB transfer limit.")
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("Meetily-\(id).meetily")
        try data.write(to: url, options: [.atomic, .completeFileProtection])
        return url
    }

    private func audioURL(_ id: UUID) throws -> URL {
        guard let directory else { throw CompanionError.message("The meeting library is unavailable.") }
        return directory.appendingPathComponent("\(id).caf")
    }

    private func update(_ id: UUID, _ change: (inout Meeting) -> Void) throws {
        var records = meetings
        guard let index = records.firstIndex(where: { $0.id == id }) else {
            throw CompanionError.message("This meeting could not be found.")
        }
        change(&records[index])
        let previous = records[index].updatedAt
        records[index].updatedAt = max(Date(), previous.addingTimeInterval(0.002))
        try persist(records)
    }

    private func persist(_ updated: [Meeting]) throws {
        guard let directory else { throw CompanionError.message("The meeting library is unavailable.") }
        let data = try JSONEncoder().encode(updated)
        try data.write(to: directory.appendingPathComponent("meetings.json"), options: [.atomic, .completeFileProtection])
        meetings = updated
    }
}
