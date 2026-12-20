<#
.SYNOPSIS
  Heffy end-to-end check on a clean Windows machine (task 026-B6-ci-e2e port of
  the 026-B6-sandbox-e2e check).

.DESCRIPTION
  Runs from the staged folder (`-Root C:\sbx` default for Windows Sandbox; CI
  passes $env:RUNNER_TEMP\sbx):
    1. Installs the MSI from the root folder with msiexec /qn.
    2. Starts fake_anthropic.py on 127.0.0.1 (the bundled python.exe).
    3. Configures Heffy through its own settings store (%APPDATA%\Heffy\settings.json,
       the DPAPI-protected safety copy and the key in Windows Credential Manager:
       a custom OpenAI-compatible provider pointing at the fake server).
    4. Starts Heffy, opens the panel, switches the keyboard layout to English,
       types "open Notepad and write hello" and presses Enter.
    5. Watches the screen: counts every dialog/question/confirmation window,
       waits for Notepad with the text "hello" (UI Automation), takes screenshots
       after each step.
    6. Toggles "Let the model see Heffy" on and off in Settings and screenshots
       the panel in both states (the B3 manual check).
    7. Writes <root>\result.json, writes the step log <root>\logs\run-e2e.log
       whose final line is `E2E: PASS` or `E2E: FAIL <step> <reason>`, and exits
       0 only on PASS.

  -DryRun prints the plan and does nothing (used by tests/test_sandbox_scripts.py).

  Windows PowerShell 5.1 compatible. ASCII only.
#>
param(
  [string]$Root = 'C:\sbx',
  [int]$Port = 8787,
  [switch]$DryRun,
  [switch]$SkipInstall,
  [int]$TaskTimeoutSec = 120,
  # Set by the elevated bootstrap when it re-runs this script with a
  # restricted token (TokenElevation 0); not meant to be passed by hand.
  [switch]$AsRestrictedToken
)

$ErrorActionPreference = 'Stop'

# First line the restricted-token child writes: proves Windows PowerShell
# started this script. Runs before anything else, so a hang before the first
# log line can be told apart from a hang inside the script.
if ($AsRestrictedToken) {
  try {
    $earlyDir = Join-Path $Root 'logs'
    if (-not (Test-Path -LiteralPath $earlyDir)) { New-Item -ItemType Directory -Force -Path $earlyDir | Out-Null }
    [System.IO.File]::AppendAllText((Join-Path $earlyDir 'restricted-child.boot.log'), ((Get-Date -Format 'HH:mm:ss') + ' script-enter' + "`r`n"))
  } catch {}
}

function Get-Plan {
  $r = $Root
  return @(
    "01 find the newest *.msi in $r and check its SHA-256",
    "02 install the MSI silently: msiexec /i <msi> /qn /norestart /l*v $r\logs\msi-install.log",
    "03 check C:\Program Files\Heffy\bin\heffy.exe and the bundled python.exe exist",
    "04 start the fake model server on 127.0.0.1:8787 ($r\fake_anthropic.py, stdlib only) and wait for /health",
    "05 write Heffy settings: custom provider http://127.0.0.1:8787/v1, mode drive, no onboarding, no wake word",
    "06 store the DPAPI-protected safety copy and the fake API key in Windows Credential Manager (dev.heffy.app/...)",
    "07 start Heffy (as the logged-on user) and wait for the Heffy window",
    "08 start heffy.exe a second time to open the panel; wait for the panel and the brain session",
    "09 switch the keyboard layout to English and wait for the Ask Heffy input",
    '10 type "open Notepad and write hello" into the panel and press Enter (zero clicks)',
    "11 watch for dialogs/questions/confirmations while the task runs, take screenshots",
    '12 check with UI Automation that Notepad is open and its text contains "hello"',
    "13 check whether heffy.exe accepts --voice-file; generate a spoken WAV; run it only if supported",
    '14 open Heffy Settings, toggle "Let the model see Heffy" on, screenshot the panel, toggle it off, screenshot the panel',
    "15 write $r\result.json with the click and question counts and the pass checks, stop the fake server",
    '16 write the final step-log line E2E: PASS or E2E: FAIL <step> <reason> (exit 0 only on PASS)'
  )
}

if ($DryRun) {
  Write-Output 'Heffy sandbox end-to-end check: DRY RUN (nothing is installed, started or changed)'
  Write-Output ("root folder: " + $Root)
  $i = 0
  foreach ($line in (Get-Plan)) {
    $i++
    Write-Output ("PLAN {0}" -f $line)
  }
  exit 0
}

# ------------------------------------------------------------------ folders
if (-not $Root) { $Root = 'C:\sbx' }
if (-not (Test-Path -LiteralPath $Root)) { New-Item -ItemType Directory -Force -Path $Root | Out-Null }
$Root = (Resolve-Path -LiteralPath $Root).Path
$LogsDir = Join-Path $Root 'logs'
$ShotsDir = Join-Path $Root 'shots'
New-Item -ItemType Directory -Force -Path $LogsDir, $ShotsDir | Out-Null

$script:RunLog = Join-Path $LogsDir 'run-e2e.log'
if ($AsRestrictedToken) { $script:RunLog = Join-Path $LogsDir 'run-e2e-child.log' }
function Boot([string]$Message) {
  # Early markers of the restricted-token child run: written
  # directly and unbuffered, so a hang before the first log line is visible.
  if (-not $AsRestrictedToken) { return }
  try { [System.IO.File]::AppendAllText((Join-Path $LogsDir 'restricted-child.boot.log'), ((Get-Date -Format 'HH:mm:ss') + ' ' + $Message + "`r`n"), (New-Object System.Text.UTF8Encoding($false))) } catch {}
}
function Say([string]$Message) {
  # Write-Host keeps logs off the pipeline: functions that Say and then return
  # a value must return only that value.
  $line = "[{0}] {1}" -f (Get-Date -Format 'HH:mm:ss'), $Message
  Write-Host $line
  try { Add-Content -LiteralPath $script:RunLog -Value $line -Encoding UTF8 } catch {
    if ($AsRestrictedToken) { try { [System.IO.File]::AppendAllText((Join-Path $LogsDir 'restricted-child.boot.log'), ("say-write-failed: " + $line + "`r`n")) } catch {} }
  }
}
Boot 'script parsed, folders ready'

function Write-E2EOutcome([bool]$Passed, [string]$Step, [string]$Reason) {
  # The final line of the step log: `E2E: PASS` or `E2E: FAIL <step> <reason>`.
  $line = 'E2E: PASS'
  if (-not $Passed) {
    $why = (($Reason -replace '[\r\n]+', ' ') -replace '\s+', ' ').Trim()
    if (-not $why) { $why = 'unknown error' }
    if (-not $Step) { $Step = 'unknown' }
    $line = "E2E: FAIL $Step $why"
  }
  try { Add-Content -LiteralPath $script:RunLog -Value $line -Encoding UTF8 } catch {}
  Write-Host $line
}

$script:ClicksByPhase = @{}
$script:Phase = 'setup'
$script:Step = 'setup'
$script:FailStep = $null
$script:FailReason = $null
$script:Dialogs = New-Object System.Collections.ArrayList
$script:PreexistingDialogs = New-Object System.Collections.ArrayList
$script:DlgSeen = @{}
$script:Screenshots = New-Object System.Collections.ArrayList
$script:FakePid = $null

function Add-Dialog([string]$Key, [string]$Kind, [string]$Detail) {
  if ($script:DlgSeen.ContainsKey($Key)) { return }
  $script:DlgSeen[$Key] = $true
  [void]$script:Dialogs.Add([ordered]@{ time = (Get-Date).ToString('o'); kind = $Kind; detail = $Detail; key = $Key })
  Say ("DIALOG/QUESTION seen: [$Kind] $Detail")
}

# ------------------------------------------------------------------ native helper
Boot 'loading assemblies'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Security
Boot 'winforms, drawing and security loaded'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Boot 'assemblies loaded'

