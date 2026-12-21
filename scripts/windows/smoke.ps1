<#
.SYNOPSIS
  Smoke check for a Heffy install on a clean Windows 11 test stand.

.DESCRIPTION
  With -MsiPath or -Download -ReleaseTag, verifies the MSI hash, installs
  Heffy when needed and exits so onboarding can run before the check.
  Otherwise checks the installed version in Apps and features, requires the
  offline Demo model and an offline network for the prepared test stand, restarts
  Heffy to define a fresh run boundary, runs heffy-cli doctor until it exits
  0, and checks only log lines written after the fresh run started. With
  -Uninstall it then removes Heffy and checks that no install files,
  shortcuts, PATH entry, sign in value or saved installer choices remain.
  It never reads API keys and never opens the Windows credential store. The only
  network access in the script is the optional tagged release download with
  -Download. Use -DryRun to print the steps only.

.PARAMETER DryRun
  Print the steps and exit 0 without touching the machine.

.PARAMETER Download
  Download Heffy-windows-x64.msi and SHA256SUMS from a tagged GitHub release
  (-ReleaseTag is required), verify the hash, install when Heffy is absent
  and exit for onboarding. No latest release is assumed.

.PARAMETER ReleaseTag
  Release tag for -Download, for example v0.2.4.

.PARAMETER MsiPath
  Path to a local MSI (for example a local build or a CI artifact), verify it
  against -ExpectedSha256 or a matching SHA256SUMS next to it, install when
  Heffy is absent and exit for onboarding.

.PARAMETER ExpectedSha256
  Expected SHA-256 for -MsiPath when no matching SHA256SUMS sits next to it.

.PARAMETER Uninstall
  Uninstall Heffy after the checks and confirm the install is gone.

.PARAMETER ExpectedVersion
  Optional exact version to require, for example 0.2.5.
#>
param(
  [switch] $DryRun,
  [switch] $Download,
  [string] $ReleaseTag = "",
  [string] $MsiPath = "",
  [string] $ExpectedSha256 = "",
  [switch] $Uninstall,
  [string] $ExpectedVersion = ""
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
Set-StrictMode -Version Latest

# Stop with a clear reason when a check fails.
function Fail([string] $Message) {
  Write-Host "FAIL: $Message"
  exit 1
}

# Run msiexec and accept success, restart needed and restart started exit codes.
function Invoke-Msiexec([string[]] $Arguments) {
  $process = Start-Process -FilePath "msiexec.exe" -ArgumentList $Arguments -Wait -PassThru
  if ($process.ExitCode -notin @(0, 3010, 1641)) {
    Fail "msiexec $($Arguments -join ' ') exited with $($process.ExitCode)"
  }
  return $process.ExitCode
}

# Find every Heffy entry in Apps and features.
function Get-AppsEntry {
  $keys = @(
    "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
  )
  return @(Get-ItemProperty -Path $keys -ErrorAction SilentlyContinue |
      Where-Object { $_.PSObject.Properties["DisplayName"] -and $_.DisplayName -ceq "Heffy" })
}

# Find processes that run from the installed Heffy folder.
function Get-InstalledProcesses([string] $InstallDir) {
  return @(Get-CimInstance Win32_Process -Filter "Name = 'heffy.exe' OR Name = 'python.exe'" |
      Where-Object {
        $_.ExecutablePath -and $_.ExecutablePath.StartsWith($InstallDir + "\", [StringComparison]::OrdinalIgnoreCase)
      })
}

# Hash bytes with SHA-256.
function Get-BytesHash([byte[]] $Bytes) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    return ([BitConverter]::ToString($sha.ComputeHash($Bytes))).Replace("-", "")
  } finally {
    $sha.Dispose()
  }
}

# Hash the first Length bytes when the file is at least that long.
function Get-PrefixHash([byte[]] $Bytes, [int64] $Length) {
  if ($Length -lt 0 -or $Bytes.Length -lt $Length) { return "" }
  $n = [int] $Length
  if ($n -eq $Bytes.Length) { return Get-BytesHash $Bytes }
  $prefix = [byte[]]::new($n)
  [Array]::Copy($Bytes, 0, $prefix, 0, $n)
  return Get-BytesHash $prefix
}

# Record each log file's exact length and content hash before the fresh run.
function Get-LogSnapshot {
  param([string] $LogDir)
  $snapshot = @{}
  if (Test-Path -LiteralPath $LogDir) {
    foreach ($file in @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File)) {
      $bytes = [IO.File]::ReadAllBytes($file.FullName)
      $snapshot[$file.FullName] = [pscustomobject]@{
        Length = [int64] $bytes.Length
        Hash = Get-BytesHash $bytes
      }
    }
  }
  return $snapshot
}

