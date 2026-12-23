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
  pwsh clients/windows/packaging/check-msi.ps1 -Msi clients/windows/packaging/out/Heffy-0.2.8-x64.msi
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
$script:SelfTestPassword = $null
# Paths the elevated checker creates itself; cleanup removes only these.
$script:SelfTestAppHome = $null
$script:SelfTestScriptDir = $null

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

function New-SelfTestUser {
  if (-not $script:IsElevated -or $script:SelfTestUser) { return }
  $Name = "hf" + [Guid]::NewGuid().ToString("N").Substring(0, 8)
  $Alphabet = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"
  $Bytes = New-Object byte[] 10
  [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($Bytes)
  $Password = "Hf!" + (-join ($Bytes | ForEach-Object { $Alphabet[$_ % $Alphabet.Length] }))
  $Net = Join-Path $env:SystemRoot "System32\net.exe"
  $Created = & $Net user $Name $Password /add 2>&1
  if ($LASTEXITCODE -ne 0) { throw "could not create the self-test user (exit $LASTEXITCODE): $Created" }
  $script:SelfTestUser = $Name
  $script:SelfTestPassword = $Password
  $script:SelfTestSid = (New-Object System.Security.Principal.NTAccount($Name)).Translate(
    [System.Security.Principal.SecurityIdentifier]).Value
}

# Remove everything the checker created: the temporary account and its
# profile (by SID, never by a path read from the trace), and the two folders
# this script made. Any failure is reported; nothing is swallowed.
function Remove-SelfTestUser {
  $Failures = @()
  foreach ($p in @(Get-Installed)) {
    try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { }
  }
  Start-Sleep -Milliseconds 300
  if ($script:SelfTestUser) {
    $User = $script:SelfTestUser
    $sid = $script:SelfTestSid
    if ($sid) {
      $Deadline = (Get-Date).AddSeconds(10)
      $ProfileError = $null
      while ($true) {
        $Profiles = @(Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid })
        if ($Profiles.Count -eq 0) { break }
        foreach ($ProfileInfo in $Profiles) {
          try {
            Remove-CimInstance -InputObject $ProfileInfo -Confirm:$false -ErrorAction Stop
          } catch {
            $ProfileError = $_.Exception.Message
          }
        }
        Start-Sleep -Milliseconds 500
        if (@(Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid }).Count -eq 0) { break }
        if ((Get-Date) -ge $Deadline) {
          $Failures += "could not remove the self-test profile $sid ($ProfileError)"
          break
        }
      }
    }
    $Net = Join-Path $env:SystemRoot "System32\net.exe"
    $Deleted = & $Net user $User /delete 2>&1
    if ($LASTEXITCODE -ne 0) {
      $Failures += "could not delete the self-test account $User (net user exit $LASTEXITCODE): $Deleted"
    }
    $UserExists = $true
    try {
      $null = Get-LocalUser -Name $User -ErrorAction Stop
    } catch {
      $UserExists = $false
    }
    if ($UserExists) { $Failures += "the self-test account $User is still there after cleanup" }
    if ($sid -and @(Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid }).Count -gt 0) {
      $Failures += "the self-test profile $sid is still there after cleanup"
    }
    if ($Failures.Count -eq 0) {
      $script:SelfTestUser = $null
      $script:SelfTestSid = $null
      $script:SelfTestPassword = $null
    }
  }
  foreach ($Dir in @($script:SelfTestAppHome, $script:SelfTestScriptDir)) {
    if (-not $Dir -or -not (Test-Path -LiteralPath $Dir)) { continue }
    $Removed = $false
    for ($Attempt = 0; $Attempt -lt 25 -and -not $Removed; $Attempt++) {
      try {
        Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction Stop
        $Removed = $true
      } catch {
        if ($Attempt -eq 24) {
          $Failures += "could not remove $Dir ($($_.Exception.Message))"
        } else {
          Start-Sleep -Milliseconds 200
        }
      }
    }
    if (-not $Removed -and (Test-Path -LiteralPath $Dir)) { $Failures += "could not remove $Dir" }
  }
  if ($Failures.Count -gt 0) { throw ($Failures -join "; ") }
  $script:SelfTestAppHome = $null
  $script:SelfTestScriptDir = $null
}

