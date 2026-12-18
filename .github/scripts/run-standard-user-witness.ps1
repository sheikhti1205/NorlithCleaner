#requires -Version 7.2
<#
.SYNOPSIS
Runs the probe's desktop witness as a fresh standard user and checks the result.

.DESCRIPTION
This is the first feasibility probe for the standard-user desktop witness. It
creates one throwaway local account, gives that account an entry on the
interactive window station and its default desktop, and launches
`norlith-probe diagnostic-desktop-witness` as that account through
CreateProcessWithLogonW with LOGON_WITH_PROFILE. The parent then checks the
child's own access token instead of trusting the child's report, closes the
window, and confirms the child's results.

A second bounded process, started the same way, proves that the account's own
profile and HKEY_CURRENT_USER hive are real: it writes a token file under
%USERPROFILE% and a token value under HKCU, and the parent reads both back from
the profile path and from HKEY_USERS\<SID> before removing them.

The script refuses to start in session 0 or without a Shell_TrayWnd window,
because it cannot prove an interactive desktop there.

Everything the script changes is undone in the finally block: the original
access control lists of the scratch folder and the probe executable are
restored, the account's access entries on the interactive window station and
its default desktop are revoked, the account is deleted, and its profile
folder, ProfileList entry and control registry key are removed. The control
helper files in the scratch folder are removed once every assertion has
passed. It never runs the product, never touches the product's settings,
cleanup or sign-in task, and never changes machine security policy.

The account password is generated in memory and passed only to the native logon
call. It is never written to a file, printed, or placed on a command line.

.PARAMETER ProbePath
Path to the built norlith-probe executable.

.PARAMETER OutFolder
A folder that does not exist yet. The witness writes witness-ready.txt and
witness-results.txt there.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ProbePath,

    [Parameter(Mandatory = $true)]
    [string]$OutFolder
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# One small helper class rather than script-level P/Invoke. Every signature and
# structure below follows the documented shape:
#   CreateProcessWithLogonW      winbase.h
#   STARTUPINFO / PROCESS_INFORMATION   processthreadsapi.h
#   NetUserAdd / NetUserDel / USER_INFO_1   lmaccess.h
#   GetTokenInformation / TOKEN_*   securitybaseapi.h, winnt.h
#   GetSecurityInfo / SetSecurityInfo / SetEntriesInAcl / EXPLICIT_ACCESS / TRUSTEE   aclapi.h, accctrl.h
#   OpenWindowStation / OpenDesktop   winuser.h
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Runtime.ExceptionServices;
using System.Text;

public sealed class WitnessChild : IDisposable
{
    public IntPtr ProcessHandle { get; private set; }
    public IntPtr ThreadHandle { get; private set; }
    public IntPtr TokenHandle { get; private set; }
    public int ProcessId { get; private set; }

    internal WitnessChild(IntPtr process, IntPtr thread, IntPtr token, int processId)
    {
        ProcessHandle = process;
        ThreadHandle = thread;
        TokenHandle = token;
        ProcessId = processId;
    }

    public int WaitForExit(int milliseconds)
    {
        int wait = WitnessHost.WaitForSingleObject(ProcessHandle, milliseconds);
        if (wait == WitnessHost.WaitTimeout)
        {
            throw new TimeoutException(
                "Process " + ProcessId + " did not exit within " + milliseconds + " ms.");
        }
        if (wait == WitnessHost.WaitFailed)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "Waiting for process " + ProcessId + " failed.");
        }
        if (wait != WitnessHost.WaitObject0 && wait != WitnessHost.WaitAbandoned)
        {
            throw new InvalidOperationException(
                "Waiting for process " + ProcessId + " returned unexpected status 0x" +
                wait.ToString("X8") + ".");
        }

        int code;
        if (!WitnessHost.GetExitCodeProcess(ProcessHandle, out code))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The exit code of process " + ProcessId + " could not be read.");
        }

        return code;
    }

    public bool IsRunning()
    {
        int wait = WitnessHost.WaitForSingleObject(ProcessHandle, 0);
        if (wait == WitnessHost.WaitObject0 || wait == WitnessHost.WaitAbandoned)
        {
            return false;
        }
        if (wait == WitnessHost.WaitTimeout)
        {
            return true;
        }
        if (wait == WitnessHost.WaitFailed)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "Checking whether process " + ProcessId + " is running failed.");
        }

        throw new InvalidOperationException(
            "Checking process " + ProcessId + " returned unexpected status 0x" +
            wait.ToString("X8") + ".");
    }

    public void Terminate()
    {
        if (!IsRunning())
        {
            return;
        }

        if (!WitnessHost.TerminateProcess(ProcessHandle, 1))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "Process " + ProcessId + " could not be terminated.");
        }

        int wait = WitnessHost.WaitForSingleObject(ProcessHandle, 10000);
        if (wait == WitnessHost.WaitTimeout)
        {
            throw new TimeoutException(
                "Process " + ProcessId + " was terminated but did not exit within 10000 ms.");
        }
        if (wait == WitnessHost.WaitFailed)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "Waiting for terminated process " + ProcessId + " failed.");
        }
        if (wait != WitnessHost.WaitObject0 && wait != WitnessHost.WaitAbandoned)
        {
            throw new InvalidOperationException(
                "Waiting for terminated process " + ProcessId + " returned unexpected status 0x" +
                wait.ToString("X8") + ".");
        }
    }

    public void Dispose()
    {
        if (TokenHandle != IntPtr.Zero) { WitnessHost.CloseHandle(TokenHandle); TokenHandle = IntPtr.Zero; }
        if (ThreadHandle != IntPtr.Zero) { WitnessHost.CloseHandle(ThreadHandle); ThreadHandle = IntPtr.Zero; }
        if (ProcessHandle != IntPtr.Zero) { WitnessHost.CloseHandle(ProcessHandle); ProcessHandle = IntPtr.Zero; }
    }
}

public static class WitnessHost
{
    public const int WaitObject0 = 0;
    public const int WaitAbandoned = 0x00000080;
    public const int WaitTimeout = 0x00000102;
    public const int WaitFailed = unchecked((int)0xFFFFFFFF);

    const int LogonWithProfile = 0x00000001;

    const int TokenQuery = 0x0008;
    const int TokenUser = 1;
    const int TokenGroups = 2;
    const int TokenElevation = 20;
    const int TokenIntegrityLevel = 25;
    // SE_GROUP_ENABLED from winnt.h: the group is enabled in the token.
    const int SeGroupEnabled = 0x00000004;

