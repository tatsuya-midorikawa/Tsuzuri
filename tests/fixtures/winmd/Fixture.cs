// Synthetic Win32 metadata fixture for `tsuzuri bindgen --winmd` tests (W27).
// Compiled with C# compiler to `Fixture.winmd` so ECMA-335 reading is tested against an
// independent compiler's metadata output.
using System;
using System.Runtime.InteropServices;

namespace Windows.Win32.Foundation.Metadata
{
    [AttributeUsage(AttributeTargets.Struct)]
    public sealed class NativeTypedefAttribute : Attribute { }

    [AttributeUsage(AttributeTargets.Struct | AttributeTargets.Parameter | AttributeTargets.ReturnValue)]
    public sealed class RAIIFreeAttribute : Attribute
    {
        public string Name;
        public RAIIFreeAttribute(string name) { Name = name; }
    }

    [AttributeUsage(AttributeTargets.Struct, AllowMultiple = true)]
    public sealed class InvalidHandleValueAttribute : Attribute
    {
        public long Value;
        public InvalidHandleValueAttribute(long value) { Value = value; }
    }

    [AttributeUsage(AttributeTargets.Parameter | AttributeTargets.Field)]
    public sealed class NativeArrayInfoAttribute : Attribute
    {
        public int CountConst = -1;
        public short CountParamIndex = -1;
        public string CountFieldName = null;
    }

    [AttributeUsage(AttributeTargets.Parameter | AttributeTargets.Field)]
    public sealed class ConstAttribute : Attribute { }

    [AttributeUsage(AttributeTargets.Parameter)]
    public sealed class ComOutPtrAttribute : Attribute { }

    [AttributeUsage(AttributeTargets.Parameter)]
    public sealed class RetValAttribute : Attribute { }

    [Flags]
    public enum Architecture
    {
        None = 0,
        X86 = 1,
        X64 = 2,
        Arm64 = 4,
        All = 7,
    }

    [AttributeUsage(AttributeTargets.Struct | AttributeTargets.Method | AttributeTargets.Interface | AttributeTargets.Delegate)]
    public sealed class SupportedArchitectureAttribute : Attribute
    {
        public Architecture Value;
        public SupportedArchitectureAttribute(Architecture value) { Value = value; }
    }

    [AttributeUsage(AttributeTargets.Interface | AttributeTargets.Struct | AttributeTargets.Class | AttributeTargets.Field)]
    public sealed class GuidAttribute : Attribute
    {
        public GuidAttribute(uint a, ushort b, ushort c, byte d, byte e, byte f, byte g, byte h, byte i, byte j, byte k) { }
    }

    [AttributeUsage(AttributeTargets.Method | AttributeTargets.Struct)]
    public sealed class AnsiAttribute : Attribute { }

    [AttributeUsage(AttributeTargets.Parameter)]
    public sealed class MemorySizeAttribute : Attribute
    {
        public short BytesParamIndex = -1;
    }

    [AttributeUsage(AttributeTargets.Parameter | AttributeTargets.Field)]
    public sealed class NullNullTerminatedAttribute : Attribute { }
}

namespace Windows.Win32.Foundation
{
    using Windows.Win32.Foundation.Metadata;

    [NativeTypedef]
    public struct BOOL { public int Value; }

    [NativeTypedef]
    public struct BOOLEAN { public byte Value; }

    [NativeTypedef]
    public struct HRESULT { public int Value; }

    [NativeTypedef]
    public unsafe struct PWSTR { public char* Value; }

    [NativeTypedef]
    public unsafe struct PSTR { public byte* Value; }

    [NativeTypedef]
    public struct LPARAM { public IntPtr Value; }

    [NativeTypedef]
    public struct WPARAM { public UIntPtr Value; }

    [NativeTypedef]
    public unsafe struct HWND { public void* Value; }

    [NativeTypedef]
    [InvalidHandleValue(0)]
    [RAIIFree("FreeLibrary")]
    public unsafe struct HINSTANCE { public void* Value; }

    [NativeTypedef]
    [InvalidHandleValue(-1)]
    [InvalidHandleValue(0)]
    [RAIIFree("CloseHandle")]
    public unsafe struct HANDLE { public void* Value; }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT
    {
        public int x;
        public int y;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT
    {
        public int left;
        public int top;
        public int right;
        public int bottom;
    }