# Read only the log lines after the boundary, including app.log -> app.1.log rotation.
function Read-LogRunSlice {
  param(
    [string] $LogDir,
    [hashtable] $Snapshot
  )
  $errors = [System.Collections.Generic.List[string]]::new()
  $lineCount = 0
  foreach ($file in @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File)) {
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    $fileHash = Get-BytesHash $bytes
    $entry = $null
    if ($Snapshot.ContainsKey($file.FullName)) { $entry = $Snapshot[$file.FullName] }
    $start = [int64] 0
    if ($file.Name -match '^(.+)\.1\.log$') {
      $primaryPath = Join-Path $file.DirectoryName ($Matches[1] + ".log")
      $primaryEntry = $null
      if ($Snapshot.ContainsKey($primaryPath)) { $primaryEntry = $Snapshot[$primaryPath] }
      $matched = $false
      # An unchanged old backup is not a new run log.
      if ($null -ne $entry) {
        $oldLength = [int64] $entry.Length
        if ($bytes.Length -eq $oldLength -and $fileHash -eq $entry.Hash) {
          $start = $oldLength
          $matched = $true
        }
      }
      # Rotation moved the old primary log here; only bytes past its old length are new.
      if (-not $matched -and $null -ne $primaryEntry) {
        $oldPrimaryLength = [int64] $primaryEntry.Length
        if ($bytes.Length -ge $oldPrimaryLength -and
            (Get-PrefixHash $bytes $oldPrimaryLength) -eq $primaryEntry.Hash) {
          $start = $oldPrimaryLength
          $matched = $true
        }
      }
      # Fall back to an append to the old backup file, if any.
      if (-not $matched -and $null -ne $entry) {
        $oldLength = [int64] $entry.Length
        if ($bytes.Length -ge $oldLength -and
            (Get-PrefixHash $bytes $oldLength) -eq $entry.Hash) {
          $start = $oldLength
          $matched = $true
        }
      }
      if (-not $matched) { $start = [int64] 0 }
    } elseif ($null -ne $entry) {
      $oldLength = [int64] $entry.Length
      if ($bytes.Length -ge $oldLength -and
          (Get-PrefixHash $bytes $oldLength) -eq $entry.Hash) {
        $start = $oldLength
      }
    }
    if ($bytes.Length -eq $start) { continue }
    $text = [Text.Encoding]::UTF8.GetString($bytes, [int] $start, [int] ($bytes.Length - $start))
    foreach ($line in ($text -split "`r?`n")) {
      if ($line.Trim().Length -eq 0) { continue }
      $lineCount++
      if ($line -cmatch '\bERROR\b') { $errors.Add("$($file.Name): $line") }
    }
  }
  return [pscustomobject]@{ Lines = $lineCount; Errors = $errors.ToArray() }
}

# Stop installed Heffy processes so the smoke run starts a fresh process.
function Stop-InstalledHeffy([string] $InstallDir) {
  $running = @(Get-InstalledProcesses $InstallDir)
  foreach ($proc in $running) {
    try {
      Stop-Process -Id $proc.ProcessId -Force -ErrorAction Stop
    } catch {
      if (Get-Process -Id $proc.ProcessId -ErrorAction SilentlyContinue) {
        Fail "could not stop installed Heffy process PID $($proc.ProcessId)"
      }
    }
  }
  $deadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $deadline) {
    $left = @(Get-InstalledProcesses $InstallDir)
    if ($left.Count -eq 0) { return }
    Start-Sleep -Milliseconds 500
  }
  $left = @(Get-InstalledProcesses $InstallDir)
  if ($left.Count -gt 0) {
    Fail "installed Heffy process is still running before the smoke run: PID $($left[0].ProcessId)"
  }
}

# Print the planned steps in dry-run mode and exit before touching Windows.
if ($DryRun) {
  Write-Host "Heffy Windows smoke test (dry run)"
  foreach ($step in @(
      "with -Download -ReleaseTag or -MsiPath, verify the MSI hash, install Heffy when absent and exit for onboarding",
      "require the Demo provider (fake:*) and an offline network on the prepared test stand",
      "find the single Heffy entry and installed version in Apps and features",
      "stop any running installed Heffy and record log lengths and hashes before the tested run",
      "start a fresh heffy.exe from the install folder and confirm the process is running",
      "run heffy-cli doctor and require exit code 0",
      "require at least one new log line and no ERROR lines after the run boundary",
      "uninstall Heffy with -Uninstall and confirm no install files or shortcuts remain"
    )) {
    Write-Host "Would $step"
  }
  exit 0
}