    // SE_OBJECT_TYPE: SE_WINDOW_OBJECT is 7 (1 would be SE_FILE_OBJECT). Used for
    // the window station and desktop handles only.
    const int SeWindowObject = 7;
    const int DaclSecurityInformation = 0x00000004;
    const int ReadControl = 0x00020000;
    const int WriteDac = 0x00040000;
    const int GenericAll = unchecked((int)0x10000000);
    // Object-specific rights from winuser.h. OpenDesktop requires
    // DESKTOP_READOBJECTS and DESKTOP_WRITEOBJECTS alongside READ_CONTROL and
    // WRITE_DAC; window station association uses WINSTA_ENUMDESKTOPS.
    const int WinStaEnumDesktops = 0x00000001;
    const int DesktopReadObjects = 0x00000001;
    const int DesktopWriteObjects = 0x00000080;
    const int SetAccess = 2;
    const int RevokeAccess = 4;
    const int TrusteeIsSid = 0;
    const int TrusteeIsUser = 1;

    const int UserPrivUser = 1;
    const int UfScript = 0x00000001;
    const int UfDontExpirePassword = 0x00010000;

    const int WmClose = 0x0010;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct STARTUPINFO
    {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX;
        public int dwY;
        public int dwXSize;
        public int dwYSize;
        public int dwXCountChars;
        public int dwYCountChars;
        public int dwFillAttribute;
        public int dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct PROCESS_INFORMATION
    {
        public IntPtr hProcess;
        public IntPtr hThread;
        public int dwProcessId;
        public int dwThreadId;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct USER_INFO_1
    {
        public string usri1_name;
        public string usri1_password;
        public int usri1_password_age;
        public int usri1_priv;
        public string usri1_home_dir;
        public string usri1_comment;
        public int usri1_flags;
        public string usri1_script_path;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct SID_AND_ATTRIBUTES
    {
        public IntPtr Sid;
        public int Attributes;
    }

    // winnt.h TOKEN_GROUPS: DWORD GroupCount followed by an inline
    // SID_AND_ATTRIBUTES Groups[] array. The single inline element makes
    // Marshal.OffsetOf report the first group at the correct offset: 8 on x64
    // after the alignment padding, 4 on x86. Never hard-code that offset; read
    // it with OffsetOf and step with Marshal.SizeOf(SID_AND_ATTRIBUTES).
    [StructLayout(LayoutKind.Sequential)]
    public struct TOKEN_GROUPS
    {
        public int GroupCount;
        public SID_AND_ATTRIBUTES FirstGroup;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct TOKEN_ELEVATION
    {
        public int TokenIsElevated;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct TOKEN_MANDATORY_LABEL
    {
        public SID_AND_ATTRIBUTES Label;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct TRUSTEE_W
    {
        public IntPtr pMultipleTrustee;
        public int MultipleTrusteeOperation;
        public int TrusteeForm;
        public int TrusteeType;
        public IntPtr ptstrName;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct EXPLICIT_ACCESS_W
    {
        public int grfAccessPermissions;
        public int grfAccessMode;
        public int grfInheritance;
        public TRUSTEE_W Trustee;
    }

    // ---- the account -------------------------------------------------------

    public static void CreateLocalUser(string name, string password)
    {
        var info = new USER_INFO_1
        {
            usri1_name = name,
            usri1_password = password,
            usri1_priv = UserPrivUser,
            usri1_flags = UfScript | UfDontExpirePassword,
        };

        int parameter;
        int status = NetUserAdd(null, 1, ref info, out parameter);
        if (status != 0)
        {
            throw new Exception(
                "NetUserAdd refused the account with status " + status +
                " (parameter index " + parameter + ").");
        }
    }

    public static void DeleteLocalUser(string name)
    {
        int status = NetUserDel(null, name);
        if (status != 0)
        {
            throw new Exception("NetUserDel refused the account with status " + status + ".");
        }
    }

    public static string SidOf(string accountName)
    {
        var account = new NTAccount(accountName);
        var sid = (SecurityIdentifier)account.Translate(typeof(SecurityIdentifier));
        return sid.Value;
    }

    // ---- the child ---------------------------------------------------------

    public static WitnessChild Launch(
        string user,
        string domain,
        string password,
        string application,
        string commandLine,
        string workingDirectory)
    {
        var startup = new STARTUPINFO();
        startup.cb = Marshal.SizeOf(typeof(STARTUPINFO));
        startup.lpDesktop = "winsta0\\default";

        // CreateProcessWithLogonW may write into the command line buffer, so it is
        // passed as a writable StringBuilder rather than a string.
        var command = new StringBuilder(commandLine);

        PROCESS_INFORMATION information;
        if (!CreateProcessWithLogonW(
                user,
                domain,
                password,
                LogonWithProfile,
                application,
                command,
                0,
                IntPtr.Zero,
                workingDirectory,
                ref startup,
                out information))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "CreateProcessWithLogonW failed for " + user + ".");
        }

        IntPtr token;
        if (!OpenProcessToken(information.hProcess, TokenQuery, out token))
        {
            int error = Marshal.GetLastWin32Error();
            CloseHandle(information.hThread);
            CloseHandle(information.hProcess);
            throw new Win32Exception(error, "OpenProcessToken failed for " + user + ".");
        }

        return new WitnessChild(information.hProcess, information.hThread, token, information.dwProcessId);
    }

    // ---- the desktop -------------------------------------------------------

    // The window station and the desktop are granted and revoked separately so
    // the caller can track each change on its own.

    public static void GrantWindowStation(string sidString)
    {
        WithSid(sidString, sid => ApplyToWindowStation(sid, SetAccess));
    }

    public static void GrantDesktop(string sidString)
    {
        WithSid(sidString, sid => ApplyToDesktop(sid, SetAccess));
    }

    public static void RevokeWindowStation(string sidString)
    {
        WithSid(sidString, sid => ApplyToWindowStation(sid, RevokeAccess));
    }

    public static void RevokeDesktop(string sidString)
    {
        WithSid(sidString, sid => ApplyToDesktop(sid, RevokeAccess));
    }

    static void WithSid(string sidString, Action<IntPtr> action)
    {
        IntPtr sid;
        if (!ConvertStringSidToSidW(sidString, out sid))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The SID " + sidString + " could not be converted.");
        }

        try
        {
            action(sid);
        }
        finally
        {
            LocalFree(sid);
        }
    }

    static void ApplyToWindowStation(IntPtr sid, int mode)
    {
        IntPtr station = OpenWindowStationW("winsta0", 0, ReadControl | WriteDac | WinStaEnumDesktops);
        if (station == IntPtr.Zero)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The interactive window station winsta0 could not be opened for its DACL.");
        }

        try
        {
            Apply(station, sid, mode);
        }
        finally
        {
            CloseWindowStation(station);
        }
    }

    static void ApplyToDesktop(IntPtr sid, int mode)
    {
        IntPtr station = OpenWindowStationW("winsta0", 0, ReadControl | WriteDac | WinStaEnumDesktops);
        if (station == IntPtr.Zero)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The interactive window station winsta0 could not be opened to reach its default desktop.");
        }

        try
        {
            IntPtr previous = GetProcessWindowStation();
            if (previous == IntPtr.Zero)
            {
                throw new Win32Exception(
                    Marshal.GetLastWin32Error(),
                    "The process window station could not be read.");
            }

            if (!SetProcessWindowStation(station))
            {
                throw new Win32Exception(
                    Marshal.GetLastWin32Error(),
                    "The interactive window station winsta0 could not be associated with this process.");
            }

            // OpenDesktop acts on the current window station, which is winsta0
            // here. Restore the previous station before changing the DACL; the
            // desktop handle already carries the access rights it was opened with.
            IntPtr desktop = IntPtr.Zero;
            Exception failure = null;
            try
            {
                desktop = OpenDesktopW(
                    "Default",
                    0,
                    0,
                    ReadControl | WriteDac | DesktopReadObjects | DesktopWriteObjects);
                if (desktop == IntPtr.Zero)
                {
                    failure = new Win32Exception(
                        Marshal.GetLastWin32Error(),
                        "The winsta0 default desktop Default could not be opened for its DACL.");
                }
            }
            catch (Exception ex)
            {
                failure = ex;
            }

            if (!SetProcessWindowStation(previous))
            {
                var restore = new Win32Exception(
                    Marshal.GetLastWin32Error(),
                    "The previous window station could not be restored after opening the default desktop.");
                if (desktop != IntPtr.Zero)
                {
                    CloseDesktop(desktop);
                }
                if (failure != null)
                {
                    throw new AggregateException(failure, restore);
                }
                throw restore;
            }

            if (failure != null)
            {
                if (desktop != IntPtr.Zero)
                {
                    CloseDesktop(desktop);
                }
                ExceptionDispatchInfo.Capture(failure).Throw();
            }

            try
            {
                Apply(desktop, sid, mode);
            }
            finally
            {
                CloseDesktop(desktop);
            }
        }
        finally
        {
            CloseWindowStation(station);
        }
    }

    static void Apply(IntPtr handle, IntPtr sid, int mode)
    {
        IntPtr owner;
        IntPtr group;
        IntPtr dacl;
        IntPtr sacl;
        IntPtr descriptor;

        int status = GetSecurityInfo(
            handle,
            SeWindowObject,
            DaclSecurityInformation,
            out owner,
            out group,
            out dacl,
            out sacl,
            out descriptor);
        if (status != 0)
        {
            throw new Exception("GetSecurityInfo failed with status " + status + ".");
        }

        try
        {
            // A NULL DACL grants everyone full access; passing it to
            // SetEntriesInAclW as a NULL OldAcl would replace it with just the
            // one explicit entry. Refuse to touch an unrestricted object.
            if (dacl == IntPtr.Zero)
            {
                throw new InvalidOperationException(
                    "The window station or desktop has a NULL DACL (unrestricted access); " +
                    "refusing to replace it with one explicit entry.");
            }

            var entry = new EXPLICIT_ACCESS_W
            {
                grfAccessPermissions = GenericAll,
                grfAccessMode = mode,
                grfInheritance = 0,
                Trustee = new TRUSTEE_W
                {
                    pMultipleTrustee = IntPtr.Zero,
                    MultipleTrusteeOperation = 0,
                    TrusteeForm = TrusteeIsSid,
                    TrusteeType = TrusteeIsUser,
                    ptstrName = sid,
                },
            };

            IntPtr acl;
            status = SetEntriesInAclW(1, ref entry, dacl, out acl);
            if (status != 0)
            {
                throw new Exception("SetEntriesInAcl failed with status " + status + ".");
            }

            try
            {
                status = SetSecurityInfo(
                    handle,
                    SeWindowObject,
                    DaclSecurityInformation,
                    IntPtr.Zero,
                    IntPtr.Zero,
                    acl,
                    IntPtr.Zero);
                if (status != 0)
                {
                    throw new Exception("SetSecurityInfo failed with status " + status + ".");
                }
            }
            finally
            {
                LocalFree(acl);
            }
        }
        finally
        {
            if (descriptor != IntPtr.Zero)
            {
                LocalFree(descriptor);
            }
        }
    }

    // ---- the token ---------------------------------------------------------

    public static string TokenUserSid(IntPtr token)
    {
        IntPtr buffer = ReadToken(token, TokenUser);
        try
        {
            var user = (SID_AND_ATTRIBUTES)Marshal.PtrToStructure(buffer, typeof(SID_AND_ATTRIBUTES));
            return new SecurityIdentifier(user.Sid).Value;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static bool TokenIsElevated(IntPtr token)
    {
        IntPtr buffer = ReadToken(token, TokenElevation);
        try
        {
            var elevation = (TOKEN_ELEVATION)Marshal.PtrToStructure(buffer, typeof(TOKEN_ELEVATION));
            return elevation.TokenIsElevated != 0;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public static int TokenIntegrityLevelRid(IntPtr token)
    {
        IntPtr buffer = ReadToken(token, TokenIntegrityLevel);
        try
        {
            var label = (TOKEN_MANDATORY_LABEL)Marshal.PtrToStructure(buffer, typeof(TOKEN_MANDATORY_LABEL));
            byte count = Marshal.ReadByte(GetSidSubAuthorityCount(label.Label.Sid));
            return Marshal.ReadInt32(GetSidSubAuthority(label.Label.Sid, count - 1));
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    static IntPtr ReadToken(IntPtr token, int informationClass)
    {
        int size;
        GetTokenInformation(token, informationClass, IntPtr.Zero, 0, out size);
        if (size <= 0)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The token information size could not be read.");
        }

        IntPtr buffer = Marshal.AllocHGlobal(size);
        if (!GetTokenInformation(token, informationClass, buffer, size, out size))
        {
            int error = Marshal.GetLastWin32Error();
            Marshal.FreeHGlobal(buffer);
            throw new Win32Exception(error, "The token information could not be read.");
        }

        return buffer;
    }

    public static bool IsMember(IntPtr token, string sidString)
    {
        // A process primary token is not an impersonation token, so
        // CheckTokenMembership cannot inspect it. Read TokenGroups instead and
        // look for an enabled group with the requested SID.
        IntPtr buffer = ReadToken(token, TokenGroups);
        try
        {
            // Read only the DWORD GroupCount here; marshalling the whole struct
            // would read past a buffer that holds no inline groups.
            int count = Marshal.ReadInt32(buffer);

            // The groups are inline after GroupCount. OffsetOf accounts for the
            // x64 alignment padding before the first SID_AND_ATTRIBUTES.
            IntPtr first = IntPtr.Add(
                buffer,
                Marshal.OffsetOf(typeof(TOKEN_GROUPS), "FirstGroup").ToInt32());
            int stride = Marshal.SizeOf(typeof(SID_AND_ATTRIBUTES));

            for (int index = 0; index < count; index++)
            {
                var group = (SID_AND_ATTRIBUTES)Marshal.PtrToStructure(
                    IntPtr.Add(first, index * stride),
                    typeof(SID_AND_ATTRIBUTES));
                if ((group.Attributes & SeGroupEnabled) == 0)
                {
                    continue;
                }

                string groupSid = new SecurityIdentifier(group.Sid).Value;
                if (string.Equals(groupSid, sidString, StringComparison.OrdinalIgnoreCase))
                {
                    return true;
                }
            }

            return false;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    // ---- the desktop as the shell sees it ----------------------------------

    public static int ProcessSession(int processId)
    {
        int session;
        if (!ProcessIdToSessionId(processId, out session))
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The session of process " + processId + " could not be read.");
        }

        return session;
    }

    public static IntPtr FindWindow(string className, string windowName)
    {
        return FindWindowW(className, windowName);
    }

    public static bool PostClose(IntPtr window)
    {
        return PostMessageW(window, WmClose, IntPtr.Zero, IntPtr.Zero);
    }

    // Returns the process that owns the window, failing when the window handle
    // is not valid.
    public static int WindowProcessId(IntPtr window)
    {
        uint processId;
        uint threadId = GetWindowThreadProcessId(window, out processId);
        if (threadId == 0 || processId == 0)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The owning process of window 0x" + window.ToInt64().ToString("X") +
                " could not be read.");
        }

        return (int)processId;
    }

    public static string WindowClass(IntPtr window)
    {
        var name = new StringBuilder(256);
        int length = GetClassNameW(window, name, name.Capacity);
        if (length <= 0)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The class of window 0x" + window.ToInt64().ToString("X") +
                " could not be read.");
        }

        return name.ToString();
    }

    public static string WindowTitle(IntPtr window)
    {
        var title = new StringBuilder(512);
        int length = GetWindowTextW(window, title, title.Capacity);
        if (length <= 0)
        {
            throw new Win32Exception(
                Marshal.GetLastWin32Error(),
                "The title of window 0x" + window.ToInt64().ToString("X") +
                " could not be read.");
        }

        return title.ToString();
    }

    // ---- imports -----------------------------------------------------------

    [DllImport("netapi32.dll", CharSet = CharSet.Unicode)]
    public static extern int NetUserAdd(string serverName, int level, ref USER_INFO_1 buffer, out int parameterError);

    [DllImport("netapi32.dll", CharSet = CharSet.Unicode)]
    public static extern int NetUserDel(string serverName, string userName);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool CreateProcessWithLogonW(
        string userName,
        string domain,
        string password,
        int logonFlags,
        string applicationName,
        [In, Out] StringBuilder commandLine,
        int creationFlags,
        IntPtr environment,
        string currentDirectory,
        ref STARTUPINFO startupInfo,
        out PROCESS_INFORMATION processInformation);

    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern bool OpenProcessToken(IntPtr processHandle, int desiredAccess, out IntPtr tokenHandle);

    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern bool GetTokenInformation(
        IntPtr tokenHandle,
        int informationClass,
        IntPtr information,
        int informationLength,
        out int returnLength);

    [DllImport("advapi32.dll")]
    public static extern IntPtr GetSidSubAuthorityCount(IntPtr sid);

    [DllImport("advapi32.dll")]
    public static extern IntPtr GetSidSubAuthority(IntPtr sid, int subAuthority);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern bool ConvertStringSidToSidW(string stringSid, out IntPtr sid);

    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern int GetSecurityInfo(
        IntPtr handle,
        int objectType,
        int securityInfo,
        out IntPtr owner,
        out IntPtr group,
        out IntPtr dacl,
        out IntPtr sacl,
        out IntPtr descriptor);

    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern int SetSecurityInfo(
        IntPtr handle,
        int objectType,
        int securityInfo,
        IntPtr owner,
        IntPtr group,
        IntPtr dacl,
        IntPtr sacl);

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int SetEntriesInAclW(int count, ref EXPLICIT_ACCESS_W entries, IntPtr oldAcl, out IntPtr newAcl);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr GetProcessWindowStation();

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool SetProcessWindowStation(IntPtr windowStation);

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr OpenWindowStationW(string name, int inherit, int desiredAccess);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool CloseWindowStation(IntPtr station);

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr OpenDesktopW(string name, int flags, int inherit, int desiredAccess);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool CloseDesktop(IntPtr desktop);

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string className, string windowName);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr window, StringBuilder className, int maxCount);

    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr window, StringBuilder text, int maxCount);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool PostMessageW(IntPtr window, int message, IntPtr wParam, IntPtr lParam);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool ProcessIdToSessionId(int processId, out int sessionId);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern int WaitForSingleObject(IntPtr handle, int milliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool GetExitCodeProcess(IntPtr process, out int exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool TerminateProcess(IntPtr process, int exitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool CloseHandle(IntPtr handle);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr LocalFree(IntPtr memory);
}
'@

function New-WitnessPassword {
    $letters = 'abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ'
    $digits = '23456789'
    $symbols = '!@#$%^&*-_=+'

    $bytes = [byte[]]::new(48)
    $generator = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try {
        $generator.GetBytes($bytes)
    }
    finally {
        $generator.Dispose()
    }

    $body = for ($index = 0; $index -lt 28; $index++) {
        $letters[$bytes[$index] % $letters.Length]
    }
    $tail = for ($index = 28; $index -lt 32; $index++) {
        $symbols[$bytes[$index] % $symbols.Length]
    }
    $number = $digits[$bytes[32] % $digits.Length]

    # Upper, lower, digit and symbol in one 36 character secret.
    'Aa1' + ($body -join '') + $number + ($tail -join '')
}

function Grant-FileAccess {
    param(
        [string]$Path,
        [string]$Sid,
        [System.Security.AccessControl.FileSystemRights]$Rights,
        [switch]$Inherit
    )

    $identity = [System.Security.Principal.SecurityIdentifier]::new($Sid)
    $original = Get-Acl -LiteralPath $Path
    $acl = Get-Acl -LiteralPath $Path
    if ($Inherit) {
        $flags = [System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor
            [System.Security.AccessControl.InheritanceFlags]::ObjectInherit
        $rule = [System.Security.AccessControl.FileSystemAccessRule]::new(
            $identity,
            $Rights,
            $flags,
            [System.Security.AccessControl.PropagationFlags]::None,
            [System.Security.AccessControl.AccessControlType]::Allow)
    }
    else {
        $rule = [System.Security.AccessControl.FileSystemAccessRule]::new(
            $identity,
            $Rights,
            [System.Security.AccessControl.AccessControlType]::Allow)
    }

    $acl.AddAccessRule($rule)
    Set-Acl -LiteralPath $Path -AclObject $acl
    # Return the ACL from before the change so the caller can restore it.
    return $original
}

function Wait-ForFile {
    param([string]$Path, [int]$TimeoutSeconds)

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if (Test-Path -LiteralPath $Path -PathType Leaf) { return $true }
        Start-Sleep -Milliseconds 200
    }

    return (Test-Path -LiteralPath $Path -PathType Leaf)
}

# The probe writes "name=value" and may add a detail after the verdict, as in
# "tray-added=ok tip=...". The verdict is the first word.
function Read-Report {
    param([string]$Path)

    $map = @{}
    foreach ($line in @(Get-Content -LiteralPath $Path)) {
        if ($line -match '^(?<key>[A-Za-z0-9-]+)=(?<value>.*)$') {
            $map[$Matches.key] = $Matches.value.Trim()
        }
    }

    return $map
}

function ConvertTo-NormalizedPath {
    param([string]$Path)

    if ([string]::IsNullOrWhiteSpace($Path)) { return '' }
    $trim = [char[]]@(
        [System.IO.Path]::DirectorySeparatorChar,
        [System.IO.Path]::AltDirectorySeparatorChar
    )
    return ([System.IO.Path]::GetFullPath($Path)).TrimEnd($trim)
}

function Add-CleanupFailure {
    param(
        [System.Collections.Generic.List[string]]$Failures,
        [string]$Message
    )

    Write-Warning $Message
    $Failures.Add($Message)
}

# Waits for a complete status line rather than for the file to merely exist.
function Wait-ForControlStatus {
    param([string]$Path, [int]$TimeoutSeconds)

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if (Test-Path -LiteralPath $Path -PathType Leaf) {
            try {
                $text = "$(Get-Content -LiteralPath $Path -Raw -ErrorAction Stop)".Trim()
                if ($text -match '^control=(ok|no-profile|reg-failed)$') {
                    return (Read-Report -Path $Path)
                }
            }
            catch { }
        }
        Start-Sleep -Milliseconds 200
    }

    return $null
}

# Waits until the profile file holds the expected path, not a partial write.
function Wait-ForProfilePath {
    param([string]$Path, [string]$ExpectedPath, [int]$TimeoutSeconds)

    $expected = ConvertTo-NormalizedPath $ExpectedPath
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if (Test-Path -LiteralPath $Path -PathType Leaf) {
            try {
                $text = "$(Get-Content -LiteralPath $Path -Raw -ErrorAction Stop)".Trim()
                if ($text.Length -gt 0 -and (ConvertTo-NormalizedPath $text) -eq $expected) {
                    return $text
                }
            }
            catch { }
        }
        Start-Sleep -Milliseconds 200
    }

    return $null
}

function Get-Verdict {
    param([string]$Value)

    if ($null -eq $Value) { return $null }
    return ($Value -split ' ', 2)[0]
}

function Assert-True {
    param([bool]$Condition, [string]$Message)

    if (-not $Condition) { throw $Message }
}

$probe = (Resolve-Path -LiteralPath $ProbePath -ErrorAction Stop).ProviderPath
if (-not (Test-Path -LiteralPath $probe -PathType Leaf)) {
    throw "The probe executable is missing at $probe."
}

if (Test-Path -LiteralPath $OutFolder) {
    throw "The witness folder already exists at $OutFolder. Refusing to reuse stale evidence."
}

New-Item -ItemType Directory -Path $OutFolder -Force | Out-Null
$folder = (Resolve-Path -LiteralPath $OutFolder).ProviderPath

$readyPath = Join-Path $folder 'witness-ready.txt'
$resultsPath = Join-Path $folder 'witness-results.txt'

$diag = [ordered]@{}
$accountName = $null
$password = $null
$sid = $null
$child = $null
$control = $null
$controlKey = $null
$controlFile = $null
$profilePath = $null
$releasePath = $null
$expectedProfile = $null
$expectedProfileCanonical = $null
$traySession = $null
$stationGranted = $false
$desktopGranted = $false
$fileAclOriginals = [ordered]@{}
$originalFailure = $null
$cleanupFailures = [System.Collections.Generic.List[string]]::new()

try {
    # ---- the runner must offer a real interactive session -----------------
    $parentSession = [System.Diagnostics.Process]::GetCurrentProcess().SessionId
    $diag['parent-session'] = $parentSession
    if ($parentSession -eq 0) {
        throw 'The runner runs in session 0, which has no interactive desktop or taskbar for a desktop witness.'
    }

    $tray = [WitnessHost]::FindWindow('Shell_TrayWnd', $null)
    $diag['shell-tray-wnd'] = ('0x{0:X}' -f $tray.ToInt64())
    if ($tray.ToInt64() -eq 0) {
        throw 'The runner has no Shell_TrayWnd window, so it has no interactive taskbar or notification area.'
    }

    $trayPid = [WitnessHost]::WindowProcessId($tray)
    $traySession = [WitnessHost]::ProcessSession($trayPid)
    $diag['shell-tray-pid'] = $trayPid
    $diag['shell-tray-session'] = $traySession
    if ($traySession -ne $parentSession) {
        throw "The Shell_TrayWnd window is in session $traySession, not the runner session $parentSession."
    }

    # ---- one fresh standard account --------------------------------------
    $accountName = 'nw' + [guid]::NewGuid().ToString('N').Substring(0, 10)
    $password = New-WitnessPassword
    [WitnessHost]::CreateLocalUser($accountName, $password)
    $diag['account'] = $accountName
    $expectedProfile = Join-Path (Join-Path $env:SystemDrive 'Users') $accountName
    $expectedProfileCanonical = ConvertTo-NormalizedPath $expectedProfile
    $diag['expected-profile'] = $expectedProfile

    for ($attempt = 0; $attempt -lt 20 -and -not $sid; $attempt++) {
        try {
            $sid = [WitnessHost]::SidOf($accountName)
        }
        catch {
            Start-Sleep -Milliseconds 250
        }
    }
    if (-not $sid) { throw "The new account $accountName has no resolvable SID." }
    $diag['sid'] = $sid

    # ---- access for that account only ------------------------------------
    $fileAclOriginals[$folder] = Grant-FileAccess -Path $folder -Sid $sid -Rights Modify -Inherit
    $fileAclOriginals[$probe] = Grant-FileAccess -Path $probe -Sid $sid -Rights ReadAndExecute
    # Mark each grant as attempted before the edit so cleanup also revokes a
    # partial grant.
    $stationGranted = $true
    [WitnessHost]::GrantWindowStation($sid)
    $desktopGranted = $true
    [WitnessHost]::GrantDesktop($sid)

    # ---- start the witness as the account --------------------------------
    $commandLine = '"{0}" diagnostic-desktop-witness "{1}"' -f $probe, $folder
    $child = [WitnessHost]::Launch($accountName, '.', $password, $probe, $commandLine, $folder)
    $diag['child-pid'] = $child.ProcessId

    # ---- the parent reads the token, not the child's report --------------
    $tokenSid = [WitnessHost]::TokenUserSid($child.TokenHandle)
    $elevated = [WitnessHost]::TokenIsElevated($child.TokenHandle)
    $admin = [WitnessHost]::IsMember($child.TokenHandle, 'S-1-5-32-544')
    $integrity = [WitnessHost]::TokenIntegrityLevelRid($child.TokenHandle)
    $childSession = [WitnessHost]::ProcessSession($child.ProcessId)

    $diag['token-user'] = $tokenSid
    $diag['elevation'] = $elevated
    $diag['administrators'] = $admin
    $diag['integrity'] = ('0x{0:X}' -f $integrity)
    $diag['child-session'] = $childSession

    Assert-True ($tokenSid -eq $sid) "The child token user is $tokenSid, not the created account $sid."
    Assert-True (-not $elevated) 'The child token is elevated.'
    Assert-True (-not $admin) 'The child token is a member of the Administrators group.'
    Assert-True ($integrity -eq 0x2000) ('The child token integrity is 0x{0:X}, not Medium (0x2000).' -f $integrity)
    Assert-True ($parentSession -gt 0) "The runner is in session $parentSession; a desktop witness needs a user session above 0."
    Assert-True ($childSession -gt 0) "The child runs in session $childSession; a desktop witness needs a user session above 0."
    Assert-True ($childSession -eq $parentSession) "The child runs in session $childSession and the runner in session $parentSession."
    Assert-True ($traySession -eq $childSession) "The Shell_TrayWnd window is in session $traySession but the child runs in session $childSession."

    # ---- the child's own evidence ----------------------------------------
    $readyDeadline = (Get-Date).AddSeconds(90)
    while (-not (Test-Path -LiteralPath $readyPath -PathType Leaf)) {
        if (-not $child.IsRunning()) {
            $exitCode = $child.WaitForExit(1000)
            $diag['witness-exit'] = $exitCode
            throw "The witness exited with code $exitCode before writing its ready report at $readyPath."
        }
        if ((Get-Date) -ge $readyDeadline) {
            throw "The witness wrote no ready report at $readyPath within 90 seconds."
        }
        Start-Sleep -Milliseconds 200
    }

    $ready = Read-Report -Path $readyPath
    Write-Host '--- witness-ready.txt ---'
    Get-Content -LiteralPath $readyPath | ForEach-Object { Write-Host $_ }

    Assert-True ($ready['result'] -eq 'ready') "The ready report says '$($ready['result'])' instead of 'ready'."
    Assert-True ("$($ready['pid'])" -eq "$($child.ProcessId)") "The ready report names pid $($ready['pid']) but the launched process is $($child.ProcessId)."
    Assert-True ((Get-Verdict $ready['window-created']) -eq 'ok') 'The witness did not create its window.'
    Assert-True ((Get-Verdict $ready['tray-added']) -eq 'ok') 'The witness did not add its notification-area icon.'
    if (-not $ready.ContainsKey('hwnd')) { throw 'The ready report has no hwnd entry.' }
    foreach ($key in @('class', 'title')) {
        Assert-True ($ready.ContainsKey($key) -and -not [string]::IsNullOrWhiteSpace($ready[$key])) "The ready report has no $key entry."
    }

    $window = [Convert]::ToInt64($ready['hwnd'], 16)
    Assert-True ($window -ne 0) 'The ready report has a zero window handle.'

    # The parent checks who owns the window handle and what it is before
    # posting WM_CLOSE, rather than trusting the ready report alone.
    $windowHandle = [IntPtr]$window
    $ownerPid = [WitnessHost]::WindowProcessId($windowHandle)
    $windowClass = [WitnessHost]::WindowClass($windowHandle)
    $windowTitle = [WitnessHost]::WindowTitle($windowHandle)
    $diag['window-owner-pid'] = $ownerPid
    $diag['window-class'] = $windowClass
    $diag['window-title'] = $windowTitle
    Assert-True ($ownerPid -eq $child.ProcessId) "The ready hwnd belongs to process $ownerPid, not the launched witness $($child.ProcessId)."
    Assert-True ($windowClass -eq $ready['class']) "The ready hwnd class is '$windowClass', not '$($ready['class'])'."
    Assert-True ($windowTitle -eq $ready['title']) "The ready hwnd title is '$windowTitle', not '$($ready['title'])'."

    # ---- close it from outside, inside the witness hold ------------------
    if (-not [WitnessHost]::PostClose($windowHandle)) {
        throw 'WM_CLOSE could not be posted to the witness window.'
    }

    $exitCode = $child.WaitForExit(60000)
    $diag['witness-exit'] = $exitCode
    Assert-True ($exitCode -eq 0) "The witness exited with code $exitCode."

    if (-not (Wait-ForFile -Path $resultsPath -TimeoutSeconds 30)) {
        throw "The witness wrote no results report at $resultsPath."
    }

    $results = Read-Report -Path $resultsPath
    Write-Host '--- witness-results.txt ---'
    Get-Content -LiteralPath $resultsPath | ForEach-Object { Write-Host $_ }

    Assert-True ($results['result'] -eq 'ok') "The witness reported '$($results['result'])'."
    Assert-True ($results['failures'] -eq '0') "The witness reported $($results['failures']) failure(s)."
    Assert-True ($results['closed-by'] -eq 'parent') "The witness was closed by '$($results['closed-by'])' instead of the parent."
    Assert-True ((Get-Verdict $results['tray-removed']) -eq 'ok') 'The witness did not remove its notification-area icon.'
    Assert-True ((Get-Verdict $results['window-destroyed']) -eq 'ok') 'The witness did not destroy its window.'
    Assert-True ((Get-Verdict $results['window-class-released']) -eq 'ok') 'The witness did not release its window class.'

    # ---- the account's own profile and HKEY_CURRENT_USER -----------------
    $controlToken = [guid]::NewGuid().ToString('N')
    $controlKey = "Software\NorlithWitnessControl-$controlToken"
    $controlFile = "norlith-witness-control-$controlToken.txt"
    $statusPath = Join-Path $folder 'profile-control-status.txt'
    $profileFile = Join-Path $folder 'profile-control-profile.txt'
    $releasePath = Join-Path $folder 'profile-control-release.txt'
    $scriptPath = Join-Path $folder 'profile-control.cmd'

    # The control process writes the profile path and both tokens, then waits for
    # the parent to release it so the hive stays loaded while it is read.
    $script = @"
@echo off
setlocal
if not defined USERPROFILE (echo control=no-profile> "$statusPath" & exit /b 4)
echo %USERPROFILE% > "$profileFile"
echo $controlToken > "%USERPROFILE%\$controlFile"
reg add "HKCU\$controlKey" /v Token /d $controlToken /f >nul 2>&1
if errorlevel 1 (echo control=reg-failed> "$statusPath" & exit /b 3)
echo control=ok> "$statusPath"
set /a loops=0
:hold
set /a loops+=1
if %loops% gtr 120 exit /b 5
if exist "$releasePath" goto done
ping -n 2 127.0.0.1 >nul
goto hold
:done
exit /b 0
"@
    Set-Content -LiteralPath $scriptPath -Value $script -Encoding ascii

    $command = Join-Path $env:SystemRoot 'System32\cmd.exe'
    $controlLine = '"{0}" /c "{1}"' -f $command, $scriptPath
    $control = [WitnessHost]::Launch($accountName, '.', $password, $command, $controlLine, $folder)
    $diag['control-pid'] = $control.ProcessId

    $status = Wait-ForControlStatus -Path $statusPath -TimeoutSeconds 90
    if ($null -eq $status) {
        throw "The profile control process wrote no complete status at $statusPath."
    }
    Assert-True ($status['control'] -eq 'ok') "The profile control process reported '$($status['control'])'."

    $profilePath = Wait-ForProfilePath -Path $profileFile -ExpectedPath $expectedProfile -TimeoutSeconds 30
    if ($null -eq $profilePath) {
        throw "The profile control process wrote no profile matching $expectedProfile at $profileFile."
    }
    $diag['control-profile'] = $profilePath
    Assert-True ($profilePath.Length -gt 0) 'The profile control process reported an empty profile path.'
    Assert-True ((ConvertTo-NormalizedPath $profilePath) -eq $expectedProfileCanonical) "The profile control process reported '$profilePath' instead of the expected profile '$expectedProfile'."

    $writtenFile = Join-Path $profilePath $controlFile
    Assert-True (Test-Path -LiteralPath $writtenFile -PathType Leaf) "The control file $writtenFile is missing from the account profile."
    $written = "$(Get-Content -LiteralPath $writtenFile -Raw)".Trim()
    Assert-True ($written -eq $controlToken) "The control file holds '$written' instead of the token."

    $hivePath = "Registry::HKEY_USERS\$sid\$controlKey"
    Assert-True (Test-Path -LiteralPath $hivePath) "The account hive is not loaded at HKEY_USERS\$sid."
    $value = (Get-ItemProperty -LiteralPath $hivePath -Name Token).Token
    Assert-True ($value -eq $controlToken) "HKEY_USERS\$sid holds '$value' instead of the token."
    Assert-True (-not (Test-Path -LiteralPath "HKCU:\$controlKey")) 'The control key was written to the runner profile instead of the new account.'

    Remove-Item -LiteralPath $hivePath -Recurse -Force
    Assert-True (-not (Test-Path -LiteralPath $hivePath)) 'The control key is still present after removal.'
    Remove-Item -LiteralPath $writtenFile -Force
    Assert-True (-not (Test-Path -LiteralPath $writtenFile)) 'The control file is still present after removal.'

    Set-Content -LiteralPath $releasePath -Value 'release' -Encoding ascii
    $controlExit = $control.WaitForExit(60000)
    $diag['control-exit'] = $controlExit
    Assert-True ($controlExit -eq 0) "The profile control process exited with code $controlExit."

    # The control files are only needed while the checks above run.
    foreach ($artifact in @($scriptPath, $statusPath, $profileFile, $releasePath)) {
        try {
            if (Test-Path -LiteralPath $artifact -PathType Leaf) {
                Remove-Item -LiteralPath $artifact -Force -ErrorAction Stop
            }
        }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The control artifact $artifact could not be removed: $($_.Exception.Message)"
        }
    }

    Write-Host ''
    Write-Host 'Standard-user desktop witness'
    Write-Host ('  account              {0}' -f $accountName)
    Write-Host ('  sid                  {0}' -f $sid)
    Write-Host ('  token user           {0}' -f $tokenSid)
    Write-Host ('  elevation            {0}' -f $elevated)
    Write-Host ('  administrators       {0}' -f $admin)
    Write-Host ('  integrity            {0}' -f $diag['integrity'])
    Write-Host ('  session              {0} (runner {1})' -f $childSession, $parentSession)
    Write-Host ('  shell tray window    {0}' -f $diag['shell-tray-wnd'])
    Write-Host ('  profile              {0}' -f $profilePath)
    Write-Host ('  closed by            {0}' -f $results['closed-by'])
    Write-Host 'result=ok'
}
catch {
    $failure = $_
    $originalFailure = $failure
    Write-Host ''
    Write-Host 'Standard-user desktop witness failed'
    foreach ($key in $diag.Keys) {
        try { Write-Host ('  {0,-20} {1}' -f $key, $diag[$key]) }
        catch { Write-Host ('  {0,-20} <could not be printed>' -f $key) }
    }

    foreach ($name in @('witness-ready.txt', 'witness-results.txt', 'profile-control-status.txt')) {
        try {
            $path = Join-Path $folder $name
            if (Test-Path -LiteralPath $path -PathType Leaf) {
                Write-Host ('--- {0} ---' -f $name)
                Get-Content -LiteralPath $path -ErrorAction Stop | ForEach-Object { Write-Host $_ }
            }
            else {
                Write-Host ('--- {0} missing ---' -f $name)
            }
        }
        catch {
            Write-Host ('--- {0} could not be read: {1} ---' -f $name, $_.Exception.Message)
        }
    }

    try {
        $tray = [WitnessHost]::FindWindow('Shell_TrayWnd', $null)
        Write-Host ('  shell-tray-wnd       0x{0:X}' -f $tray.ToInt64())
    }
    catch {
        Write-Host ('  shell-tray-wnd       could not be read: {0}' -f $_.Exception.Message)
    }
    Write-Host ('  evidence folder      {0}' -f $folder)
    throw $failure
}
finally {
    # Release a waiting control process before it is stopped.
    if ($null -ne $releasePath) {
        try {
            if (-not (Test-Path -LiteralPath $releasePath)) {
                Set-Content -LiteralPath $releasePath -Value 'release' -Encoding ascii -ErrorAction Stop
            }
        }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The control release file $releasePath could not be written: $($_.Exception.Message)"
        }
    }

