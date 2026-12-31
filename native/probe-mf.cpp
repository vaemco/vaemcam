#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mftransform.h>
#include <mferror.h>
#include <objbase.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <iostream>
#include <iomanip>
#include <string>

#pragma comment(lib, "mfplat.lib")
#pragma comment(lib, "mfuuid.lib")
#pragma comment(lib, "ole32.lib")

static std::wstring GuidText(REFGUID value) {
    wchar_t buffer[64]{};
    StringFromGUID2(value, buffer, 64);
    return buffer;
}

static void EnumerateDecoder(const wchar_t* label, REFGUID subtype) {
    MFT_REGISTER_TYPE_INFO input{MFMediaType_Video, subtype};
    IMFActivate** activates = nullptr;
    UINT32 count = 0;
    const UINT32 flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
    HRESULT hr = MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, flags, &input, nullptr, &activates, &count);
    std::wcout << L"\nHardware decoder MFTs for " << label << L": ";
    if (FAILED(hr)) {
        std::wcout << L"enumeration failed (HRESULT 0x" << std::hex << std::uppercase
                   << static_cast<unsigned long>(hr) << std::dec << L")\n";
        return;
    }
    std::wcout << count << L"\n";
    for (UINT32 i = 0; i < count; ++i) {
        WCHAR* name = nullptr;
        UINT32 chars = 0;
        if (SUCCEEDED(activates[i]->GetAllocatedString(MFT_FRIENDLY_NAME_Attribute, &name, &chars))) {
            std::wcout << L"  " << name;
            CoTaskMemFree(name);
        } else {
            std::wcout << L"  (unnamed MFT)";
        }
        GUID clsid{};
        if (SUCCEEDED(activates[i]->GetGUID(MFT_TRANSFORM_CLSID_Attribute, &clsid)))
            std::wcout << L" [" << GuidText(clsid) << L"]";
        std::wcout << L"\n";
        activates[i]->Release();
    }
    CoTaskMemFree(activates);
}

static void EnumerateCameras() {
    IMFAttributes* attributes = nullptr;
    IMFActivate** devices = nullptr;
    UINT32 count = 0;
    HRESULT hr = MFCreateAttributes(&attributes, 1);
    if (SUCCEEDED(hr)) hr = attributes->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                                                MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID);
    if (SUCCEEDED(hr)) hr = MFEnumDeviceSources(attributes, &devices, &count);
    std::wcout << L"\nMedia Foundation camera sources currently enumerable: ";
    if (FAILED(hr)) {
        std::wcout << L"enumeration failed (HRESULT 0x" << std::hex << std::uppercase
                   << static_cast<unsigned long>(hr) << std::dec << L")\n";
    } else {
        std::wcout << count << L"\n";
        for (UINT32 i = 0; i < count; ++i) {
            WCHAR* name = nullptr;
            WCHAR* link = nullptr;
            UINT32 chars = 0;
            std::wcout << L"  ";
            if (SUCCEEDED(devices[i]->GetAllocatedString(MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &name, &chars))) {
                std::wcout << name;
                CoTaskMemFree(name);
            } else std::wcout << L"(unnamed camera)";
            if (SUCCEEDED(devices[i]->GetAllocatedString(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                                                         &link, &chars))) {
                std::wcout << L"\n    " << link;
                CoTaskMemFree(link);
            }
            std::wcout << L"\n";
            devices[i]->Release();
        }
        CoTaskMemFree(devices);
    }
    if (attributes) attributes->Release();
}

static void CheckVirtualCameraApi() {
    HMODULE module = LoadLibraryExW(L"mfsensorgroup.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) {
        std::wcout << L"\nMFCreateVirtualCamera export: unavailable (mfsensorgroup.dll could not be loaded)\n";
        return;
    }
    const bool present = GetProcAddress(module, "MFCreateVirtualCamera") != nullptr;
    std::wcout << L"\nMFCreateVirtualCamera export: " << (present ? L"present" : L"not found") << L"\n";
    FreeLibrary(module);
}

