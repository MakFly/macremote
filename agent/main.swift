// macremote agent — runs on the Mac.
// Captures the main display (ScreenCaptureKit), encodes it in hardware
// (VideoToolbox, H.264 low-latency) and streams it over TCP.
//
// Wire protocol (all integers little-endian):
//   message = [u8 kind][u32 len][len bytes payload]
//   Mac -> PC : 1 VIDEO  [u64 capture_us][u8 flags: bit0=keyframe][Annex-B H.264]
//               2 INFO   [u32 width][u32 height]
//               3 PONG   (echo of PING payload)
//   PC -> Mac : 10 PING  [u64 client_us]
//               11 KEYFRAME_REQUEST (empty)
//               20 MOUSE_MOVE   [f32 x][f32 y]  normalized 0..1 over the captured display
//               21 MOUSE_BUTTON [u8 button: 0 left, 1 right, 2 middle][u8 down]
//               22 SCROLL       [f32 dx][f32 dy] in pixels, positive dy = scroll up
//               23 KEY          [u16 mac virtual keycode][u8 state: 0 up, 1 down, 2 repeat]

import ApplicationServices
import CoreMedia
import CoreVideo
import Foundation
import Network
import ScreenCaptureKit
import VideoToolbox

// MARK: - Config / logging

struct Config {
    var port: UInt16 = 7878
    var bitrateMbps: Int = 20
    var fps: Int = 60
    /// Stream a synthetic animated pattern instead of the screen (no permission needed).
    var testPattern = false
    /// Listen on every interface instead of 127.0.0.1 only. Unsafe: no authentication.
    var listenAny = false
}

func parseArgs() -> Config {
    var c = Config()
    var it = CommandLine.arguments.dropFirst().makeIterator()
    while let a = it.next() {
        switch a {
        case "--port": if let v = it.next(), let n = UInt16(v) { c.port = n }
        case "--bitrate": if let v = it.next(), let n = Int(v) { c.bitrateMbps = n }
        case "--fps": if let v = it.next(), let n = Int(v) { c.fps = n }
        case "--test-pattern": c.testPattern = true
        case "--listen-any": c.listenAny = true
        default: log("unknown argument: \(a)")
        }
    }
    return c
}

let logFormatter: DateFormatter = {
    let f = DateFormatter()
    f.dateFormat = "HH:mm:ss.SSS"
    return f
}()

func log(_ s: String) {
    FileHandle.standardError.write("\(logFormatter.string(from: Date())) \(s)\n".data(using: .utf8)!)
}

enum Kind {
    static let video: UInt8 = 1
    static let info: UInt8 = 2
    static let pong: UInt8 = 3
    static let ping: UInt8 = 10
    static let keyframeRequest: UInt8 = 11
}

func message(_ kind: UInt8, _ payload: Data) -> Data {
    var d = Data(capacity: 5 + payload.count)
    d.append(kind)
    d.appendLE(UInt32(payload.count))
    d.append(payload)
    return d
}

extension Data {
    mutating func appendLE<T: FixedWidthInteger>(_ v: T) {
        var le = v.littleEndian
        Swift.withUnsafeBytes(of: &le) { append(contentsOf: $0) }
    }
}

struct AgentError: Error, CustomStringConvertible {
    let description: String
}

func hostMicros() -> UInt64 {
    UInt64(CMClockGetTime(CMClockGetHostTimeClock()).seconds * 1_000_000)
}

// MARK: - TCP server (one client at a time; a new client replaces the old one)

final class Server {
    let queue: DispatchQueue
    private var listener: NWListener!
    private var conn: NWConnection?
    private(set) var ready = false
    /// Messages handed to the connection but not yet consumed by the TCP stack.
    private(set) var pending = 0
    var videoSize: (Int, Int) = (0, 0)
    var onClientReady: (() -> Void)?
    var onKeyframeRequest: (() -> Void)?
    var onInput: ((UInt8, Data) -> Void)?
    var onDisconnect: (() -> Void)?