    if ($null -ne $control) {
        try { $control.Terminate() }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The profile control process $($control.ProcessId) could not be stopped: $($_.Exception.Message)"
        }
        try { $control.Dispose() }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The profile control process handles could not be closed: $($_.Exception.Message)"
        }
    }

    if ($null -ne $child) {
        try { $child.Terminate() }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The witness process $($child.ProcessId) could not be stopped: $($_.Exception.Message)"
        }
        try { $child.Dispose() }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The witness process handles could not be closed: $($_.Exception.Message)"
        }
    }

    # Remove the account's control key even when the run failed earlier.
    if ($controlKey) {
        $registryPaths = @()
        if ($sid) { $registryPaths += "Registry::HKEY_USERS\$sid\$controlKey" }
        $registryPaths += "HKCU:\$controlKey"
        foreach ($registryPath in $registryPaths) {
            try {
                if (Test-Path -LiteralPath $registryPath) {
                    Remove-Item -LiteralPath $registryPath -Recurse -Force -ErrorAction Stop
                }
                if (Test-Path -LiteralPath $registryPath) {
                    Add-CleanupFailure -Failures $cleanupFailures -Message "The control registry key $registryPath is still present."
                }
            }
            catch {
                Add-CleanupFailure -Failures $cleanupFailures -Message "The control registry key $registryPath could not be removed: $($_.Exception.Message)"
            }
        }
    }

    # Each grant is tracked separately so a partial desktop grant still revokes
    # the window station entry and vice versa.
    if ($desktopGranted -and $sid) {
        try { [WitnessHost]::RevokeDesktop($sid) }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The default desktop DACL entry for $sid could not be removed: $($_.Exception.Message)"
        }
    }

    if ($stationGranted -and $sid) {
        try { [WitnessHost]::RevokeWindowStation($sid) }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The window station winsta0 DACL entry for $sid could not be removed: $($_.Exception.Message)"
        }
    }

    # Restore the ACLs captured before Grant-FileAccess changed them.
    foreach ($path in $fileAclOriginals.Keys) {
        try { Set-Acl -LiteralPath $path -AclObject $fileAclOriginals[$path] -ErrorAction Stop }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The original ACL of $path could not be restored: $($_.Exception.Message)"
        }
    }

    if ($accountName) {
        try { [WitnessHost]::DeleteLocalUser($accountName) }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The account $accountName could not be removed: $($_.Exception.Message)"
        }
    }

    # Delete only the profile path derived from the fresh account name.
    if ($expectedProfile) {
        if ($profilePath) {
            try {
                $reported = ConvertTo-NormalizedPath $profilePath
                if ($reported -ne $expectedProfileCanonical) {
                    Add-CleanupFailure -Failures $cleanupFailures -Message "The reported profile path $profilePath is not the expected $expectedProfile; leaving it in place."
                }
            }
            catch {
                Add-CleanupFailure -Failures $cleanupFailures -Message "The reported profile path $profilePath could not be normalized; leaving it in place: $($_.Exception.Message)"
            }
        }

        try {
            if (Test-Path -LiteralPath $expectedProfile) {
                for ($attempt = 0; $attempt -lt 10; $attempt++) {
                    try {
                        Remove-Item -LiteralPath $expectedProfile -Recurse -Force -ErrorAction Stop
                        break
                    }
                    catch {
                        Start-Sleep -Milliseconds 500
                    }
                }
                if (Test-Path -LiteralPath $expectedProfile) {
                    Add-CleanupFailure -Failures $cleanupFailures -Message "The profile folder $expectedProfile is still present."
                }
            }
        }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The profile folder $expectedProfile could not be removed: $($_.Exception.Message)"
        }
    }

    if ($sid) {
        $profileKey = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid"
        try {
            if (Test-Path -LiteralPath $profileKey) {
                Remove-Item -LiteralPath $profileKey -Recurse -Force -ErrorAction Stop
            }
            if (Test-Path -LiteralPath $profileKey) {
                Add-CleanupFailure -Failures $cleanupFailures -Message "The ProfileList entry for $sid is still present."
            }
        }
        catch {
            Add-CleanupFailure -Failures $cleanupFailures -Message "The ProfileList entry for $sid could not be removed: $($_.Exception.Message)"
        }
    }

    # Drop the only reference to the secret.
    $password = $null

    if ($null -eq $originalFailure -and $cleanupFailures.Count -gt 0) {
        throw ("Cleanup failed after the witness checks passed:`n- " + ($cleanupFailures -join "`n- "))
    }
}
