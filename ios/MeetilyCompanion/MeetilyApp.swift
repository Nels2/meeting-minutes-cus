import AVFoundation
import Combine
import SwiftUI

@main
@MainActor
struct MeetilyApp: App {
    @State private var library = MeetingLibrary()
    @State private var path: [UUID] = []
    @State private var errorMessage: String?

    var body: some Scene {
        WindowGroup {
            NavigationStack(path: $path) {
                List {
                    if let error = library.storageError {
                        Text(error).foregroundStyle(.red)
                    }
                    ForEach(library.meetings) { meeting in
                        NavigationLink(value: meeting.id) {
                            VStack(alignment: .leading) {
                                Text(meeting.title)
                                Text(meeting.meetingDate, format: .dateTime.month().day().year().hour().minute())
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                .overlay {
                    if library.meetings.isEmpty && library.storageError == nil {
                        ContentUnavailableView("No Meetings", systemImage: "mic", description: Text("Create a meeting to start recording."))
                    }
                }
                .navigationTitle("Meetily")
                .toolbar {
                    Button("New Meeting", systemImage: "plus") {
                        do { path.append(try library.create()) }
                        catch { errorMessage = error.localizedDescription }
                    }
                    .disabled(library.storageError != nil)
                }
                .navigationDestination(for: UUID.self) { id in
                    if let meeting = library.meeting(id) {
                        MeetingView(library: library, meeting: meeting)
                    }
                }
                .alert("Meetily", isPresented: Binding(
                    get: { errorMessage != nil },
                    set: { if !$0 { errorMessage = nil } }
                )) {
                    Button("OK", role: .cancel) {}
                } message: {
                    Text(errorMessage ?? "")
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.interruptionNotification)) { notification in
                if notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt == AVAudioSession.InterruptionType.began.rawValue,
                   library.recording != nil {
                    library.stopRecording()
                }
            }
        }
    }
}

@MainActor
private struct MeetingView: View {
    let library: MeetingLibrary
    let id: UUID
    @State private var title: String
    @State private var transcript: String
    @State private var work: String?
    @State private var errorMessage: String?
    @State private var confirmUpload = false
    @State private var confirmRetranscribe = false
    @State private var shareFile: URL?
    @AppStorage("summaryEndpoint") private var endpoint = ""
    @AppStorage("summaryModel") private var model = ""
    @State private var apiKey = ""

    init(library: MeetingLibrary, meeting: Meeting) {
        self.library = library
        id = meeting.id
        _title = State(initialValue: meeting.title)
        _transcript = State(initialValue: meeting.transcript)
    }

    var body: some View {
        Form {
            Section("Meeting") {
                TextField("Title", text: $title)
                if library.recording == id {
                    Button(role: .destructive) {
                        library.stopRecording()
                    } label: {
                        Label("Stop Recording", systemImage: "stop.circle")
                    }
                } else if !library.hasAudio(id) {
                    Button("Start Recording", systemImage: "mic") {
                        run("Starting microphone") { try await library.startRecording(id) }
                    }
                } else {
                    Button("Transcribe Recording", systemImage: "waveform") {
                        if transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            transcribe()
                        } else {
                            confirmRetranscribe = true
                        }
                    }
                }
            }
            Section("Transcript") {
                TextEditor(text: $transcript)
                    .frame(minHeight: 140)
                    .accessibilityLabel("Meeting transcript")
                Button("Save Meeting Details") {
                    run("Saving") { try saveDetails() }
                }
            }
            Section("Summary Provider") {
                TextField("HTTPS chat completions URL", text: $endpoint)
                    .textContentType(.URL)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                TextField("Model", text: $model)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                SecureField("API key (optional)", text: $apiKey)
                    .textInputAutocapitalization(.never)
                Button("Generate Summary") { confirmUpload = true }
                    .disabled(transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            if let summary = library.meeting(id)?.summary {
                Section("Summary") {
                    Text(summary.overview)
                    summaryList("Decisions", items: summary.decisions)
                    summaryList("Action Items", items: summary.actionItems)
                    if let shareFile {
                        ShareLink(item: shareFile) {
                            Label("Share Meetily Summary", systemImage: "square.and.arrow.up")
                        }
                    } else {
                        Button("Prepare Desktop Transfer") {
                            run("Preparing transfer") {
                                try saveDetails()
                                shareFile = try library.transferFile(id)
                            }
                        }
                    }
                }
            }
        }
        .disabled(work != nil)
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(work != nil || library.recording == id)
        .onChange(of: title) { _, _ in shareFile = nil }
        .overlay(alignment: .bottom) {
            if let work {
                ProgressView(work)
                    .padding()
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
                    .padding()
            }
        }
        .alert("Send transcript to summary provider?", isPresented: $confirmUpload) {
            Button("Generate") {
                run("Generating summary") {
                    try saveDetails()
                    let provider = SummaryProvider(endpoint: endpoint, model: model, apiKey: apiKey)
                    try await library.generate(id, with: provider)
                    shareFile = nil
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Meetily will send the transcript to the chat completions endpoint you entered.")
        }
        .alert("Replace the current transcript?", isPresented: $confirmRetranscribe) {
            Button("Transcribe", role: .destructive) { transcribe() }
            Button("Cancel", role: .cancel) {}
        }
        .alert("Meetily", isPresented: Binding(
            get: { errorMessage != nil },
            set: { if !$0 { errorMessage = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(errorMessage ?? "")
        }
    }

    @ViewBuilder
    private func summaryList(_ title: String, items: [String]) -> some View {
        if !items.isEmpty {
            Text(title).font(.headline)
            ForEach(items.indices, id: \.self) { index in
                Text("• " + items[index])
            }
        }
    }

    private func saveDetails() throws {
        try library.saveDetails(id, title: title, transcript: transcript)
    }

    private func transcribe() {
        run("Transcribing recording") {
            try saveDetails()
            transcript = try await library.transcribe(id)
        }
    }

    private func run(_ activity: String, operation: @escaping @MainActor () async throws -> Void) {
        work = activity
        Task {
            defer { work = nil }
            do { try await operation() }
            catch { errorMessage = error.localizedDescription }
        }
    }
}
