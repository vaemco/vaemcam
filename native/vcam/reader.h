#pragma once
#include "camera.h"
#include <algorithm>
#include <memory>

// Worker-thread only. Duplex overlapped reader for protocol v2 framed NV12 packets.
class Reader {
    enum class Phase {
        ReadingHeader,
        ReadingPayload,
        SkippingPayload,
    };

    static constexpr DWORD discardSize = 65536;
    static constexpr LONGLONG retryInterval = 2500000LL; // 250 ms
    static constexpr LONGLONG targetResendInterval = 2500000LL; // 250 ms

    HANDLE pipe = INVALID_HANDLE_VALUE;
    OVERLAPPED readOp{};
    OVERLAPPED writeOp{};
    bool readPending = false;
    bool writePending = false;
    Phase phase = Phase::ReadingHeader;
    FrameHeader headerBuf{};
    TargetRequest writeBuf{};
    DWORD readOffset = 0;
    DWORD skipRemaining = 0;
    LONGLONG lastFrame = 0;
    LONGLONG retryAt = 0;
    LONGLONG lastTargetSent = 0;
    bool hasValidFrame = false;
    bool targetDirty = true;

    VideoFormat target = supportedFormats[defaultFormatIndex];
    DWORD targetPixels = formatPixels(supportedFormats[defaultFormatIndex]);
    DWORD targetBytes = formatFrameBytes(supportedFormats[defaultFormatIndex]);
    std::unique_ptr<BYTE[]> staging{new BYTE[formatFrameBytes(supportedFormats[defaultFormatIndex])]};
    std::unique_ptr<BYTE[]> latest{new BYTE[formatFrameBytes(supportedFormats[defaultFormatIndex])]};
    std::unique_ptr<BYTE[]> discard{new BYTE[discardSize]};

    void cancelPending() {
        if (pipe == INVALID_HANDLE_VALUE) {
            readPending = false;
            writePending = false;
            return;
        }
        if (readPending) {
            CancelIoEx(pipe, &readOp);
            DWORD ignored = 0;
            GetOverlappedResult(pipe, &readOp, &ignored, TRUE);
            readPending = false;
        }
        if (writePending) {
            CancelIoEx(pipe, &writeOp);
            DWORD ignored = 0;
            GetOverlappedResult(pipe, &writeOp, &ignored, TRUE);
            writePending = false;
        }
    }

    void disconnect(LONGLONG delay = retryInterval) {
        cancelPending();
        if (pipe != INVALID_HANDLE_VALUE) {
            CloseHandle(pipe);
            pipe = INVALID_HANDLE_VALUE;
        }
        phase = Phase::ReadingHeader;
        readOffset = 0;
        skipRemaining = 0;
        lastFrame = 0;
        hasValidFrame = false;
        targetDirty = true;
        lastTargetSent = 0;
        retryAt = delay ? (MFGetSystemTime() + delay) : 0;
    }

    void pumpWrite(LONGLONG now) {
        if (pipe == INVALID_HANDLE_VALUE || !writeOp.hEvent) return;
        if (writePending) {
            DWORD bytes = 0;
            if (!GetOverlappedResult(pipe, &writeOp, &bytes, FALSE)) {
                if (GetLastError() == ERROR_IO_INCOMPLETE) return;
                writePending = false;
                disconnect();
                return;
            }
            writePending = false;
        }
        const bool resendForMismatch = (phase == Phase::SkippingPayload) &&
            (now - lastTargetSent >= targetResendInterval);
        if (!targetDirty && !resendForMismatch) return;
        std::memcpy(writeBuf.magic, targetMagic, sizeof(targetMagic));
        writeBuf.width = target.width;
        writeBuf.height = target.height;
        writeBuf.fpsNum = target.fpsNum;
        writeBuf.fpsDen = target.fpsDen;
        writeBuf.reserved = 0;
        targetDirty = false;
        lastTargetSent = now;
        ResetEvent(writeOp.hEvent);
        DWORD written = 0;
        if (!WriteFile(pipe, &writeBuf, sizeof(writeBuf), &written, &writeOp)) {
            if (GetLastError() == ERROR_IO_PENDING) {
                writePending = true;
            } else {
                disconnect();
            }
        } else if (written != sizeof(writeBuf)) {
            disconnect();
        }
    }

public:
    Reader() {
        readOp.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        writeOp.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }
    Reader(const Reader&) = delete;
    Reader& operator=(const Reader&) = delete;
    ~Reader() {
        disconnect();
        if (readOp.hEvent) CloseHandle(readOp.hEvent);
        if (writeOp.hEvent) CloseHandle(writeOp.hEvent);
    }

