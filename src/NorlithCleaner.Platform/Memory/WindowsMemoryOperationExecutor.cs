using System.ComponentModel;
using System.Globalization;
using System.Runtime.InteropServices;
using NorlithCleaner.Core.Operations;
using NorlithCleaner.Platform.Security;

namespace NorlithCleaner.Platform.Memory;

/// <summary>
/// Performs the memory operations on Windows using the same system calls the program this
/// one replaces uses.
/// </summary>
/// <remarks>
/// <para>
/// This type runs elevated. It does not prompt, and it does not decide whether an operation
/// should run; the coordinator does that and passes one operation at a time.
/// </para>
/// <para>
/// Every operation enables the privilege it needs first. An elevated token holds those
/// privileges disabled, so skipping that step makes the operation fail with a status that
/// reads like a permission problem it is not.
/// </para>
/// <para>
/// Windows 11 is the only supported system, so there are no version checks: every call here
/// exists on every supported build.
/// </para>
/// </remarks>
public sealed class WindowsMemoryOperationExecutor : IMemoryOperationExecutor
{
    /// <inheritdoc />
    /// <exception cref="ArgumentOutOfRangeException">
    /// <paramref name="operation"/> is not a declared operation.
    /// </exception>
    public OperationOutcome Execute(MemoryOperation operation) => operation switch
    {
        MemoryOperation.LowPriorityStandbyList => PurgeStandbyList(operation, lowPriority: true),
        MemoryOperation.StandbyList => PurgeStandbyList(operation, lowPriority: false),
        MemoryOperation.WorkingSets => EmptyWorkingSets(operation),
        MemoryOperation.ModifiedPageList => FlushModifiedPageList(operation),
        MemoryOperation.CombinedPageList => CombinePhysicalPages(operation),
        MemoryOperation.RegistryCache => ReconcileRegistry(operation),
        MemoryOperation.ModifiedFileCache => FlushDriveCaches(operation),
        MemoryOperation.SystemFileCache => ShrinkSystemFileCache(operation),
        _ => throw new ArgumentOutOfRangeException(
            nameof(operation),
            operation,
            "Not a declared memory operation."),
    };

    private static OperationOutcome PurgeStandbyList(MemoryOperation operation, bool lowPriority)
    {
        if (PrivilegeFailure(operation, ProcessPrivileges.ProfileSingleProcess) is { } failure)
        {
            return failure;
        }

        var command = lowPriority
            ? SystemMemoryListCommand.MemoryPurgeLowPriorityStandbyList
            : SystemMemoryListCommand.MemoryPurgeStandbyList;

        return FromStatus(operation, SetMemoryListCommand(command));
    }

    private static OperationOutcome EmptyWorkingSets(MemoryOperation operation)
    {
        if (PrivilegeFailure(operation, ProcessPrivileges.ProfileSingleProcess) is { } failure)
        {
            return failure;
        }

        return FromStatus(operation, SetMemoryListCommand(SystemMemoryListCommand.MemoryEmptyWorkingSets));
    }

    private static OperationOutcome FlushModifiedPageList(MemoryOperation operation)
    {
        if (PrivilegeFailure(operation, ProcessPrivileges.ProfileSingleProcess) is { } failure)
        {
            return failure;
        }

        return FromStatus(operation, SetMemoryListCommand(SystemMemoryListCommand.MemoryFlushModifiedList));
    }

    private static unsafe OperationOutcome CombinePhysicalPages(MemoryOperation operation)
    {
        if (PrivilegeFailure(operation, ProcessPrivileges.ProfileSingleProcess) is { } failure)
        {
            return failure;
        }

        var information = default(MemoryCombineInformationEx);

        var status = NativeSystemInformationMethods.NtSetSystemInformation(
            SystemInformationClass.SystemCombinePhysicalMemoryInformation,
            (IntPtr)(&information),
            sizeof(MemoryCombineInformationEx));

        return FromStatus(operation, status);
    }

    private static OperationOutcome ReconcileRegistry(MemoryOperation operation)
    {
        // No privilege is raised for this one. The call needs none; if a future Windows
        // build starts requiring one, the status it returns says so and the message
        // carries the code.
        var status = NativeSystemInformationMethods.NtSetSystemInformation(
            SystemInformationClass.SystemRegistryReconciliationInformation,
            IntPtr.Zero,
            0);

        return FromStatus(operation, status);
    }

    private static unsafe OperationOutcome ShrinkSystemFileCache(MemoryOperation operation)
    {
        if (PrivilegeFailure(operation, ProcessPrivileges.IncreaseQuota) is { } failure)
        {
            return failure;
        }

        // The kernel reads these two members as SIZE_T, and the maximum value means "leave
        // the limit alone" for this request. The flush that follows is what releases the
        // cache, and it is the documented call.
        var information = new SystemFileCacheInformation64
        {
            MinimumWorkingSet = new UIntPtr(ulong.MaxValue),
            MaximumWorkingSet = new UIntPtr(ulong.MaxValue),
        };

        var status = NativeSystemInformationMethods.NtSetSystemInformation(
            SystemInformationClass.SystemFileCacheInformation,
            (IntPtr)(&information),
            sizeof(SystemFileCacheInformation64));

        if (status != 0)
        {
            return FromStatus(operation, status);
        }

        if (!NativeVolumeMethods.SetSystemFileCacheSize(
                new UIntPtr(ulong.MaxValue),
                new UIntPtr(ulong.MaxValue),
                0))
        {
            return Win32Failure(operation, "Windows would not flush the system file cache");
        }

        return Success(operation);
    }

