import Foundation

enum FrameError: Error, Equatable {
    case invalidSize, tooLarge, tooManyFrames
}

enum FrameCodec {
    static let maxMessageSize = 4096

    static func encode(_ message: Data, id: UInt8, maxFrameSize: Int) throws -> [Data] {
        guard maxFrameSize > 3 else { throw FrameError.invalidSize }
        guard message.count <= maxMessageSize else { throw FrameError.tooLarge }
        let capacity = maxFrameSize - 3
        let count = max(1, (message.count + capacity - 1) / capacity)
        guard count <= 128 else { throw FrameError.tooManyFrames }
        return (0..<count).map { sequence in
            let start = sequence * capacity
            let end = min(start + capacity, message.count)
            var frame = Data([0xC7, id, UInt8(sequence) | (sequence + 1 < count ? 0x80 : 0)])
            frame.append(message.subdata(in: start..<end))
            return frame
        }
    }
}

struct FrameAssembler {
    private var id: UInt8?
    private var nextSequence = 0
    private var started: Date?
    private var buffer = Data()

    mutating func reset() {
        id = nil
        nextSequence = 0
        started = nil
        buffer.removeAll()
    }

    mutating func receive(_ frame: Data, now: Date = Date()) -> Data? {
        if let started = started, now.timeIntervalSince(started) >= 10 { reset() }
        let bytes = [UInt8](frame)
        guard bytes.count >= 3, bytes[0] == 0xC7 else { reset(); return nil }
        let sequence = Int(bytes[2] & 0x7F)
        if sequence == 0 {
            reset()
            id = bytes[1]
            started = now
        }
        guard id == bytes[1], sequence == nextSequence else { reset(); return nil }
        guard buffer.count + bytes.count - 3 <= FrameCodec.maxMessageSize else {
            reset()
            return nil
        }
        buffer.append(contentsOf: bytes.dropFirst(3))
        nextSequence += 1
        if bytes[2] & 0x80 != 0 {
            if nextSequence >= 128 { reset() }
            return nil
        }
        let result = buffer
        reset()
        return result
    }
}
