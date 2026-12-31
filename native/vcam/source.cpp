#include "stream.h"
#ifndef VAEMCAM_TEST
#pragma comment(linker, "/EXPORT:DllGetClassObject")
#pragma comment(linker, "/EXPORT:DllCanUnloadNow")
#endif

class Source final : public Events<ChainInterfaces<IMFMediaSourceEx, IMFMediaSource, IMFMediaEventGenerator>,
    IMFGetService, IKsControl, IMFSampleAllocatorControl> {
    std::mutex lock;
    ComPtr<Stream> stream;
    ComPtr<IMFAttributes> attrs;
    ComPtr<IMFPresentationDescriptor> presentation;
    bool running = false;
public:
    HRESULT init(IMFAttributes* context) {
        CHECK_HR(MFCreateEventQueue(&events));
        CHECK_HR(MFCreateAttributes(&attrs, 4));
        if (context) CHECK_HR(context->CopyAllItems(attrs.Get()));
        CHECK_HR(attrs->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID));
        stream = Make<Stream>();
        if (!stream) return E_OUTOFMEMORY;
        CHECK_HR(stream->init());
        IMFStreamDescriptor* streams[] = {stream->descriptor.Get()};
        CHECK_HR(MFCreatePresentationDescriptor(1, streams, &presentation));
        return presentation->SelectStream(0);
    }
    STDMETHODIMP GetCharacteristics(DWORD* out) override {
        if (!out) return E_POINTER;
        *out = MFMEDIASOURCE_IS_LIVE;
        return S_OK;
    }
    STDMETHODIMP CreatePresentationDescriptor(IMFPresentationDescriptor** out) override {
        if (!out) return E_POINTER;
        std::lock_guard guard(lock);
        return stream ? presentation->Clone(out) : MF_E_SHUTDOWN;
    }
    STDMETHODIMP Start(IMFPresentationDescriptor* pd, const GUID* format, const PROPVARIANT* position) override {
        if (!pd || !position) return E_INVALIDARG;
        if (format && *format != GUID_NULL) return MF_E_UNSUPPORTED_TIME_FORMAT;
        std::lock_guard guard(lock);
        if (!stream) return MF_E_SHUTDOWN;
        ComPtr<IMFStreamDescriptor> sd;
        BOOL selected = FALSE;
        DWORD id = 0;
        CHECK_HR(pd->GetStreamDescriptorByIndex(0, &selected, &sd));
        CHECK_HR(sd->GetStreamIdentifier(&id));
        if (!selected || id) return MF_E_INVALIDSTREAMNUMBER;
        ComPtr<IMFMediaTypeHandler> handler;
        ComPtr<IMFMediaType> type;
        CHECK_HR(sd->GetMediaTypeHandler(&handler));
        CHECK_HR(handler->GetCurrentMediaType(&type));
        VideoFormat matched{};
        size_t matchedIndex = 0;
        if (!matchSupportedFormat(type.Get(), &matched, &matchedIndex)) {
            return MF_E_INVALIDMEDIATYPE;
        }
        CHECK_HR(stream->begin(this, matched, matchedIndex));
        PROPVARIANT timestamp{};
        timestamp.vt = VT_I8;
        timestamp.hVal.QuadPart = MFGetSystemTime();
        auto event = running ? MEUpdatedStream : MENewStream;
        running = true;
        CHECK_HR(events->QueueEventParamUnk(event, GUID_NULL, S_OK, static_cast<IMFMediaStream*>(stream.Get())));
        CHECK_HR(stream->QueueEvent(MEStreamStarted, GUID_NULL, S_OK, &timestamp));
        return QueueEvent(MESourceStarted, GUID_NULL, S_OK, &timestamp);
    }
    STDMETHODIMP Stop() override {
        std::lock_guard guard(lock);
        if (!stream) return MF_E_SHUTDOWN;
        running = false;
        stream->end(false);
        CHECK_HR(stream->QueueEvent(MEStreamStopped, GUID_NULL, S_OK, nullptr));
        return QueueEvent(MESourceStopped, GUID_NULL, S_OK, nullptr);
    }
    STDMETHODIMP Pause() override { return MF_E_INVALID_STATE_TRANSITION; }
    STDMETHODIMP Shutdown() override {
        std::lock_guard guard(lock);
        if (!stream) return MF_E_SHUTDOWN;
        stream->end(true);
        stream.Reset();
        return events->Shutdown();
    }
    STDMETHODIMP GetSourceAttributes(IMFAttributes** out) override {
        if (!out) return E_POINTER;
        return attrs.CopyTo(out);
    }
    STDMETHODIMP GetStreamAttributes(DWORD id, IMFAttributes** out) override {
        if (!out) return E_POINTER;
        std::lock_guard guard(lock);
        if (!stream) return MF_E_SHUTDOWN;
        return id ? MF_E_INVALIDSTREAMNUMBER : stream->descriptor.CopyTo(out);
    }
    STDMETHODIMP SetD3DManager(IUnknown*) override { return E_NOTIMPL; }
    STDMETHODIMP GetService(REFGUID, REFIID, void** out) override {
        if (out) *out = nullptr;
        return MF_E_UNSUPPORTED_SERVICE;
    }
    STDMETHODIMP SetDefaultAllocator(DWORD id, IUnknown*) override {
        return id ? MF_E_INVALIDSTREAMNUMBER : S_OK;
    }
    STDMETHODIMP GetAllocatorUsage(DWORD id, DWORD* input, MFSampleAllocatorUsage* usage) override {
        if (id) return MF_E_INVALIDSTREAMNUMBER;
        if (!input || !usage) return E_POINTER;
        *input = 0;
        *usage = MFSampleAllocatorUsage_UsesCustomAllocator;
        return S_OK;
    }
    STDMETHODIMP KsProperty(PKSPROPERTY, ULONG, void*, ULONG, ULONG*) noexcept override { return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND); }
    STDMETHODIMP KsMethod(PKSMETHOD, ULONG, void*, ULONG, ULONG*) noexcept override { return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND); }
    STDMETHODIMP KsEvent(PKSEVENT, ULONG, void*, ULONG, ULONG*) noexcept override { return HRESULT_FROM_WIN32(ERROR_SET_NOT_FOUND); }
};

