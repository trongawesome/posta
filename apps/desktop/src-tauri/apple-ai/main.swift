// posta-apple-ai: Posta's bridge to Apple's on-device model (Apple
// Intelligence, the Foundation Models framework).
//
// Reads one JSON request from stdin, writes one JSON answer line to stdout,
// exits. The protocol is described in crates/posta-core/src/ai_apple.rs.
// Built by apps/desktop/src-tauri/build.rs with plain `swiftc` on macOS; it
// runs on macOS 12 and later and says "osTooOld" before macOS 26. Nothing
// here uses the network.

import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

func emit(_ object: [String: Any]) {
    let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data("{\"error\":\"failed\"}".utf8)
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data("\n".utf8))
}

let input = FileHandle.standardInput.readDataToEndOfFile()
let request = (try? JSONSerialization.jsonObject(with: input)) as? [String: Any] ?? [:]
let op = request["op"] as? String ?? ""

#if canImport(FoundationModels)
@available(macOS 26.0, *)
func reasonName(_ r: SystemLanguageModel.Availability.UnavailableReason) -> String {
    switch r {
    case .deviceNotEligible: return "deviceNotEligible"
    case .appleIntelligenceNotEnabled: return "appleIntelligenceNotEnabled"
    case .modelNotReady: return "modelNotReady"
    @unknown default: return "unknown"
    }
}

/// The error kind from a framework error, by its case name: the error types
/// changed between macOS 26 (`GenerationError`) and 27 (`LanguageModelError`).
func errorKind(_ error: Error) -> String {
    let d = String(reflecting: error)
    if d.contains("exceededContextWindowSize") || d.contains("contextSizeExceeded") { return "tooLong" }
    if d.contains("unsupportedLanguageOrLocale") { return "unsupportedLanguage" }
    if d.contains("guardrailViolation") || d.contains("refusal") { return "refused" }
    if d.contains("rateLimited") || d.contains("concurrentRequests") { return "busy" }
    if d.contains("assetsUnavailable") { return "unavailable" }
    return "failed"
}

@available(macOS 26.0, *)
func run(op: String, instructions: String, prompt: String, maxTokens: Int) async {
    let model = SystemLanguageModel(guardrails: .permissiveContentTransformations)
    switch op {
    case "status":
        switch model.availability {
        case .available:
            emit(["available": true, "contextSize": model.contextSize])
        case .unavailable(let r):
            emit(["available": false, "reason": reasonName(r)])
        }
    case "respond":
        guard case .available = model.availability else {
            if case .unavailable(let r) = model.availability {
                emit(["error": "unavailable", "reason": reasonName(r)])
            }
            return
        }
        let context = model.contextSize > 0 ? model.contextSize : 4096
        // The whole request must fit: refuse rather than cut the text.
        var used = (instructions.utf8.count + prompt.utf8.count) / 3 + 32
        if #available(macOS 26.4, *) {
            if let n = try? await model.tokenCount(for: instructions + "\n\n" + prompt) {
                used = n + 32
            }
        }
        if used + maxTokens > context {
            emit(["error": "tooLong", "message": "\(used) + \(maxTokens) tokens > \(context)"])
            return
        }
        let session = LanguageModelSession(model: model, instructions: instructions)
        var options = GenerationOptions()
        options.maximumResponseTokens = maxTokens
        do {
            let answer = try await session.respond(to: prompt, options: options)
            emit(["text": answer.content])
        } catch {
            let kind = errorKind(error)
            if kind == "unavailable" {
                emit(["error": "unavailable", "reason": "modelNotReady"])
            } else {
                emit(["error": kind, "message": error.localizedDescription])
            }
        }
    default:
        emit(["error": "failed", "message": "unknown request"])
    }
}

if #available(macOS 26.0, *) {
    await run(op: op, instructions: request["instructions"] as? String ?? "", prompt: request["prompt"] as? String ?? "", maxTokens: max(64, request["maxTokens"] as? Int ?? 1024))
} else if op == "status" {
    emit(["available": false, "reason": "osTooOld"])
} else {
    emit(["error": "unavailable", "reason": "osTooOld"])
}
#else
// Built with an SDK that has no Foundation Models framework.
if op == "status" {
    emit(["available": false, "reason": "notInBuild"])
} else {
    emit(["error": "unavailable", "reason": "notInBuild"])
}
#endif
