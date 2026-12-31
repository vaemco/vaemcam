#pragma once
#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <wrl.h>
#include <array>
#include <cstdint>
#include <cstring>

using namespace Microsoft::WRL;

constexpr wchar_t sourceId[] = L"{92f4d485-1942-4f24-b1f3-627c6e69c421}";
#ifdef VAEMCAM_TEST
constexpr wchar_t pipeName[] = LR"(\\.\pipe\vaemcam-video-selftest-v2)";
#else
constexpr wchar_t pipeName[] = LR"(\\.\pipe\vaemcam-video-v2)";
#endif

constexpr DWORD maxVideoDimension = 4096;
constexpr DWORD maxVideoFps = 120;
constexpr LONGLONG hundredNsPerSec = 10000000LL;
constexpr LONGLONG staleFrameLimit = 5000000LL; // 500 ms

constexpr uint8_t frameMagic[4] = {'V', 'F', '0', '2'};
constexpr uint8_t targetMagic[4] = {'V', 'T', '0', '2'};

#pragma pack(push, 1)
struct FrameHeader {
    uint8_t magic[4];
    uint32_t width;
    uint32_t height;
    uint32_t fpsNum;
    uint32_t fpsDen;
    uint32_t payloadLen;
};

struct TargetRequest {
    uint8_t magic[4];
    uint32_t width;
    uint32_t height;
    uint32_t fpsNum;
    uint32_t fpsDen;
    uint32_t reserved;
};
#pragma pack(pop)

static_assert(sizeof(FrameHeader) == 24, "FrameHeader wire size must be 24 bytes");
static_assert(sizeof(TargetRequest) == 24, "TargetRequest wire size must be 24 bytes");

struct VideoFormat {
    DWORD width;
    DWORD height;
    DWORD fpsNum;
    DWORD fpsDen;

    constexpr bool operator==(const VideoFormat& other) const {
        return width == other.width && height == other.height &&
            fpsNum == other.fpsNum && fpsDen == other.fpsDen;
    }

    constexpr bool sameSize(const VideoFormat& other) const {
        return width == other.width && height == other.height;
    }

    constexpr bool operator!=(const VideoFormat& other) const {
        return !(*this == other);
    }
};

constexpr std::array<VideoFormat, 4> supportedFormats = {{
    {1920, 1080, 60, 1},
    {1920, 1080, 30, 1},
    {3840, 2160, 60, 1},
    {3840, 2160, 30, 1},
}};

constexpr size_t defaultFormatIndex = 0; // 1920x1080 @ 60 fps

inline bool nv12ByteSize(DWORD w, DWORD h, DWORD* outPixels, DWORD* outBytes) {
    if (w < 2 || h < 2 || w > maxVideoDimension || h > maxVideoDimension ||
        (w & 1) != 0 || (h & 1) != 0) {
        return false;
    }
    const uint64_t pixels = static_cast<uint64_t>(w) * static_cast<uint64_t>(h);
    const uint64_t bytes = pixels + pixels / 2;
    if (bytes > UINT32_MAX) return false;
    if (outPixels) *outPixels = static_cast<DWORD>(pixels);
    if (outBytes) *outBytes = static_cast<DWORD>(bytes);
    return true;
}

inline DWORD formatPixels(const VideoFormat& fmt) {
    return fmt.width * fmt.height;
}

inline DWORD formatFrameBytes(const VideoFormat& fmt) {
    return fmt.width * fmt.height * 3 / 2;
}

inline LONGLONG formatPeriod(const VideoFormat& fmt) {
    return hundredNsPerSec * static_cast<LONGLONG>(fmt.fpsDen) / static_cast<LONGLONG>(fmt.fpsNum);
}

inline bool validFrameHeader(const FrameHeader& hdr) {
    if (std::memcmp(hdr.magic, frameMagic, sizeof(frameMagic)) != 0) return false;
    if (hdr.fpsNum == 0 || hdr.fpsDen == 0) return false;
    if (static_cast<uint64_t>(hdr.fpsNum) > static_cast<uint64_t>(hdr.fpsDen) * maxVideoFps) {
        return false;
    }
    DWORD expectedBytes = 0;
    if (!nv12ByteSize(hdr.width, hdr.height, nullptr, &expectedBytes)) return false;
    return hdr.payloadLen == expectedBytes;
}