    init(port: UInt16, listenAny: Bool, queue: DispatchQueue) throws {
        self.queue = queue
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        let params = NWParameters(tls: nil, tcp: tcp)
        params.allowLocalEndpointReuse = true
        let nwPort = NWEndpoint.Port(rawValue: port)!
        if listenAny {
            log("WARNING: listening on all interfaces, anyone on the network can connect")
            listener = try NWListener(using: params, on: nwPort)
        } else {
            // Loopback only: clients come through an SSH tunnel (ssh -L), which does the authentication.
            params.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: nwPort)
            listener = try NWListener(using: params)
        }
        listener.newConnectionHandler = { [weak self] c in self?.accept(c) }
        listener.stateUpdateHandler = { st in log("listener: \(st)") }
        listener.start(queue: queue)
    }

    private func accept(_ c: NWConnection) {
        if let old = conn {
            log("replacing client \(old.endpoint)")
            old.cancel()
        }
        conn = c
        ready = false
        pending = 0
        log("client connecting: \(c.endpoint)")
        c.stateUpdateHandler = { [weak self, weak c] st in
            guard let self, let c, self.conn === c else { return }
            switch st {
            case .ready:
                self.ready = true
                log("client ready: \(c.endpoint)")
                var p = Data()
                p.appendLE(UInt32(self.videoSize.0))
                p.appendLE(UInt32(self.videoSize.1))
                self.send(message(Kind.info, p))
                self.onClientReady?()
            case .failed(let e):
                log("client failed: \(e)")
                self.drop(c)
            case .cancelled:
                self.drop(c)
            default:
                break
            }
        }
        c.start(queue: queue)
        receive(c)
    }

    private func drop(_ c: NWConnection) {
        guard conn === c else { return }
        conn = nil
        ready = false
        pending = 0
        log("client disconnected")
        onDisconnect?()
    }

    private func receive(_ c: NWConnection) {
        c.receive(minimumIncompleteLength: 5, maximumLength: 5) { [weak self] data, _, isComplete, err in
            guard let self else { return }
            guard err == nil, let data, data.count == 5 else {
                if isComplete || err != nil { c.cancel() }
                return
            }
            let kind = data[data.startIndex]
            let len = Int(UInt32(littleEndian: data.dropFirst().withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }))
            if len == 0 {
                self.handle(kind, Data())
                self.receive(c)
                return
            }
            guard len < 1 << 20 else { log("bad message length \(len)"); c.cancel(); return }
            c.receive(minimumIncompleteLength: len, maximumLength: len) { body, _, _, err in
                guard err == nil, let body, body.count == len else { c.cancel(); return }
                self.handle(kind, body)
                self.receive(c)
            }
        }
    }

    private func handle(_ kind: UInt8, _ body: Data) {
        switch kind {
        case Kind.ping: send(message(Kind.pong, body))
        case Kind.keyframeRequest: onKeyframeRequest?()
        case 20...29: onInput?(kind, body)
        default: log("unknown message kind \(kind)")
        }
    }

    func send(_ d: Data) {
        guard ready, let c = conn else { return }
        pending += 1
        c.send(content: d, completion: .contentProcessed { [weak self, weak c] _ in
            guard let self, let c, self.conn === c else { return }
            self.pending -= 1
        })
    }
}

// MARK: - Hardware H.264 encoder

final class Encoder {
    private var session: VTCompressionSession
    private let queue: DispatchQueue
    /// Called on `queue` with an Annex-B access unit.
    var onFrame: ((Data, Bool, UInt64) -> Void)?