function Start-HeffySelfTest([string] $Exe, [string] $Out) {
  $arguments = "--self-test --out `"$Out`" --timeout 900"
  if (-not $script:IsElevated) {
    Start-Process -FilePath $Exe -WindowStyle Hidden `
      -ArgumentList @("--self-test", "--out", "`"$Out`"", "--timeout", "900") | Out-Null
    return
  }
  if (-not $script:SelfTestUser -or -not $script:SelfTestScriptDir) {
    throw "the self-test account or its launcher folder was not created"
  }
  $Wrapper = Join-Path $script:SelfTestScriptDir "self-test.cmd"
  $Line = '@"' + $Exe + '" ' + $arguments + ' > "' + $Out + '.log" 2>&1'
  [IO.File]::WriteAllText($Wrapper, "@echo off`r`n" + $Line + "`r`n", [Text.Encoding]::ASCII)
  $Cmd = Join-Path $env:SystemRoot "System32\cmd.exe"
  $Started = [HeffySelfTestLauncher]::Start($script:SelfTestUser, $script:SelfTestPassword, $Cmd, "/d /c `"$Wrapper`"")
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
$CheckPassed = $false
try {
$AppHome = if ($script:IsElevated) {
  Join-Path $env:ProgramData ("HeffyCheck-" + [Guid]::NewGuid().ToString("N"))
} else {
  Join-Path ([IO.Path]::GetTempPath()) ("heffy-check-" + [Guid]::NewGuid().ToString("N"))
}
$script:SelfTestAppHome = $AppHome
if ($script:IsElevated) { New-SelfTestUser }
New-Item -ItemType Directory -Force -Path $AppHome | Out-Null
if ($script:IsElevated) {
  & icacls.exe $AppHome /inheritance:r /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not restrict access to $AppHome" }
  & icacls.exe $AppHome /grant "*S-1-5-18:(OI)(CI)F" /grant "*S-1-5-32-544:(OI)(CI)F" /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not keep administrators in control of $AppHome" }
  & icacls.exe $AppHome /grant "$($script:SelfTestUser):(OI)(CI)M" /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not grant the self-test account access to $AppHome" }
  # The launcher is admin-owned and read-only for the test account.
  $ScriptDir = "$AppHome-run"
  $script:SelfTestScriptDir = $ScriptDir
  New-Item -ItemType Directory -Force -Path $ScriptDir | Out-Null
  & icacls.exe $ScriptDir /inheritance:r /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not restrict access to $ScriptDir" }
  & icacls.exe $ScriptDir /grant "*S-1-5-18:(OI)(CI)F" /grant "*S-1-5-32-544:(OI)(CI)F" /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not keep administrators in control of $ScriptDir" }
  & icacls.exe $ScriptDir /grant "$($script:SelfTestUser):(OI)(CI)RX" /Q | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "could not let the self-test account run its launcher" }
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
$App = @($Running | Where-Object { $_.Name -eq "heffy.exe" })
$Brain = @($Running | Where-Object { $_.Name -eq "python.exe" })
if ($App.Count -lt 1) { throw "the app connected, but no heffy.exe runs from $InstallDir" }
if ($Brain.Count -lt 1) { throw "the app connected, but no brain runs from $InstallDir" }
# Record the identities of the two processes the self-test started; the
# uninstall check follows these PIDs, not just any process of the same name.
$SelfTestPids = @($App | ForEach-Object { [int] $_.ProcessId })
$BrainPids = @($Brain | ForEach-Object { [int] $_.ProcessId })
Write-Host "installed app: started the bundled brain ($($Brain[0].ExecutablePath)) on port $Port and connected"

# What the app writes when "Open Heffy when I sign in" is on.
New-ItemProperty -LiteralPath $RunKey -Name "Heffy" -PropertyType String -Value "`"$(Join-Path $InstallDir 'bin\heffy.exe')`"" -Force | Out-Null

Write-Host "uninstall, with the app and its brain running"
foreach ($ProcId in @($SelfTestPids + $BrainPids)) {
  if (-not (Get-Process -Id $ProcId -ErrorAction SilentlyContinue)) {
    throw "the app or its brain (PID $ProcId) exited before the uninstall"
  }
}
$Code = Invoke-Msiexec @("/x", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'uninstall.log')`"")
if ($Code -ne 0) { throw "the uninstall needs a restart (exit $Code): something still held the installed files" }
$ExitDeadline = (Get-Date).AddSeconds(10)
while ((Get-Date) -lt $ExitDeadline -and @(@($SelfTestPids + $BrainPids) | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }).Count -gt 0) {
  Start-Sleep -Milliseconds 200
}
$AliveApp = @($SelfTestPids | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue })
if ($AliveApp.Count -gt 0) { throw "the uninstall did not end heffy.exe (PID $($AliveApp[0]))" }
$AliveBrain = @($BrainPids | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue })
if ($AliveBrain.Count -gt 0) { throw "the brain (python.exe $($AliveBrain[0])) still runs after the uninstall" }
if (@(Get-Installed | Where-Object { $_.Name -eq "heffy.exe" }).Count -gt 0) { throw "the uninstall did not end heffy.exe" }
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
$CheckPassed = $true
} finally {
  $CleanupError = $null
  try {
    Remove-SelfTestUser
  } catch {
    $CleanupError = $_.Exception.Message
  }
  if ($CleanupError) {
    Write-Host "install check: FAIL: cleanup failed: $CleanupError"
    throw $CleanupError
  }
  if ($CheckPassed) { Write-Host "install check: PASS" }
}
