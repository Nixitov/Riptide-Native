//! Binding records and signature claims.
//!
//! A name is not a contract. An import routed to our implementation must carry
//! the signature the implementation was checked against. The PE carries the
//! name/ordinal, not the arity, so the claim is a hand-checked statement about
//! the implementation, with its source. No claim means no HLE route: the
//! loader falls through to the host export or records a failure.

/// The symbol as the image names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Symbol {
    Name(String),
    Ordinal(u16),
}

impl std::fmt::Display for Symbol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Symbol::Name(name) => f.write_str(name),
            Symbol::Ordinal(ordinal) => write!(f, "#{ordinal}"),
        }
    }
}

/// Who provides the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provenance {
    Ours,
    Host,
    Title,
    Stub,
}

/// The calling convention of the implementation. Windows x64 has one system
/// convention; the field is explicit so a later port cannot silently claim a
/// different one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Convention {
    System,
}

/// The signature an HLE implementation was checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignatureClaim {
    pub function: &'static str,
    pub arity: u8,
    pub convention: Convention,
    /// Where the check is written down, e.g. the Microsoft/Winsock prototype
    /// and the date it was compared by hand.
    pub checked_by: &'static str,
}

/// The claims we have checked so far. Extend one entry at a time; an import
/// with no entry is not routed to HLE.
pub const CLAIMS: &[SignatureClaim] = &[
    SignatureClaim {
        function: "XMemAlloc",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemAlloc(size_t, uint64_t) -> void*; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemFree",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemFree(void*, uint64_t); victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemAllocDefault",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemAllocDefault(size_t, uint64_t) -> void*; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemFreeDefault",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemFreeDefault(void*, uint64_t); victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemIsToolsMemAvailable",
        arity: 0,
        convention: Convention::System,
        checked_by: "XMemIsToolsMemAvailable() -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemAllocatePhysicalPages",
        arity: 3,
        convention: Convention::System,
        checked_by: "XMemAllocatePhysicalPages(uint64_t, size_t*, size_t*) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemFreePhysicalPages",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemFreePhysicalPages(size_t, const size_t*) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemMapPhysicalPages",
        arity: 3,
        convention: Convention::System,
        checked_by: "XMemMapPhysicalPages(void*, size_t, const size_t*) -> void*; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemMapPhysicalPagesScatter",
        arity: 3,
        convention: Convention::System,
        checked_by: "XMemMapPhysicalPagesScatter(void* const*, size_t, const size_t*) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemVirtualAlloc",
        arity: 5,
        convention: Convention::System,
        checked_by: "XMemVirtualAlloc(void*, size_t, uint32_t, uint64_t, uint32_t) -> void*; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemVirtualQuery",
        arity: 3,
        convention: Convention::System,
        checked_by: "XMemVirtualQuery(HANDLE, const void*, BasicInformation*) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemGetWorkingSetStatistics",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemGetWorkingSetStatistics(uint32_t, WorkingSet*) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XMemTransferMemory",
        arity: 2,
        convention: Convention::System,
        checked_by: "XMemTransferMemory(uint32_t, size_t) -> BOOL; victory-hle xmem.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "D3D12SerializeVersionedRootSignature",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT D3D12SerializeVersionedRootSignature(const D3D12_VERSIONED_ROOT_SIGNATURE_DESC*, ID3DBlob**, ID3DBlob**); three arguments observed at the run 87 throw; our d3d12_xs export drops the console flags in 0xff00_0000 (translator victory-gpu/src/root.rs CONSOLE_FLAGS) and forwards to host d3d12.dll; host export checked 2026-12-02",
    },
    SignatureClaim {
        function: "WinHttpConnect",
        arity: 4,
        convention: Convention::System,
        checked_by: "HINTERNET WinHttpConnect(HINTERNET, LPCWSTR, INTERNET_PORT, DWORD); winhttp.h; the loader replaces only this import to refuse submit.backtrace.io and forwards every other host to WINHTTP.dll; host export checked 2026-12-02",
    },
    SignatureClaim {
        function: "VirtualAlloc",
        arity: 4,
        convention: Convention::System,
        checked_by: "LPVOID VirtualAlloc(LPVOID, SIZE_T, DWORD, DWORD); memoryapi.h; the loader retries without MEM_LARGE_PAGES when the host refuses the large-page request; hand-checked 2026-12-04",
    },
    SignatureClaim {
        function: "D3D12ConfigureVirtualMemoryX",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT D3D12ConfigureVirtualMemoryX(D3D12_VIRTUAL_MEMORY_CONFIG*); victory-gpu device.rs:197-230; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "D3D12XboxCreateDevice",
        arity: 4,
        convention: Convention::System,
        checked_by: "HRESULT D3D12XboxCreateDevice(const void* adapter, const uint32_t* parameters, const IID* iid, void** out); victory-gpu device.rs:125-180; ADR 0012; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "LoadLibraryExW",
        arity: 3,
        convention: Convention::System,
        checked_by: "HMODULE LoadLibraryExW(LPCWSTR, HANDLE, DWORD); victory-hle kernel.rs:107-140; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "LoadLibraryExA",
        arity: 3,
        convention: Convention::System,
        checked_by: "HMODULE LoadLibraryExA(LPCSTR, HANDLE, DWORD); victory-hle kernel.rs:107-140; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "LoadLibraryW",
        arity: 1,
        convention: Convention::System,
        checked_by: "HMODULE LoadLibraryW(LPCWSTR); victory-hle kernel.rs:147-149; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "LoadLibraryA",
        arity: 1,
        convention: Convention::System,
        checked_by: "HMODULE LoadLibraryA(LPCSTR); victory-hle kernel.rs:143-145; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "GetProcAddress",
        arity: 2,
        convention: Convention::System,
        checked_by: "FARPROC GetProcAddress(HMODULE, LPCSTR); victory-hle kernel.rs:151-178; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "GetModuleHandleW",
        arity: 1,
        convention: Convention::System,
        checked_by: "HMODULE GetModuleHandleW(LPCWSTR); victory-hle kernel.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "GetModuleHandleA",
        arity: 1,
        convention: Convention::System,
        checked_by: "HMODULE GetModuleHandleA(LPCSTR); victory-hle kernel.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "FreeLibrary",
        arity: 1,
        convention: Convention::System,
        checked_by: "BOOL FreeLibrary(HMODULE); victory-hle kernel.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "QueryApiImpl",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT QueryApiImpl(const GUID* provider, const GUID* iid, void** out); victory-hle xgameruntime.rs:222-261; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "InitializeApiImpl",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT InitializeApiImpl(uint64_t version, uint64_t build); victory-hle xgameruntime.rs:193-196; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "InitializeApiImplEx",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT InitializeApiImplEx(uint64_t version, uint64_t build, uint64_t flags); victory-hle xgameruntime.rs:198-201; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "InitializeApiImplEx2",
        arity: 4,
        convention: Convention::System,
        checked_by: "HRESULT InitializeApiImplEx2(uint64_t version, uint64_t build, uint64_t flags, const void* options); victory-hle xgameruntime.rs:206-214; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "UninitializeApiImpl",
        arity: 0,
        convention: Convention::System,
        checked_by: "void UninitializeApiImpl(); victory-hle xgameruntime.rs:216-218; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XErrorReport",
        arity: 2,
        convention: Convention::System,
        checked_by: "void XErrorReport(HRESULT hr, const char* message); victory-hle xgameruntime.rs:263-271; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XGSuggestSwizzleMode",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT XGSuggestSwizzleMode(const ResourceDesc*, uint32_t flags, uint32_t* layout); victory-hle xg.rs:72-86; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XGCreateTextureComputer",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT XGCreateTextureComputer(const ResourceDesc*, TextureComputer** out); victory-hle xg.rs:104-135; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "DStorageGetFactory",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT DStorageGetFactory(const GUID* iid, void** out); dstorage.rs:38-64; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageFactory.CreateStatusArray",
        arity: 5,
        convention: Convention::System,
        checked_by: "HRESULT CreateStatusArray(this, uint32_t capacity, const char* name, const GUID* iid, void** out); dstorage.rs:164-185, 267; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageFactory.CreateQueue",
        arity: 4,
        convention: Convention::System,
        checked_by: "HRESULT CreateQueue(this, const QueueDesc* desc, const GUID* iid, void** out); dstorage.rs:187-231, 272; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.AddRef",
        arity: 1,
        convention: Convention::System,
        checked_by: "uint32_t AddRef(this); dstorage.rs:89-92, 2013; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.Release",
        arity: 1,
        convention: Convention::System,
        checked_by: "uint32_t Release(this); dstorage.rs:94-102, 2014; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.EnqueueRequest",
        arity: 2,
        convention: Convention::System,
        checked_by: "void EnqueueRequest(this, const Request* request); dstorage.rs:1218-1249, 1503-1509, 2015; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.EnqueueStatus",
        arity: 3,
        convention: Convention::System,
        checked_by: "void EnqueueStatus(this, StatusArray* array, uint32_t index); dstorage.rs:1512-1533, 2016; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.Submit",
        arity: 1,
        convention: Convention::System,
        checked_by: "void Submit(this); dstorage.rs:1594-1609, 2018; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageQueue.Close",
        arity: 1,
        convention: Convention::System,
        checked_by: "void Close(this); dstorage.rs:1611-1617, 2020; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageStatusArray.AddRef",
        arity: 1,
        convention: Convention::System,
        checked_by: "uint32_t AddRef(this); dstorage.rs:89-92, 543; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageStatusArray.Release",
        arity: 1,
        convention: Convention::System,
        checked_by: "uint32_t Release(this); dstorage.rs:94-102, 544; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageStatusArray.IsComplete",
        arity: 2,
        convention: Convention::System,
        checked_by: "bool IsComplete(this, uint32_t index); dstorage.rs:519-539, 545; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DStorageStatusArray.GetHResult",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT GetHResult(this, uint32_t index); dstorage.rs:509-517, 546; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "CreateFileW",
        arity: 7,
        convention: Convention::System,
        checked_by: "HANDLE CreateFileW(LPCWSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "ReadFile",
        arity: 5,
        convention: Convention::System,
        checked_by: "BOOL ReadFile(HANDLE, LPVOID, DWORD, LPDWORD, LPOVERLAPPED); forwarded to host and logged for the content chain; hand-checked 2026-12-05",
    },
    SignatureClaim {
        function: "GetFileAttributesW",
        arity: 1,
        convention: Convention::System,
        checked_by: "DWORD GetFileAttributesW(LPCWSTR); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "GetFileAttributesExW",
        arity: 3,
        convention: Convention::System,
        checked_by: "BOOL GetFileAttributesExW(LPCWSTR, GET_FILEEX_INFO_LEVELS, LPVOID); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "FindFirstFileW",
        arity: 2,
        convention: Convention::System,
        checked_by: "HANDLE FindFirstFileW(LPCWSTR, LPWIN32_FIND_DATAW); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "CreateDirectoryW",
        arity: 2,
        convention: Convention::System,
        checked_by: "BOOL CreateDirectoryW(LPCWSTR, LPSECURITY_ATTRIBUTES); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "DeleteFileW",
        arity: 1,
        convention: Convention::System,
        checked_by: "BOOL DeleteFileW(LPCWSTR); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "MoveFileExW",
        arity: 3,
        convention: Convention::System,
        checked_by: "BOOL MoveFileExW(LPCWSTR, LPCWSTR, DWORD); forwarded to host; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "bind",
        arity: 3,
        convention: Convention::System,
        checked_by: "Winsock bind(SOCKET, const sockaddr*, int) -> int; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "connect",
        arity: 3,
        convention: Convention::System,
        checked_by: "Winsock connect(SOCKET, const sockaddr*, int) -> int; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "sendto",
        arity: 6,
        convention: Convention::System,
        checked_by: "Winsock sendto(SOCKET, const char*, int, int, const sockaddr*, int) -> int; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "gethostbyname",
        arity: 1,
        convention: Convention::System,
        checked_by: "Winsock gethostbyname(const char*) -> hostent*; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "GameInputCreate",
        arity: 1,
        convention: Convention::System,
        checked_by: "GameInputCreate(IGameInput**) -> HRESULT; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncGetStatus",
        arity: 2,
        convention: Convention::System,
        checked_by: "XAsyncGetStatus(XAsyncBlock*, bool) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncGetResultSize",
        arity: 2,
        convention: Convention::System,
        checked_by: "XAsyncGetResultSize(XAsyncBlock*, size_t*) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncCancel",
        arity: 1,
        convention: Convention::System,
        checked_by: "XAsyncCancel(XAsyncBlock*); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncRun",
        arity: 2,
        convention: Convention::System,
        checked_by: "XAsyncRun(XAsyncBlock*, XAsyncWork) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncBegin",
        arity: 5,
        convention: Convention::System,
        checked_by: "XAsyncBegin(XAsyncBlock*, void*, const void*, const char*, XAsyncProvider) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncSchedule",
        arity: 2,
        convention: Convention::System,
        checked_by: "XAsyncSchedule(XAsyncBlock*, uint32_t delay) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncComplete",
        arity: 3,
        convention: Convention::System,
        checked_by: "XAsyncComplete(XAsyncBlock*, HRESULT, size_t); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XAsyncGetResult",
        arity: 5,
        convention: Convention::System,
        checked_by: "XAsyncGetResult(XAsyncBlock*, const void*, size_t, void*, size_t*) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueCreate",
        arity: 3,
        convention: Convention::System,
        checked_by: "XTaskQueueCreate(uint32_t work, uint32_t completion, XTaskQueueHandle* out) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueCreateComposite",
        arity: 3,
        convention: Convention::System,
        checked_by: "XTaskQueueCreateComposite(XTaskQueuePortHandle work, XTaskQueuePortHandle completion, XTaskQueueHandle* out) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueGetPort",
        arity: 3,
        convention: Convention::System,
        checked_by: "XTaskQueueGetPort(XTaskQueueHandle, uint32_t port, XTaskQueuePortHandle* out) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueDuplicateHandle",
        arity: 2,
        convention: Convention::System,
        checked_by: "XTaskQueueDuplicateHandle(XTaskQueueHandle, XTaskQueueHandle* out) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueDispatch",
        arity: 3,
        convention: Convention::System,
        checked_by: "XTaskQueueDispatch(XTaskQueueHandle, uint32_t port, uint32_t timeout) -> bool; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueCloseHandle",
        arity: 1,
        convention: Convention::System,
        checked_by: "XTaskQueueCloseHandle(XTaskQueueHandle); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueSubmitCallback",
        arity: 4,
        convention: Convention::System,
        checked_by: "XTaskQueueSubmitCallback(XTaskQueueHandle, uint32_t port, void* context, XTaskQueueCallback) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueSubmitDelayedCallback",
        arity: 5,
        convention: Convention::System,
        checked_by: "XTaskQueueSubmitDelayedCallback(XTaskQueueHandle, uint32_t port, uint32_t delay, void* context, XTaskQueueCallback) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueTerminate",
        arity: 4,
        convention: Convention::System,
        checked_by: "XTaskQueueTerminate(XTaskQueueHandle, bool wait, void* context, XTaskQueueTerminatedCallback) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueRegisterMonitor",
        arity: 4,
        convention: Convention::System,
        checked_by: "XTaskQueueRegisterMonitor(XTaskQueueHandle, void* context, XTaskQueueMonitorCallback, uint64_t* token) -> HRESULT; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueUnregisterMonitor",
        arity: 2,
        convention: Convention::System,
        checked_by: "XTaskQueueUnregisterMonitor(XTaskQueueHandle, uint64_t token); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueGetCurrentProcessTaskQueue",
        arity: 1,
        convention: Convention::System,
        checked_by: "XTaskQueueGetCurrentProcessTaskQueue(XTaskQueueHandle* out) -> bool; victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XTaskQueueSetCurrentProcessTaskQueue",
        arity: 1,
        convention: Convention::System,
        checked_by: "XTaskQueueSetCurrentProcessTaskQueue(XTaskQueueHandle); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "XThreadAssertNotTimeSensitive",
        arity: 0,
        convention: Convention::System,
        checked_by: "XThreadAssertNotTimeSensitive(); victory-hle xasync.rs; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "IDXGIDevice::GetAdapter",
        arity: 1,
        convention: Convention::System,
        checked_by: "IDXGIDevice::GetAdapter(IDXGIAdapter**) -> HRESULT; console slot 7; title +0x2481d08; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "IDXGIAdapter::EnumOutputs",
        arity: 2,
        convention: Convention::System,
        checked_by: "IDXGIAdapter::EnumOutputs(UINT, IDXGIOutput**) -> HRESULT; console slot 7; title +0x2481d40; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "IDXGIOutput::GetDisplayModeList",
        arity: 4,
        convention: Convention::System,
        checked_by: "IDXGIOutput::GetDisplayModeList(DXGI_FORMAT, UINT, UINT*, DXGI_MODE_DESC*) -> HRESULT; console slot 21 -> host PC slot 8; title +0x2481d97; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "CreateDXGIFactory1",
        arity: 2,
        convention: Convention::System,
        checked_by: "CreateDXGIFactory1(REFIID, void**) -> HRESULT; dxgi.dll; hand-checked 2026-12-02",
    },
    SignatureClaim {
        function: "ApuCreateHeap",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT ApuCreateHeap(u32 cached, u32 non_cached); victory-hle/src/modules/audio.rs:142-154; title call game_scarlett_master.exe+0x43ad938 passes ecx=count<<20, edx=0x226e00; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "ApuAlloc",
        arity: 5,
        convention: Convention::System,
        checked_by: "HRESULT ApuAlloc(void** out, u32* apu, u32 size, u32 align, u32 flags); victory-hle/src/modules/audio.rs:193-214; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "ApuFree",
        arity: 1,
        convention: Convention::System,
        checked_by: "void ApuFree(void*); victory-hle/src/modules/audio.rs:216-218; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "ApuMapApuAddress",
        arity: 1,
        convention: Convention::System,
        checked_by: "void* ApuMapApuAddress(u32); victory-hle/src/modules/audio.rs:157-159; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "ApuMapVirtualAddress",
        arity: 1,
        convention: Convention::System,
        checked_by: "u32 ApuMapVirtualAddress(const void*); victory-hle/src/modules/audio.rs:220-222; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "ApuIsVirtualAddressValid",
        arity: 2,
        convention: Convention::System,
        checked_by: "bool ApuIsVirtualAddressValid(const void*, u32); victory-hle/src/modules/audio.rs:224-227; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "AcpHalAllocateShapeContexts",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT AcpHalAllocateShapeContexts(ShapeContexts*); victory-hle/src/modules/audio.rs:246-278; title +0x43aec78; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "AcpHalReleaseShapeContexts",
        arity: 0,
        convention: Convention::System,
        checked_by: "HRESULT AcpHalReleaseShapeContexts(); victory-hle/src/modules/audio.rs:280-289; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "AcpHalCreate",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT AcpHalCreate(Acp** out); victory-hle/src/modules/audio.rs:914-931; the title calls the object's first vtable slot with (0x1000,0x1000) at +0x43aedba; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XApuConnect",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT XApuConnect(const ConnectInput*, ConnectOutput*, Connection**); victory-hle/src/modules/apu.rs:146-225; title +0x43aee69; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XApuDisconnect",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT XApuDisconnect(Connection*); victory-hle/src/modules/apu.rs:226-236; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XApuEnqueueCommand",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT XApuEnqueueCommand(Connection*, const CommandId*, u32* total); victory-hle/src/modules/apu.rs:241-321; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XApuDequeueResult",
        arity: 2,
        convention: Convention::System,
        checked_by: "HRESULT XApuDequeueResult(Connection*, ApuResult*); victory-hle/src/modules/apu.rs:374-389; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XApuGetResultCount",
        arity: 2,
        convention: Convention::System,
        checked_by: "u32 XApuGetResultCount(Connection*, u32* total); victory-hle/src/modules/apu.rs:391-402; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XDspConnectWithMaximumStreamLimit",
        arity: 6,
        convention: Convention::System,
        checked_by: "HRESULT XDspConnectWithMaximumStreamLimit(void* base, u32 base_length, u32 ir_seconds, u32 max_streams, u32 max_channels, Dsp** out); victory-hle/src/modules/dsp.rs:100-133; title +0x5b52633; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XDspDisconnect",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT XDspDisconnect(Dsp*); victory-hle/src/modules/dsp.rs:135-143; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XDspActivate",
        arity: 4,
        convention: Convention::System,
        checked_by: "HRESULT XDspActivate(Dsp*, const StreamDesc*, const Status**, Stream**); victory-hle/src/modules/dsp.rs:157-218; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XDspDeactivate",
        arity: 1,
        convention: Convention::System,
        checked_by: "HRESULT XDspDeactivate(Stream*); victory-hle/src/modules/dsp.rs:220-230; hand-checked 2026-12-03",
    },
    SignatureClaim {
        function: "XDspSubmitCommand",
        arity: 3,
        convention: Convention::System,
        checked_by: "HRESULT XDspSubmitCommand(Stream*, const Command*, u32* ticket); victory-hle/src/modules/dsp.rs:234-268; hand-checked 2026-12-03",
    },
];