$nativeCode = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class HeffyE2E {
  public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int cmd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr LoadKeyboardLayoutW(string id, uint flags);
  [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint threadId);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);

  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public INPUTUNION u; }

  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct CREDENTIAL {
    public uint Flags;
    public uint Type;
    [MarshalAs(UnmanagedType.LPWStr)] public string TargetName;
    [MarshalAs(UnmanagedType.LPWStr)] public string Comment;
    public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
    public uint CredentialBlobSize;
    public IntPtr CredentialBlob;
    public uint Persist;
    public uint AttributeCount;
    public IntPtr Attributes;
    [MarshalAs(UnmanagedType.LPWStr)] public string TargetAlias;
    [MarshalAs(UnmanagedType.LPWStr)] public string UserName;
  }
  [DllImport("advapi32.dll", EntryPoint = "CredWriteW", CharSet = CharSet.Unicode, SetLastError = true)]
  [return: MarshalAs(UnmanagedType.Bool)] static extern bool CredWriteW(ref CREDENTIAL cred, uint flags);
  [DllImport("advapi32.dll", EntryPoint = "CredReadW", CharSet = CharSet.Unicode, SetLastError = true)]
  [return: MarshalAs(UnmanagedType.Bool)] static extern bool CredReadW(string target, uint type, uint flags, out IntPtr cred);
  [DllImport("advapi32.dll", EntryPoint = "CredDeleteW", CharSet = CharSet.Unicode, SetLastError = true)]
  [return: MarshalAs(UnmanagedType.Bool)] static extern bool CredDeleteW(string target, uint type, uint flags);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr buffer);

  public static IntPtr[] TopWindows() {
    List<IntPtr> list = new List<IntPtr>();
    EnumWindows(delegate(IntPtr h, IntPtr l) { list.Add(h); return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  public static string WindowTitle(IntPtr h) {
    StringBuilder sb = new StringBuilder(512);
    GetWindowTextW(h, sb, sb.Capacity);
    return sb.ToString();
  }
  public static string WindowClass(IntPtr h) {
    StringBuilder sb = new StringBuilder(256);
    GetClassNameW(h, sb, sb.Capacity);
    return sb.ToString();
  }
  public static int WindowPid(IntPtr h) {
    uint pid = 0;
    GetWindowThreadProcessId(h, out pid);
    return (int)pid;
  }
  public static int[] WindowRectArray(IntPtr h) {
    RECT r;
    GetWindowRect(h, out r);
    return new int[] { r.Left, r.Top, r.Right, r.Bottom };
  }
  public static bool PostMsg(IntPtr h, uint msg, IntPtr w, IntPtr l) {
    return PostMessageW(h, msg, w, l);
  }
  public static string KeyboardLayoutHex() {
    IntPtr hkl = GetKeyboardLayout(0);
    return (((long)hkl) & 0xFFFF).ToString("X4");
  }
  public static string SwitchToEnglish(IntPtr hwnd) {
    IntPtr hkl = LoadKeyboardLayoutW("00000409", 0x00000001); // KLF_ACTIVATE
    if (hkl == IntPtr.Zero) { hkl = LoadKeyboardLayoutW("00000409", 0x00000100); } // KLF_SETFORPROCESS
    if (hkl != IntPtr.Zero && hwnd != IntPtr.Zero) {
      PostMessageW(hwnd, 0x0050, IntPtr.Zero, hkl); // WM_INPUTLANGCHANGEREQUEST
    }
    Thread.Sleep(250);
    return KeyboardLayoutHex();
  }
  public static void ForceForeground(IntPtr hwnd) {
    if (hwnd == IntPtr.Zero) { return; }
    ShowWindow(hwnd, 5); // SW_SHOW
    uint fgPid = 0;
    uint myPid = 0;
    uint fgThread = GetWindowThreadProcessId(GetForegroundWindow(), out fgPid);
    uint myThread = GetWindowThreadProcessId(hwnd, out myPid);
    if (myThread != 0 && fgThread != 0 && myThread != fgThread) {
      AttachThreadInput(fgThread, myThread, true);
      BringWindowToTop(hwnd);
      SetForegroundWindow(hwnd);
      AttachThreadInput(fgThread, myThread, false);
    } else {
      BringWindowToTop(hwnd);
      SetForegroundWindow(hwnd);
    }
    Thread.Sleep(250);
  }
  public static void TypeText(string text) {
    if (text == null || text.Length == 0) { return; }
    INPUT[] inputs = new INPUT[text.Length * 2];
    for (int i = 0; i < text.Length; i++) {
      ushort ch = (ushort)text[i];
      INPUT down = new INPUT();
      down.type = 1; // INPUT_KEYBOARD
      down.u.ki.wVk = 0;
      down.u.ki.wScan = ch;
      down.u.ki.dwFlags = 0x0004; // KEYEVENTF_UNICODE
      inputs[i * 2] = down;
      INPUT up = new INPUT();
      up.type = 1;
      up.u.ki.wVk = 0;
      up.u.ki.wScan = ch;
      up.u.ki.dwFlags = 0x0004 | 0x0002; // KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
      inputs[i * 2 + 1] = up;
    }
    int size = Marshal.SizeOf(typeof(INPUT));
    uint sent = SendInput((uint)inputs.Length, inputs, size);
    if (sent != (uint)inputs.Length) {
      throw new Exception("SendInput sent " + sent + " of " + inputs.Length + " events, error " + Marshal.GetLastWin32Error());
    }
  }
  public static void PressVk(int vk) {
    keybd_event((byte)vk, 0, 0, UIntPtr.Zero);
    Thread.Sleep(40);
    keybd_event((byte)vk, 0, 2, UIntPtr.Zero);
    Thread.Sleep(40);
  }
  public static void Hotkey(int[] mods, int vk) {
    for (int i = 0; i < mods.Length; i++) { keybd_event((byte)mods[i], 0, 0, UIntPtr.Zero); Thread.Sleep(30); }
    keybd_event((byte)vk, 0, 0, UIntPtr.Zero);
    Thread.Sleep(40);
    keybd_event((byte)vk, 0, 2, UIntPtr.Zero);
    for (int i = mods.Length - 1; i >= 0; i--) { keybd_event((byte)mods[i], 0, 2, UIntPtr.Zero); Thread.Sleep(30); }
  }
  public static void ClickAt(int x, int y) {
    SetCursorPos(x, y);
    Thread.Sleep(80);
    mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); // LEFTDOWN
    Thread.Sleep(60);
    mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero); // LEFTUP
    Thread.Sleep(80);
  }

  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct STARTUPINFO {
    public int cb;
    public string lpReserved;
    public string lpDesktop;
    public string lpTitle;
    public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
    public short wShowWindow, cbReserved2;
    public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
  }
  [StructLayout(LayoutKind.Sequential)]
  struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

  [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
  [DllImport("advapi32.dll", SetLastError = true)] static extern bool GetTokenInformation(IntPtr token, int infoClass, out uint value, uint length, out uint returned);
  [DllImport("kernel32.dll", SetLastError = true)] static extern uint WaitForSingleObject(IntPtr h, uint ms);
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool GetExitCodeProcess(IntPtr h, out uint code);
  [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr VirtualQueryEx(IntPtr process, IntPtr addr, out MEMORY_BASIC_INFORMATION info, IntPtr length);
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool ReadProcessMemory(IntPtr process, IntPtr addr, byte[] buffer, IntPtr size, out IntPtr read);

  [StructLayout(LayoutKind.Sequential)]
  struct MEMORY_BASIC_INFORMATION {
    public IntPtr BaseAddress;
    public IntPtr AllocationBase;
    public uint AllocationProtect;
    public IntPtr RegionSize;
    public uint State;
    public uint Protect;
    public uint Type;
  }

  // Printable ASCII keys of the readable private heap pages of a process that
  // contain at least one marker (for example "capture:"): the full text of an
  // error that app.log keeps only as its length.
  public static string[] ReadProcessMarkedStrings(int pid, string[] markers) {
    List<string> found = new List<string>();
    IntPtr proc = OpenProcess(0x0410, false, pid); // PROCESS_QUERY_INFORMATION | PROCESS_VM_READ
    if (proc == IntPtr.Zero) { return found.ToArray(); }
    try {
      IntPtr addr = IntPtr.Zero;
      long total = 0;
      IntPtr mbiSize = (IntPtr)Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION));
      while (true) {
        MEMORY_BASIC_INFORMATION mbi;
        if (VirtualQueryEx(proc, addr, out mbi, mbiSize) == IntPtr.Zero) { break; }
        long baseAddr = mbi.BaseAddress.ToInt64();
        long size = mbi.RegionSize.ToInt64();
        if (size <= 0) { break; }
        bool readable = (mbi.Protect & 0x101) == 0 && (mbi.Protect & 0xff) != 0;
        if (mbi.State == 0x1000 && mbi.Type == 0x20000 && readable && size <= 33554432 && total < 1073741824) {
          byte[] buf = new byte[size];
          IntPtr got;
          if (ReadProcessMemory(proc, mbi.BaseAddress, buf, (IntPtr)size, out got) && got.ToInt64() > 0) {
            int n = (int)got.ToInt64();
            total += n;
            int i = 0;
            while (i < n) {
              if (buf[i] >= 0x20 && buf[i] < 0x7f) {
                int start = i;
                while (i < n && buf[i] >= 0x20 && buf[i] < 0x7f) { i++; }
                int len = i - start;
                if (len >= 24 && len <= 2000) {
                  string s = Encoding.ASCII.GetString(buf, start, len);
                  foreach (string mk in markers) {
                    if (s.IndexOf(mk, StringComparison.Ordinal) >= 0) {
                      if (s.Length > 700) { s = s.Substring(0, 700); }
                      if (!found.Contains(s)) { found.Add(s); }
                      break;
                    }
                  }
                }
              } else { i++; }
            }
          }
        }
        long next = baseAddr + size;
        if (next <= baseAddr) { break; }
        addr = new IntPtr(next);
      }
    } finally { CloseHandle(proc); }
    return found.ToArray();
  }

  public static string StartRestrictedError = "";
  static IntPtr ChildProcess = IntPtr.Zero;
  static IntPtr ProbeProcess = IntPtr.Zero;
  [StructLayout(LayoutKind.Sequential)]
  struct LUID_AND_ONE { public uint PrivilegeCount; public uint LowPart; public int HighPart; public uint Attributes; }
  [StructLayout(LayoutKind.Sequential)]
  struct SID_AND_ATTR { public IntPtr Sid; public uint Attributes; }
  [DllImport("advapi32.dll", SetLastError = true)]
  static extern bool CreateRestrictedToken(IntPtr existingToken, uint flags, uint disableSidCount, IntPtr sidsToDisable, uint deletePrivilegeCount, IntPtr privilegesToDelete, uint restrictedSidCount, IntPtr sidsToRestrict, out IntPtr newToken);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool CreateProcessWithTokenW(IntPtr token, uint logonFlags, string appName, StringBuilder cmdLine, uint creationFlags, IntPtr env, string currentDir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool CreateProcessAsUserW(IntPtr token, string appName, StringBuilder cmdLine, IntPtr procAttrs, IntPtr threadAttrs, bool inheritHandles, uint creationFlags, IntPtr env, string currentDir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool LookupPrivilegeValueW(string systemName, string name, out long luid);
  [DllImport("advapi32.dll", SetLastError = true)]
  static extern bool AdjustTokenPrivileges(IntPtr token, bool disableAllPrivileges, ref LUID_AND_ONE newState, uint bufferLength, IntPtr previousState, IntPtr returnLength);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool ConvertStringSidToSidW(string sidString, out IntPtr sid);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool ConvertSidToStringSidW(IntPtr sid, out IntPtr sidString);
  [DllImport("advapi32.dll", SetLastError = true)]
  static extern bool GetTokenInformation(IntPtr token, int infoClass, IntPtr info, uint length, out uint returned);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool TerminateProcess(IntPtr h, uint code);
  [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr h);

  static string TokenInfo(IntPtr token) {
    string info = "";
    uint value, returned;
    if (GetTokenInformation(token, 20, out value, 4, out returned)) { info += "elev=" + value; }
    if (GetTokenInformation(token, 18, out value, 4, out returned)) { info += " type=" + value; }
    if (GetTokenInformation(token, 8, out value, 4, out returned)) { info += " restricted=" + value; }
    if (GetTokenInformation(token, 21, out value, 4, out returned)) { info += " hasrestrictions=" + value; }
    uint need = 0;
    GetTokenInformation(token, 25, IntPtr.Zero, 0, out need);
    if (need > 0) {
      IntPtr buf = Marshal.AllocHGlobal((int)need);
      try {
        if (GetTokenInformation(token, 25, buf, need, out returned)) {
          IntPtr sid = Marshal.ReadIntPtr(buf);
          IntPtr str;
          if (ConvertSidToStringSidW(sid, out str)) {
            info += " il=" + Marshal.PtrToStringUni(str);
            LocalFree(str);
          }
        }
      } finally { Marshal.FreeHGlobal(buf); }
    }
    info += " groups=[";
    need = 0;
    GetTokenInformation(token, 2, IntPtr.Zero, 0, out need);
    if (need > 0) {
      IntPtr buf = Marshal.AllocHGlobal((int)need);
      try {
        if (GetTokenInformation(token, 2, buf, need, out returned)) {
          int count = Marshal.ReadInt32(buf);
          for (int i = 0; i < count; i++) {
            IntPtr pa = new IntPtr(buf.ToInt64() + 8 + i * 16);
            if (IntPtr.Size == 4) { pa = new IntPtr(buf.ToInt64() + 4 + i * 8); }
            IntPtr sid = Marshal.ReadIntPtr(pa);
            uint attr = (uint)Marshal.ReadInt32(new IntPtr(pa.ToInt64() + IntPtr.Size));
            IntPtr str;
            if (ConvertSidToStringSidW(sid, out str)) {
              string ss = Marshal.PtrToStringUni(str);
              LocalFree(str);
              if (ss == "S-1-5-32-544" || ss == "S-1-5-4" || ss == "S-1-16-8192" || ss == "S-1-16-12288" || ss == "S-1-16-4096") {
                info += ss + ":" + attr.ToString("x") + " ";
              }
            }
          }
        }
      } finally { Marshal.FreeHGlobal(buf); }
    }
    info += "]";
    return info;
  }

  static void EnablePrivilege(IntPtr token, string name) {
    long luid;
    if (LookupPrivilegeValueW(null, name, out luid)) {
      LUID_AND_ONE tp = new LUID_AND_ONE();
      tp.PrivilegeCount = 1;
      tp.LowPart = (uint)(luid & 0xFFFFFFFFL);
      tp.HighPart = (int)(luid >> 32);
      tp.Attributes = 2; // SE_PRIVILEGE_ENABLED
      AdjustTokenPrivileges(token, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero);
    }
  }

  // Starts a program with a restricted copy of the current user's token
  // marked as a low-profile UAC token (CreateRestrictedToken, LUA_TOKEN):
  // the copy reports TokenElevation 0, runs on this desktop and keeps this
  // user's per-user services (Graphics Capture). Used on an elevated CI
  // runner (UAC off) when the caller is already the desktop user.
  static int StartRestrictedInternal(uint logonFlags, string appName, string commandLine, uint tokenFlags, bool restrictSids, string desktop, uint creationFlags, bool useAsUser, out IntPtr process, out string tokenInfo) {
    StartRestrictedError = "";
    process = IntPtr.Zero;
    tokenInfo = "";
    IntPtr token = IntPtr.Zero;
    IntPtr restricted = IntPtr.Zero;
    IntPtr sidArray = IntPtr.Zero;
    System.Collections.Generic.List<IntPtr> sidAllocs = new System.Collections.Generic.List<IntPtr>();
    try {
      if (!OpenProcessToken(GetCurrentProcess(), 0x000F01FF, out token)) {
        StartRestrictedError = "OpenProcessToken error " + Marshal.GetLastWin32Error();
        return -1;
      }
      EnablePrivilege(token, "SeImpersonatePrivilege");
      EnablePrivilege(token, "SeAssignPrimaryTokenPrivilege");
      EnablePrivilege(token, "SeIncreaseQuotaPrivilege");
      uint restrictedCount = 0;
      if (restrictSids) {
        System.Collections.Generic.List<IntPtr> all = new System.Collections.Generic.List<IntPtr>();
        uint need = 0;
        GetTokenInformation(token, 1, IntPtr.Zero, 0, out need);
        if (need > 0) {
          IntPtr ubuf = Marshal.AllocHGlobal((int)need);
          try {
            uint got;
            if (GetTokenInformation(token, 1, ubuf, need, out got)) {
              IntPtr userSid = Marshal.ReadIntPtr(ubuf);
              IntPtr str;
              if (ConvertSidToStringSidW(userSid, out str)) {
                string us = Marshal.PtrToStringUni(str);
                LocalFree(str);
                IntPtr s2;
                if (ConvertStringSidToSidW(us, out s2)) { all.Add(s2); }
              }
            }
          } finally { Marshal.FreeHGlobal(ubuf); }
        }
        string[] names = new string[] { "S-1-1-0", "S-1-5-32-545", "S-1-5-11", "S-1-5-4" };
        for (int i = 0; i < names.Length; i++) {
          IntPtr s;
          if (ConvertStringSidToSidW(names[i], out s)) { all.Add(s); }
        }
        restrictedCount = (uint)all.Count;
        if (restrictedCount > 0) {
          int stride = Marshal.SizeOf(typeof(SID_AND_ATTR));
          sidArray = Marshal.AllocHGlobal(stride * all.Count);
          for (int i = 0; i < all.Count; i++) {
            SID_AND_ATTR e = new SID_AND_ATTR();
            e.Sid = all[i];
            e.Attributes = 0;
            Marshal.StructureToPtr(e, new IntPtr(sidArray.ToInt64() + stride * i), false);
          }
          sidAllocs = all;
        }
      }
      if (!CreateRestrictedToken(token, tokenFlags, 0, IntPtr.Zero, 0, IntPtr.Zero, restrictedCount, sidArray, out restricted)) {
        StartRestrictedError = "CreateRestrictedToken error " + Marshal.GetLastWin32Error();
        return -1;
      }
      tokenInfo = TokenInfo(restricted) + " rsids=" + restrictedCount;
      uint value, returned;
      if (!GetTokenInformation(restricted, 20, out value, 4, out returned)) {
        StartRestrictedError = "TokenElevation query error " + Marshal.GetLastWin32Error();
        return -1;
      }
      if (value != 0) {
        StartRestrictedError = "the restricted token still reports TokenElevation " + value;
        return -1;
      }
      STARTUPINFO si = new STARTUPINFO();
      si.cb = Marshal.SizeOf(typeof(STARTUPINFO));
      if (desktop != null) { si.lpDesktop = desktop; }
      PROCESS_INFORMATION pi;
      StringBuilder cmd = new StringBuilder(commandLine);
      bool ok;
      if (useAsUser) {
        ok = CreateProcessAsUserW(restricted, appName, cmd, IntPtr.Zero, IntPtr.Zero, false, creationFlags, IntPtr.Zero, null, ref si, out pi);
      } else {
        ok = CreateProcessWithTokenW(restricted, logonFlags, appName, cmd, creationFlags, IntPtr.Zero, null, ref si, out pi);
      }
      if (!ok) {
        StartRestrictedError = (useAsUser ? "CreateProcessAsUserW error " : "CreateProcessWithTokenW error ") + Marshal.GetLastWin32Error();
        return -1;
      }
      CloseHandle(pi.hThread);
      process = pi.hProcess;
      return pi.dwProcessId;
    } finally {
      if (sidArray != IntPtr.Zero) { Marshal.FreeHGlobal(sidArray); }
      for (int i = 0; i < sidAllocs.Count; i++) { LocalFree(sidAllocs[i]); }
      if (restricted != IntPtr.Zero) { CloseHandle(restricted); }
      if (token != IntPtr.Zero) { CloseHandle(token); }
    }
  }

  public static string LastTokenInfo = "";
  public static int StartAsRestricted(string appName, string commandLine) {
    IntPtr h;
    string ti;
    int pid = StartRestrictedInternal(0, appName, commandLine, 4, true, "winsta0\\default", 0x08000000, false, out h, out ti);
    LastTokenInfo = ti;
    if (pid > 0) { ChildProcess = h; }
    return pid;
  }

  public static int StartRestrictedProbe(string appName, string commandLine, uint logonFlags, uint tokenFlags, bool restrictSids, string desktop, uint creationFlags, bool useAsUser) {
    IntPtr h;
    string ti;
    int pid = StartRestrictedInternal(logonFlags, appName, commandLine, tokenFlags, restrictSids, desktop, creationFlags, useAsUser, out h, out ti);
    LastTokenInfo = ti;
    if (pid > 0) { ProbeProcess = h; }
    return pid;
  }

  static int WaitAndClose(ref IntPtr process, uint timeoutMs) {
    if (process == IntPtr.Zero) { return -1; }
    uint waited = WaitForSingleObject(process, timeoutMs);
    if (waited == 0x102) { return -2; } // WAIT_TIMEOUT
    uint code = 0;
    GetExitCodeProcess(process, out code);
    CloseHandle(process);
    process = IntPtr.Zero;
    return (int)code;
  }

  // Returns the exit code, or -2 if the process did not end within timeoutMs.
  public static int WaitRestricted(uint timeoutMs) {
    return WaitAndClose(ref ChildProcess, timeoutMs);
  }

  public static int WaitProbe(uint timeoutMs) {
    return WaitAndClose(ref ProbeProcess, timeoutMs);
  }

  public static void KillProbe() {
    if (ProbeProcess != IntPtr.Zero) {
      TerminateProcess(ProbeProcess, 1);
      CloseHandle(ProbeProcess);
      ProbeProcess = IntPtr.Zero;
    }
  }

  // TokenElevation (info class 20) of a running process: 0 normal, 1 elevated, negative on error.
  public static int ProcessElevation(int pid) {
    IntPtr proc = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if (proc == IntPtr.Zero) { return -1; }
    try {
      IntPtr token;
      if (!OpenProcessToken(proc, 0x0008, out token)) { return -2; }
      try {
        uint value, returned;
        if (!GetTokenInformation(token, 20, out value, 4, out returned)) { return -3; }
        return (int)value;
      } finally { CloseHandle(token); }
    } finally { CloseHandle(proc); }
  }

  public static bool WriteCred(string target, string user, byte[] blob) {
    IntPtr mem = Marshal.AllocHGlobal(blob.Length == 0 ? 1 : blob.Length);
    try {
      if (blob.Length > 0) { Marshal.Copy(blob, 0, mem, blob.Length); }
      CREDENTIAL c = new CREDENTIAL();
      c.Type = 1; // CRED_TYPE_GENERIC
      c.TargetName = target;
      c.UserName = user;
      c.CredentialBlob = mem;
      c.CredentialBlobSize = (uint)blob.Length;
      c.Persist = 2; // CRED_PERSIST_LOCAL_MACHINE
      if (!CredWriteW(ref c, 0)) {
        throw new Exception("CredWriteW(" + target + ") failed: " + Marshal.GetLastWin32Error());
      }
      return true;
    } finally {
      Marshal.FreeHGlobal(mem);
    }
  }
  public static byte[] ReadCred(string target) {
    IntPtr p;
    if (!CredReadW(target, 1, 0, out p)) { return null; }
    try {
      CREDENTIAL c = (CREDENTIAL)Marshal.PtrToStructure(p, typeof(CREDENTIAL));
      byte[] b = new byte[c.CredentialBlobSize];
      if (c.CredentialBlobSize > 0) { Marshal.Copy(c.CredentialBlob, b, 0, (int)c.CredentialBlobSize); }
      return b;
    } finally {
      CredFree(p);
    }
  }
  public static bool DeleteCred(string target) {
    if (CredDeleteW(target, 1, 0)) { return true; }
    return Marshal.GetLastWin32Error() == 1168; // ERROR_NOT_FOUND is fine
  }
  public static string CustomKeyEnv(string baseUrl) {
    string u = baseUrl.Trim().TrimEnd('/').ToLowerInvariant();
    ulong h = 0xcbf29ce484222325UL;
    unchecked {
      foreach (byte b in Encoding.UTF8.GetBytes(u)) {
        h ^= b;
        h *= 0x100000001b3UL;
      }
    }
    return "CUSTOM_" + (h >> 16).ToString("X12") + "_API_KEY";
  }
}
'@
Add-Type -TypeDefinition $nativeCode -Language CSharp
Boot 'native helper compiled'

# ------------------------------------------------------------------ helpers
function Test-Elevated {
  $id = [Security.Principal.WindowsIdentity]::GetCurrent()
  $pr = New-Object Security.Principal.WindowsPrincipal($id)
  return $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Read-SharedText([string]$Path) {
  if (-not (Test-Path -LiteralPath $Path)) { return '' }
  try {
    $fs = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
      $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
      return $sr.ReadToEnd()
    } finally { $fs.Dispose() }
  } catch { return '' }
}

function Get-HttpText([string]$Url) {
  $req = [System.Net.WebRequest]::Create($Url)
  $req.Proxy = $null
  $req.Timeout = 3000
  $resp = $req.GetResponse()
  try {
    $sr = New-Object System.IO.StreamReader($resp.GetResponseStream())
    return $sr.ReadToEnd()
  } finally { $resp.Close() }
}

function Get-TopWindows {
  $list = @()
  foreach ($h in [HeffyE2E]::TopWindows()) {
    if (-not [HeffyE2E]::IsWindowVisible($h)) { continue }
    $procId = [HeffyE2E]::WindowPid($h)
    $pname = ''
    try { $pname = (Get-Process -Id $procId -ErrorAction Stop).ProcessName } catch {}
    $list += [pscustomobject]@{
      Handle = $h
      Title = [HeffyE2E]::WindowTitle($h)
      Class = [HeffyE2E]::WindowClass($h)
      Pid = $procId
      Process = $pname
      Rect = [HeffyE2E]::WindowRectArray($h)
    }
  }
  return $list
}

function Get-HeffyWindow([string]$Title) {
  foreach ($w in (Get-TopWindows)) {
    if ($w.Process -eq 'heffy' -and $w.Title -eq $Title) { return $w }
  }
  return $null
}

function Update-DialogWatch([switch]$Baseline) {
  try {
    foreach ($w in (Get-TopWindows)) {
      $isDlg = $false
      $kind = 'dialog'
      if ($w.Class -eq '#32770') { $isDlg = $true }
      # Heffy's own top-level windows: the panel, Settings and History are
      # expected. The companion overlay (class HeffyOverlay) and the hidden
      # tray message window (HeffyShellMsg) are not dialogs.
      $heffyChrome = @('HeffyOverlay', 'HeffyShellMsg')
      if ($w.Process -eq 'heffy' -and $heffyChrome -notcontains $w.Class -and @('Heffy', 'Heffy Settings', 'Heffy History', 'Welcome to Heffy') -notcontains $w.Title) {
        $isDlg = $true
        $kind = 'question'
      }
      if ($w.Process -match '^(consent|CredentialUIBroker|CredentialDialog)$' -and $w.Title -ne '') { $isDlg = $true; $kind = 'system dialog' }
      if ($isDlg) {
        $key = "{0}|{1}|{2}" -f $w.Process, $w.Class, $w.Title
        $detail = "{0} [{1}] '{2}' rect {3}" -f $w.Process, $w.Class, $w.Title, ($w.Rect -join ',')
        if ($w.Process -eq 'SystemPropertiesPerformance') {
          # The windows-latest image opens Performance Options by itself; it is
          # not Heffy's window and must not fail the walk.
          if (-not $script:DlgSeen.ContainsKey($key)) {
            $script:DlgSeen[$key] = $true
            [void]$script:PreexistingDialogs.Add([ordered]@{ time = (Get-Date).ToString('o'); kind = 'environment'; detail = $detail; key = $key })
            Say ("environment window ignored (not Heffy): [$kind] $detail")
          }
          continue
        }
        if ($Baseline) {
          # Already open before Heffy starts (e.g. a window the clean VM image
          # left behind): record it as preexisting, never as Heffy's question.
          if (-not $script:DlgSeen.ContainsKey($key)) {
            $script:DlgSeen[$key] = $true
            [void]$script:PreexistingDialogs.Add([ordered]@{ time = (Get-Date).ToString('o'); kind = $kind; detail = $detail; key = $key })
            Say ("preexisting window before Heffy (not counted): [$kind] $detail")
          }
          continue
        }
        Add-Dialog $key $kind $detail
      }
    }
    $panel = Get-HeffyWindow 'Heffy'
    if ($panel) {
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($panel.Handle)
      foreach ($nm in @('Heffy asks first', 'Keep the settings from the file?')) {
        $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $nm)
        $found = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($found) { Add-Dialog ("panel:" + $nm) 'question' ("Heffy panel card: " + $nm) }
      }
    }
  } catch { }
}

function Click-Point([int]$X, [int]$Y) {
  [HeffyE2E]::ClickAt($X, $Y)
  if (-not $script:ClicksByPhase.ContainsKey($script:Phase)) { $script:ClicksByPhase[$script:Phase] = 0 }
  $script:ClicksByPhase[$script:Phase] = $script:ClicksByPhase[$script:Phase] + 1
  Say ("click at {0},{1} (phase {2})" -f $X, $Y, $script:Phase)
}

function Save-Png($Bitmap, [string]$Path) {
  # GDI+ Save(path) can fail with "A generic error occurred in GDI+" when the
  # file already exists or the token is restricted; encode to memory first and
  # write the bytes, which also gives a readable error if the write is denied.
  $ms = New-Object System.IO.MemoryStream
  try {
    $Bitmap.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    [System.IO.File]::WriteAllBytes($Path, $ms.ToArray())
  } finally { $ms.Dispose() }
}

function Save-Screen([string]$Name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.X, $b.Y, 0, 0, (New-Object System.Drawing.Size $b.Width, $b.Height))
  $path = Join-Path $ShotsDir ($Name + '.png')
  Save-Png $bmp $path
  $g.Dispose()
  $bmp.Dispose()
  [void]$script:Screenshots.Add($path)
  Say ("screenshot " + $path)
  return $path
}