    init(width: Int, height: Int, fps: Int, bitrateMbps: Int, queue: DispatchQueue) throws {
        self.queue = queue
        var s: VTCompressionSession?
        let lowLatency: [CFString: Any] = [kVTVideoEncoderSpecification_EnableLowLatencyRateControl: true]
        var st = VTCompressionSessionCreate(
            allocator: nil, width: Int32(width), height: Int32(height),
            codecType: kCMVideoCodecType_H264, encoderSpecification: lowLatency as CFDictionary,
            imageBufferAttributes: nil, compressedDataAllocator: nil,
            outputCallback: nil, refcon: nil, compressionSessionOut: &s)
        if st != noErr {
            log("low-latency encoder unavailable (\(st)), falling back to the regular one")
            st = VTCompressionSessionCreate(
                allocator: nil, width: Int32(width), height: Int32(height),
                codecType: kCMVideoCodecType_H264, encoderSpecification: nil,
                imageBufferAttributes: nil, compressedDataAllocator: nil,
                outputCallback: nil, refcon: nil, compressionSessionOut: &s)
        }
        guard st == noErr, let s else { throw AgentError(description: "VTCompressionSessionCreate failed: \(st)") }
        session = s

        func set(_ key: CFString, _ value: CFTypeRef) {
            let r = VTSessionSetProperty(s, key: key, value: value)
            if r != noErr { log("encoder: could not set \(key) (\(r))") }
        }
        set(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue)
        // Constrained Baseline: no B-frames, no CABAC -> cheap, zero-delay decode on the PC.
        set(kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel)
        set(kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse)
        set(kVTCompressionPropertyKey_AverageBitRate, NSNumber(value: bitrateMbps * 1_000_000))
        set(kVTCompressionPropertyKey_ExpectedFrameRate, NSNumber(value: fps))
        set(kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, NSNumber(value: 30))
        set(kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality, kCFBooleanTrue)
        VTCompressionSessionPrepareToEncodeFrames(s)
        log("encoder ready: \(width)x\(height) @\(fps) fps, \(bitrateMbps) Mb/s")
    }

    func encode(_ pb: CVPixelBuffer, captureUs: UInt64, forceKeyframe: Bool) {
        let props: CFDictionary? = forceKeyframe
            ? [kVTEncodeFrameOptionKey_ForceKeyFrame: kCFBooleanTrue!] as CFDictionary : nil
        // Host clock: strictly increasing even when we re-encode the same buffer.
        let pts = CMClockGetTime(CMClockGetHostTimeClock())
        let st = VTCompressionSessionEncodeFrame(
            session, imageBuffer: pb, presentationTimeStamp: pts, duration: .invalid,
            frameProperties: props, infoFlagsOut: nil
        ) { [weak self] status, _, sb in
            guard let self else { return }
            guard status == noErr, let sb else {
                if status != noErr { log("encode error \(status)") }
                return
            }
            guard let (au, key) = Self.annexB(sb) else { return }
            self.queue.async { self.onFrame?(au, key, captureUs) }
        }
        if st != noErr { log("VTCompressionSessionEncodeFrame failed: \(st)") }
    }

    /// Converts VideoToolbox's AVCC output to Annex-B, prepending SPS/PPS on keyframes.
    private static func annexB(_ sb: CMSampleBuffer) -> (Data, Bool)? {
        let startCode: [UInt8] = [0, 0, 0, 1]
        var notSync = false
        if let arr = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[CFString: Any]],
           let a = arr.first {
            notSync = (a[kCMSampleAttachmentKey_NotSync] as? Bool) ?? false
        }
        let key = !notSync
        var out = Data()