/// The claim for `name`, case-insensitively. `None` means the import must not
/// be routed to HLE.
pub fn claim(name: &str) -> Option<&'static SignatureClaim> {
    CLAIMS
        .iter()
        .find(|claim| claim.function.eq_ignore_ascii_case(name))
}

/// One bound import, ready for the report.
#[derive(Clone, Debug)]
pub struct BindRecord {
    pub module: String,
    pub symbol: Symbol,
    /// The export name the resolver found, if any (for an ordinal this is the
    /// name read from the loaded module's export table).
    pub resolved_name: Option<String>,
    /// Address the resolver tried, or 0 for a failure.
    pub address: usize,
    pub provenance: Provenance,
    /// `Some` only for an HLE route; host and title exports carry `None`.
    pub signature: Option<&'static SignatureClaim>,
    pub note: &'static str,
}

impl BindRecord {
    pub fn ours(
        module: impl Into<String>,
        symbol: Symbol,
        address: usize,
        signature: &'static SignatureClaim,
    ) -> Self {
        Self {
            module: module.into(),
            symbol,
            resolved_name: None,
            address,
            provenance: Provenance::Ours,
            signature: Some(signature),
            note: "HLE signature claim",
        }
    }

    pub fn host(module: impl Into<String>, symbol: Symbol, address: usize) -> Self {
        Self {
            module: module.into(),
            symbol,
            resolved_name: None,
            address,
            provenance: Provenance::Host,
            signature: None,
            note: "host export; no HLE signature",
        }
    }