function Save-WindowShot([IntPtr]$Handle, [string]$Name) {
  $r = [HeffyE2E]::WindowRectArray($Handle)
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $left = [Math]::Max($r[0], $b.Left)
  $top = [Math]::Max($r[1], $b.Top)
  $right = [Math]::Min($r[2], $b.Right)
  $bottom = [Math]::Min($r[3], $b.Bottom)
  $w = $right - $left
  $h = $bottom - $top
  if ($w -lt 20 -or $h -lt 20) { return (Save-Screen $Name) }
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($left, $top, 0, 0, (New-Object System.Drawing.Size $w, $h))
  $path = Join-Path $ShotsDir ($Name + '.png')
  Save-Png $bmp $path
  $g.Dispose()
  $bmp.Dispose()
  [void]$script:Screenshots.Add($path)
  Say ("window screenshot " + $path)
  return $path
}

function Get-ImageStats([string]$Path) {
  $bmp = New-Object System.Drawing.Bitmap $Path
  try {
    $set = New-Object 'System.Collections.Generic.HashSet[int]'
    for ($y = 0; $y -lt $bmp.Height; $y += 8) {
      for ($x = 0; $x -lt $bmp.Width; $x += 8) {
        [void]$set.Add($bmp.GetPixel($x, $y).ToArgb())
      }
    }
    return [ordered]@{ width = $bmp.Width; height = $bmp.Height; distinct_colors = $set.Count }
  } finally { $bmp.Dispose() }
}

