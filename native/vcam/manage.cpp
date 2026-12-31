#include "camera.h"
#include <mfvirtualcamera.h>
#include <mfreadwrite.h>
#include <cstdio>
#include <cstdlib>

static HRESULT manage(bool install) {
    ComPtr<IMFVirtualCamera> camera;
    CHECK_HR(MFCreateVirtualCamera(MFVirtualCameraType_SoftwareCameraSource,
        MFVirtualCameraLifetime_System, MFVirtualCameraAccess_CurrentUser,
        L"vaemCam", sourceId, nullptr, 0, &camera));
    HRESULT hr = install ? camera->Start(nullptr) : camera->Remove();
    camera->Shutdown();
    return hr;
}

static HRESULT readCamera(IMFActivate* activate, const VideoFormat& fmt) {
    ComPtr<IMFMediaSource> source;
    CHECK_HR(activate->ActivateObject(IID_PPV_ARGS(&source)));
    struct Shutdown {
        IMFMediaSource* source;
        ~Shutdown() { source->Shutdown(); }
    } shutdown{source.Get()};
    ComPtr<IMFSourceReader> reader;
    CHECK_HR(MFCreateSourceReaderFromMediaSource(source.Get(), nullptr, &reader));

    for (DWORD idx = 0; idx < 32; ++idx) {
        ComPtr<IMFMediaType> nativeType;
        if (FAILED(reader->GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, idx, &nativeType))) {
            break;
        }
        UINT32 w = 0, h = 0, num = 0, den = 1;
        MFGetAttributeSize(nativeType.Get(), MF_MT_FRAME_SIZE, &w, &h);
        MFGetAttributeRatio(nativeType.Get(), MF_MT_FRAME_RATE, &num, &den);
        printf("  Advertised[%lu]: %ux%u @ %u/%u fps\n",
            static_cast<unsigned long>(idx), w, h, num, den);
    }

    ComPtr<IMFMediaType> type;
    CHECK_HR(MFCreateMediaType(&type));
    CHECK_HR(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    CHECK_HR(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    CHECK_HR(MFSetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, fmt.width, fmt.height));
    CHECK_HR(MFSetAttributeRatio(type.Get(), MF_MT_FRAME_RATE, fmt.fpsNum, fmt.fpsDen));
    CHECK_HR(reader->SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, nullptr, type.Get()));

    const DWORD expectedPixels = formatPixels(fmt);
    const DWORD expectedBytes = formatFrameBytes(fmt);
    unsigned count = 0, nonBlack = 0;
    const ULONGLONG startMs = GetTickCount64();
    for (unsigned attempt = 0; count < 60 && attempt < 180; ++attempt) {
        ComPtr<IMFSample> sample;
        DWORD flags = 0;
        CHECK_HR(reader->ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0, nullptr, &flags, nullptr, &sample));
        if (flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_ENDOFSTREAM)) return E_FAIL;
        if (!sample) continue;
        ComPtr<IMFMediaBuffer> buffer;
        CHECK_HR(sample->ConvertToContiguousBuffer(&buffer));
        BYTE* data = nullptr;
        DWORD length = 0;
        CHECK_HR(buffer->Lock(&data, nullptr, &length));
        if (length >= expectedBytes) {
            for (DWORD i = 0; i < expectedPixels; i += 127) {
                if (data[i] > 20) {
                    ++nonBlack;
                    break;
                }
            }
        }
        CHECK_HR(buffer->Unlock());
        if (length < expectedBytes) return MF_E_BUFFERTOOSMALL;
        ++count;
    }
    const double elapsedSec = static_cast<double>(GetTickCount64() - startMs) / 1000.0;
    const double achievedFps = elapsedSec > 0.0 ? static_cast<double>(count) / elapsedSec : 0.0;
    printf("vaemCam %lux%lu@%lu/%lu NV12: %u frames in %.2fs (%.1f fps), %u with sampled luma above 20\n",
        static_cast<unsigned long>(fmt.width),
        static_cast<unsigned long>(fmt.height),
        static_cast<unsigned long>(fmt.fpsNum),
        static_cast<unsigned long>(fmt.fpsDen),
        count, elapsedSec, achievedFps, nonBlack);
    return count == 60 ? S_OK : E_FAIL;
}

static HRESULT test(const VideoFormat& fmt) {
    ComPtr<IMFAttributes> attrs;
    CHECK_HR(MFCreateAttributes(&attrs, 1));
    CHECK_HR(attrs->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID));
    IMFActivate** devices = nullptr;
    UINT32 count = 0;
    CHECK_HR(MFEnumDeviceSources(attrs.Get(), &devices, &count));
    HRESULT hr = HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    for (UINT32 i = 0; i < count; ++i) {
        WCHAR name[256]{};
        if (SUCCEEDED(devices[i]->GetString(MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, name, 256, nullptr))
            && (!wcscmp(name, L"vaemCam") || !wcsncmp(name, L"vaemCam ", 8))) {
            hr = readCamera(devices[i], fmt);
        }
        devices[i]->Release();
    }
    CoTaskMemFree(devices);
    return hr;
}

int wmain(int argc, wchar_t** argv) {
    VideoFormat fmt = supportedFormats[defaultFormatIndex];
    const bool isTest = argc >= 2 && !wcscmp(argv[1], L"test");
    if (isTest && argc == 5) {
        fmt.width = static_cast<DWORD>(_wtoi(argv[2]));
        fmt.height = static_cast<DWORD>(_wtoi(argv[3]));
        fmt.fpsNum = static_cast<DWORD>(_wtoi(argv[4]));
        fmt.fpsDen = 1;
        DWORD ignored = 0;
        if (!nv12ByteSize(fmt.width, fmt.height, nullptr, &ignored) || fmt.fpsNum == 0 || fmt.fpsNum > maxVideoFps) {
            puts("Invalid format arguments.");
            return 2;
        }
    } else if (argc != 2 || (wcscmp(argv[1], L"install") && wcscmp(argv[1], L"remove") && !isTest)) {
        puts("Usage: vaemcam-camera.exe install|remove|test [width height fps]");
        return 2;
    }
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (SUCCEEDED(hr)) {
        hr = MFStartup(MF_VERSION);
        if (SUCCEEDED(hr)) {
            hr = isTest ? test(fmt) : manage(!wcscmp(argv[1], L"install"));
            MFShutdown();
        }
        CoUninitialize();
    }
    printf("Camera operation HRESULT 0x%08lX\n", static_cast<unsigned long>(hr));
    return FAILED(hr);
}
