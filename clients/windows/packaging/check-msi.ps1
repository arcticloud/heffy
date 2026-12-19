<#
.SYNOPSIS
  Install the built Heffy MSI, check what a user sees, then remove it.

.DESCRIPTION
  For a throwaway Windows machine (the msi CI job), run as administrator. It
  installs the MSI silently and checks:
  - Apps and features lists Heffy (an uninstall entry named Heffy, with
    its version, the uninstall command and the Drop icon);
  - the Start menu entry "Heffy", the desktop shortcut and the sign-in
    value written as the user (open by default) are there;
  - the installed files are there, and the installed brain imports, with the
    parts of pywin32 that mcp uses and on-device speech (onnxruntime, onnx_asr,
    numpy, with the C++ runtime next to python.exe);
  - bin\ is on the machine PATH, and heffy-brain.cmd and heffy-cli.exe
    found by name there are the installed ones;
  - no installed file outside the brain's Python packages is named after
    the upstream project, and the licences file Settings > About opens is there;
  - the installed app finds the bundled brain, starts it and connects to it
    (heffy --self-test: fixed steps, no windows, nothing captured, keys in
    memory, its settings and logs in a new folder under TEMP);
  - removing it while that app and its brain still run ends both, and takes
    away the entry, the Start menu entry, the desktop shortcut, the folder,
    the PATH entry, the saved installer choices and the "Open Heffy when I
    sign in" value (set here as the app would).
  Both msiexec logs are written next to the MSI.

.EXAMPLE
  pwsh clients/windows/packaging/check-msi.ps1 -Msi clients/windows/packaging/out/Heffy-0.2.0-x64.msi
#>
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  # Default: the version in the file name build-msi.ps1 gives it.
  [string] $Version = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$script:IsElevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
  [Security.Principal.WindowsBuiltInRole]::Administrator)
$script:SelfTestUser = $null
$script:SelfTestSid = $null
$script:SelfTestAppHome = $null
$script:SelfTestHome = $null

