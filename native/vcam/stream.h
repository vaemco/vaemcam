#pragma once
#include "reader.h"
#include <ks.h>
#include <ksmedia.h>
#include <ksproxy.h>
#include <array>
#include <mutex>
#include <thread>

#ifndef CREATE_WAITABLE_TIMER_HIGH_RESOLUTION
#define CREATE_WAITABLE_TIMER_HIGH_RESOLUTION 0x00000002
#endif

template<class... Interfaces>
class Events : public RuntimeClass<RuntimeClassFlags<ClassicCom>, Interfaces..., FtmBase> {
public:
    ComPtr<IMFMediaEventQueue> events;
    STDMETHODIMP GetEvent(DWORD flags, IMFMediaEvent** event) override {
        return events->GetEvent(flags, event);
    }
    STDMETHODIMP BeginGetEvent(IMFAsyncCallback* callback, IUnknown* state) override {
        return events->BeginGetEvent(callback, state);
    }
    STDMETHODIMP EndGetEvent(IMFAsyncResult* result, IMFMediaEvent** event) override {
        return events->EndGetEvent(result, event);
    }
    STDMETHODIMP QueueEvent(MediaEventType type, REFGUID id, HRESULT status, const PROPVARIANT* value) override {
        return events->QueueEventParamVar(type, id, status, value);
    }
};

class Stream final : public Events<ChainInterfaces<IMFMediaStream2, IMFMediaStream, IMFMediaEventGenerator>> {
    std::mutex lock;
    ComPtr<IMFMediaSource> parent;
    MF_STREAM_STATE state = MF_STREAM_STATE_STOPPED;
    VideoFormat activeFormat = supportedFormats[defaultFormatIndex];
    uint64_t formatSeq = 1;
    std::array<ComPtr<IUnknown>, 16> tokens;
    size_t head = 0, count = 0;
    HANDLE stop = nullptr;
    HANDLE wake = nullptr;
    HANDLE timer = nullptr;
    std::thread worker;

    HRESULT emit(Reader& reader, const VideoFormat& fmt, LONGLONG now, IUnknown* token) {
        const DWORD bytes = formatFrameBytes(fmt);
        const LONGLONG period = formatPeriod(fmt);
        ComPtr<IMFSample> sample;
        ComPtr<IMFMediaBuffer> buffer;
        CHECK_HR(MFCreateSample(&sample));
        CHECK_HR(MFCreateMemoryBuffer(bytes, &buffer));
        BYTE* data = nullptr;
        CHECK_HR(buffer->Lock(&data, nullptr, nullptr));
        reader.copy(data, bytes, now);
        CHECK_HR(buffer->Unlock());
        CHECK_HR(buffer->SetCurrentLength(bytes));
        CHECK_HR(sample->AddBuffer(buffer.Get()));
        CHECK_HR(sample->SetSampleTime(now));
        CHECK_HR(sample->SetSampleDuration(period));
        if (token) CHECK_HR(sample->SetUnknown(MFSampleExtension_Token, token));
        return events->QueueEventParamUnk(MEMediaSample, GUID_NULL, S_OK, sample.Get());
    }

    void run(Reader& reader) {
        VideoFormat localFormat = supportedFormats[defaultFormatIndex];
        uint64_t localSeq = 0;
        LONGLONG baseTime = MFGetSystemTime();
        uint64_t frameIndex = 0;

        while (WaitForSingleObject(stop, 0) == WAIT_TIMEOUT) {
            {
                std::lock_guard guard(lock);
                if (formatSeq != localSeq) {
                    localFormat = activeFormat;
                    localSeq = formatSeq;
                    reader.setTarget(localFormat);
                    baseTime = MFGetSystemTime();
                    frameIndex = 0;
                }
            }
            reader.pump();
            const LONGLONG now = MFGetSystemTime();
            LONGLONG next = baseTime +
                static_cast<LONGLONG>(frameIndex) * hundredNsPerSec *
                static_cast<LONGLONG>(localFormat.fpsDen) /
                static_cast<LONGLONG>(localFormat.fpsNum);
            if (now >= next) {
                ++frameIndex;
                LONGLONG following = baseTime +
                    static_cast<LONGLONG>(frameIndex) * hundredNsPerSec *
                    static_cast<LONGLONG>(localFormat.fpsDen) /
                    static_cast<LONGLONG>(localFormat.fpsNum);
                if (following <= now) {
                    baseTime = now;
                    frameIndex = 1;
                    following = baseTime + formatPeriod(localFormat);
                }
                next = following;
                std::lock_guard guard(lock);
                if (count && state == MF_STREAM_STATE_RUNNING) {
                    auto token = std::move(tokens[head]);
                    head = (head + 1) % tokens.size();
                    --count;
                    HRESULT hr = emit(reader, localFormat, now, token.Get());
                    if (FAILED(hr)) QueueEvent(MEError, GUID_NULL, hr, nullptr);
                }
            }
            const LONGLONG remaining = next - MFGetSystemTime();
            if (remaining > 0) {
                HANDLE waits[4];
                DWORD waitCount = 0;
                waits[waitCount++] = stop;
                waits[waitCount++] = wake;
                if (HANDLE ready = reader.ready()) waits[waitCount++] = ready;
                DWORD timeoutMs = INFINITE;
                if (timer) {
                    LARGE_INTEGER due{};
                    due.QuadPart = -remaining;
                    if (SetWaitableTimer(timer, &due, 0, nullptr, nullptr, FALSE)) {
                        waits[waitCount++] = timer;
                    } else {
                        timeoutMs = static_cast<DWORD>((remaining + 9999) / 10000);
                    }
                } else {
                    timeoutMs = static_cast<DWORD>((remaining + 9999) / 10000);
                }
                WaitForMultipleObjects(waitCount, waits, FALSE, timeoutMs);
            }
        }
    }

public:
    ComPtr<IMFStreamDescriptor> descriptor;
    std::array<ComPtr<IMFMediaType>, supportedFormats.size()> types;