function Invoke-Smoke {
  $InstallDir = Join-Path $env:ProgramFiles "Heffy"
  $BinDir = Join-Path $InstallDir "bin"
  $HeffyExe = Join-Path $BinDir "heffy.exe"
  $HeffyCli = Join-Path $BinDir "heffy-cli.exe"
  $LogDir = Join-Path $env:LOCALAPPDATA "Heffy\logs"
  $SettingsPath = Join-Path $env:APPDATA "Heffy\settings.json"
  $StartMenuShortcut = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\Heffy.lnk"
  $DesktopShortcuts = @(
    (Join-Path ([Environment]::GetFolderPath("CommonDesktopDirectory")) "Heffy.lnk"),
    (Join-Path ([Environment]::GetFolderPath("DesktopDirectory")) "Heffy.lnk")
  )
  $RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
  $MarkerKey = "HKCU:\Software\Heffy\Installer"

  $installMode = $Download -or [bool] $MsiPath
  if ($Download -and $MsiPath) { Fail "use either -Download or -MsiPath, not both" }
  if ($Uninstall -and $installMode) { Fail "-Uninstall runs after the smoke checks, without -Download or -MsiPath" }

  # Install verified MSI only, then exit so onboarding can happen before doctor.
  if ($installMode) {
    $tempDir = $null
    try {
      $msi = ""
      $wantHash = ""
      $installLogDir = ""
      if ($Download) {
        if (-not $ReleaseTag) {
          Fail "-Download needs -ReleaseTag (for example v0.2.4); there is no published latest release yet"
        }
        if ($ReleaseTag -notmatch '^v[0-9A-Za-z._-]+$') { Fail "ReleaseTag must look like v0.2.4" }
        Write-Host "Downloading release $ReleaseTag from GitHub"
        $tempDir = Join-Path ([IO.Path]::GetTempPath()) ("heffy-smoke-" + [Guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Force -Path $tempDir | Out-Null
        $base = "https://github.com/arcticloud/heffy/releases/download/$ReleaseTag"
        $msi = Join-Path $tempDir "Heffy-windows-x64.msi"
        $sums = Join-Path $tempDir "SHA256SUMS"
        Invoke-WebRequest -Uri "$base/Heffy-windows-x64.msi" -OutFile $msi
        Invoke-WebRequest -Uri "$base/SHA256SUMS" -OutFile $sums
        $sumLines = @(Get-Content -LiteralPath $sums | Where-Object { $_ -match '^\s*[0-9A-Fa-f]{64}\s+\*?Heffy-windows-x64\.msi\s*$' })
        if ($sumLines.Count -ne 1) { Fail "SHA256SUMS does not list Heffy-windows-x64.msi exactly once" }
        $wantHash = ([regex]::Match($sumLines[0], '[0-9A-Fa-f]{64}')).Value.ToUpperInvariant()
        $installLogDir = $tempDir
      } else {
        if (-not (Test-Path -LiteralPath $MsiPath)) { Fail "MSI not found: $MsiPath" }
        $msi = (Resolve-Path -LiteralPath $MsiPath).Path
        $installLogDir = Join-Path ([IO.Path]::GetTempPath()) ("heffy-smoke-" + [Guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Force -Path $installLogDir | Out-Null
        if ($ExpectedSha256) {
          $wantHash = $ExpectedSha256.Trim().ToUpperInvariant()
        } else {
          $sums = Join-Path (Split-Path -Parent $msi) "SHA256SUMS"
          if (Test-Path -LiteralPath $sums) {
            $leaf = Split-Path -Leaf $msi
            $sumLines = @(Get-Content -LiteralPath $sums |
                Where-Object { $_ -match ('^\s*[0-9A-Fa-f]{64}\s+\*?' + [regex]::Escape($leaf) + '\s*$') })
            if ($sumLines.Count -eq 1) {
              $wantHash = ([regex]::Match($sumLines[0], '[0-9A-Fa-f]{64}')).Value.ToUpperInvariant()
            }
          }
        }
        if (-not $wantHash) {
          Fail "pass -ExpectedSha256 for $msi or put a matching SHA256SUMS in $(Split-Path -Parent $msi)"
        }
      }
      if ($wantHash -notmatch '^[0-9A-F]{64}$') { Fail "expected SHA-256 is not 64 hex characters: $wantHash" }
      $gotHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash.ToUpperInvariant()
      if ($gotHash -ne $wantHash) { Fail "MSI hash $gotHash does not match expected $wantHash" }
      Write-Host "Verified $msi with SHA-256 $gotHash"

      $entriesBefore = @(Get-AppsEntry)
      if ($entriesBefore.Count -eq 0) {
        $installLog = Join-Path $installLogDir "install.log"
        Write-Host "Installing the verified MSI"
        [void] (Invoke-Msiexec @("/i", "`"$msi`"", "/qn", "/norestart", "/l*v", "`"$installLog`""))
        $entriesAfter = @(Get-AppsEntry)
        if ($entriesAfter.Count -ne 1) { Fail "expected one Heffy entry after install, found $($entriesAfter.Count)" }
        Write-Host "Install finished. Finish onboarding with the Demo model, disconnect the network, then run this script again with no install switches."
      } elseif ($entriesBefore.Count -eq 1) {
        Write-Host "Heffy is already installed, so the MSI was verified only."
      } else {
        Fail "Apps and features has $($entriesBefore.Count) Heffy entries"
      }
      exit 0
    } finally {
      if ($tempDir -and (Test-Path -LiteralPath $tempDir)) {
        Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
      }
    }
  }

  # Offline check and Demo provider: doctor's model check for fake:* needs no provider request.
  $networkUp = [System.Net.NetworkInformation.NetworkInterface]::GetIsNetworkAvailable()
  if ($networkUp) {
    Fail "the network is up. Finish all downloads, disconnect the network adapter, then run again on the prepared offline test stand"
  }
  Write-Host "Network is offline for this run"
  if (-not (Test-Path -LiteralPath $SettingsPath)) {
    Fail "settings not found: $SettingsPath. Open Heffy, finish onboarding with the Demo model, then run again"
  }
  try {
    $settings = Get-Content -Raw -LiteralPath $SettingsPath | ConvertFrom-Json
  } catch {
    Fail "cannot read settings JSON at $SettingsPath`: $($_.Exception.Message)"
  }
  $provider = ""
  if ($settings.PSObject.Properties["provider"]) { $provider = [string] $settings.provider }
  if (-not $provider.StartsWith("fake:")) {
    Fail "offline smoke check requires the Demo model (provider fake:*), but settings.json has '$provider'"
  }
  Write-Host "Demo provider selected: $provider"

  # Check that one Heffy entry exists and print its installed version.
  $entries = @(Get-AppsEntry)
  if ($entries.Count -ne 1) { Fail "expected one Heffy entry in Apps and features, found $($entries.Count)" }
  $entry = $entries[0]
  $version = ""
  if ($entry.PSObject.Properties["DisplayVersion"]) { $version = [string] $entry.DisplayVersion }
  if (-not $version) { Fail "the Heffy entry in Apps and features has no version" }
  if ($ExpectedVersion -and $version -ne $ExpectedVersion) { Fail "installed version is $version, expected $ExpectedVersion" }
  if (-not (Test-Path -LiteralPath $HeffyExe)) { Fail "missing $HeffyExe" }
  if (-not (Test-Path -LiteralPath $HeffyCli)) { Fail "missing $HeffyCli" }
  Write-Host "Heffy installed version: $version"

  # Check that the install bin folder is on the machine PATH.
  $machinePath = @((([Environment]::GetEnvironmentVariable("Path", "Machine") + "") -split ";") |
      Where-Object { $_ } | ForEach-Object { $_.TrimEnd("\") })
  if ($machinePath -notcontains $BinDir) { Fail "machine PATH is missing $BinDir" }
  Write-Host "Machine PATH has $BinDir"

  # Tested run boundary: stop any old process first, then record log hashes and lengths, then start fresh.
  Write-Host "Stopping any running installed Heffy before the tested run"
  Stop-InstalledHeffy $InstallDir
  $logSnapshot = Get-LogSnapshot -LogDir $LogDir
  Write-Host "Run boundary: log lengths and hashes recorded for $($logSnapshot.Count) file(s) before a fresh heffy.exe start"

  Write-Host "Starting fresh $HeffyExe"
  [void] (Start-Process -FilePath $HeffyExe)
  $deadline = (Get-Date).AddSeconds(60)
  $apps = @()
  while ((Get-Date) -lt $deadline) {
    $apps = @(Get-InstalledProcesses $InstallDir | Where-Object { $_.Name -eq "heffy.exe" })
    if ($apps.Count -gt 0) { break }
    Start-Sleep -Milliseconds 500
  }
  if ($apps.Count -eq 0) { Fail "fresh heffy.exe did not start from $InstallDir" }
  Write-Host "Fresh Heffy process is running: PID $($apps[0].ProcessId), $($apps[0].ExecutablePath)"

  # Run heffy-cli doctor until it exits 0 or the wait runs out.
  $doctorExit = 1
  $doctorOutput = ""
  $deadline = (Get-Date).AddSeconds(90)
  while ((Get-Date) -lt $deadline) {
    $doctorOutput = (& $HeffyCli doctor 2>&1 | Out-String)
    $doctorExit = $LASTEXITCODE
    if ($doctorExit -eq 0) { break }
    Start-Sleep -Seconds 2
  }
  if ($doctorExit -ne 0) {
    Write-Host $doctorOutput
    Fail "heffy-cli doctor exited with $doctorExit"
  }
  Write-Host "heffy-cli doctor exited 0"

  # Check only lines appended after the fresh run boundary; require evidence from this run.
  if (-not (Test-Path -LiteralPath $LogDir)) { Fail "log folder not found: $LogDir" }
  $logFiles = @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File)
  if ($logFiles.Count -eq 0) { Fail "no log files in $LogDir" }
  $runLog = $null
  $deadline = (Get-Date).AddSeconds(5)
  while ((Get-Date) -lt $deadline) {
    $runLog = Read-LogRunSlice -LogDir $LogDir -Snapshot $logSnapshot
    if ($runLog.Lines -gt 0) { break }
    Start-Sleep -Milliseconds 200
  }
  if ($runLog.Lines -eq 0) {
    Fail "no log lines were written after the run boundary; the fresh run did not prove its logs were read"
  }
  $errors = @($runLog.Errors)
  if ($errors.Count -gt 0) { Fail "ERROR in this run's logs:`n$($errors -join "`n")" }
  Write-Host "Log run boundary checked: $($runLog.Lines) new line(s), no ERROR lines from the fresh run: $LogDir"

  # Uninstall when asked and confirm the install files and settings are gone.
  if ($Uninstall) {
    Write-Host "Uninstalling Heffy"
    $productCode = [string] $entry.PSChildName
    if (-not $productCode) { Fail "cannot find the Heffy product code for uninstall" }
    $uninstallLog = Join-Path ([IO.Path]::GetTempPath()) ("heffy-smoke-uninstall-" + [Guid]::NewGuid().ToString("N") + ".log")
    $uninstallCode = Invoke-Msiexec @("/x", "`"$productCode`"", "/qn", "/norestart", "/l*v", "`"$uninstallLog`"")
    if ($uninstallCode -ne 0) { Fail "uninstall needs a restart (exit $uninstallCode); files may remain" }
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline) {
      $left = @(Get-InstalledProcesses $InstallDir)
      if ($left.Count -eq 0) { break }
      Start-Sleep -Milliseconds 500
    }
    $left = @(Get-InstalledProcesses $InstallDir)
    if ($left.Count -gt 0) { Fail "a Heffy process still runs after uninstall" }
    if (@(Get-AppsEntry).Count -gt 0) { Fail "Apps and features still lists Heffy after uninstall" }
    if (Test-Path -LiteralPath $InstallDir) { Fail "$InstallDir is still there after uninstall" }
    if (Test-Path -LiteralPath $StartMenuShortcut) { Fail "Start menu shortcut is still there after uninstall" }
    foreach ($shortcut in $DesktopShortcuts) {
      if (Test-Path -LiteralPath $shortcut) { Fail "desktop shortcut $shortcut is still there after uninstall" }
    }
    if (Test-Path -LiteralPath $MarkerKey) { Fail "saved installer choices are still there after uninstall" }
    if (Get-ItemProperty -LiteralPath $RunKey -Name "Heffy" -ErrorAction SilentlyContinue) {
      Fail "the Open Heffy when I sign in value is still there after uninstall"
    }
    $machinePathAfter = @((([Environment]::GetEnvironmentVariable("Path", "Machine") + "") -split ";") |
        Where-Object { $_ } | ForEach-Object { $_.TrimEnd("\") })
    if ($machinePathAfter -contains $BinDir) { Fail "machine PATH still has $BinDir after uninstall" }
    Write-Host "Uninstall check: PASS"
  }

  Write-Host "Windows smoke check: PASS"
  exit 0
}

if ($MyInvocation.InvocationName -ne ".") {
  Invoke-Smoke
}
