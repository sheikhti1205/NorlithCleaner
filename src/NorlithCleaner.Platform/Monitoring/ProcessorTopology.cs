using System.Runtime.InteropServices;
using NorlithCleaner.Core.Monitoring;

namespace NorlithCleaner.Platform.Monitoring;

/// <summary>
/// Which logical processors are performance cores and which are efficiency cores.
/// </summary>
/// <remarks>
/// <para>
/// Windows reports an efficiency class per physical core, not per logical processor, and the
/// classes are relative: the highest class on a machine is its performance cores and the
/// lowest is its efficiency cores. A machine where every core has the same class is not
/// hybrid, and every processor is reported as unknown rather than as a performance core,
/// because saying "8 of 8 are performance cores" on a laptop with no efficiency cores would
/// be noise on the card.
/// </para>
/// <para>
/// Only the first processor group is read. A machine with more than 64 logical processors
/// spans groups, and the per-core view on the rail is not worth the second set of masks.
/// </para>
/// </remarks>
public static partial class ProcessorTopology
{
    private const int RelationProcessorCore = 0;

    /// <summary>Reads the class of each logical processor, by index.</summary>
    /// <returns>
    /// One entry per logical processor in the first group, or an empty array when the
    /// machine cannot be asked.
    /// </returns>
    public static CpuClass[] ReadClasses()
    {
        var length = 0;

        _ = GetLogicalProcessorInformationEx(RelationProcessorCore, 0, ref length);

        if (length <= 0)
        {
            return [];
        }

        var buffer = Marshal.AllocHGlobal(length);

        try
        {
            if (!GetLogicalProcessorInformationEx(RelationProcessorCore, buffer, ref length))
            {
                return [];
            }

            var classes = new Dictionary<int, byte>();
            var offset = 0;

            while (offset + 8 <= length)
            {
                var size = Marshal.ReadInt32(buffer, offset + 4);

                if (size < 8 || offset + size > length)
                {
                    break;
                }

                // Flags is one byte at +8, EfficiencyClass the next. The record's group masks
                // follow a fixed 24-byte relationship header.
                var efficiencyClass = Marshal.ReadByte(buffer, offset + 9);
                var groupCount = (ushort)Marshal.ReadInt16(buffer, offset + 30);
                var maskOffset = offset + 32;

                for (var group = 0; group < groupCount; group++)
                {
                    var record = maskOffset + (group * 16);
                    var groupNumber = (ushort)Marshal.ReadInt16(buffer, record + 8);
                    var mask = (ulong)Marshal.ReadInt64(buffer, record);

                    if (groupNumber != 0)
                    {
                        continue;
                    }

                    for (var bit = 0; bit < 64; bit++)
                    {
                        if ((mask & (1UL << bit)) != 0)
                        {
                            classes[bit] = efficiencyClass;
                        }
                    }
                }

                offset += size;
            }

            if (classes.Count == 0)
            {
                return [];
            }

            var values = classes.Values.Distinct().Order().ToList();

            if (values.Count < 2)
            {
                return [];
            }

            var highest = values[^1];
            var lowest = values[0];
            var count = classes.Keys.Max() + 1;
            var result = new CpuClass[count];

            for (var index = 0; index < count; index++)
            {
                result[index] = classes.TryGetValue(index, out var value)
                    ? value == highest ? CpuClass.Performance
                    : value == lowest ? CpuClass.Efficiency
                    : CpuClass.Unknown
                    : CpuClass.Unknown;
            }

            return result;
        }
        catch (Exception exception) when (exception is not OutOfMemoryException)
        {
            return [];
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetLogicalProcessorInformationEx(
        int relationship,
        nint buffer,
        ref int length);
}