    HRESULT init() {
        CHECK_HR(MFCreateEventQueue(&events));
        std::array<IMFMediaType*, supportedFormats.size()> rawTypes{};
        for (size_t i = 0; i < supportedFormats.size(); ++i) {
            CHECK_HR(createVideoMediaType(supportedFormats[i], &types[i]));
            rawTypes[i] = types[i].Get();
        }
        CHECK_HR(MFCreateStreamDescriptor(0, static_cast<DWORD>(rawTypes.size()), rawTypes.data(), &descriptor));
        ComPtr<IMFMediaTypeHandler> handler;
        CHECK_HR(descriptor->GetMediaTypeHandler(&handler));
        CHECK_HR(handler->SetCurrentMediaType(types[defaultFormatIndex].Get()));
        CHECK_HR(descriptor->SetGUID(MF_DEVICESTREAM_STREAM_CATEGORY, PINNAME_VIDEO_CAPTURE));
        CHECK_HR(descriptor->SetUINT32(MF_DEVICESTREAM_STREAM_ID, 0));
        CHECK_HR(descriptor->SetUINT32(MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES, MFFrameSourceTypes_Color));
        CHECK_HR(descriptor->SetUINT32(MF_DEVICESTREAM_FRAMESERVER_SHARED, TRUE));
        stop = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        if (!stop) return HRESULT_FROM_WIN32(GetLastError());
        wake = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (!wake) return HRESULT_FROM_WIN32(GetLastError());
        timer = CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS);
        return S_OK;
    }

    ~Stream() {
        if (timer) CloseHandle(timer);
        if (wake) CloseHandle(wake);
        if (stop) CloseHandle(stop);
    }

    // Only the owning source starts and joins the worker, serialized by its lock.
    HRESULT begin(IMFMediaSource* source, const VideoFormat& fmt, size_t formatIndex) {
        if (formatIndex >= types.size()) return E_INVALIDARG;
        ComPtr<IMFMediaTypeHandler> handler;
        CHECK_HR(descriptor->GetMediaTypeHandler(&handler));
        CHECK_HR(handler->SetCurrentMediaType(types[formatIndex].Get()));
        {
            std::lock_guard guard(lock);
            parent = source;
            state = MF_STREAM_STATE_RUNNING;
            if (fmt != activeFormat || !worker.joinable()) {
                activeFormat = fmt;
                ++formatSeq;
            }
        }
        if (!worker.joinable()) {
            ResetEvent(stop);
            try {
                auto reader = std::make_unique<Reader>();
                reader->setTarget(fmt);
                worker = std::thread([this, reader = std::move(reader)] {
                    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
                    if (SUCCEEDED(hr)) {
                        run(*reader);
                        CoUninitialize();
                    } else {
                        QueueEvent(MEError, GUID_NULL, hr, nullptr);
                    }
                });
            } catch (...) {
                return E_OUTOFMEMORY;
            }
        } else {
            SetEvent(wake);
        }
        return S_OK;
    }

    void end(bool shutdown) {
        if (worker.joinable()) {
            SetEvent(stop);
            SetEvent(wake);
            worker.join();
        }
        std::lock_guard guard(lock);
        state = MF_STREAM_STATE_STOPPED;
        tokens = {};
        head = count = 0;
        if (shutdown) {
            parent.Reset();
            events->Shutdown();
        }
    }

    STDMETHODIMP GetMediaSource(IMFMediaSource** out) override {
        if (!out) return E_POINTER;
        std::lock_guard guard(lock);
        return parent ? parent.CopyTo(out) : MF_E_SHUTDOWN;
    }
    STDMETHODIMP GetStreamDescriptor(IMFStreamDescriptor** out) override {
        if (!out) return E_POINTER;
        return descriptor.CopyTo(out);
    }
    STDMETHODIMP RequestSample(IUnknown* token) override {
        std::lock_guard guard(lock);
        if (state != MF_STREAM_STATE_RUNNING) return MF_E_INVALIDREQUEST;
        if (count == tokens.size()) return MF_E_NOTACCEPTING;
        tokens[(head + count) % tokens.size()] = token;
        ++count;
        return S_OK;
    }
    STDMETHODIMP GetStreamState(MF_STREAM_STATE* out) override {
        if (!out) return E_POINTER;
        std::lock_guard guard(lock);
        *out = state;
        return S_OK;
    }
    STDMETHODIMP SetStreamState(MF_STREAM_STATE value) override {
        std::lock_guard guard(lock);
        if (value != MF_STREAM_STATE_RUNNING && value != MF_STREAM_STATE_STOPPED &&
            value != MF_STREAM_STATE_PAUSED) return E_INVALIDARG;
        state = value;
        if (value == MF_STREAM_STATE_STOPPED) {
            tokens = {};
            head = count = 0;
        }
        return S_OK;
    }
};