    pub fn title(module: impl Into<String>, symbol: Symbol, address: usize) -> Self {
        Self {
            module: module.into(),
            symbol,
            resolved_name: None,
            address,
            provenance: Provenance::Title,
            signature: None,
            note: "title export; no HLE signature",
        }
    }

    /// A deliberate loud failure: the loader installs a stub that names the
    /// call and returns a defined error. Never a host passthrough.
    pub fn stub(module: impl Into<String>, symbol: Symbol, reason: &'static str) -> Self {
        Self {
            module: module.into(),
            symbol,
            resolved_name: None,
            address: 0,
            provenance: Provenance::Stub,
            signature: None,
            note: reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_name_has_a_claim() {
        let claim = claim("connect").expect("connect is claimed");
        assert_eq!(claim.arity, 3);
        assert_eq!(claim.convention, Convention::System);
        assert!(claim.checked_by.contains("Winsock"));
    }

    #[test]
    fn names_are_case_insensitive() {
        assert!(claim("GameInputCreate").is_some());
        assert!(claim("gameinputcreate").is_some());
    }

    #[test]
    fn an_unknown_name_has_no_claim() {
        assert!(
            claim("accept").is_none(),
            "not claimed yet; do not route to HLE"
        );
        assert!(claim("not_a_winsock_function").is_none());
    }

    #[test]
    fn host_and_title_records_carry_no_hle_signature() {
        let host = BindRecord::host("WS2_32.dll", Symbol::Ordinal(1), 0x1000);
        assert_eq!(host.provenance, Provenance::Host);
        assert!(host.signature.is_none());
        let title = BindRecord::title("Bink2Scarlett.dll", Symbol::Name("BinkOpen".into()), 0x2000);
        assert_eq!(title.provenance, Provenance::Title);
        assert!(title.signature.is_none());
    }

    #[test]
    fn a_stub_is_a_loud_failure_not_a_passthrough() {
        let stub = BindRecord::stub(
            "WS2_32.dll",
            Symbol::Ordinal(1),
            "accept: loud failure WSAENETUNREACH; no host passthrough",
        );
        assert_eq!(stub.provenance, Provenance::Stub);
        assert_eq!(stub.address, 0);
        assert!(stub.signature.is_none());
        assert!(stub.note.contains("no host passthrough"));
    }
}