inline HRESULT createVideoMediaType(const VideoFormat& fmt, IMFMediaType** out) {
    if (!out) return E_POINTER;
    DWORD bytes = 0;
    if (!nv12ByteSize(fmt.width, fmt.height, nullptr, &bytes)) return E_INVALIDARG;
    ComPtr<IMFMediaType> type;
    HRESULT hr = MFCreateMediaType(&type);
    if (FAILED(hr)) return hr;
    if (FAILED(hr = type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video))) return hr;
    if (FAILED(hr = type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12))) return hr;
    if (FAILED(hr = MFSetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, fmt.width, fmt.height))) return hr;
    if (FAILED(hr = MFSetAttributeRatio(type.Get(), MF_MT_FRAME_RATE, fmt.fpsNum, fmt.fpsDen))) return hr;
    if (FAILED(hr = MFSetAttributeRatio(type.Get(), MF_MT_FRAME_RATE_RANGE_MIN, fmt.fpsNum, fmt.fpsDen))) return hr;
    if (FAILED(hr = MFSetAttributeRatio(type.Get(), MF_MT_FRAME_RATE_RANGE_MAX, fmt.fpsNum, fmt.fpsDen))) return hr;
    if (FAILED(hr = MFSetAttributeRatio(type.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_ALL_SAMPLES_INDEPENDENT, TRUE))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_FIXED_SIZE_SAMPLES, TRUE))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_SAMPLE_SIZE, bytes))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_DEFAULT_STRIDE, fmt.width))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235))) return hr;
    if (FAILED(hr = type->SetUINT32(MF_MT_VIDEO_CHROMA_SITING, MFVideoChromaSubsampling_MPEG2))) return hr;
    *out = type.Detach();
    return S_OK;
}

inline bool ratiosEqual(UINT32 numA, UINT32 denA, UINT32 numB, UINT32 denB) {
    if (denA == 0 || denB == 0) return false;
    return static_cast<uint64_t>(numA) * static_cast<uint64_t>(denB) ==
        static_cast<uint64_t>(numB) * static_cast<uint64_t>(denA);
}

inline bool matchSupportedFormat(IMFMediaType* candidate, VideoFormat* outFormat, size_t* outIndex) {
    if (!candidate) return false;
    GUID major{};
    GUID subtype{};
    if (FAILED(candidate->GetGUID(MF_MT_MAJOR_TYPE, &major)) || major != MFMediaType_Video) {
        return false;
    }
    if (FAILED(candidate->GetGUID(MF_MT_SUBTYPE, &subtype)) || subtype != MFVideoFormat_NV12) {
        return false;
    }
    UINT32 w = 0, h = 0;
    if (FAILED(MFGetAttributeSize(candidate, MF_MT_FRAME_SIZE, &w, &h))) {
        return false;
    }
    UINT32 fpsNum = 0, fpsDen = 0;
    const bool hasRate = SUCCEEDED(MFGetAttributeRatio(candidate, MF_MT_FRAME_RATE, &fpsNum, &fpsDen));
    UINT32 interlace = MFVideoInterlace_Progressive;
    if (SUCCEEDED(candidate->GetUINT32(MF_MT_INTERLACE_MODE, &interlace)) &&
        interlace != MFVideoInterlace_Progressive &&
        interlace != MFVideoInterlace_Unknown) {
        return false;
    }
    UINT32 parNum = 1, parDen = 1;
    if (SUCCEEDED(MFGetAttributeRatio(candidate, MF_MT_PIXEL_ASPECT_RATIO, &parNum, &parDen)) &&
        !ratiosEqual(parNum, parDen, 1, 1)) {
        return false;
    }
    for (size_t i = 0; i < supportedFormats.size(); ++i) {
        const auto& fmt = supportedFormats[i];
        if (fmt.width != w || fmt.height != h) continue;
        if (hasRate && !ratiosEqual(fpsNum, fpsDen, fmt.fpsNum, fmt.fpsDen)) continue;
        if (outFormat) *outFormat = fmt;
        if (outIndex) *outIndex = i;
        return true;
    }
    return false;
}

#define CHECK_HR(expr) do { HRESULT result_ = (expr); if (FAILED(result_)) return result_; } while (0)
