using System.Runtime.InteropServices;

namespace NorlithCleaner.Platform.Security;

/// <summary>
/// Privileges the memory operations ask the process token to enable.
/// </summary>
internal static class ProcessPrivileges
{
    /// <summary>Needed to profile and adjust the memory of a single process.</summary>
    internal const string ProfileSingleProcess = "SeProfileSingleProcessPrivilege";

    /// <summary>Needed to change the size of the system file cache.</summary>
    internal const string IncreaseQuota = "SeIncreaseQuotaPrivilege";

    /// <summary>
    /// Enables one privilege on the current process token.
    /// </summary>
    /// <param name="privilege">The privilege name, such as <c>SeProfileSingleProcessPrivilege</c>.</param>
    /// <param name="errorCode">
    /// The Win32 error on failure, or <see cref="NativePrivilegeMethods.ErrorNotAllAssigned"/>
    /// when the process is not granted the privilege at all.
    /// </param>
    /// <returns><see langword="true"/> when the privilege was enabled.</returns>
    /// <remarks>
    /// <c>AdjustTokenPrivileges</c> returns success even when it enabled nothing, so the
    /// thread's last error is checked as well. Missing that check is how an application
    /// ends up reporting a privilege failure as a permission problem somewhere else.
    /// </remarks>
    internal static bool TryEnable(string privilege, out int errorCode)
    {
        errorCode = 0;

        if (!NativePrivilegeMethods.OpenProcessToken(
                NativePrivilegeMethods.GetCurrentProcess(),
                NativePrivilegeMethods.TokenAdjustPrivileges | NativePrivilegeMethods.TokenQuery,
                out var token))
        {
            errorCode = Marshal.GetLastPInvokeError();
            return false;
        }

        try
        {
            if (!NativePrivilegeMethods.LookupPrivilegeValue(null, privilege, out var luid))
            {
                errorCode = Marshal.GetLastPInvokeError();
                return false;
            }

            var state = new TokenPrivileges
            {
                PrivilegeCount = 1,
                Luid = luid,
                Attributes = NativePrivilegeMethods.SePrivilegeEnabled,
            };

            if (!NativePrivilegeMethods.AdjustTokenPrivileges(
                    token,
                    disableAllPrivileges: false,
                    ref state,
                    bufferLength: 0,
                    previousState: IntPtr.Zero,
                    returnLength: IntPtr.Zero))
            {
                errorCode = Marshal.GetLastPInvokeError();
                return false;
            }

            errorCode = Marshal.GetLastPInvokeError();

            return errorCode != NativePrivilegeMethods.ErrorNotAllAssigned;
        }
        finally
        {
            _ = NativePrivilegeMethods.CloseHandle(token);
        }
    }
}
