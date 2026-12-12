using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Lists the display adapters and the identifier the GPU counters name them by.
/// </summary>
/// <remarks>
/// <para>
/// A GPU performance counter instance carries a LUID, which is the only thing that ties a
/// counter to a particular adapter. The names come from DXGI, which is also where Windows
/// gets them, so the rail shows the same adapter name Task Manager does.
/// </para>
/// <para>
/// Nothing here is worth failing over. A machine with no DXGI, a virtual display driver, or a
/// runtime that refuses the call gets an empty list, and the sampler then names the adapters
/// by position. The percentage is unaffected: only the label changes.
/// </para>
/// </remarks>
internal static partial class DxgiAdapters
{
    private static readonly Guid Factory1 = new("770aae78-f26f-4dba-a829-253c83d1b387");

    private const int NotFound = unchecked((int)0x887A0002);

    /// <summary>Enumerates the adapters.</summary>
    /// <returns>One entry per adapter, holding its LUID and its description.</returns>
    public static IReadOnlyList<(string Luid, string Name)> Enumerate()
    {
        IDxgiFactory1? factory = null;

        try
        {
            var iid = Factory1;
            var created = CreateDXGIFactory1(ref iid, out factory);

            if (created != 0 || factory is null)
            {
                return [];
            }

            var adapters = new List<(string Luid, string Name)>();

            for (uint index = 0; ; index++)
            {
                var result = factory.EnumAdapters1(index, out var adapter);

                if (result == NotFound)
                {
                    break;
                }

                if (result != 0 || adapter is null)
                {
                    break;
                }

                try
                {
                    if (adapter.GetDesc1(out var description) == 0)
                    {
                        adapters.Add((FormatLuid(description.Luid), description.Name()));
                    }
                }
                finally
                {
                    Marshal.ReleaseComObject(adapter);
                }
            }

            return adapters;
        }
        catch (Exception exception) when (
            exception is COMException
            or InvalidCastException
            or DllNotFoundException
            or EntryPointNotFoundException)
        {
            return [];
        }
        finally
        {
            if (factory is not null)
            {
                Marshal.ReleaseComObject(factory);
            }
        }
    }

    [DllImport("dxgi.dll", SetLastError = true)]
    private static extern int CreateDXGIFactory1(ref Guid iid, out IDxgiFactory1 factory);

    /// <summary>Formats an adapter's identifier the way a counter instance spells it.</summary>
    /// <param name="luid">The adapter's LUID.</param>
    /// <returns>The identifier, such as <c>0x00000000_0x0000D3A0</c>.</returns>
    private static string FormatLuid(Luid luid) =>
        "0x" + luid.High.ToString("X8", System.Globalization.CultureInfo.InvariantCulture)
        + "_0x" + luid.Low.ToString("X8", System.Globalization.CultureInfo.InvariantCulture);

    [StructLayout(LayoutKind.Sequential)]
    private struct Luid
    {
        public uint Low;

        public int High;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct AdapterDescription1
    {
        // The description is a fixed character array in the native structure. Declaring it as
        // an inline string of the same size lets the marshaler copy it into managed memory
        // once, so nothing here needs unsafe code or a pointer to a value on the stack.
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Description;

        public uint VendorId;

        public uint DeviceId;

        public uint SubSystemId;

        public uint Revision;

        public ulong DedicatedVideoMemory;

        public ulong DedicatedSystemMemory;

        public ulong SharedSystemMemory;

        public Luid Luid;

        public uint Flags;

        /// <summary>The description, without the terminator.</summary>
        /// <returns>The adapter's name.</returns>
        public readonly string Name() => Description ?? string.Empty;
    }

    [ComImport]
    [Guid("770aae78-f26f-4dba-a829-253c83d1b387")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDxgiFactory1
    {
        // The four members the interface inherits from IDXGIObject are declared so the
        // vtable order matches: a COM call is dispatched by position, not by name.
        void SetPrivateData();

        void SetPrivateDataInterface();

        void GetPrivateData();

        void GetParent();

        void EnumAdapters();

        void MakeWindowAssociation();

        void GetWindowAssociation();

        void CreateSwapChain();

        void CreateSoftwareAdapter();

        [PreserveSig]
        int EnumAdapters1(uint index, out IDxgiAdapter1 adapter);

        [PreserveSig]
        int IsCurrent();
    }

    [ComImport]
    [Guid("29038f61-3839-4626-91fd-086879011a05")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDxgiAdapter1
    {
        void SetPrivateData();

        void SetPrivateDataInterface();

        void GetPrivateData();

        void GetParent();

        void EnumOutputs();

        void GetDesc();

        void CheckInterfaceSupport();

        [PreserveSig]
        int GetDesc1(out AdapterDescription1 description);
    }
}