        if key, let fd = CMSampleBufferGetFormatDescription(sb) {
            var count = 0
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                fd, parameterSetIndex: 0, parameterSetPointerOut: nil, parameterSetSizeOut: nil,
                parameterSetCountOut: &count, nalUnitHeaderLengthOut: nil)
            for i in 0..<count {
                var p: UnsafePointer<UInt8>?
                var size = 0
                if CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    fd, parameterSetIndex: i, parameterSetPointerOut: &p, parameterSetSizeOut: &size,
                    parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil) == noErr, let p {
                    out.append(contentsOf: startCode)
                    out.append(p, count: size)
                }
            }
        }

        guard let bb = CMSampleBufferGetDataBuffer(sb) else { return nil }
        let total = CMBlockBufferGetDataLength(bb)
        var avcc = Data(count: total)
        let r = avcc.withUnsafeMutableBytes {
            CMBlockBufferCopyDataBytes(bb, atOffset: 0, dataLength: total, destination: $0.baseAddress!)
        }
        guard r == noErr else { return nil }
        var off = 0
        while off + 4 <= total {
            let n = Int(avcc[off]) << 24 | Int(avcc[off + 1]) << 16 | Int(avcc[off + 2]) << 8 | Int(avcc[off + 3])
            off += 4
            guard n > 0, off + n <= total else { break }
            out.append(contentsOf: startCode)
            out.append(avcc[off..<(off + n)])
            off += n
        }
        return (out, key)
    }
}

// MARK: - Screen capture

final class Capture: NSObject, SCStreamOutput, SCStreamDelegate {
    private var stream: SCStream?
    private var display: SCDisplay?
    /// Called on the sample handler queue for every frame whose content changed.
    var onFrame: ((CVPixelBuffer) -> Void)?

    /// Finds the main display and returns its size in pixels.
    func prepare() async throws -> (Int, Int) {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let d = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) ?? content.displays.first
        else { throw AgentError(description: "no display found") }
        display = d
        let mode = CGDisplayCopyDisplayMode(d.displayID)
        let w = (mode?.pixelWidth ?? d.width) & ~1
        let h = (mode?.pixelHeight ?? d.height) & ~1
        return (w, h)
    }

    func start(width: Int, height: Int, fps: Int, queue: DispatchQueue) async throws {
        guard let display else { throw AgentError(description: "prepare() first") }
        let cfg = SCStreamConfiguration()
        cfg.width = width
        cfg.height = height
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
        cfg.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange  // NV12: fed to the encoder as-is
        cfg.queueDepth = 4
        cfg.showsCursor = true
        let s = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: cfg, delegate: self)
        try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        try await s.startCapture()
        stream = s
        log("capture started: display \(display.displayID), \(width)x\(height)")
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sb.isValid,
              let arr = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = arr.first?[.status] as? Int,
              let status = SCFrameStatus(rawValue: raw), status == .complete,
              let pb = CMSampleBufferGetImageBuffer(sb)
        else { return }
        onFrame?(pb)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        log("capture stopped: \(error)")
        exit(2)
    }
}

// MARK: - Input injection (needs the Accessibility permission)

final class Input {
    private let src = CGEventSource(stateID: .hidSystemState)
    private let displayID: CGDirectDisplayID
    private var flags: CGEventFlags = []
    private var pos = CGPoint.zero
    private var heldButtons = Set<UInt8>()
    private var heldKeys = Set<UInt16>()
    private var clickButton: UInt8 = 255
    private var clickTime: TimeInterval = 0
    private var clickPos = CGPoint.zero
    private var clickCount: Int64 = 0

    private static let modifiers: [UInt16: CGEventFlags] = [
        0x37: .maskCommand, 0x36: .maskCommand,
        0x38: .maskShift, 0x3C: .maskShift,
        0x3A: .maskAlternate, 0x3D: .maskAlternate,
        0x3B: .maskControl, 0x3E: .maskControl,
    ]