function Save-HeffyUiDump([string]$Name = 'heffy-ui') {
  # What Heffy's windows show (the panel shows the error text that app.log
  # keeps as only its length) and the files the app left in its data.
  try {
    $lines = @()
    $wins = @(Get-TopWindows)
    foreach ($w in $wins) {
      if ($w.Process -eq 'heffy') { $lines += ("WINDOW [{0}] '{1}' rect {2}" -f $w.Class, $w.Title, ($w.Rect -join ',')) }
    }
    foreach ($w in $wins) {
      if ($w.Process -ne 'heffy') { continue }
      try {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($w.Handle)
        $els = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $n = 0
        foreach ($el in $els) {
          if ($n -ge 1500) { break }
          $n++
          try {
            $nm = [string]$el.Current.Name
            $ct = ''
            try { $ct = [string]$el.Current.ControlType.ProgrammaticName } catch {}
            $aid = ''
            try { $aid = [string]$el.Current.AutomationId } catch {}
            $txt = Read-ElementText $el
            if ($nm -or $txt) {
              $line = "  " + $ct + " id=" + $aid + " name=" + ($nm -replace "`r?`n", " / ") + " text=" + ($txt -replace "`r?`n", " / ")
              if ($line.Length -gt 500) { $line = $line.Substring(0, 500) }
              $lines += $line
            }
          } catch {}
        }
      } catch { $lines += ("  uia failed: " + $_.Exception.Message) }
    }
    [System.IO.File]::WriteAllLines((Join-Path $LogsDir ($Name + '.txt')), [string[]]$lines, (New-Object System.Text.UTF8Encoding($false)))
  } catch {}
  try {
    $src = Join-Path $env:LOCALAPPDATA 'Heffy'
    $dst = Join-Path $LogsDir 'heffy-local'
    if (Test-Path -LiteralPath $src) {
      New-Item -ItemType Directory -Force -Path $dst | Out-Null
      foreach ($f in @(Get-ChildItem -LiteralPath $src -Recurse -File -ErrorAction SilentlyContinue)) {
        if ($f.Length -gt 2000000) { continue }
        $rel = $f.FullName.Substring($src.Length).TrimStart('\')
        $out = Join-Path $dst $rel
        $dir = Split-Path -Parent $out
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        Copy-Item -LiteralPath $f.FullName -Destination $out -Force
      }
    }
  } catch {}
}

function Save-HeffyHeapStrings([string]$Name = 'heffy-heap') {
  # The full error text of a failed session: app.log keeps only its length,
  # the panel shows a friendly line, and the message itself is on the
  # process heap (view.notices). Look for the backend error prefixes there.
  try {
    $lines = @()
    $pids = @()
    try { $pids = @(Get-Process -Name heffy -ErrorAction SilentlyContinue | ForEach-Object { $_.Id }) } catch {}
    foreach ($procId in $pids) {
      try {
        foreach ($s in @([HeffyE2E]::ReadProcessMarkedStrings($procId, [string[]]@('capture:', 'uia:', 'jpeg:', 'COM:', 'backends')))) {
          $lines += ("pid " + $procId + ": " + $s)
        }
      } catch { $lines += ("pid " + $procId + ": read failed: " + $_.Exception.Message) }
    }
    [System.IO.File]::WriteAllLines((Join-Path $LogsDir ($Name + '.txt')), [string[]]$lines, (New-Object System.Text.UTF8Encoding($false)))
  } catch {}
}

function Write-EnvDiagnostics([string]$Name) {
  # Why the real backends start or fail on this machine: OS edition, the
  # Graphics Capture services and what GraphicsCaptureSession::IsSupported says.
  $out = @()
  try {
    $id = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    $out += ("who=" + $id + " session=" + [System.Diagnostics.Process]::GetCurrentProcess().SessionId + " elevated=" + (Test-Elevated))
    try {
      $os = Get-CimInstance Win32_OperatingSystem
      $out += ("os=" + $os.Caption + " | " + $os.Version + " | build " + $os.BuildNumber)
    } catch {}
    $out += ("capture dll=" + (Test-Path -LiteralPath (Join-Path $env:WINDIR 'System32\CaptureService.dll')) + " gfx=" + (Test-Path -LiteralPath (Join-Path $env:WINDIR 'System32\GraphicsCapture.dll')))
    try {
      $svcs = @(Get-CimInstance Win32_Service | Where-Object { $_.Name -match '^(CaptureService|GraphicsPerfSvc|FrameServer)' } | ForEach-Object { $_.Name + ':' + $_.State + ':' + $_.StartMode })
      $out += ("services=" + ($svcs -join '; '))
    } catch { $out += ("services error: " + $_.Exception.Message) }
    try {
      $keys = @()
      foreach ($k in @(Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Services' -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -match '^(CaptureService|GraphicsPerfSvc|FrameServer)' })) {
        $p = Get-ItemProperty $k.PSPath
        $keys += ($k.PSChildName + ':Start=' + $p.Start + ',Type=' + $p.Type + ',Flags=' + $p.UserServiceFlags)
      }
      $out += ("registry=" + ($keys -join '; '))
    } catch { $out += ("registry error: " + $_.Exception.Message) }
    try {
      $procs = @(Get-Process explorer, dwm -ErrorAction SilentlyContinue | ForEach-Object { $_.ProcessName + ':' + $_.Id + ':s' + $_.SessionId })
      $out += ("processes=" + ($procs -join '; '))
    } catch {}
    try {
      $t = [Windows.Graphics.Capture.GraphicsCaptureSession, Windows.Graphics.Capture, ContentType = WindowsRuntime]
      $v = $t::IsSupported()
      $out += ("IsSupported=" + $v)
    } catch {
      $e = $_.Exception
      $hr = ''
      try { $hr = ('0x{0:X8}' -f $e.HResult) } catch {}
      $inner = ''
      try { if ($e.InnerException) { $inner = $e.InnerException.Message } } catch {}
      $out += ("IsSupported failed: " + $e.Message + " | inner=" + $inner + " | hr=" + $hr)
    }
  } catch { $out += ("probe error: " + $_.Exception.Message) }
  try { [System.IO.File]::WriteAllLines((Join-Path $LogsDir ($Name + '.txt')), [string[]]$out, (New-Object System.Text.UTF8Encoding($false))) } catch {}
  if ($Name -eq 'env-diag-parent') { foreach ($l in $out) { Write-Host ("[env] " + $l) } }
}

function Find-ByName($ElRoot, [string]$Name) {
  try {
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    return $ElRoot.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
  } catch { return $null }
}

function Invoke-Element($Element) {
  if (-not $Element) { return $false }
  try {
    $p = $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $p.Invoke()
    return $true
  } catch {}
  try {
    $p = $Element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    $p.Toggle()
    return $true
  } catch {}
  return $false
}

function Toggle-Element($Element, [IntPtr]$WindowHandle) {
  if (-not $Element) { return 'none' }
  try {
    $p = $Element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    $p.Toggle()
    return 'toggle'
  } catch {}
  try {
    $p = $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $p.Invoke()
    return 'invoke'
  } catch {}
  try {
    $p = $Element.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern)
    $p.ScrollIntoView()
  } catch {}
  try {
    [HeffyE2E]::ForceForeground($WindowHandle)
    $rc = $Element.Current.BoundingRectangle
    if ($rc.Width -gt 2 -and $rc.Height -gt 2) {
      Click-Point ([int]($rc.Left + $rc.Width / 2)) ([int]($rc.Top + $rc.Height / 2))
      return 'click'
    }
  } catch {}
  return 'none'
}

function Read-ElementText($Element) {
  if (-not $Element) { return '' }
  try {
    $vp = $Element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($vp.Current.Value) { return [string]$vp.Current.Value }
  } catch {}
  try {
    $tp = $Element.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    if ($tp.DocumentRange) { return [string]$tp.DocumentRange.GetText(4000) }
  } catch {}
  return ''
}

function Get-NotepadInfo {
  $info = [ordered]@{ found = $false; windows = @(); text = ''; has_hello = $false; processes = @() }
  $pids = @()
  try { $pids = @(Get-Process -Name notepad -ErrorAction SilentlyContinue | ForEach-Object { $_.Id }) } catch {}
  $info.processes = $pids
  $cands = @()
  foreach ($w in (Get-TopWindows)) {
    if (($pids -contains $w.Pid) -or ($w.Title -match 'Notepad') -or ($w.Title -match 'Untitled')) { $cands += $w }
  }
  $texts = @()
  foreach ($w in $cands) {
    $info.found = $true
    $info.windows += ("{0} [{1}] {2}" -f $w.Process, $w.Class, $w.Title)
    try {
      $root = [System.Windows.Automation.AutomationElement]::FromHandle($w.Handle)
      $c1 = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)
      $c2 = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Document)
      $cond = New-Object System.Windows.Automation.OrCondition($c1, $c2)
      $els = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
      foreach ($el in $els) {
        $t = Read-ElementText $el
        if ($t) { $texts += $t }
      }
    } catch {}
  }
  if ($texts.Count -gt 0) {
    $best = ''
    foreach ($t in $texts) { if ($t.Length -gt $best.Length) { $best = $t } }
    $info.text = $best
  }
  if ($info.text -match 'hello') { $info.has_hello = $true }
  return $info
}