    private static unsafe OperationOutcome FlushDriveCaches(MemoryOperation operation)
    {
        string[] drives;

        try
        {
            drives = DriveInfo.GetDrives()
                .Where(drive => drive.DriveType == DriveType.Fixed)
                .Select(drive => drive.Name)
                .ToArray();
        }
        catch (IOException exception)
        {
            return Failure(operation, 0, "The drive list could not be read: " + exception.Message);
        }

        if (drives.Length == 0)
        {
            return Failure(operation, 0, "No fixed drive was found to flush.");
        }

        var failures = new List<string>();
        var writeOrderBuffer = (byte)0;

        foreach (var drive in drives)
        {
            // Name is "C:\". The volume path is "\\.\C:".
            var letter = drive.TrimEnd('\\');

            if (letter.Length != 2)
            {
                continue;
            }

            var volume = @"\\.\" + letter;

            var handle = NativeVolumeMethods.CreateFile(
                volume,
                NativeVolumeMethods.GenericRead | NativeVolumeMethods.GenericWrite,
                NativeVolumeMethods.FileShareRead | NativeVolumeMethods.FileShareWrite,
                IntPtr.Zero,
                NativeVolumeMethods.OpenExisting,
                0,
                IntPtr.Zero);

            if (handle == new IntPtr(-1))
            {
                failures.Add(letter + ": " + DescribeWin32(Marshal.GetLastPInvokeError()));
                continue;
            }

            try
            {
                // Both of these are best-effort, as in the source this is ported from: not
                // every volume supports them, and the flush below is what matters.
                _ = NativeVolumeMethods.DeviceIoControl(
                    handle,
                    NativeVolumeMethods.FsctlResetWriteOrder,
                    (IntPtr)(&writeOrderBuffer),
                    1,
                    IntPtr.Zero,
                    0,
                    out _,
                    IntPtr.Zero);

                _ = NativeVolumeMethods.DeviceIoControl(
                    handle,
                    NativeVolumeMethods.FsctlDiscardVolumeCache,
                    IntPtr.Zero,
                    0,
                    IntPtr.Zero,
                    0,
                    out _,
                    IntPtr.Zero);

                if (!NativeVolumeMethods.FlushFileBuffers(handle))
                {
                    failures.Add(letter + ": " + DescribeWin32(Marshal.GetLastPInvokeError()));
                }
            }
            finally
            {
                _ = NativeVolumeMethods.CloseHandle(handle);
            }
        }

        return failures.Count == 0
            ? Success(operation)
            : Failure(
                operation,
                0,
                "Some drives could not be flushed. " + string.Join(" ", failures));
    }

    private static unsafe int SetMemoryListCommand(int command)
    {
        return NativeSystemInformationMethods.NtSetSystemInformation(
            SystemInformationClass.SystemMemoryListInformation,
            (IntPtr)(&command),
            sizeof(int));
    }

    private static OperationOutcome? PrivilegeFailure(MemoryOperation operation, string privilege)
    {
        if (ProcessPrivileges.TryEnable(privilege, out var error))
        {
            return null;
        }

        return Failure(
            operation,
            error,
            "Windows would not enable " + PrivilegeLabel(privilege) + ": " + DescribeWin32(error));
    }

    private static string PrivilegeLabel(string privilege) => privilege switch
    {
        ProcessPrivileges.ProfileSingleProcess => "the profile single process privilege",
        ProcessPrivileges.IncreaseQuota => "the adjust memory quotas privilege",
        _ => "a required privilege",
    };

    private static OperationOutcome FromStatus(MemoryOperation operation, int status) =>
        status == 0
            ? Success(operation)
            : Failure(operation, status, DescribeNtStatus(status));

    private static OperationOutcome Success(MemoryOperation operation) => new()
    {
        Operation = operation,
        Succeeded = true,
        Duration = TimeSpan.Zero,
    };

    private static OperationOutcome Failure(MemoryOperation operation, int code, string message) => new()
    {
        Operation = operation,
        Succeeded = false,
        Duration = TimeSpan.Zero,
        NativeErrorCode = code,
        FailureMessage = message,
    };

    private static OperationOutcome Win32Failure(MemoryOperation operation, string message)
    {
        var error = Marshal.GetLastPInvokeError();

        return Failure(operation, error, message + ": " + DescribeWin32(error));
    }

    private static string DescribeNtStatus(int status)
    {
        var value = unchecked((uint)status);
        var code = value.ToString("X8", CultureInfo.InvariantCulture);

        return value switch
        {
            0xC0000061 =>
                "Windows reported the process does not hold the privilege this operation "
                + "needs (0xC0000061).",
            0xC000000D => "Windows rejected the request as invalid (0xC000000D).",
            0xC0000023 => "Windows reported the request buffer was the wrong size (0xC0000023).",
            0xC0000001 => "Windows reported the request failed without saying why (0xC0000001).",
            _ => "Windows returned status 0x" + code + ".",
        };
    }

    private static string DescribeWin32(int error) =>
        new Win32Exception(error).Message
        + " ("
        + error.ToString(CultureInfo.InvariantCulture)
        + ")";
}