    init(displayID: CGDirectDisplayID) {
        self.displayID = displayID
        // Asks once (system prompt); afterwards only checks silently, so no prompt loop.
        if AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary) {
            log("accessibility: granted (remote control enabled)")
        } else {
            log("accessibility: NOT granted — add MacRemote Agent in Réglages > Confidentialité et sécurité > "
                + "Ignorer les protections du système et des apps")
            watchTrust()
        }
    }

    private var trustTimer: DispatchSourceTimer?

    private func watchTrust() {
        let t = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        t.schedule(deadline: .now() + 3, repeating: 3)
        t.setEventHandler { [weak self] in
            guard AXIsProcessTrusted() else { return }
            log("accessibility: granted (remote control enabled)")
            self?.trustTimer?.cancel()
            self?.trustTimer = nil
        }
        t.resume()
        trustTimer = t
    }

    func move(nx: Float, ny: Float) {
        let b = CGDisplayBounds(displayID)
        pos = CGPoint(x: b.minX + CGFloat(min(max(nx, 0), 1)) * (b.width - 1),
                      y: b.minY + CGFloat(min(max(ny, 0), 1)) * (b.height - 1))
        let (type, button): (CGEventType, CGMouseButton) =
            heldButtons.contains(0) ? (.leftMouseDragged, .left)
            : heldButtons.contains(1) ? (.rightMouseDragged, .right)
            : heldButtons.contains(2) ? (.otherMouseDragged, .center)
            : (.mouseMoved, .left)
        post(CGEvent(mouseEventSource: src, mouseType: type, mouseCursorPosition: pos, mouseButton: button))
    }

    func button(_ b: UInt8, down: Bool) {
        let (downType, upType, mb): (CGEventType, CGEventType, CGMouseButton) = switch b {
        case 0: (.leftMouseDown, .leftMouseUp, .left)
        case 1: (.rightMouseDown, .rightMouseUp, .right)
        default: (.otherMouseDown, .otherMouseUp, .center)
        }
        if down {
            // macOS needs an explicit click count for double/triple clicks.
            let now = ProcessInfo.processInfo.systemUptime
            let near = abs(pos.x - clickPos.x) < 5 && abs(pos.y - clickPos.y) < 5
            clickCount = (b == clickButton && now - clickTime < 0.4 && near) ? clickCount + 1 : 1
            clickButton = b; clickTime = now; clickPos = pos
            heldButtons.insert(b)
        } else {
            heldButtons.remove(b)
        }
        guard let e = CGEvent(mouseEventSource: src, mouseType: down ? downType : upType,
                              mouseCursorPosition: pos, mouseButton: mb) else { return }
        e.setIntegerValueField(.mouseEventClickState, value: max(clickCount, 1))
        if b > 1 { e.setIntegerValueField(.mouseEventButtonNumber, value: Int64(b)) }
        post(e)
    }

    func scroll(dx: Float, dy: Float) {
        post(CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 2,
                     wheel1: Int32(dy.rounded()), wheel2: Int32(dx.rounded()), wheel3: 0))
    }

    func key(_ code: UInt16, state: UInt8) {
        let down = state != 0
        if down { heldKeys.insert(code) } else { heldKeys.remove(code) }
        guard let e = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: down) else { return }
        if let m = Self.modifiers[code] {
            if down {
                flags.insert(m)
            } else if !heldKeys.contains(where: { Self.modifiers[$0] == m }) {
                flags.remove(m)
            }
            e.type = .flagsChanged
        } else if state == 2 {
            e.setIntegerValueField(.keyboardEventAutorepeat, value: 1)
        }
        post(e)
    }

    /// Releases everything still held (client vanished mid-press).
    func reset() {
        for b in heldButtons { button(b, down: false) }
        for k in heldKeys { key(k, state: 0) }
        flags = []
    }

    private func post(_ e: CGEvent?) {
        guard let e else { return }
        e.flags = flags
        e.post(tap: .cghidEventTap)
    }
}

func readLE<T: FixedWidthInteger>(_ b: [UInt8], _ off: Int, _: T.Type) -> T {
    var v: T = 0
    for i in 0..<MemoryLayout<T>.size { v |= T(b[off + i]) << (8 * i) }
    return v
}

func readF32(_ b: [UInt8], _ off: Int) -> Float { Float(bitPattern: readLE(b, off, UInt32.self)) }

// MARK: - Test pattern (validates encode -> network -> decode -> display without capture rights)

final class TestPattern {
    private var timer: DispatchSourceTimer?
    private var pool: CVPixelBufferPool?
    private var tick = 0