function Wait-For([scriptblock]$Condition, [int]$TimeoutSec, [int]$IntervalMs = 250) {
  $deadline = (Get-Date).AddSeconds($TimeoutSec)
  while ((Get-Date) -lt $deadline) {
    Update-DialogWatch
    $v = & $Condition
    if ($v) { return $v }
    Start-Sleep -Milliseconds $IntervalMs
  }
  return $null
}

function Start-HeffyApp([string]$Exe, [string]$Arguments = '') {
  # Start the app directly (UseShellExecute = false), not through the shell:
  # on a runner with UAC off the shell would elevate it back to administrator
  # rights, and Heffy refuses to run elevated.
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $Exe
  if ($Arguments) { $psi.Arguments = $Arguments }
  $psi.UseShellExecute = $false
  $psi.WorkingDirectory = Split-Path -Parent $Exe
  $p = [System.Diagnostics.Process]::Start($psi)
  $procId = 0
  $elevation = -1
  if ($p) {
    $procId = $p.Id
    $elevation = [HeffyE2E]::ProcessElevation($p.Id)
  }
  Say ("launched: {0} {1} (pid {2}, token elevation {3})" -f $Exe, $Arguments, $procId, $elevation)
}

function Get-AppLogPath { return (Join-Path $env:LOCALAPPDATA 'Heffy\logs\app.log') }
function Get-BrainLogPath { return (Join-Path $env:LOCALAPPDATA 'Heffy\logs\brain.log') }