static const wchar_t* ProfileName(REFGUID profile) {
    if (IsEqualGUID(profile, D3D11_DECODER_PROFILE_H264_VLD_NOFGT)) return L"H.264 VLD";
    if (IsEqualGUID(profile, D3D11_DECODER_PROFILE_HEVC_VLD_MAIN)) return L"HEVC Main";
    if (IsEqualGUID(profile, D3D11_DECODER_PROFILE_HEVC_VLD_MAIN10)) return L"HEVC Main10";
    if (IsEqualGUID(profile, D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0)) return L"VP9 Profile 0";
    if (IsEqualGUID(profile, D3D11_DECODER_PROFILE_VP9_VLD_10BIT_PROFILE2)) return L"VP9 Profile 2 (10-bit)";
    constexpr GUID av1Profile0{0xb8be4ccb, 0xcf53, 0x46ba,
                               {0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a}};
    if (IsEqualGUID(profile, av1Profile0)) return L"AV1 Profile 0";
    return nullptr;
}

static void EnumerateD3D11DecodeProfiles() {
    IDXGIFactory1* factory = nullptr;
    HRESULT hr = CreateDXGIFactory1(IID_PPV_ARGS(&factory));
    std::wcout << L"\nD3D11 video decode profiles by adapter:\n";
    if (FAILED(hr)) {
        std::wcout << L"  DXGI factory creation failed (HRESULT 0x" << std::hex
                   << static_cast<unsigned long>(hr) << std::dec << L")\n";
        return;
    }
    for (UINT index = 0;; ++index) {
        IDXGIAdapter1* adapter = nullptr;
        if (factory->EnumAdapters1(index, &adapter) == DXGI_ERROR_NOT_FOUND) break;
        DXGI_ADAPTER_DESC1 desc{};
        adapter->GetDesc1(&desc);
        ID3D11Device* device = nullptr;
        ID3D11DeviceContext* context = nullptr;
        D3D_FEATURE_LEVEL level{};
        hr = D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                               D3D11_CREATE_DEVICE_VIDEO_SUPPORT, nullptr, 0,
                               D3D11_SDK_VERSION, &device, &level, &context);
        std::wcout << L"  " << desc.Description << L": ";
        if (FAILED(hr)) {
            std::wcout << L"D3D11 video device creation failed (HRESULT 0x" << std::hex
                       << static_cast<unsigned long>(hr) << std::dec << L")\n";
            adapter->Release();
            continue;
        }
        ID3D11VideoDevice* video = nullptr;
        hr = device->QueryInterface(IID_PPV_ARGS(&video));
        if (FAILED(hr)) {
            std::wcout << L"ID3D11VideoDevice unavailable\n";
        } else {
            UINT count = video->GetVideoDecoderProfileCount();
            bool found = false;
            for (UINT p = 0; p < count; ++p) {
                GUID profile{};
                if (FAILED(video->GetVideoDecoderProfile(p, &profile))) continue;
                const wchar_t* name = ProfileName(profile);
                if (!name) continue;
                found = true;
                BOOL nv12 = FALSE;
                BOOL p010 = FALSE;
                video->CheckVideoDecoderFormat(&profile, DXGI_FORMAT_NV12, &nv12);
                video->CheckVideoDecoderFormat(&profile, DXGI_FORMAT_P010, &p010);
                std::wcout << L"\n    " << name << L" (NV12 " << (nv12 ? L"yes" : L"no")
                           << L", P010 " << (p010 ? L"yes" : L"no") << L")";
            }
            if (!found) std::wcout << L"no matching H.264/HEVC/VP9/AV1 profiles";
            std::wcout << L"\n";
            video->Release();
        }
        if (context) context->Release();
        device->Release();
        adapter->Release();
    }
    factory->Release();
}

int wmain() {
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (FAILED(hr)) {
        std::wcerr << L"COM initialization failed: 0x" << std::hex << static_cast<unsigned long>(hr) << L"\n";
        return 2;
    }
    hr = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    if (FAILED(hr)) {
        std::wcerr << L"Media Foundation startup failed: 0x" << std::hex << static_cast<unsigned long>(hr) << L"\n";
        CoUninitialize();
        return 2;
    }
    std::wcout << L"Media Foundation hardware-decoder and camera enumeration\n"
               << L"This probe does not register, install, or remove devices.\n";
    EnumerateDecoder(L"H.264", MFVideoFormat_H264);
    EnumerateDecoder(L"HEVC", MFVideoFormat_HEVC);
    EnumerateDecoder(L"VP9", MFVideoFormat_VP90);
    EnumerateDecoder(L"AV1", MFVideoFormat_AV1);
    EnumerateD3D11DecodeProfiles();
    EnumerateCameras();
    CheckVirtualCameraApi();
    MFShutdown();
    CoUninitialize();
    return 0;
}