    func start(width: Int, height: Int, fps: Int, queue: DispatchQueue, onFrame: @escaping (CVPixelBuffer) -> Void) {
        let attrs: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferWidthKey: width,
            kCVPixelBufferHeightKey: height,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ]
        CVPixelBufferPoolCreate(nil, nil, attrs as CFDictionary, &pool)
        let t = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        t.schedule(deadline: .now(), repeating: 1.0 / Double(fps))
        t.setEventHandler { [unowned self] in
            guard let pool = self.pool else { return }
            var pb: CVPixelBuffer?
            guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &pb) == kCVReturnSuccess, let pb else { return }
            self.draw(pb, width: width, height: height)
            self.tick += 1
            onFrame(pb)
        }
        t.resume()
        timer = t
        log("test pattern started: \(width)x\(height) @\(fps) fps")
    }

    /// Diagonal luma gradient + a white bar sweeping left to right + coloured quadrants.
    private func draw(_ pb: CVPixelBuffer, width: Int, height: Int) {
        CVPixelBufferLockBaseAddress(pb, [])
        defer { CVPixelBufferUnlockBaseAddress(pb, []) }
        let y = CVPixelBufferGetBaseAddressOfPlane(pb, 0)!.assumingMemoryBound(to: UInt8.self)
        let ys = CVPixelBufferGetBytesPerRowOfPlane(pb, 0)
        let barX = (tick * 12) % width
        for row in 0..<height {
            let line = y + row * ys
            let base = 16 + (row * 120 / height)
            for col in stride(from: 0, to: width, by: 1) {
                line[col] = UInt8(base + (col * 80 / width))
            }
            let x0 = barX, x1 = min(width, barX + 40)
            if x1 > x0 { memset(line + x0, 235, x1 - x0) }
        }
        let uv = CVPixelBufferGetBaseAddressOfPlane(pb, 1)!.assumingMemoryBound(to: UInt8.self)
        let uvs = CVPixelBufferGetBytesPerRowOfPlane(pb, 1)
        for row in 0..<(height / 2) {
            let line = uv + row * uvs
            let top = row < height / 4
            for c in 0..<(width / 2) {
                let left = c < width / 4
                // (Cb, Cr): reddish, greenish, bluish, neutral quadrants.
                let (cb, cr): (UInt8, UInt8) = top ? (left ? (110, 180) : (90, 90)) : (left ? (180, 110) : (128, 128))
                line[c * 2] = cb
                line[c * 2 + 1] = cr
            }
        }
    }
}

// MARK: - Agent

final class Agent {
    let cfg: Config
    let q = DispatchQueue(label: "macremote.agent", qos: .userInteractive)
    let capture = Capture()
    var encoder: Encoder?
    var server: Server?
    var needKeyframe = true
    var lastFrame: CVPixelBuffer?
    var statFrames = 0, statBytes = 0, statDropped = 0, statKeyframes = 0
    var statsTimer: DispatchSourceTimer?

    init(cfg: Config) { self.cfg = cfg }

    let testPattern = TestPattern()
    var input: Input?

    /// Asks for screen recording once, then waits silently. Exiting instead would make
    /// launchd relaunch us every few seconds, and every launch shows the prompt again.
    private func waitForScreenCapture() async {
        if CGPreflightScreenCaptureAccess() { return }
        log("screen recording: NOT granted — enable MacRemote Agent in Réglages > Confidentialité et sécurité > "
            + "Enregistrement de l'écran et audio système")
        _ = CGRequestScreenCaptureAccess()
        let start = Date()
        while !CGPreflightScreenCaptureAccess() {
            if Date().timeIntervalSince(start) > 1800 {
                log("still no screen recording permission after 30 min, restarting")
                exit(1)
            }
            try? await Task.sleep(nanoseconds: 3_000_000_000)
        }
        log("screen recording: granted")
    }