if ((Test-Elevated) -and -not $AsRestrictedToken) {
  # On an elevated shell (a CI runner with UAC off, or an admin sandbox)
  # explorer.exe is elevated too and Heffy refuses administrator rights by
  # design. The check installs the MSI as the administrator, then re-runs
  # itself with a restricted copy of its own token marked as a low-profile
  # UAC token (CreateRestrictedToken, LUA_TOKEN). The child reports
  # TokenElevation 0 and stays the same user: same profile, Credential
  # Manager and desktop, and the same per-user Graphics Capture service, so
  # Heffy starts as a normal user and can capture the screen.
  $script:Phase = 'install'
  $script:Step = 'bootstrap'
  $msi = Get-ChildItem -LiteralPath $Root -Filter '*.msi' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if (-not $msi) { throw "no *.msi in $Root" }
  Say ("MSI: {0} sha256 {1}" -f $msi.FullName, (Get-FileHash -Algorithm SHA256 -LiteralPath $msi.FullName).Hash)
  Save-Screen '00-before-install'
  if (-not $SkipInstall) {
    $msiLog = Join-Path $LogsDir 'msi-install.log'
    if (Test-Path -LiteralPath $msiLog) { Remove-Item -LiteralPath $msiLog -Force }
    $msiArgs = '/i "{0}" /qn /norestart /l*v "{1}"' -f $msi.FullName, $msiLog
    $p = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\msiexec.exe') -ArgumentList $msiArgs -Wait -PassThru
    Say ("msiexec exit code " + $p.ExitCode)
    if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) { throw ("msiexec failed with exit code " + $p.ExitCode + "; see " + $msiLog) }
  } else {
    Say 'SkipInstall: msiexec not run'
  }
  Save-Screen '01-installed-desktop'
  $heffyExe = Join-Path $env:ProgramFiles 'Heffy\bin\heffy.exe'
  if (-not (Test-Path -LiteralPath $heffyExe)) { throw "installed app not found: $heffyExe" }

  Write-EnvDiagnostics 'env-diag-parent'
  # Diagnostic probe: which restricted-token launch makes a child actually run?
  try {
    $cmdExe0 = Join-Path $env:WINDIR 'System32\cmd.exe'
    $probes = @(
      @{ n = 'asuser-norsids-desk'; exe = $cmdExe0; flags = [uint32]0x08000000; asuser = $true; rsids = $false; desk = 'winsta0\default' },
      @{ n = 'asuser-norsids-nodesk'; exe = $cmdExe0; flags = [uint32]0x08000000; asuser = $true; rsids = $false; desk = $null },
      @{ n = 'asuser-rsids-nodesk'; exe = $cmdExe0; flags = [uint32]0x08000000; asuser = $true; rsids = $true; desk = $null },
      @{ n = 'withtoken-norsids'; exe = $cmdExe0; flags = [uint32]0x08000000; asuser = $false; rsids = $false; desk = 'winsta0\default' }
    )
    foreach ($v in $probes) {
      $pf = Join-Path $LogsDir ("restricted-probe-{0}.txt" -f $v.n)
      if (Test-Path -LiteralPath $pf) { Remove-Item -LiteralPath $pf -Force }
      $pc = Join-Path $LogsDir ("restricted-probe-{0}.cmd" -f $v.n)
      $pt = '@echo off' + "`r`n" + 'whoami /groups > "' + $pf + '" 2>&1' + "`r`n" + 'echo probe-ok >> "' + $pf + '"' + "`r`n" + 'ping -n 4 127.0.0.1 >nul' + "`r`n" + 'exit /b 7' + "`r`n"
      [System.IO.File]::WriteAllText($pc, $pt, (New-Object System.Text.ASCIIEncoding))
      $pline = '"' + $v.exe + '" /d /c "' + $pc + '"'
      $ppid2 = [HeffyE2E]::StartRestrictedProbe($v.exe, $pline, [uint32]0, [uint32]4, [bool]$v.rsids, $v.desk, $v.flags, [bool]$v.asuser)
      if ($ppid2 -le 0) { Say ("probe " + $v.n + ": could not start (" + [HeffyE2E]::StartRestrictedError + ")"); continue }
      $pel = [HeffyE2E]::ProcessElevation($ppid2)
      $pw = -2
      for ($pi2 = 0; $pi2 -lt 5; $pi2++) { $pw = [HeffyE2E]::WaitProbe(2000); if ($pw -ne -2) { break } }
      if ($pw -eq -2) { [HeffyE2E]::KillProbe(); $pw = 'timeout (killed)' }
      $pex = Test-Path -LiteralPath $pf
      $ptxt = ''
      if ($pex) { try { $ptxt = (Read-SharedText $pf).Trim() } catch {} }
      Say ("probe " + $v.n + ": pid " + $ppid2 + " elev " + $pel + " exit " + $pw + " file " + $pex + " text '" + ($ptxt -replace "`r?`n", ' | ') + "'")
    }
  } catch { Say ("probe error: " + $_.Exception.Message) }
  try {
    $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $wscript = Join-Path $env:WINDIR 'System32\wscript.exe'
    $runas = Join-Path $env:WINDIR 'System32\runas.exe'
    $scriptPath = $PSCommandPath
    if (-not $scriptPath) { $scriptPath = Join-Path $Root 'run-e2e.ps1' }
    $outLog = Join-Path $LogsDir 'restricted-child.out.log'
    $bootLog = Join-Path $LogsDir 'restricted-child.boot.log'
    $childLog = Join-Path $LogsDir 'run-e2e-child.log'
    foreach ($old in @($outLog, $bootLog, $childLog)) { if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force } }
    # A cmd.exe wrapper leaves milestones in the boot log and sends the
    # child script's console output to the .out.log file. A .vbs host starts
    # that wrapper with a hidden window, so no console shows on the desktop
    # while the check takes screenshots.
    $wrapper = Join-Path $LogsDir 'run-restricted.cmd'
    $childLine = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + $scriptPath + '" -Root "' + $Root + '" -Port ' + $Port + ' -SkipInstall -AsRestrictedToken -TaskTimeoutSec ' + $TaskTimeoutSec
    $wrapperText = '@echo off' + "`r`n" + 'echo cmd-start >> "' + $bootLog + '"' + "`r`n" + '"' + $ps + '" ' + $childLine + ' > "' + $outLog + '" 2>&1' + "`r`n" + 'set HEFFY_E2E_RC=%ERRORLEVEL%' + "`r`n" + 'echo cmd-exit %HEFFY_E2E_RC% >> "' + $bootLog + '"' + "`r`n" + 'exit /b %HEFFY_E2E_RC%' + "`r`n"
    [System.IO.File]::WriteAllText($wrapper, $wrapperText, (New-Object System.Text.ASCIIEncoding))
    $vbs = Join-Path $LogsDir 'run-restricted.vbs'
    $vbsText = 'Set sh = CreateObject("WScript.Shell")' + "`r`n" + 'rc = sh.Run("cmd.exe /d /c " & Chr(34) & "' + $wrapper + '" & Chr(34), 0, True)' + "`r`n" + 'WScript.Quit rc' + "`r`n"
    [System.IO.File]::WriteAllText($vbs, $vbsText, (New-Object System.Text.ASCIIEncoding))
    # runas /trustlevel:0x20000 runs the script host with a Safer restricted
    # token of this user: same profile, desktop and per-user services.
    $runasArgs = '/trustlevel:0x20000 "' + $wscript + ' //B //Nologo \"' + $vbs + '\""'
    $rp = Start-Process -FilePath $runas -ArgumentList $runasArgs -PassThru -WindowStyle Hidden
    $rp.WaitForExit(20000) | Out-Null
    Say ("runas /trustlevel launch exit code " + $rp.ExitCode + "; milestones go to logs\restricted-child.boot.log, console output to logs\restricted-child.out.log")
    $deadline = (Get-Date).AddSeconds(600)
    $code = $null
    $t0c = Get-Date
    $loggedState = $false
    while ((Get-Date) -lt $deadline) {
      Start-Sleep -Milliseconds 2000
      $b = ''
      if (Test-Path -LiteralPath $bootLog) { try { $b = Read-SharedText $bootLog } catch { $b = '' } }
      $m = [regex]::Match($b, 'cmd-exit (-?\d+)')
      if ($m.Success) { $code = [int]$m.Groups[1].Value; break }
      if ((-not $loggedState) -and ((Get-Date) - $t0c).TotalSeconds -ge 20) {
        $loggedState = $true
        Say ("child boot markers so far: " + ($b.Trim() -replace "`r?`n", ' | '))
      }
    }
    # The child logs to its own file (the parent keeps run-e2e.log open between
    # lines); copy the child's lines into the shared log in order.
    $childLines = @()
    try { if (Test-Path -LiteralPath $childLog) { $childLines = @((Read-SharedText $childLog) -split "`r?`n" | Where-Object { $_ -ne '' }) } } catch {}
    if ($childLines.Count -eq 0) {
      try { $childLines = @((Read-SharedText $outLog) -split "`r?`n" | Where-Object { $_ -ne '' }) } catch {}
    }
    $sharedLog = Join-Path $LogsDir 'run-e2e.log'
    foreach ($cl in $childLines) { Add-Content -LiteralPath $sharedLog -Value $cl -Encoding UTF8 }
    if ($null -eq $code) {
      try { $boot = (Read-SharedText $bootLog).Trim() } catch { $boot = '' }
      Say ("the restricted-token child has not finished; boot markers: " + ($boot -replace "`r?`n", ' | '))
      try {
        foreach ($p in @(Get-CimInstance Win32_Process -Filter "Name = 'cmd.exe' OR Name = 'powershell.exe' OR Name = 'wscript.exe' OR Name = 'heffy.exe' OR Name = 'python.exe'")) {
          $own = ''
          try { $o = Invoke-CimMethod -InputObject $p -MethodName GetOwner -ErrorAction Stop; $own = $o.Domain + '\' + $o.User } catch {}
          Say ("process: {0} pid {1} ppid {2} session {3} owner {4} elev {5} cmd {6}" -f $p.Name, $p.ProcessId, $p.ParentProcessId, $p.SessionId, $own, [HeffyE2E]::ProcessElevation($p.ProcessId), $p.CommandLine)
        }
      } catch { Say ("process list error: " + $_.Exception.Message) }
      throw 'the restricted-token child did not finish within 10 minutes (see logs\restricted-child.boot.log and logs\restricted-child.out.log)'
    }
    # Not Say: the child already wrote the final E2E line to the shared log.
    Write-Host ("[{0}] the restricted-token child ended with exit code {1}" -f (Get-Date -Format 'HH:mm:ss'), $code)
    exit $code
  } catch {
    $where = ''
    try { $where = " (line " + $_.InvocationInfo.ScriptLineNumber + ": " + $_.InvocationInfo.Line.Trim() + ")" } catch {}
    Say ("ERROR: " + $_.Exception.Message + " [" + $_.Exception.GetType().FullName + "]" + $where)
    try { [void](Save-Screen '99-on-error') } catch {}
    Write-E2EOutcome $false 'bootstrap' $_.Exception.Message
    exit 1
  }
}

# ------------------------------------------------------------------ result skeleton
$result = [ordered]@{
  task = '026-B6-ci-e2e'
  started = (Get-Date).ToString('o')
  finished = $null
  root = $Root
  msi = $null
  msi_sha256 = $null
  install = [ordered]@{ exit_code = $null; installed = $false; installed_exe = $false; bundled_python = $false }
  fake_server = [ordered]@{ port = $Port; pid = $null; health = $null; requests = @() }
  config = [ordered]@{ settings_path = $null; safety_blob_bytes = 0; key_env = $null; safety_roundtrip = $false; key_roundtrip = $false; see_heffy_initial = $null }
  launch = [ordered]@{ elevated = (Test-Elevated); restricted_token = [bool]$AsRestrictedToken; panel_opened = $false; brain_ready = $false; session_mode = $null; layout_before = $null; layout_after = $null }
  request = [ordered]@{ text = 'open Notepad and write hello'; typed = $false; elapsed_s = $null; task_log_lines = @(); notepad = $null; hello_found = $false }
  voice_file = [ordered]@{ wav_generated = $false; wav_path = $null; supported = $false; ran = $false; shot = $null; note = '' }
  b3 = [ordered]@{ see_heffy_on_setting = $null; see_heffy_on_shot = $null; see_heffy_on_stats = $null; panel_renders_on = $false; see_heffy_off_setting = $null; see_heffy_off_shot = $null; see_heffy_off_stats = $null; panel_renders_off = $false; toggle_method = @() }
  dialogs = @()
  screenshots = @()
  clicks = $script:ClicksByPhase
  app_log_tail = @()
  brain_log_tail = @()
  errors = @()
  pass_checks = [ordered]@{}
  pass = $false
}