class Activation final : public RuntimeClass<RuntimeClassFlags<ClassicCom>, ChainInterfaces<IMFActivate, IMFAttributes>, FtmBase> {
public:
    ComPtr<IMFAttributes> attrs;
    STDMETHODIMP ActivateObject(REFIID iid, void** out) override {
        if (!out) return E_POINTER;
        auto source = Make<Source>();
        if (!source) return E_OUTOFMEMORY;
        CHECK_HR(source->init(attrs.Get()));
        return source.CopyTo(iid, out);
    }
    STDMETHODIMP ShutdownObject() override { return E_NOTIMPL; }
    STDMETHODIMP DetachObject() override { return E_NOTIMPL; }
#define FORWARD(name, args, call) STDMETHODIMP name args override { return attrs->name call; }
    FORWARD(GetItem, (REFGUID k, PROPVARIANT* v), (k,v))
    FORWARD(GetItemType, (REFGUID k, MF_ATTRIBUTE_TYPE* v), (k,v))
    FORWARD(CompareItem, (REFGUID k, REFPROPVARIANT v, BOOL* b), (k,v,b))
    FORWARD(Compare, (IMFAttributes* a, MF_ATTRIBUTES_MATCH_TYPE t, BOOL* b), (a,t,b))
    FORWARD(GetUINT32, (REFGUID k, UINT32* v), (k,v))
    FORWARD(GetUINT64, (REFGUID k, UINT64* v), (k,v))
    FORWARD(GetDouble, (REFGUID k, double* v), (k,v))
    FORWARD(GetGUID, (REFGUID k, GUID* v), (k,v))
    FORWARD(GetStringLength, (REFGUID k, UINT32* n), (k,n))
    FORWARD(GetString, (REFGUID k, LPWSTR v, UINT32 n, UINT32* s), (k,v,n,s))
    FORWARD(GetAllocatedString, (REFGUID k, LPWSTR* v, UINT32* n), (k,v,n))
    FORWARD(GetBlobSize, (REFGUID k, UINT32* n), (k,n))
    FORWARD(GetBlob, (REFGUID k, UINT8* v, UINT32 n, UINT32* s), (k,v,n,s))
    FORWARD(GetAllocatedBlob, (REFGUID k, UINT8** v, UINT32* n), (k,v,n))
    FORWARD(GetUnknown, (REFGUID k, REFIID i, void** v), (k,i,v))
    FORWARD(SetItem, (REFGUID k, REFPROPVARIANT v), (k,v))
    FORWARD(DeleteItem, (REFGUID k), (k))
    FORWARD(DeleteAllItems, (), ())
    FORWARD(SetUINT32, (REFGUID k, UINT32 v), (k,v))
    FORWARD(SetUINT64, (REFGUID k, UINT64 v), (k,v))
    FORWARD(SetDouble, (REFGUID k, double v), (k,v))
    FORWARD(SetGUID, (REFGUID k, REFGUID v), (k,v))
    FORWARD(SetString, (REFGUID k, LPCWSTR v), (k,v))
    FORWARD(SetBlob, (REFGUID k, const UINT8* v, UINT32 n), (k,v,n))
    FORWARD(SetUnknown, (REFGUID k, IUnknown* v), (k,v))
    FORWARD(LockStore, (), ())
    FORWARD(UnlockStore, (), ())
    FORWARD(GetCount, (UINT32* n), (n))
    FORWARD(GetItemByIndex, (UINT32 i, GUID* k, PROPVARIANT* v), (i,k,v))
    FORWARD(CopyAllItems, (IMFAttributes* a), (a))
#undef FORWARD
};

class Factory final : public RuntimeClass<RuntimeClassFlags<ClassicCom>, IClassFactory> {
public:
    STDMETHODIMP CreateInstance(IUnknown* outer, REFIID iid, void** out) override {
        if (!out) return E_POINTER;
        if (outer) return CLASS_E_NOAGGREGATION;
        auto activation = Make<Activation>();
        if (!activation) return E_OUTOFMEMORY;
        CHECK_HR(MFCreateAttributes(&activation->attrs, 4));
        if (iid == __uuidof(IMFMediaSource) || iid == __uuidof(IMFMediaSourceEx))
            return activation->ActivateObject(iid, out);
        return activation.CopyTo(iid, out);
    }
    STDMETHODIMP LockServer(BOOL on) override {
        auto& module = Module<InProc>::GetModule();
        if (on) module.IncrementObjectCount();
        else module.DecrementObjectCount();
        return S_OK;
    }
};

extern "C" HRESULT WINAPI DllGetClassObject(REFCLSID clsid, REFIID iid, void** out) {
    if (!out) return E_POINTER;
    CLSID expected;
    CHECK_HR(CLSIDFromString(sourceId, &expected));
    if (expected != clsid) return CLASS_E_CLASSNOTAVAILABLE;
    Module<InProc>::GetModule();
    auto factory = Make<Factory>();
    return factory ? factory.CopyTo(iid, out) : E_OUTOFMEMORY;
}

extern "C" HRESULT WINAPI DllCanUnloadNow() {
    return Module<InProc>::GetModule().GetObjectCount() ? S_FALSE : S_OK;
}