    HANDLE ready() const { return readPending ? readOp.hEvent : nullptr; }

    void setTarget(const VideoFormat& fmt) {
        if (fmt == target) return;
        const bool sizeChanged = !fmt.sameSize(target);
        target = fmt;
        targetPixels = formatPixels(fmt);
        targetBytes = formatFrameBytes(fmt);
        targetDirty = true;
        if (sizeChanged) {
            if (readPending && phase == Phase::ReadingPayload) {
                // Reconnect immediately rather than risking stream-offset uncertainty
                // after cancelling a mid-payload read into the previous staging buffer.
                disconnect(0);
            } else if (phase == Phase::ReadingPayload) {
                skipRemaining = headerBuf.payloadLen - readOffset;
                readOffset = 0;
                phase = skipRemaining ? Phase::SkippingPayload : Phase::ReadingHeader;
            }
            staging.reset(new BYTE[targetBytes]);
            latest.reset(new BYTE[targetBytes]);
            hasValidFrame = false;
            lastFrame = 0;
        }
    }

    void pump() {
        if (!readOp.hEvent || !writeOp.hEvent) return;
        const LONGLONG now = MFGetSystemTime();
        if (now < retryAt) return;
        if (pipe == INVALID_HANDLE_VALUE) {
            // Prevent the pipe server from impersonating the camera service.
            pipe = CreateFileW(pipeName, GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS, nullptr);
            if (pipe == INVALID_HANDLE_VALUE) {
                disconnect();
                return;
            }
            targetDirty = true;
        }

        pumpWrite(now);
        if (pipe == INVALID_HANDLE_VALUE) return;

        // Limit work per pass so pacing stays responsive even under heavy frame rates.
        for (int i = 0; i < 64; ++i) {
            DWORD bytes = 0;
            if (readPending) {
                if (!GetOverlappedResult(pipe, &readOp, &bytes, FALSE)) {
                    if (GetLastError() == ERROR_IO_INCOMPLETE) return;
                    readPending = false;
                    disconnect();
                    return;
                }
                readPending = false;
            } else {
                BYTE* dest = nullptr;
                DWORD want = 0;
                switch (phase) {
                case Phase::ReadingHeader:
                    dest = reinterpret_cast<BYTE*>(&headerBuf) + readOffset;
                    want = static_cast<DWORD>(sizeof(headerBuf)) - readOffset;
                    break;
                case Phase::ReadingPayload:
                    dest = staging.get() + readOffset;
                    want = targetBytes - readOffset;
                    break;
                case Phase::SkippingPayload:
                    dest = discard.get();
                    want = std::min(skipRemaining, discardSize);
                    break;
                }
                ResetEvent(readOp.hEvent);
                if (!ReadFile(pipe, dest, want, &bytes, &readOp)) {
                    if (GetLastError() != ERROR_IO_PENDING) {
                        disconnect();
                        return;
                    }
                    readPending = true;
                    return;
                }
            }
            if (!bytes) {
                disconnect();
                return;
            }

            switch (phase) {
            case Phase::ReadingHeader:
                readOffset += bytes;
                if (readOffset == sizeof(headerBuf)) {
                    if (!validFrameHeader(headerBuf)) {
                        disconnect();
                        return;
                    }
                    readOffset = 0;
                    if (headerBuf.width == target.width && headerBuf.height == target.height) {
                        phase = Phase::ReadingPayload;
                    } else {
                        skipRemaining = headerBuf.payloadLen;
                        phase = Phase::SkippingPayload;
                        pumpWrite(MFGetSystemTime());
                        if (pipe == INVALID_HANDLE_VALUE) return;
                    }
                }
                break;
            case Phase::ReadingPayload:
                readOffset += bytes;
                if (readOffset == targetBytes) {
                    latest.swap(staging);
                    hasValidFrame = true;
                    lastFrame = MFGetSystemTime();
                    readOffset = 0;
                    phase = Phase::ReadingHeader;
                }
                break;
            case Phase::SkippingPayload:
                skipRemaining -= bytes;
                if (skipRemaining == 0) {
                    phase = Phase::ReadingHeader;
                }
                break;
            }
        }
    }

    void copy(BYTE* dest, DWORD destBytes, LONGLONG now) const {
        if (destBytes != targetBytes) return;
        if (hasValidFrame && lastFrame && now - lastFrame < staleFrameLimit) {
            std::memcpy(dest, latest.get(), targetBytes);
        } else {
            std::memset(dest, 16, targetPixels);
            std::memset(dest + targetPixels, 128, targetBytes - targetPixels);
        }
    }
};