# Start the installed heffy.exe as a temporary standard user: the command
# line's --self-test refuses administrator rights by design, while the CI
# runner runs this checker elevated (with UAC off there is no medium token of
# the runner's own to borrow from the desktop shell).
$HeffyLauncherSource = @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class HeffySelfTestLauncher {
    [StructLayout(LayoutKind.Sequential)] struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct STARTUPINFO {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [DllImport("advapi32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    static extern bool CreateProcessWithLogonW(string user, string domain, string password, uint logonFlags,
        string appName, StringBuilder cmdLine, uint creationFlags, IntPtr env, string currentDir,
        ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    static extern uint GetLongPathNameW(string shortPath, StringBuilder longPath, uint size);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    public static string Long(string path) {
        var sb = new StringBuilder(1024);
        uint n = GetLongPathNameW(path, sb, (uint) sb.Capacity);
        return n > 0 && n < sb.Capacity ? sb.ToString(0, (int) n) : path;
    }
    public static int Start(string user, string password, string exe, string args) {
        var si = new STARTUPINFO();
        si.cb = Marshal.SizeOf(typeof(STARTUPINFO));
        var cmd = new StringBuilder("\"" + exe + "\" " + args);
        PROCESS_INFORMATION pi;
        bool ok = CreateProcessWithLogonW(user, null, password, 1, exe, cmd, 0x08000000, IntPtr.Zero, null, ref si, out pi);
        if (!ok) { int e = Marshal.GetLastWin32Error(); return e == 0 ? -1 : -e; }
        int started = pi.dwProcessId;
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
        return started;
    }
}
'@
Add-Type -TypeDefinition $HeffyLauncherSource

$Msi = (Resolve-Path -LiteralPath $Msi).Path
if (-not $Version) {
  if ((Split-Path -Leaf $Msi) -notmatch '^Heffy-(\d+\.\d+\.\d+)-x64\.msi$') { throw "pass -Version: no version in the file name $Msi" }
  $Version = $Matches[1]
}
$Logs = Split-Path -Parent $Msi
$InstallDir = Join-Path $env:ProgramFiles "Heffy"
$Shortcut = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\Heffy.lnk"
$UninstallKeys = @(
  "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
  "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
)
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$MarkerKey = "HKCU:\Software\Heffy\Installer"

function Get-AppsEntry {
  @(Get-ItemProperty -Path $UninstallKeys -ErrorAction SilentlyContinue |
    Where-Object { $_.PSObject.Properties["DisplayName"] -and $_.DisplayName -ceq "Heffy" })
}

function Invoke-Msiexec([string[]] $Arguments) {
  $p = Start-Process -FilePath "msiexec.exe" -ArgumentList $Arguments -Wait -PassThru
  # 3010: done, a restart is needed to finish; 1641: done, a restart was started.
  if ($p.ExitCode -notin @(0, 3010, 1641)) { throw "msiexec $($Arguments -join ' ') exited with $($p.ExitCode)" }
  $p.ExitCode
}

# Processes started from the install folder (the app, its brain's python.exe).
function Get-Installed {
  @(Get-CimInstance Win32_Process -Filter "Name = 'heffy.exe' OR Name = 'python.exe'" |
    Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($InstallDir + "\", [StringComparison]::OrdinalIgnoreCase) })
}

function Remove-SelfTestUser {
  if ($script:SelfTestUser) {
    foreach ($p in @(Get-Installed)) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 300
    if ($script:SelfTestSid) {
      $Deadline = (Get-Date).AddSeconds(10)
      do {
        $Profiles = @(Get-CimInstance Win32_UserProfile -Filter "SID='$($script:SelfTestSid)'" -ErrorAction SilentlyContinue)
        if (-not $Profiles) { break }
        foreach ($ProfileInfo in $Profiles) {
          Remove-CimInstance -InputObject $ProfileInfo -Confirm:$false -ErrorAction SilentlyContinue
        }
        Start-Sleep -Milliseconds 500
      } while ((Get-Date) -lt $Deadline -and @(Get-CimInstance Win32_UserProfile -Filter "SID='$($script:SelfTestSid)'" -ErrorAction SilentlyContinue))
    }
    $Net = Join-Path $env:SystemRoot "System32\net.exe"
    & $Net user $script:SelfTestUser /delete *> $null
    $script:SelfTestUser = $null
    $script:SelfTestSid = $null
  }
  if ($script:SelfTestHome -and (Test-Path -LiteralPath $script:SelfTestHome)) {
    Remove-Item -LiteralPath $script:SelfTestHome -Recurse -Force -ErrorAction SilentlyContinue
  }
  if ($script:SelfTestAppHome -and (Test-Path -LiteralPath $script:SelfTestAppHome)) {
    Remove-Item -LiteralPath $script:SelfTestAppHome -Recurse -Force -ErrorAction SilentlyContinue
  }
}

function Start-HeffySelfTest([string] $Exe, [string] $Out) {
  $arguments = "--self-test --out `"$Out`" --timeout 900"
  if (-not $script:IsElevated) {
    Start-Process -FilePath $Exe -WindowStyle Hidden `
      -ArgumentList @("--self-test", "--out", "`"$Out`"", "--timeout", "900") | Out-Null
    return
  }
  $script:SelfTestUser = "hf" + [Guid]::NewGuid().ToString("N").Substring(0, 8)
  $Alphabet = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"
  $Bytes = New-Object byte[] 10
  [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($Bytes)
  $Password = "Hf!" + (-join ($Bytes | ForEach-Object { $Alphabet[$_ % $Alphabet.Length] }))
  $Net = Join-Path $env:SystemRoot "System32\net.exe"
  $Created = & $Net user $script:SelfTestUser $Password /add 2>&1
  if ($LASTEXITCODE -ne 0) {
    $script:SelfTestUser = $null
    throw "could not create the self-test user (exit $LASTEXITCODE): $Created"
  }
  $script:SelfTestSid = (New-Object System.Security.Principal.NTAccount($script:SelfTestUser)).Translate(
    [System.Security.Principal.SecurityIdentifier]).Value
  $Wrapper = Join-Path (Split-Path -Parent $Out) "self-test.cmd"
  $Line = '@"' + $Exe + '" ' + $arguments + ' > "' + $Out + '.log" 2>&1'
  [IO.File]::WriteAllText($Wrapper, "@echo off`r`n" + $Line + "`r`n", [Text.Encoding]::ASCII)
  $Cmd = Join-Path $env:SystemRoot "System32\cmd.exe"
  $Started = [HeffySelfTestLauncher]::Start($script:SelfTestUser, $Password, $Cmd, "/d /c `"$Wrapper`"")
  if ($Started -le 0) {
    throw "could not start the self-test as the standard user (error $(-$Started))"
  }
}

if (Get-AppsEntry) { throw "Heffy is already installed on this machine; this check needs a clean one" }
if (Get-ItemProperty -LiteralPath $RunKey -Name "Heffy" -ErrorAction SilentlyContinue) {
  throw "this user already has a Heffy sign-in entry; this check needs a clean one"
}
if (Test-Path -LiteralPath $MarkerKey) {
  throw "this user already has saved Heffy installer choices; this check needs a clean one"
}

Write-Host "install"
[void] (Invoke-Msiexec @("/i", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'install.log')`""))

$Entry = @(Get-AppsEntry)
if ($Entry.Count -ne 1) { throw "Apps and features: expected one Heffy entry, found $($Entry.Count)" }
$Entry = $Entry[0]
if ($Entry.DisplayVersion -ne $Version) { throw "Apps and features: version $($Entry.DisplayVersion), expected $Version" }
if ($Entry.Publisher -ne "Heffy") { throw "Apps and features: publisher '$($Entry.Publisher)'" }
if (-not ($Entry.UninstallString -match "MsiExec\.exe")) { throw "Apps and features: no uninstall command ($($Entry.UninstallString))" }
# ARPPRODUCTICON: Windows Installer keeps the icon in its cache and gives
# Apps and features its path as the product's ProductIcon.
$Installer = New-Object -ComObject WindowsInstaller.Installer
$IconPath = [string] $Installer.GetType().InvokeMember("ProductInfo", "GetProperty", $null, $Installer, @($Entry.PSChildName, "ProductIcon"))
if (-not $IconPath -or -not (Test-Path -LiteralPath $IconPath)) { throw "Apps and features: no icon ('$IconPath')" }
Write-Host "Apps and features: $($Entry.DisplayName) $($Entry.DisplayVersion), icon $IconPath"

foreach ($f in @("heffy-brain.cmd", "bin\heffy-brain.cmd", "bin\heffy.exe", "bin\heffy-cli.exe",
    "brain\python\python.exe", "brain\python\msvcp140.dll", "brain\python\msvcp140_1.dll", "brain\python\LICENSE.txt",
    "brain\runner\llama-server.exe", "brain\runner\llama.dll", "brain\runner\ggml-base.dll",
    "LICENSE.txt", "THIRD-PARTY-NOTICES.txt",
    "fonts\atkinson-hyperlegible\OFL.txt", "fonts\lexend\OFL.txt", "fonts\source-sans-3\OFL.txt",
    "fonts\atkinson-hyperlegible\AtkinsonHyperlegibleNext-wght.ttf", "fonts\lexend\Lexend-wght.ttf",
    "fonts\source-sans-3\SourceSans3-wght.ttf")) {
  if (-not (Test-Path -LiteralPath (Join-Path $InstallDir $f))) { throw "missing after install: $f" }
}
$OldBrand = "free" + "fall"
if (Test-Path -LiteralPath (Join-Path $InstallDir ($OldBrand + ".cmd"))) { throw "the old prompt-loop launcher $OldBrand.cmd is still installed" }
$SitePackages = Join-Path $InstallDir "brain\python\Lib\site-packages"
$OldNames = @(Get-ChildItem -LiteralPath $InstallDir -Recurse | Where-Object {
  $_.Name.IndexOf($OldBrand, [StringComparison]::OrdinalIgnoreCase) -ge 0 -and -not $_.FullName.StartsWith($SitePackages + "\", [StringComparison]::OrdinalIgnoreCase) })
if ($OldNames) { throw "installed under the old name: $(($OldNames | ForEach-Object { $_.FullName }) -join ', ')" }

# What a user types in a new CMD window finds both commands on PATH (public
# #1105: the brain launcher was only in the install folder, not on PATH). A new
# terminal reads PATH from the registry; this process still has the old one.
# The installer adds bin\ to the machine PATH (System="yes"), and the
# uninstall takes it away again (public #1131).
function Get-MachinePathEntries {
  @(([Environment]::GetEnvironmentVariable("Path", "Machine") + "") -split ";" |
    Where-Object { $_ } | ForEach-Object { $_.TrimEnd("\") })
}
$BinDir = Join-Path $InstallDir "bin"
if ((Get-MachinePathEntries) -notcontains $BinDir) { throw "machine PATH is missing $BinDir" }
# cmd.exe and where.exe look in the current folder before PATH: run from one
# with no launcher in it, so only the installed copy can answer (public #1131).
Push-Location -LiteralPath $env:TEMP
$OldPath = $env:Path
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
try {
  foreach ($Name in @("heffy-brain.cmd", "heffy-cli.exe")) {
    $Found = @(& where.exe $Name 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $Found) { throw "$Name is not on PATH after install" }
    $Want = Join-Path $BinDir $Name
    if ($Found[0].Trim() -ne $Want) { throw "$Name resolves to '$($Found[0])', expected '$Want'" }
    Write-Host "on PATH: $Name -> $($Found[0])"
  }
  # By name, through the bin\ launcher, to the brain: it answers --help.
  $Help = & cmd.exe /d /c "heffy-brain.cmd --help" | Out-String
  if ($LASTEXITCODE -ne 0 -or $Help -notmatch "usage") { throw "heffy-brain.cmd --help by name failed: $Help" }
  Write-Host "heffy-brain.cmd by name: starts the brain"
} finally {
  $env:Path = $OldPath
  Pop-Location
}
# The launchers keep CRLF line ends (cmd can miss a goto label in LF-only files).
$Launcher = [IO.File]::ReadAllText((Join-Path $InstallDir "heffy-brain.cmd"))
if ($Launcher -match "[^\r]`n") { throw "heffy-brain.cmd was installed with LF-only line ends" }

if (-not (Test-Path -LiteralPath $Shortcut)) { throw "no Start menu entry at $Shortcut" }
$Link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
$Want = Join-Path $InstallDir "bin\heffy.exe"
if ($Link.TargetPath -ne $Want) { throw "the Start menu entry points at '$($Link.TargetPath)', expected '$Want'" }
Write-Host "Start menu: Heffy -> $($Link.TargetPath)"

# The install default leaves the desktop shortcut and the sign-in value on;
# both are for this user, and the options are saved for the next upgrade.
$DesktopShortcut = @(
  (Join-Path ([Environment]::GetFolderPath("CommonDesktopDirectory")) "Heffy.lnk"),
  (Join-Path ([Environment]::GetFolderPath("DesktopDirectory")) "Heffy.lnk")
) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $DesktopShortcut) { throw "no Heffy desktop shortcut was installed" }
$DesktopLink = (New-Object -ComObject WScript.Shell).CreateShortcut($DesktopShortcut)
if ($DesktopLink.TargetPath -ne $Want) { throw "the desktop shortcut points at '$($DesktopLink.TargetPath)', expected '$Want'" }
Write-Host "Desktop: Heffy -> $($DesktopLink.TargetPath)"
$RunValue = (Get-ItemProperty -LiteralPath $RunKey -Name "Heffy" -ErrorAction SilentlyContinue).Heffy
$WantRun = "`"$Want`""
if ($RunValue -ne $WantRun) { throw "the installer's sign-in value is '$RunValue', expected '$WantRun'" }
$SavedOptions = Get-ItemProperty -LiteralPath $MarkerKey -ErrorAction SilentlyContinue
foreach ($Option in @("StartWithWindows", "DesktopShortcut", "StartMenuShortcut", "OpenAfterInstall")) {
  $Value = if ($SavedOptions) { $SavedOptions.PSObject.Properties[$Option].Value }
  if ($Value -ne "1") { throw "the installer did not save $Option as 1" }
}
Write-Host "installer options: sign-in and shortcuts on, saved for upgrades"

$Python = Join-Path $InstallDir "brain\python\python.exe"
& $Python -I -B -c "import heffy.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('installed brain imports')"
if ($LASTEXITCODE -ne 0) { throw "the installed brain does not import" }
& $Python -I -B (Join-Path $PSScriptRoot "speech-check.py")
if ($LASTEXITCODE -ne 0) { throw "on-device speech does not load from the installed brain" }

# The installed app finds the bundled brain (bin\..\brain\python\python.exe),
# starts it and connects with its owner proof: heffy --self-test, the one
# thing a release build runs without windows. Fixed steps with a scripted
# model (fake:demo, no key), the fake screen and input, keys in memory, and
# settings, History and logs in a new folder of its own under %TEMP% (the
# "start" line of the trace names it). Its last step keeps it running for
# the uninstall below.
try {
$AppHome = if ($script:IsElevated) {
  Join-Path $env:ProgramData ("HeffyCheck-" + [Guid]::NewGuid().ToString("N"))
} else {
  Join-Path ([IO.Path]::GetTempPath()) ("heffy-check-" + [Guid]::NewGuid().ToString("N"))
}
$script:SelfTestAppHome = $AppHome
New-Item -ItemType Directory -Force -Path $AppHome | Out-Null
if ($script:IsElevated) {
  & icacls.exe $AppHome /grant "*S-1-5-32-545:(OI)(CI)M" /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not grant Users access to $AppHome" }
}
$Trace = Join-Path $AppHome "self-test.jsonl"
Start-HeffySelfTest -Exe (Join-Path $InstallDir "bin\heffy.exe") -Out $Trace
$Started = Get-Date
$Deadline = $Started.AddSeconds(150)
$Connected = $false
while ((Get-Date) -lt $Deadline) {
  if ((Test-Path -LiteralPath $Trace) -and (Select-String -LiteralPath $Trace -SimpleMatch '"n":4' -Quiet)) { $Connected = $true; break }
  if ((Get-Date) -gt $Started.AddSeconds(8) -and @(Get-Installed | Where-Object { $_.Name -eq "heffy.exe" }).Count -eq 0) { break }
  Start-Sleep -Milliseconds 500
}
$SelfTestHome = $null
$Port = $null
if (Test-Path -LiteralPath $Trace) {
  foreach ($Line in Get-Content -LiteralPath $Trace) {
    $Event = $Line | ConvertFrom-Json
    if ($Event.kind -eq "start" -and $Event.home) { $SelfTestHome = [string] $Event.home }
    if ($Event.kind -eq "step" -and $Event.n -eq 1) { $Port = ([uri] [string] $Event.step.settings.brain_url).Port }
  }
}
$script:SelfTestHome = $SelfTestHome
if (-not $Connected) {
  if (Test-Path -LiteralPath $Trace) { Get-Content -LiteralPath $Trace -Tail 20 | ForEach-Object { Write-Host "  $_" } }
  $TestLog = "$Trace.log"
  if (Test-Path -LiteralPath $TestLog) { Get-Content -LiteralPath $TestLog -Tail 20 | ForEach-Object { Write-Host "  self-test: $_" } }
  if ($SelfTestHome) {
    $BrainLog = Join-Path $SelfTestHome "Local\logs\brain.log"
    if (Test-Path -LiteralPath $BrainLog) { Get-Content -LiteralPath $BrainLog -Tail 20 | ForEach-Object { Write-Host "  brain: $_" } }
  }
  foreach ($p in @(Get-Installed)) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
  throw "the installed heffy.exe did not start and connect to the bundled brain"
}
$SelfTestTemp = [IO.Path]::GetTempPath()
if ($script:SelfTestSid) {
  $ProfileInfo = Get-CimInstance Win32_UserProfile -Filter "SID='$($script:SelfTestSid)'" -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($ProfileInfo -and $ProfileInfo.LocalPath) { $SelfTestTemp = Join-Path $ProfileInfo.LocalPath "AppData\Local\Temp" }
}
if (-not $SelfTestHome -or -not [HeffySelfTestLauncher]::Long($SelfTestHome).StartsWith(
    [HeffySelfTestLauncher]::Long($SelfTestTemp), [StringComparison]::OrdinalIgnoreCase)) {
  throw "the self-test did not keep its files in a folder of its own under TEMP ('$SelfTestHome')"
}
$Running = @(Get-Installed)
$Brain = @($Running | Where-Object { $_.Name -eq "python.exe" })
if ($Brain.Count -lt 1) { throw "the app connected, but no brain runs from $InstallDir" }
Write-Host "installed app: started the bundled brain ($($Brain[0].ExecutablePath)) on port $Port and connected"

# What the app writes when "Open Heffy when I sign in" is on.
New-ItemProperty -LiteralPath $RunKey -Name "Heffy" -PropertyType String -Value "`"$(Join-Path $InstallDir 'bin\heffy.exe')`"" -Force | Out-Null

Write-Host "uninstall, with the app and its brain running"
$Code = Invoke-Msiexec @("/x", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'uninstall.log')`"")
if ($Code -ne 0) { throw "the uninstall needs a restart (exit $Code): something still held the installed files" }
$ExitDeadline = (Get-Date).AddSeconds(10)
while ((Get-Date) -lt $ExitDeadline -and @(Get-Installed | Where-Object { $_.Name -eq "heffy.exe" }).Count -gt 0) {
  Start-Sleep -Milliseconds 200
}
if (@(Get-Installed | Where-Object { $_.Name -eq "heffy.exe" }).Count -gt 0) { throw "the uninstall did not end heffy.exe" }
$Left = @(Get-CimInstance Win32_Process -Filter "Name = 'python.exe'" | Where-Object { $_.ProcessId -in @($Brain | ForEach-Object { $_.ProcessId }) })
if ($Left) { throw "the brain (python.exe $($Left[0].ProcessId)) still runs after the uninstall" }
Write-Host "the uninstall ended the app and its brain"
if (Get-AppsEntry) { throw "Apps and features still lists Heffy after uninstall" }
if (Test-Path -LiteralPath $Shortcut) { throw "the Start menu entry is still there after uninstall" }
if ($DesktopShortcut -and (Test-Path -LiteralPath $DesktopShortcut)) { throw "the desktop shortcut is still there after uninstall" }
if (Test-Path -LiteralPath $MarkerKey) { throw "the saved installer choices are still there after uninstall" }
if (Test-Path -LiteralPath $InstallDir) { throw "$InstallDir is still there after uninstall" }
if ((Get-MachinePathEntries) -contains $BinDir) { throw "machine PATH still has $BinDir after uninstall" }
if (Get-ItemProperty -LiteralPath $RunKey -Name "Heffy" -ErrorAction SilentlyContinue) {
  Remove-ItemProperty -LiteralPath $RunKey -Name "Heffy"
  throw "the Open Heffy when I sign in value is still there after uninstall"
}
Write-Host "install check: PASS"
} finally {
  Remove-SelfTestUser
}