try {
  if ($AsRestrictedToken) { Write-EnvDiagnostics 'env-diag-child' }
  # ---------------------------------------------------------------- 1. MSI
  $script:Phase = 'install'
  $script:Step = 'install'
  $msi = Get-ChildItem -LiteralPath $Root -Filter '*.msi' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
  if (-not $msi) { throw "no *.msi in $Root" }
  $result.msi = $msi.FullName
  $result.msi_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi.FullName).Hash
  Say ("MSI: {0} sha256 {1}" -f $msi.FullName, $result.msi_sha256)
  if (-not $AsRestrictedToken) { Save-Screen '00-before-install' }

  # ---------------------------------------------------------------- 2. install
  if (-not $SkipInstall) {
    $msiLog = Join-Path $LogsDir 'msi-install.log'
    if (Test-Path -LiteralPath $msiLog) { Remove-Item -LiteralPath $msiLog -Force }
    $msiArgs = '/i "{0}" /qn /norestart /l*v "{1}"' -f $msi.FullName, $msiLog
    $p = Start-Process -FilePath (Join-Path $env:WINDIR 'System32\msiexec.exe') -ArgumentList $msiArgs -Wait -PassThru
    $result.install.exit_code = $p.ExitCode
    Say ("msiexec exit code " + $p.ExitCode)
    if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) { throw ("msiexec failed with exit code " + $p.ExitCode + "; see " + $msiLog) }
  } else {
    Say 'SkipInstall: msiexec not run'
  }

  # ---------------------------------------------------------------- 3. files
  $script:Step = 'install-check'
  $heffyExe = Join-Path $env:ProgramFiles 'Heffy\bin\heffy.exe'
  $bundlePy = Join-Path $env:ProgramFiles 'Heffy\brain\python\python.exe'
  $result.install.installed = $true
  $result.install.installed_exe = (Test-Path -LiteralPath $heffyExe)
  $result.install.bundled_python = (Test-Path -LiteralPath $bundlePy)
  if (-not $result.install.installed_exe) { throw "installed app not found: $heffyExe" }
  if (-not $result.install.bundled_python) { throw "bundled python not found: $bundlePy" }
  Say ("installed: {0} (sha256 {1})" -f $heffyExe, (Get-FileHash -Algorithm SHA256 -LiteralPath $heffyExe).Hash)
  if (-not $AsRestrictedToken) { Save-Screen '01-installed-desktop' }

  # ---------------------------------------------------------------- 4. fake server
  $script:Step = 'fake-server'
  $fakeScript = Join-Path $Root 'fake_anthropic.py'
  if (-not (Test-Path -LiteralPath $fakeScript)) { throw "missing $fakeScript" }
  $fakeLog = Join-Path $LogsDir 'fake-requests.jsonl'
  if (Test-Path -LiteralPath $fakeLog) { Remove-Item -LiteralPath $fakeLog -Force }
  $fakeOut = Join-Path $LogsDir 'fake-server.out.log'
  $fakeErr = Join-Path $LogsDir 'fake-server.err.log'
  $fakeKey = 'sk-ant-fake-e2e-0001'
  $fakeArgs = '-I -B "{0}" --host 127.0.0.1 --port {1} --log-file "{2}" --expect-key "{3}"' -f $fakeScript, $Port, $fakeLog, $fakeKey
  $fakeProc = Start-Process -FilePath $bundlePy -ArgumentList $fakeArgs -PassThru -WindowStyle Hidden -RedirectStandardOutput $fakeOut -RedirectStandardError $fakeErr
  $script:FakePid = $fakeProc.Id
  $result.fake_server.pid = $fakeProc.Id
  $baseUrl = "http://127.0.0.1:$Port/v1"
  $health = $null
  $deadline = (Get-Date).AddSeconds(20)
  while ((Get-Date) -lt $deadline) {
    try {
      $health = Get-HttpText "http://127.0.0.1:$Port/health" | ConvertFrom-Json
      if ($health.ok) { break }
    } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $health -or -not $health.ok) { throw ("fake server did not answer on 127.0.0.1:$Port; see $fakeErr") }
  $result.fake_server.health = $health
  Say ("fake server pid {0} listening on 127.0.0.1:{1}" -f $fakeProc.Id, $Port)

  # ---------------------------------------------------------------- 5. settings
  $script:Phase = 'configure'
  $script:Step = 'configure'
  $appDataDir = Join-Path $env:APPDATA 'Heffy'
  New-Item -ItemType Directory -Force -Path $appDataDir | Out-Null
  $settingsPath = Join-Path $appDataDir 'settings.json'
  $result.config.settings_path = $settingsPath
  $talk = [ordered]@{ ctrl = $true; shift = $false; alt = $false; win = $false; vk = 32 }
  $openK = [ordered]@{ ctrl = $false; shift = $true; alt = $true; win = $false; vk = 32 }
  $safety = [ordered]@{
    confirm_risky = $true
    drive_consent = $true
    mode = 'drive'
    provider = 'openai-compatible:claude-haiku-5-5'
    decider = 'local'
    live_provider = ''
    brain_url = 'ws://127.0.0.1:8765/v1/session'
    auto_start_brain = $true
    see_heffy = $false
    capture_mode = 'full'
    private_app = $null
    disclosure_accepted = $true
    stt = ''
    voice_local = $false
    speech_model = $null
    memory_enabled = $false
    voice_on = $false
    voice_engine = 'system'
    show_buddy = $true
    countdown = 12
    talk_shortcut = $talk
    open_shortcut = $openK
    microphone_id = $null
    drawing_on = $true
    launch_at_login = $false
    installer_stamp = $null
    wake_on = $false
    wake_word = 'Heffy'
    wake_sensitivity = 'normal'
    wake_chime = $true
    provider_base_url = $baseUrl
    stt_base_url = ''
    acting_default = $true
    crash_reports = $false
    schema_version = 3
  }
  $settings = [ordered]@{}
  foreach ($k in $safety.Keys) { $settings[$k] = $safety[$k] }
  $settings['companion'] = 'paper-plane'
  $settings['text_size'] = 'default'
  $settings['font'] = 'system'
  $settings['follow_cursor'] = $true
  $settings['update_auto'] = $false
  $settings['update_daily_check'] = $false
  $settings['voice_language'] = 'auto'
  $settings['voice_rate'] = 1.0
  $settings['voice_name'] = $null
  $settings['custom_providers'] = @([ordered]@{ name = 'Fake Anthropic'; base_url = $baseUrl; model = 'claude-haiku-5-5' })
  $settings['onboarded'] = $true
  $settings['start_mode_chosen'] = $true
  $settings['background_hint_dismissed'] = $true
  $settingsJson = $settings | ConvertTo-Json -Depth 10
  [System.IO.File]::WriteAllText($settingsPath, $settingsJson, (New-Object System.Text.UTF8Encoding($false)))
  Say ("wrote " + $settingsPath)

  # The protected copy the app keeps in Credential Manager: DPAPI (this user) over the Safety JSON.
  $safetyJson = $safety | ConvertTo-Json -Depth 6 -Compress
  $entropy = [System.Text.Encoding]::ASCII.GetBytes('heffy settings safety v1')
  $plain = [System.Text.Encoding]::UTF8.GetBytes($safetyJson)
  $sealed = [System.Security.Cryptography.ProtectedData]::Protect($plain, $entropy, [System.Security.Cryptography.DataProtectionScope]::CurrentUser)
  $safetyTarget = 'dev.heffy.app/SETTINGS_SAFETY'
  [void][HeffyE2E]::DeleteCred($safetyTarget)
  [void][HeffyE2E]::WriteCred($safetyTarget, 'SETTINGS_SAFETY', $sealed)
  $result.config.safety_blob_bytes = $sealed.Length
  $back = [HeffyE2E]::ReadCred($safetyTarget)
  $result.config.safety_roundtrip = ($back -ne $null -and $back.Length -eq $sealed.Length)

  $customEnv = [HeffyE2E]::CustomKeyEnv($baseUrl)
  $result.config.key_env = $customEnv
  $keyTarget = "dev.heffy.app/$customEnv"
  [void][HeffyE2E]::DeleteCred($keyTarget)
  [void][HeffyE2E]::WriteCred($keyTarget, $customEnv, [System.Text.Encoding]::UTF8.GetBytes($fakeKey))
  $keyBack = [HeffyE2E]::ReadCred($keyTarget)
  $result.config.key_roundtrip = ($keyBack -ne $null -and [System.Text.Encoding]::UTF8.GetString($keyBack) -eq $fakeKey)
  Say ("configured provider openai-compatible:claude-haiku-5-5 at {0}; key env {1}; safety blob {2} bytes" -f $baseUrl, $customEnv, $sealed.Length)

  # ---------------------------------------------------------------- 6. start Heffy
  $script:Phase = 'launch'
  $script:Step = 'launch'
  $appLog = Get-AppLogPath
  $brainLog = Get-BrainLogPath
  # Dialogs already open before Heffy starts are not Heffy's questions.
  Update-DialogWatch -Baseline
  # The first launch starts in the background (the companion dot); the second
  # launch asks the running copy to show its panel.
  Start-HeffyApp $heffyExe
  $started = Wait-For {
    $log = Read-SharedText $appLog
    if ($log -match 'start: heffy-app') { return $true }
    return $false
  } 30 400
  if (-not $started) {
    Save-Screen '01b-after-start-no-panel'
    throw 'Heffy did not start within 30 s (see app.log)'
  }
  Say 'Heffy started in the background; opening the panel'
  Start-Sleep -Milliseconds 800
  Start-HeffyApp $heffyExe
  $panelWin = Wait-For { Get-HeffyWindow 'Heffy' } 30
  if (-not $panelWin) {
    [HeffyE2E]::Hotkey(@(0x12, 0x10), 0x20)  # Alt+Shift+Space, the open_shortcut in settings
    $panelWin = Wait-For { Get-HeffyWindow 'Heffy' } 10
  }
  if (-not $panelWin) {
    # Maybe a question or error dialog appeared instead; record what is on screen.
    Save-Screen '01b-after-start-no-panel'
    throw 'Heffy panel window did not appear (see app.log)'
  }
  Say ("Heffy panel up: hwnd {0} rect {1}" -f $panelWin.Handle, ($panelWin.Rect -join ','))
  $result.launch.panel_opened = $true
  Save-Screen '02-panel-opened'

  # Wait for the brain session: app.log says the brain is ready and the session started in drive mode.
  $ready = Wait-For {
    $log = Read-SharedText $appLog
    if ($log -match 'brain: ready' -and $log -match 'session: mode drive') { return $true }
    return $false
  } 105 400
  $logNow = Read-SharedText $appLog
  $result.launch.brain_ready = ($logNow -match 'brain: ready')
  $m = [regex]::Match($logNow, 'session: mode (\w+)')
  if ($m.Success) { $result.launch.session_mode = $m.Groups[1].Value }
  if (-not $ready) { Say 'WARNING: brain ready / session mode drive not seen in app.log within 105 s' }
  else { Say ("brain ready; session mode " + $result.launch.session_mode + "; connected") }
  Start-Sleep -Milliseconds 800
  Save-Screen '02b-panel-ready'
  Save-HeffyUiDump 'heffy-ui-02b'
  Save-HeffyHeapStrings 'heffy-heap-02b'

  # ---------------------------------------------------------------- 7. English layout and the Ask Heffy input
  $panelWin = Get-HeffyWindow 'Heffy'
  if (-not $panelWin) { throw 'the panel window disappeared before typing' }
  [HeffyE2E]::ForceForeground($panelWin.Handle)
  $result.launch.layout_before = [HeffyE2E]::KeyboardLayoutHex()
  $result.launch.layout_after = [HeffyE2E]::SwitchToEnglish($panelWin.Handle)
  Say ("keyboard layout before {0}, after switch {1}" -f $result.launch.layout_before, $result.launch.layout_after)

  $panelRoot = [System.Windows.Automation.AutomationElement]::FromHandle($panelWin.Handle)
  $inputEl = $null
  $inputEl = Wait-For { Find-ByName $panelRoot 'Ask Heffy' } 30 400
  if (-not $inputEl) {
    Save-Screen '02c-no-ask-input'
    throw 'the Ask Heffy input was not found in the panel (UI Automation); the panel may be on setup or a problem card'
  }
  Say 'Ask Heffy input found'
  # The panel focuses the input itself when it is shown (ff-shown). Click only if UIA says focus is elsewhere.
  try {
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    $same = ($focused -and $focused.Current.Name -eq 'Ask Heffy')
    if (-not $same) { Write-Output 'note: focused element is not Ask Heffy; trying SetFocus' }
    if (-not $same) { $inputEl.SetFocus(); Start-Sleep -Milliseconds 200 }
  } catch {}

  # ---------------------------------------------------------------- 8. type the request
  $script:Phase = 'request'
  $script:Step = 'request'
  [HeffyE2E]::ForceForeground($panelWin.Handle)
  $result.launch.layout_after = [HeffyE2E]::SwitchToEnglish($panelWin.Handle)
  $requestText = 'open Notepad and write hello'
  $t0 = Get-Date
  [HeffyE2E]::TypeText($requestText)
  Start-Sleep -Milliseconds 350
  Save-Screen '03-request-typed'
  [HeffyE2E]::PressVk(0x0D)
  $result.request.typed = $true
  Say 'request typed and Enter pressed'
  Start-Sleep -Milliseconds 700
  Update-DialogWatch
  Save-Screen '03b-request-sent'

  # ---------------------------------------------------------------- 9. watch until Notepad has hello and the task ended
  $script:Step = 'task-run'
  $notepad = $null
  $done = $false
  $lastNotepadCheck = [DateTime]::MinValue
  $lastState = ''
  $deadline = $t0.AddSeconds($TaskTimeoutSec)
  while ((Get-Date) -lt $deadline) {
    Update-DialogWatch
    $log = Read-SharedText $appLog
    $matches2 = [regex]::Matches($log, 'task (\S+): (\w+)')
    if ($matches2.Count -gt 0) {
      $lastState = $matches2[$matches2.Count - 1].Groups[2].Value
    }
    if (((Get-Date) - $lastNotepadCheck).TotalMilliseconds -gt 500) {
      $notepad = Get-NotepadInfo
      $lastNotepadCheck = Get-Date
      if ($notepad.has_hello -and $lastState -match '^(done|unverified|error|failed|stopped|asked)$') { $done = $true; break }
      if ($notepad.has_hello -and ((Get-Date) - $t0).TotalSeconds -gt 12 -and $lastState -eq '') { $done = $true; break }
    }
    Start-Sleep -Milliseconds 150
  }
  $elapsed = ((Get-Date) - $t0).TotalSeconds
  $result.request.elapsed_s = [Math]::Round($elapsed, 1)
  if (-not $notepad) { $notepad = Get-NotepadInfo }
  $result.request.notepad = $notepad
  $result.request.hello_found = [bool]$notepad.has_hello
  $logAfter = Read-SharedText $appLog
  $taskLines = @()
  foreach ($mm in [regex]::Matches($logAfter, '(?m)^.*task .*$')) { $taskLines += $mm.Value.Trim() }
  $result.request.task_log_lines = $taskLines
  Say ("task state '{0}', Notepad found={1}, hello={2}, elapsed {3}s" -f $lastState, $notepad.found, $notepad.has_hello, $result.request.elapsed_s)
  Start-Sleep -Milliseconds 600
  Update-DialogWatch
  Save-Screen '04-notepad-hello'
  $npWin = $null
  foreach ($w in (Get-TopWindows)) { if (($w.Title -match 'Notepad') -or ($w.Title -match 'Untitled')) { $npWin = $w } }
  if ($npWin) { [void](Save-WindowShot $npWin.Handle '04b-notepad-window') }
  $panelWin = Get-HeffyWindow 'Heffy'
  if ($panelWin) { [void](Save-Screen '04c-panel-after-task') }

  # ---------------------------------------------------------------- 10. voice file check
  $script:Phase = 'voice'
  $script:Step = 'voice'
  $wavPath = Join-Path $Root 'voice-open-notepad-hello.wav'
  try {
    Add-Type -AssemblyName System.Speech
    $synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
    $synth.SetOutputToWaveFile($wavPath)
    $synth.Speak('open Notepad and write hello')
    $synth.Dispose()
    $result.voice_file.wav_generated = Test-Path -LiteralPath $wavPath
    $result.voice_file.wav_path = $wavPath
  } catch {
    $result.voice_file.note = ("could not generate the WAV: " + $_.Exception.Message)
  }
  $exeText = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($heffyExe))
  $supportsVoice = $exeText.Contains('--voice-file')
  $result.voice_file.supported = $supportsVoice
  if ($supportsVoice -and $result.voice_file.wav_generated) {
    Say 'heffy.exe mentions --voice-file; starting it with the WAV'
    Start-HeffyApp $heffyExe ('--voice-file "' + $wavPath + '"')
    Start-Sleep -Seconds 8
    Update-DialogWatch
    $result.voice_file.ran = $true
    $result.voice_file.shot = Save-Screen '05-voice-file'
  } elseif (-not $supportsVoice) {
    $result.voice_file.note = 'heffy.exe has no --voice-file option (the desktop app cannot take a voice file; the brain CLI has --voice-file)'
    Say ('voice file skipped: ' + $result.voice_file.note)
  }

  # ---------------------------------------------------------------- 11. B3: Let the model see Heffy on and off
  $script:Phase = 'b3'
  $script:Step = 'b3-see-heffy'
  $panelWin = Get-HeffyWindow 'Heffy'
  if (-not $panelWin) {
    Start-HeffyApp $heffyExe
    Start-Sleep -Seconds 2
    $panelWin = Get-HeffyWindow 'Heffy'
  }
  $settingsBtn = $null
  if ($panelWin) {
    [HeffyE2E]::ForceForeground($panelWin.Handle)
    $panelRoot = [System.Windows.Automation.AutomationElement]::FromHandle($panelWin.Handle)
    $settingsBtn = Wait-For { Find-ByName $panelRoot 'Settings' } 10 300
  }
  if ($settingsBtn) {
    $how = 'invoke'
    if (-not (Invoke-Element $settingsBtn)) {
      try {
        $rc = $settingsBtn.Current.BoundingRectangle
        Click-Point ([int]($rc.Left + $rc.Width / 2)) ([int]($rc.Top + $rc.Height / 2))
        $how = 'click'
      } catch { $how = 'none' }
    }
    $result.b3.toggle_method += ("open settings: " + $how)
    Say ("opened Settings via " + $how)
  } else {
    Say 'WARNING: Settings button not found in the panel'
  }
  $settingsWin = Wait-For { Get-HeffyWindow 'Heffy Settings' } 12
  if ($settingsWin) {
    Say ("Settings window up: hwnd {0}" -f $settingsWin.Handle)
    $settingsRoot = [System.Windows.Automation.AutomationElement]::FromHandle($settingsWin.Handle)
    $toggleEl = Wait-For { Find-ByName $settingsRoot 'Let the model see Heffy' } 12 300
    if ($toggleEl) {
      for ($round = 0; $round -lt 2; $round++) {
        $want = ($round -eq 0)
        $label = 'on'
        if (-not $want) { $label = 'off' }
        $method = Toggle-Element $toggleEl $settingsWin.Handle
        $result.b3.toggle_method += ("see_heffy " + $label + ": " + $method)
        Say ("toggled Let the model see Heffy " + $label + " via " + $method)
        $stateSeen = Wait-For {
          try {
            $j = (Read-SharedText $settingsPath) | ConvertFrom-Json
            if ([bool]$j.see_heffy -eq $want) { return $true }
          } catch {}
          return $false
        } 8 250
        Start-Sleep -Milliseconds 900
        if ($panelWin) {
          [HeffyE2E]::ForceForeground($panelWin.Handle)
          Start-Sleep -Milliseconds 500
          $shot = Save-WindowShot $panelWin.Handle ("{0}-b3-see-heffy-{1}-panel" -f (@('06', '07')[$round]), $label)
        } else {
          $shot = Save-Screen ("{0}-b3-see-heffy-{1}-screen" -f (@('06', '07')[$round]), $label)
        }
        [void](Save-Screen ("{0}-b3-see-heffy-{1}-screen" -f (@('06', '07')[$round]), $label))
        $stats = Get-ImageStats $shot
        $renders = ($stats.distinct_colors -gt 25)
        if ($want) {
          $result.b3.see_heffy_on_setting = [bool]$stateSeen
          $result.b3.see_heffy_on_shot = $shot
          $result.b3.see_heffy_on_stats = $stats
          $result.b3.panel_renders_on = $renders
        } else {
          $result.b3.see_heffy_off_setting = [bool]$stateSeen
          $result.b3.see_heffy_off_shot = $shot
          $result.b3.see_heffy_off_stats = $stats
          $result.b3.panel_renders_off = $renders
        }
        Say ("see_heffy={0}: setting saved={1}, distinct colors in panel shot={2}, renders={3}" -f $label, $stateSeen, $stats.distinct_colors, $renders)
        if ($round -eq 0) {
          # Bring Settings back to the front before toggling again.
          $settingsWin = Get-HeffyWindow 'Heffy Settings'
          if ($settingsWin) {
            [HeffyE2E]::ForceForeground($settingsWin.Handle)
            $settingsRoot = [System.Windows.Automation.AutomationElement]::FromHandle($settingsWin.Handle)
            $toggleEl = Wait-For { Find-ByName $settingsRoot 'Let the model see Heffy' } 5 250
          }
        }
      }
    } else {
      Say 'WARNING: Let the model see Heffy switch not found in Settings'
    }
  } else {
    Say 'WARNING: Settings window did not open'
  }
  Update-DialogWatch
  Save-Screen '08-final'
  Save-HeffyUiDump 'heffy-ui-final'
  Save-HeffyHeapStrings 'heffy-heap-final'
} catch {
  $err = $_.Exception.Message
  $script:FailStep = $script:Step
  $script:FailReason = $err
  Say ("ERROR: " + $err)
  $result.errors += $err
  try { Update-DialogWatch } catch {}
  try { Save-Screen '99-on-error' } catch {}
  try { Save-HeffyUiDump 'heffy-ui-error' } catch {}
  try { Save-HeffyHeapStrings 'heffy-heap-error' } catch {}
} finally {
  # ------------------------------------------------------------------ collect logs, write result
  try {
    $appTail = (Read-SharedText (Get-AppLogPath)) -split "`r?`n" | Where-Object { $_ -ne '' } | Select-Object -Last 60
    $result.app_log_tail = @($appTail)
  } catch {}
  try {
    $brainTail = (Read-SharedText (Get-BrainLogPath)) -split "`r?`n" | Where-Object { $_ -ne '' } | Select-Object -Last 60
    $result.brain_log_tail = @($brainTail)
  } catch {}
  try { $result.fake_server.health = (Get-HttpText "http://127.0.0.1:$Port/requests") | ConvertFrom-Json } catch {}
  try {
    $fakeReq = Read-SharedText (Join-Path $LogsDir 'fake-requests.jsonl')
    $reqs = @()
    foreach ($line in ($fakeReq -split "`r?`n")) { if ($line.Trim()) { $reqs += ($line | ConvertFrom-Json) } }
    $result.fake_server.requests = $reqs
  } catch {}
  $result.clicks = $script:ClicksByPhase
  $result.dialogs = @($script:Dialogs)
  $result.preexisting_dialogs = @($script:PreexistingDialogs)
  $result.screenshots = @($script:Screenshots)
  $requestClicks = 0
  if ($script:ClicksByPhase.ContainsKey('request')) { $requestClicks = $script:ClicksByPhase['request'] }
  $result.pass_checks = [ordered]@{
    notepad_open_with_hello = [bool]$result.request.hello_found
    zero_questions = ($script:Dialogs.Count -eq 0)
    zero_extra_clicks = ($requestClicks -eq 0)
    panel_renders_see_heffy_on = [bool]$result.b3.panel_renders_on
    panel_renders_see_heffy_off = [bool]$result.b3.panel_renders_off
  }
  $allPass = $true
  foreach ($k in $result.pass_checks.Keys) { if (-not $result.pass_checks[$k]) { $allPass = $false } }
  if ($result.errors.Count -gt 0) { $allPass = $false }
  if (-not $allPass -and -not $script:FailStep) {
    $failed = @()
    foreach ($k in $result.pass_checks.Keys) { if (-not $result.pass_checks[$k]) { $failed += $k } }
    $script:FailStep = 'pass-checks'
    if ($failed.Count -gt 0) {
      $script:FailReason = 'failed: ' + ($failed -join ', ')
    } else {
      $script:FailReason = 'errors recorded without a failed check'
    }
  }
  $result.pass = $allPass
  $result.finished = (Get-Date).ToString('o')
  $resultPath = Join-Path $Root 'result.json'
  try {
    $json = $result | ConvertTo-Json -Depth 12
    [System.IO.File]::WriteAllText($resultPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    Say ("wrote " + $resultPath)
  } catch { Write-Output ("could not write result.json: " + $_.Exception.Message) }
  Say ("PASS=" + $result.pass)
  if ($script:FakePid) {
    try { Stop-Process -Id $script:FakePid -Force -ErrorAction SilentlyContinue } catch {}
  }
  Write-E2EOutcome ([bool]$result.pass) $script:FailStep $script:FailReason
}
if ($result.pass) { exit 0 } else { exit 1 }