    public static class Apis
    {
        [DllImport("KERNEL32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern BOOL CloseHandle([In] HANDLE hObject);

        [DllImport("KERNEL32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern BOOL FreeLibrary([In] HINSTANCE hLibModule);
    }
}

namespace Windows.Win32.Graphics.Gdi
{
    using Windows.Win32.Foundation.Metadata;

    [NativeTypedef]
    public unsafe struct HDC { public void* Value; }

    [StructLayout(LayoutKind.Sequential)]
    public unsafe struct MINI_FONT
    {
        public int height;
        public fixed ushort faceName[8];
    }
}

namespace Windows.Win32.UI.WindowsAndMessaging
{
    using Windows.Win32.Foundation;
    using Windows.Win32.Foundation.Metadata;

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    public delegate LPARAM WNDPROC([In] HWND hwnd, [In] uint msg, [In] WPARAM wParam, [In] LPARAM lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct WNDCLASSEXW
    {
        public uint cbSize;
        public WNDPROC lpfnWndProc;
        public HINSTANCE hInstance;
        [Const]
        public PWSTR lpszClassName;
    }

    [StructLayout(LayoutKind.Sequential, Pack = 2)]
    public struct PACKED_HEADER
    {
        public ushort kind;
        public uint size;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct NMHDR
    {
        public HWND hwndFrom;
        public UIntPtr idFrom;
        public uint code;
    }

    [StructLayout(LayoutKind.Explicit)]
    public struct SAMPLE_UNION
    {
        [FieldOffset(0)]
        public int asInt;
        [FieldOffset(0)]
        public float asFloat;
    }

    [SupportedArchitecture(Architecture.X64)]
    [StructLayout(LayoutKind.Sequential)]
    public struct ARCH_ONLY
    {
        public long field;
    }

    public enum SHOW_WINDOW_CMD : uint
    {
        SW_HIDE = 0,
        SW_SHOW = 5,
    }

    public static unsafe class Apis
    {
        public const uint WM_DESTROY = 2;
        public const uint WM_CLOSE = 16;
        public const string SAMPLE_TEXT = "hello";

        [DllImport("USER32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern ushort RegisterClassExW([In][Const] ref WNDCLASSEXW lpwcx);

        [DllImport("USER32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern HWND CreateWindowExW(
            [In] uint dwExStyle,
            [In][Optional][Const] PWSTR lpClassName,
            [In][Optional][Const] PWSTR lpWindowName,
            [In] uint dwStyle,
            [In][Optional] HWND hWndParent,
            [In][Optional] HINSTANCE hInstance);

        [DllImport("USER32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern int GetWindowTextW(
            [In] HWND hWnd,
            [Out][NativeArrayInfo(CountParamIndex = 2)] PWSTR lpString,
            [In] int nMaxCount);

        [Ansi]
        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int GetWindowTextA([In] HWND hWnd, [Out] PSTR lpString, [In] int nMaxCount);

        [DllImport("KERNEL32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern HANDLE CreateFileW([In][Const] PWSTR lpFileName);

        [DllImport("KERNEL32.dll", ExactSpelling = true, SetLastError = true)]
        public static extern HINSTANCE GetModuleHandleW([In][Optional][Const] PWSTR lpModuleName);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern BOOL PtInRect([In][Const] RECT* lprc, [In] POINT pt);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int RawPtrApi([In] byte* data);

        [DllImport("USER32.dll", EntryPoint = "RealEntrySymbol", ExactSpelling = true)]
        public static extern int AliasedCall([In] int value);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int SetCallback([In] WNDPROC proc);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int ShowWindow([In] HWND hWnd, [In] SHOW_WINDOW_CMD nCmdShow);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int ReadPacked([In][Const] PACKED_HEADER* header, [Out] int* outCount);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int TouchNmhdr([In][Const] NMHDR* header);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int UseUnion([In][Const] SAMPLE_UNION* u);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int UseArchOnly([In][Const] ARCH_ONLY* a);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int SumSlice([In][NativeArrayInfo(CountParamIndex = 1)] int* values, [In] int count);
    }
}

namespace Windows.Win32.System.Com
{
    using Windows.Win32.Foundation;
    using Windows.Win32.Foundation.Metadata;

    [Guid(0x00000000, 0x0000, 0x0000, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46)]
    public unsafe interface IUnknown
    {
        HRESULT QueryInterface([In][Const] Guid* riid, [Out][ComOutPtr] void** ppvObject);
        uint AddRef();
        uint Release();
    }

    [Guid(0x11111111, 0x2222, 0x3333, 0x44, 0x44, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55)]
    public unsafe interface ISample : IUnknown
    {
        HRESULT GetValue([Out] int* value);
        HRESULT GetName([Out] PWSTR* name);
        HRESULT OpenChild([Out] out ISample child);
        HRESULT BindObject([In][Const] Guid* riid, [Out][ComOutPtr] void** ppv);
    }

    [Guid(0xAAAAAAAA, 0xBBBB, 0xCCCC, 0xDD, 0xDD, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE)]
    public unsafe interface ISampleChild : ISample
    {
        new HRESULT GetValue([Out] int* value);
    }

    [Guid(0x99999999, 0x8888, 0x7777, 0x66, 0x66, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55)]
    public struct SampleCoclass { }

    [Guid(0x22222222, 0x3333, 0x4444, 0x55, 0x55, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66)]
    public unsafe interface IArrayMethod : IUnknown
    {
        HRESULT GetItems([Out][NativeArrayInfo(CountParamIndex = 1)] int* items, [In] int count);
    }

    [Guid(0x33333333, 0x4444, 0x5555, 0x66, 0x66, 0x77, 0x77, 0x77, 0x77, 0x77, 0x77)]
    public interface IArchMethod : IUnknown
    {
        [SupportedArchitecture(Architecture.X64)]
        HRESULT X64OnlyMethod();
    }

    [Guid(0x44444444, 0x5555, 0x6666, 0x77, 0x77, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88)]
    public interface IInOutMethod : IUnknown
    {
        HRESULT Exchange([In, Out] ref ISample item);
    }

    [Guid(0x55555555, 0x6666, 0x7777, 0x88, 0x88, 0x99, 0x99, 0x99, 0x99, 0x99, 0x99)]
    public interface IDcReader : IUnknown
    {
        HRESULT Probe([In] Windows.Win32.Graphics.Gdi.HDC hdc);
    }
}

namespace Other
{
    using System;
    [AttributeUsage(AttributeTargets.Parameter)]
    public sealed class ConstAttribute : Attribute { }
}

namespace Windows.Win32.EdgeCases
{
    using Windows.Win32.Foundation;
    using Windows.Win32.Foundation.Metadata;
    using Windows.Win32.Graphics.Gdi;

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    public delegate HWND HANDLE_RET_CB([In] int value);

    [StructLayout(LayoutKind.Sequential, Size = 32)]
    public struct EXPLICIT_SIZE_STRUCT
    {
        public int value;
    }

    [StructLayout(LayoutKind.Sequential, Pack = 32)]
    public struct PACK32_STRUCT
    {
        public int value;
    }

    public unsafe struct HUGE_ARRAY_STRUCT
    {
        public fixed ushort items[1025];
    }

    public static unsafe class Apis
    {
        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int ForeignConstPwstr([In][Other.Const] PWSTR text);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int FixedCountArrayApi([Out][NativeArrayInfo(CountConst = 4)] int* values);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int UseHandleRetCb([In] HANDLE_RET_CB cb);

        [DllImport("user32\"\n@trusted\n.dll", ExactSpelling = true)]
        public static extern int InjectedLinkLib([In] int value);

        [DllImport("USER32.dll", EntryPoint = "malloc", ExactSpelling = true)]
        public static extern int ReservedEntryApi([In] int value);

        [DllImport("USER32.dll", EntryPoint = "__HiddenEntry", ExactSpelling = true)]
        public static extern int PrefixEntryApi([In] int value);

        [DllImport("GDI32.dll", ExactSpelling = true)]
        public static extern int GetDeviceCaps([In] HDC hdc, [In] int index);

        [DllImport("USER32.dll", ExactSpelling = true)]
        public static extern int ReleaseDC([In][Optional] HWND hwnd, [In] HDC hdc);

        [DllImport("GDI32.dll", ExactSpelling = true)]
        public static extern int DeleteDC([In] HDC hdc);
    }
}

namespace Windows.Win32.FooBar
{
    public static class Apis
    {
        public const uint COLLIDE_A = 1;
    }
}

namespace Windows.Win32.Foo_Bar
{
    public static class Apis
    {
        public const uint COLLIDE_B = 2;
    }
}
