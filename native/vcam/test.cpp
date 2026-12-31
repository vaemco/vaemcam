#include "source.cpp"
#include <cstdio>
#include <vector>

#define VERIFY(x) do { if (!(x)) { printf("FAILED at line %d: %s\n", __LINE__, #x); return E_FAIL; } } while (0)

static HRESULT nextEvent(IMFMediaEventGenerator* object, MediaEventType expected, PROPVARIANT* value = nullptr) {
    ComPtr<IMFMediaEvent> event;
    for (int i = 0; i < 600; ++i) {
        HRESULT hr = object->GetEvent(MF_EVENT_FLAG_NO_WAIT, &event);
        if (hr == MF_E_NO_EVENTS_AVAILABLE) { Sleep(5); continue; }
        CHECK_HR(hr);
        MediaEventType actual;
        CHECK_HR(event->GetType(&actual));
        VERIFY(actual == expected);
        return value ? event->GetValue(value) : S_OK;
    }
    return HRESULT_FROM_WIN32(ERROR_TIMEOUT);
}

struct PropVarGuard {
    PROPVARIANT value{};
    ~PropVarGuard() { PropVariantClear(&value); }
};

static HRESULT readExact(HANDLE pipe, void* buf, DWORD len) {
    DWORD offset = 0;
    BYTE* out = static_cast<BYTE*>(buf);
    while (offset < len) {
        DWORD got = 0;
        if (!ReadFile(pipe, out + offset, len - offset, &got, nullptr) || !got) {
            return HRESULT_FROM_WIN32(GetLastError());
        }
        offset += got;
    }
    return S_OK;
}

static HRESULT writeAll(HANDLE pipe, const void* buf, DWORD len) {
    DWORD offset = 0;
    const BYTE* in = static_cast<const BYTE*>(buf);
    while (offset < len) {
        DWORD written = 0;
        if (!WriteFile(pipe, in + offset, len - offset, &written, nullptr) || !written) {
            return HRESULT_FROM_WIN32(GetLastError());
        }
        offset += written;
    }
    return S_OK;
}

static HRESULT sendFrame(HANDLE pipe, const VideoFormat& fmt, BYTE y, BYTE uv, bool fragmentHeader) {
    const DWORD pixels = formatPixels(fmt);
    const DWORD bytes = formatFrameBytes(fmt);
    FrameHeader hdr{};
    std::memcpy(hdr.magic, frameMagic, sizeof(frameMagic));
    hdr.width = fmt.width;
    hdr.height = fmt.height;
    hdr.fpsNum = fmt.fpsNum;
    hdr.fpsDen = fmt.fpsDen;
    hdr.payloadLen = bytes;
    std::vector<BYTE> payload(bytes);
    std::memset(payload.data(), y, pixels);
    std::memset(payload.data() + pixels, uv, bytes - pixels);
    if (fragmentHeader) {
        CHECK_HR(writeAll(pipe, &hdr, 9));
        Sleep(10);
        CHECK_HR(writeAll(pipe, reinterpret_cast<const BYTE*>(&hdr) + 9, sizeof(hdr) - 9));
        CHECK_HR(writeAll(pipe, payload.data(), 37));
        Sleep(10);
        return writeAll(pipe, payload.data() + 37, bytes - 37);
    }
    CHECK_HR(writeAll(pipe, &hdr, sizeof(hdr)));
    return writeAll(pipe, payload.data(), bytes);
}

static HRESULT checkTargetRequest(HANDLE pipe, const VideoFormat& expected) {
    TargetRequest req{};
    CHECK_HR(readExact(pipe, &req, sizeof(req)));
    VERIFY(std::memcmp(req.magic, targetMagic, sizeof(targetMagic)) == 0);
    VERIFY(req.width == expected.width);
    VERIFY(req.height == expected.height);
    VERIFY(req.fpsNum == expected.fpsNum);
    VERIFY(req.fpsDen == expected.fpsDen);
    return S_OK;
}

static HRESULT checkFrame(IMFMediaStream* stream, const VideoFormat& fmt, BYTE y, BYTE uv) {
    const DWORD pixels = formatPixels(fmt);
    const DWORD bytes = formatFrameBytes(fmt);
    const LONGLONG expectedPeriod = formatPeriod(fmt);
    CHECK_HR(stream->RequestSample(stream));
    PropVarGuard eventValue;
    CHECK_HR(nextEvent(stream, MEMediaSample, &eventValue.value));
    VERIFY(eventValue.value.vt == VT_UNKNOWN && eventValue.value.punkVal != nullptr);
    ComPtr<IMFSample> sample;
    CHECK_HR(eventValue.value.punkVal->QueryInterface(IID_PPV_ARGS(&sample)));
    ComPtr<IUnknown> token;
    CHECK_HR(sample->GetUnknown(MFSampleExtension_Token, IID_PPV_ARGS(&token)));
    VERIFY(token.Get() == stream);
    LONGLONG duration = 0;
    CHECK_HR(sample->GetSampleDuration(&duration));
    VERIFY(duration == expectedPeriod);
    ComPtr<IMFMediaBuffer> buffer;
    CHECK_HR(sample->GetBufferByIndex(0, &buffer));
    DWORD length = 0;
    BYTE* data = nullptr;
    CHECK_HR(buffer->Lock(&data, nullptr, &length));
    bool valid = (length == bytes);
    if (valid) {
        for (DWORD i = 0; i < length; i += 97) {
            if (data[i] != (i < pixels ? y : uv)) {
                valid = false;
                break;
            }
        }
        if (valid) {
            valid = data[0] == y && data[pixels - 1] == y &&
                data[pixels] == uv && data[length - 1] == uv;
        }
    }
    CHECK_HR(buffer->Unlock());
    VERIFY(valid);
    return S_OK;
}

