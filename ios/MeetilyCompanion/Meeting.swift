import Foundation

struct MeetingSummary: Codable {
    var overview: String
    var decisions: [String]
    var actionItems: [String]
}

struct Meeting: Codable, Identifiable {
    var id = UUID()
    var title = "New Meeting"
    var meetingDate = Date()
    var updatedAt = Date()
    var transcript = ""
    var summary: MeetingSummary?
}

struct SummaryTransfer: Encodable {
    let version = 1
    let meetingId: UUID
    let title: String
    let meetingDate: Date
    let updatedAt: Date
    let summary: MeetingSummary
}

enum CompanionError: LocalizedError {
    case message(String)

    var errorDescription: String? {
        switch self {
        case .message(let value): return value
        }
    }
}