    func run() async throws {
        let inp = Input(displayID: CGMainDisplayID())
        if !cfg.testPattern { await waitForScreenCapture() }
        let (w, h) = cfg.testPattern ? (2560, 1440) : try await capture.prepare()
        let enc = try Encoder(width: w, height: h, fps: cfg.fps, bitrateMbps: cfg.bitrateMbps, queue: q)
        let srv = try Server(port: cfg.port, listenAny: cfg.listenAny, queue: q)
        q.sync {
            srv.videoSize = (w, h)
            srv.onClientReady = { [unowned self] in self.requestKeyframe() }
            srv.onKeyframeRequest = { [unowned self] in self.requestKeyframe() }
            srv.onInput = { [unowned self] kind, body in self.handleInput(kind, body) }
            srv.onDisconnect = { inp.reset() }
            input = inp
            enc.onFrame = { [unowned self] au, key, us in self.send(au, key: key, captureUs: us) }
            capture.onFrame = { [unowned self] pb in self.onCapture(pb) }
            encoder = enc
            server = srv
            startStats()
        }
        if cfg.testPattern {
            testPattern.start(width: w, height: h, fps: cfg.fps, queue: q) { [unowned self] pb in self.onCapture(pb) }
        } else {
            try await capture.start(width: w, height: h, fps: cfg.fps, queue: q)
        }
        log("listening on port \(cfg.port)")
    }

    // All methods below run on `q`.

    private func onCapture(_ pb: CVPixelBuffer) {
        lastFrame = pb
        guard let srv = server, srv.ready, let enc = encoder else { return }
        // Back-pressure: if the network can't keep up, drop frames instead of queueing
        // them (queueing = latency). The next frame sent must then be a keyframe.
        if srv.pending > 2 {
            statDropped += 1
            needKeyframe = true
            return
        }
        enc.encode(pb, captureUs: hostMicros(), forceKeyframe: needKeyframe)
        needKeyframe = false
    }

    private func handleInput(_ kind: UInt8, _ body: Data) {
        guard let input else { return }
        let b = [UInt8](body)
        switch kind {
        case 20 where b.count >= 8: input.move(nx: readF32(b, 0), ny: readF32(b, 4))
        case 21 where b.count >= 2: input.button(b[0], down: b[1] != 0)
        case 22 where b.count >= 8: input.scroll(dx: readF32(b, 0), dy: readF32(b, 4))
        case 23 where b.count >= 3: input.key(readLE(b, 0, UInt16.self), state: b[2])
        default: break
        }
    }

    private func requestKeyframe() {
        needKeyframe = true
        // The screen may be static (no new frames): re-encode the last one right away.
        if let pb = lastFrame { onCapture(pb) }
    }

    private func send(_ au: Data, key: Bool, captureUs: UInt64) {
        var p = Data(capacity: 9 + au.count)
        p.appendLE(captureUs)
        p.append(key ? 1 : 0)
        p.append(au)
        server?.send(message(Kind.video, p))
        statFrames += 1
        statBytes += au.count
        if key { statKeyframes += 1 }
    }

    private func startStats() {
        let t = DispatchSource.makeTimerSource(queue: q)
        t.schedule(deadline: .now() + 5, repeating: 5)
        t.setEventHandler { [unowned self] in
            guard self.server?.ready == true, self.statFrames + self.statDropped > 0 else { return }
            log(String(format: "%.1f fps, %.1f Mb/s, %d keyframes, %d dropped",
                       Double(self.statFrames) / 5, Double(self.statBytes) * 8 / 5 / 1e6,
                       self.statKeyframes, self.statDropped))
            self.statFrames = 0; self.statBytes = 0; self.statDropped = 0; self.statKeyframes = 0
        }
        t.resume()
        statsTimer = t
    }
}

let agent = Agent(cfg: parseArgs())
Task {
    do {
        try await agent.run()
    } catch {
        log("fatal: \(error)")
        exit(1)
    }
}
dispatchMain()