static HRESULT setMinimalFormat(IMFPresentationDescriptor* pd, const VideoFormat& fmt) {
    ComPtr<IMFStreamDescriptor> sd;
    BOOL selected = FALSE;
    CHECK_HR(pd->GetStreamDescriptorByIndex(0, &selected, &sd));
    ComPtr<IMFMediaTypeHandler> handler;
    CHECK_HR(sd->GetMediaTypeHandler(&handler));
    ComPtr<IMFMediaType> minimal;
    CHECK_HR(MFCreateMediaType(&minimal));
    CHECK_HR(minimal->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    CHECK_HR(minimal->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    CHECK_HR(MFSetAttributeSize(minimal.Get(), MF_MT_FRAME_SIZE, fmt.width, fmt.height));
    CHECK_HR(MFSetAttributeRatio(minimal.Get(), MF_MT_FRAME_RATE, fmt.fpsNum, fmt.fpsDen));
    return handler->SetCurrentMediaType(minimal.Get());
}

static HRESULT run() {
    CLSID clsid;
    CHECK_HR(CLSIDFromString(sourceId, &clsid));
    ComPtr<IClassFactory> factory;
    CHECK_HR(DllGetClassObject(clsid, IID_PPV_ARGS(&factory)));
    VERIFY(DllCanUnloadNow() == S_FALSE);
    ComPtr<IMFActivate> activation;
    CHECK_HR(factory->CreateInstance(nullptr, IID_PPV_ARGS(&activation)));
    ComPtr<IMFMediaSourceEx> source;
    CHECK_HR(activation->ActivateObject(IID_PPV_ARGS(&source)));
    ComPtr<IMFPresentationDescriptor> pd;
    CHECK_HR(source->CreatePresentationDescriptor(&pd));

    // Verify all 4 advertised formats and BT.709 colorimetry metadata.
    ComPtr<IMFStreamDescriptor> sd;
    BOOL selected = FALSE;
    CHECK_HR(pd->GetStreamDescriptorByIndex(0, &selected, &sd));
    VERIFY(selected);
    ComPtr<IMFMediaTypeHandler> handler;
    CHECK_HR(sd->GetMediaTypeHandler(&handler));
    DWORD typeCount = 0;
    CHECK_HR(handler->GetMediaTypeCount(&typeCount));
    VERIFY(typeCount == supportedFormats.size());
    for (DWORD i = 0; i < typeCount; ++i) {
        ComPtr<IMFMediaType> advertised;
        CHECK_HR(handler->GetMediaTypeByIndex(i, &advertised));
        UINT32 matrix = 0, range = 0, primaries = 0, transfer = 0;
        CHECK_HR(advertised->GetUINT32(MF_MT_YUV_MATRIX, &matrix));
        CHECK_HR(advertised->GetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, &range));
        CHECK_HR(advertised->GetUINT32(MF_MT_VIDEO_PRIMARIES, &primaries));
        CHECK_HR(advertised->GetUINT32(MF_MT_TRANSFER_FUNCTION, &transfer));
        VERIFY(matrix == MFVideoTransferMatrix_BT709);
        VERIFY(range == MFNominalRange_16_235);
        VERIFY(primaries == MFVideoPrimaries_BT709);
        VERIFY(transfer == MFVideoTransFunc_709);
    }

    const VideoFormat f1080p60 = {1920, 1080, 60, 1};
    const VideoFormat f4k60 = {3840, 2160, 60, 1};

    // Default current media type must match 1920x1080 @ 60 fps.
    ComPtr<IMFMediaType> defaultType;
    CHECK_HR(handler->GetCurrentMediaType(&defaultType));
    VideoFormat defaultFmt{};
    VERIFY(matchSupportedFormat(defaultType.Get(), &defaultFmt, nullptr));
    VERIFY(defaultFmt == f1080p60);

    // Reject unsupported resolutions (including 720p and 480p).
    ComPtr<IMFMediaType> invalidType;
    CHECK_HR(MFCreateMediaType(&invalidType));
    CHECK_HR(invalidType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    CHECK_HR(invalidType->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    CHECK_HR(MFSetAttributeSize(invalidType.Get(), MF_MT_FRAME_SIZE, 640, 480));
    VERIFY(!matchSupportedFormat(invalidType.Get(), nullptr, nullptr));
    CHECK_HR(MFSetAttributeSize(invalidType.Get(), MF_MT_FRAME_SIZE, 1280, 720));
    VERIFY(!matchSupportedFormat(invalidType.Get(), nullptr, nullptr));

    // Create duplex test pipe.
    HANDLE pipe = CreateNamedPipeW(pipeName,
        PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
        1, 16 * 1024 * 1024, 4096, 0, nullptr);
    VERIFY(pipe != INVALID_HANDLE_VALUE);

    // Start with minimal 1080p60 media type (no colorimetry attributes).
    CHECK_HR(setMinimalFormat(pd.Get(), f1080p60));
    PROPVARIANT position{};
    CHECK_HR(source->Start(pd.Get(), nullptr, &position));
    PropVarGuard streamEvent;
    CHECK_HR(nextEvent(source.Get(), MENewStream, &streamEvent.value));
    VERIFY(streamEvent.value.vt == VT_UNKNOWN && streamEvent.value.punkVal != nullptr);
    ComPtr<IMFMediaStream2> stream;
    CHECK_HR(streamEvent.value.punkVal->QueryInterface(IID_PPV_ARGS(&stream)));
    CHECK_HR(nextEvent(source.Get(), MESourceStarted));
    CHECK_HR(nextEvent(stream.Get(), MEStreamStarted));

    // Expect black fallback before pipe connects.
    CHECK_HR(checkFrame(stream.Get(), f1080p60, 16, 128));

    VERIFY(ConnectNamedPipe(pipe, nullptr) || GetLastError() == ERROR_PIPE_CONNECTED);
    CHECK_HR(checkTargetRequest(pipe, f1080p60));

    // Mismatched 4K frame must be cleanly skipped without breaking sync.
    CHECK_HR(sendFrame(pipe, f4k60, 50, 50, false));
    Sleep(30);
    CHECK_HR(checkFrame(stream.Get(), f1080p60, 16, 128));

    // Fragmented valid 1080p60 frame.
    CHECK_HR(sendFrame(pipe, f1080p60, 90, 140, true));
    Sleep(40);
    CHECK_HR(checkFrame(stream.Get(), f1080p60, 90, 140));

    // Check high-res waitable timer pacing at 60 fps (15 frames ~ 250 ms).
    const ULONGLONG t0 = GetTickCount64();
    for (int i = 0; i < 15; ++i) {
        CHECK_HR(checkFrame(stream.Get(), f1080p60, 90, 140));
    }
    const ULONGLONG elapsedMs = GetTickCount64() - t0;
    printf("60 fps pacing check: 15 frames in %llu ms\n", static_cast<unsigned long long>(elapsedMs));
    VERIFY(elapsedMs >= 180 && elapsedMs <= 420);

    // Switch dynamically to 4K60 (Stop + Start with updated media type).
    CHECK_HR(source->Stop());
    CHECK_HR(nextEvent(stream.Get(), MEStreamStopped));
    CHECK_HR(nextEvent(source.Get(), MESourceStopped));
    // Re-create pipe server instance cleanly for fresh connect.
    CloseHandle(pipe);
    pipe = CreateNamedPipeW(pipeName,
        PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
        1, 16 * 1024 * 1024, 4096, 0, nullptr);
    VERIFY(pipe != INVALID_HANDLE_VALUE);

    CHECK_HR(setMinimalFormat(pd.Get(), f4k60));
    CHECK_HR(source->Start(pd.Get(), nullptr, &position));
    PropVarGuard streamEvent2;
    CHECK_HR(nextEvent(source.Get(), MENewStream, &streamEvent2.value));
    CHECK_HR(nextEvent(source.Get(), MESourceStarted));
    CHECK_HR(nextEvent(stream.Get(), MEStreamStarted));
    VERIFY(ConnectNamedPipe(pipe, nullptr) || GetLastError() == ERROR_PIPE_CONNECTED);
    CHECK_HR(checkTargetRequest(pipe, f4k60));
    CHECK_HR(sendFrame(pipe, f4k60, 110, 130, false));
    Sleep(50);
    CHECK_HR(checkFrame(stream.Get(), f4k60, 110, 130));

    // Disconnect -> black fallback.
    CloseHandle(pipe);
    Sleep(60);
    CHECK_HR(checkFrame(stream.Get(), f4k60, 16, 128));

    CHECK_HR(source->Stop());
    CHECK_HR(nextEvent(stream.Get(), MEStreamStopped));
    CHECK_HR(nextEvent(source.Get(), MESourceStopped));
    CHECK_HR(source->Shutdown());
    VERIFY(source->Start(pd.Get(), nullptr, &position) == MF_E_SHUTDOWN);
    return S_OK;
}

int main() {
    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED)) || FAILED(MFStartup(MF_VERSION))) return 1;
    HRESULT hr = run();
    if (SUCCEEDED(hr) && DllCanUnloadNow() != S_OK) hr = E_UNEXPECTED;
    printf("vaemCam source self-test HRESULT 0x%08lX\n", static_cast<unsigned long>(hr));
    MFShutdown();
    CoUninitialize();
    return FAILED(hr);
}
