<#
.SYNOPSIS
  Build the Heffy MSI for Windows x64: the desktop app, the command-line
  client and the bundled brain.

.DESCRIPTION
  1. cargo build --locked --release of heffy-app (the desktop app,
     heffy.exe, with its icon compiled in by the Windows SDK's rc.exe) and
     heffy-windows (the command-line client, installed as heffy-cli.exe:
     the crates keep their old names until the source rename).
  2. The python.org Windows embeddable Python (pinned version and SHA-256
     below). Its python.exe, DLLs and .pyd files are signed by the Python
     Software Foundation, so Windows Smart App Control (signed or reputable
     code only) lets the brain start (public #810: the unsigned
     python-build-standalone _asyncio.pyd and _overlapped.pyd were blocked).
     The build fails unless each one is validly signed by its exact expected
     signer (the PSF, or Microsoft for the two Visual C++ runtime DLLs).
  3. The brain's dependencies from the hash lock scripts\brain-lock-windows.txt
     (--require-hashes --no-deps, wheels only, PyPI only, no pip config), then
     the brain built offline from this checkout, by a host Python of the same
     minor version (the embeddable one has no pip). The Microsoft C++ runtime
     DLLs that on-device speech (ONNX Runtime) needs are copied next to
     python.exe from this machine's Visual Studio redistributable folder,
     each checked for Microsoft's signature.
  4. WiX Toolset 5 and its UI and Util extensions, each the exact NuGet
     package pinned by SHA-256 below, build out\Heffy-<version>-x64.msi.
     The UI shows the license, an options page (start with Windows, desktop
     and Start menu shortcuts, open after install), progress and the last
     page; the options are kept per user for upgrades.

  Needs the Visual Studio C++ build tools (dumpbin and the redistributable
  folder) and the Windows SDK (rc.exe), as on the windows-latest runner.

  It builds a file. It does not upload or publish anything. Given a
  code-signing certificate (-SignCertThumbprint, or -SignAzureDlib with
  -SignAzureMetadata), it signs heffy.exe, heffy-cli.exe and the MSI;
  without one it builds them unsigned, as before, and says so. It prints
  the shipped executables, DLLs and .pyd files that are not signed (some
  dependency wheels, and the app and the client of an unsigned build);
  Smart App Control judges those by reputation.

.EXAMPLE
  pwsh clients/windows/packaging/build-msi.ps1 -HostPython python
.EXAMPLE
  pwsh clients/windows/packaging/build-msi.ps1 -HostPython python -Version 0.3.0 -SignCertThumbprint <40 hex>
#>
param(
  # python.org stopped Windows binaries for 3.13 after 3.13.17 (security-only
  # releases are source only). Bump both values together: the SHA-256 is the
  # one python.org lists for python-<version>-embed-amd64.zip.
  [ValidatePattern('^3\.\d+\.\d+$')] [string] $PythonVersion = "3.13.17",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PythonSha256 = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38",
  # A full Python of the same major.minor that runs pip (CI: actions/setup-python).
  [string] $HostPython = "python",
  # The MSI's ProductVersion: by default the tree's version, and when given
  # (the release tag) it must be that version (Get-ReleaseVersion below).
  [string] $Version = "",
  [string] $WixVersion = "5.0.2",
  # Where the stage, tools and MSI go (default: out\ next to this script). A
  # checkout in a deep folder can push the deepest brain files (onnxruntime's
  # byte-code) past Windows' 260-character path limit; pass a short folder then.
  [string] $OutDir = "",
  # Authenticode, optional (docs/releasing-updates.md). Either a certificate in
  # the Windows certificate store (a hardware token's shows up there too)...
  [ValidatePattern('^([0-9a-fA-F]{40})?$')] [string] $SignCertThumbprint = "",
  [switch] $SignMachineStore,
  # ...or Azure Artifact Signing: signtool's dlib and its metadata file.
  [string] $SignAzureDlib = "",
  [string] $SignAzureMetadata = "",
  # signtool.exe to use (default: the newest in the Windows 10/11 SDK) and the
  # RFC 3161 timestamp server (default: the signing service's own).
  [string] $SignTool = "",
  [string] $SignTimestampUrl = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..\..\..")).Path
$Out = if ($OutDir) { [IO.Path]::GetFullPath($OutDir) } else { Join-Path $Here "out" }
$Stage = Join-Path $Out "stage"

# U3 N4: out\ holds what goes into the MSI (wix.exe, its extensions, the
# staged exes and the brain): only this user, Administrators and SYSTEM may
# change it. A new out\ gets exactly that ACL (nothing inherited); an
# existing one that anybody else can write is refused, since a folder made
# under C:\ lets every signed-in account change what is built there.
function Protect-OutDir([string] $Path) {
  $Me = [Security.Principal.WindowsIdentity]::GetCurrent().User
  $Admins = [Security.Principal.SecurityIdentifier]::new("S-1-5-32-544")
  $System = [Security.Principal.SecurityIdentifier]::new("S-1-5-18")
  if (-not (Test-Path -LiteralPath $Path)) {
    New-Item -ItemType Directory -Path $Path | Out-Null
    $Acl = [Security.AccessControl.DirectorySecurity]::new()
    $Acl.SetAccessRuleProtection($true, $false)
    foreach ($Sid in @($Me, $Admins, $System)) {
      $Acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($Sid, "FullControl", "ContainerInherit, ObjectInherit", "None", "Allow"))
    }
    Set-Acl -LiteralPath $Path -AclObject $Acl
  }
  # Write or append data, write attributes, delete, change permissions or
  # owner, delete children, and the generic write and all rights.
  $Mask = 0x2 -bor 0x4 -bor 0x10 -bor 0x100 -bor 0x40 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000
  $Trusted = @($Me.Value, $Admins.Value, $System.Value, "S-1-3-0",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464")
  foreach ($Rule in (Get-Acl -LiteralPath $Path).Access) {
    if ($Rule.AccessControlType -ne "Allow") { continue }
    $Sid = $Rule.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value
    if ($Trusted -notcontains $Sid -and ([int64] $Rule.FileSystemRights -band $Mask)) {
      throw "$Path can be changed by $($Rule.IdentityReference): pass an -OutDir only you and administrators can write"
    }
  }
}
# >>> signing (tests/test_windows_msi_signing.py runs this block on its own)
# Authenticode, optional. With a certificate in the Windows certificate store
# or with Azure Artifact Signing, heffy.exe, heffy-cli.exe and the MSI are
# signed with SHA-256 file digests and an RFC 3161 timestamp, then checked
# with signtool verify /pa and Windows' own signature check. With neither,
# the build is the unsigned one it always was. No secret goes on signtool's
# command line or into this log: a token asks for its PIN itself, Azure takes
# its sign-in from the environment (DefaultAzureCredential), and a .pfx file
# with a password is not accepted at all.
$CodeSigningEku = "1.3.6.1.5.5.7.3.3"
$AzureMetadataFields = @("Endpoint", "CodeSigningAccountName", "CertificateProfileName", "CorrelationId", "ExcludeCredentials")

function Find-SignCert([string] $Thumbprint, [bool] $Machine) {
  $Store = if ($Machine) { "LocalMachine" } else { "CurrentUser" }
  Get-Item -LiteralPath "Cert:\$Store\My\$Thumbprint" -ErrorAction SilentlyContinue
}

# Why a certificate cannot sign Heffy, or $null when it can.
function Test-SignCert($Cert, [string] $Thumbprint) {
  if (-not $Cert) { return "there is no certificate $Thumbprint in the store" }
  if (-not $Cert.HasPrivateKey) { return "certificate $Thumbprint has no private key on this PC (is the token plugged in?)" }
  $Ekus = @($Cert.EnhancedKeyUsageList | ForEach-Object { $_.ObjectId })
  if ($Ekus -notcontains $CodeSigningEku) { return "certificate $Thumbprint is not a code-signing certificate" }
  $Now = Get-Date
  if ($Cert.NotBefore -gt $Now -or $Cert.NotAfter -lt $Now) {
    return "certificate $Thumbprint is valid from $($Cert.NotBefore) to $($Cert.NotAfter), not today"
  }
  $null
}

function Find-SignTool([string] $Path) {
  if ($Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "there is no signtool at $Path" }
    return (Resolve-Path -LiteralPath $Path).Path
  }
  $Kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
  $Found = @(Get-ChildItem -LiteralPath $Kits -Directory -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -as [version] } | Sort-Object { [version] $_.Name } -Descending |
    ForEach-Object { Join-Path $_.FullName "x64\signtool.exe" } | Where-Object { Test-Path -LiteralPath $_ })
  if (-not $Found) { throw "signtool.exe was not found: install the Windows SDK or pass -SignTool" }
  $Found[0]
}

# What to sign with, checked before the build starts; $null when nothing is set.
function Get-SignPlan([string] $Thumbprint, [bool] $Machine, [string] $Dlib, [string] $Metadata, [string] $Tool, [string] $TimestampUrl) {
  $Azure = [bool] ($Dlib -or $Metadata)
  if (-not $Thumbprint -and -not $Azure) { return $null }
  if ($Thumbprint -and $Azure) { throw "sign with -SignCertThumbprint or with Azure Artifact Signing, not both" }
  if ($TimestampUrl -and -not [regex]::IsMatch($TimestampUrl, '^https?://[A-Za-z0-9.-]+(:\d+)?(/[^\s"]*)?$')) {
    throw "-SignTimestampUrl must be a plain http or https address"
  }
  if ($Thumbprint) {
    $Thumbprint = $Thumbprint.ToUpperInvariant()
    $Why = Test-SignCert (Find-SignCert $Thumbprint $Machine) $Thumbprint
    if ($Why) { throw "cannot sign: $Why" }
    $With = @("/sha1", $Thumbprint, "/s", "My")
    if ($Machine) { $With += "/sm" }
    $Url = if ($TimestampUrl) { $TimestampUrl } else { "http://timestamp.digicert.com" }
    $What = "certificate $Thumbprint from the " + $(if ($Machine) { "machine" } else { "user" }) + " store"
  } else {
    if (-not ($Dlib -and $Metadata)) { throw "Azure Artifact Signing needs both -SignAzureDlib and -SignAzureMetadata" }
    if ((Split-Path -Leaf $Dlib) -ne "Azure.CodeSigning.Dlib.dll" -or -not (Test-Path -LiteralPath $Dlib -PathType Leaf)) {
      throw "-SignAzureDlib must be the x64 Azure.CodeSigning.Dlib.dll"
    }
    if (-not (Test-Path -LiteralPath $Metadata -PathType Leaf)) { throw "there is no metadata file at $Metadata" }
    try { $Meta = [IO.File]::ReadAllText($Metadata) | ConvertFrom-Json } catch { throw "the Azure metadata file is not JSON" }
    $Fields = @($Meta.PSObject.Properties | ForEach-Object { $_.Name })
    $Extra = @($Fields | Where-Object { $AzureMetadataFields -notcontains $_ })
    if ($Extra) {
      throw "the Azure metadata file may hold only $($AzureMetadataFields -join ', '), not $($Extra -join ', '): keep the sign-in in the environment"
    }
    foreach ($Field in @("Endpoint", "CodeSigningAccountName", "CertificateProfileName")) {
      if ($Fields -notcontains $Field -or -not [string] $Meta.$Field) { throw "the Azure metadata file needs $Field" }
    }
    if (-not [regex]::IsMatch([string] $Meta.Endpoint, '^https://[a-z0-9-]+\.codesigning\.azure\.net/?$')) {
      throw "the Azure endpoint must be https://<region>.codesigning.azure.net"
    }
    $With = @("/dlib", (Resolve-Path -LiteralPath $Dlib).Path, "/dmdf", (Resolve-Path -LiteralPath $Metadata).Path)
    $Url = if ($TimestampUrl) { $TimestampUrl } else { "http://timestamp.acs.microsoft.com" }
    $What = "Azure Artifact Signing, account $($Meta.CodeSigningAccountName), profile $($Meta.CertificateProfileName)"
    $Thumbprint = ""
  }
  @{ Tool = (Find-SignTool $Tool); With = $With; Timestamp = $Url; What = $What; Thumbprint = $Thumbprint }
}

# Sign each file, then accept it only if signtool's /pa check and Windows'
# own check both find a valid, timestamped signature by the planned signer.
function Invoke-Sign($Plan, [string[]] $Files) {
  foreach ($File in $Files) {
    $Name = Split-Path -Leaf $File
    & $Plan.Tool sign /fd SHA256 /tr $Plan.Timestamp /td SHA256 /d "Heffy" /du "https://github.com/arcticloud/heffy" @($Plan.With) $File
    if ($LASTEXITCODE -ne 0) { throw "signtool could not sign $Name" }
    & $Plan.Tool verify /pa $File
    if ($LASTEXITCODE -ne 0) { throw "signtool verify /pa does not accept $Name" }
    $Sig = Get-AuthenticodeSignature -LiteralPath $File
    if ($Sig.Status -ne "Valid") { throw "$Name is not validly signed after signing ($($Sig.Status))" }
    if (-not $Sig.TimeStamperCertificate) { throw "$Name was signed without a timestamp" }
    if ($Plan.Thumbprint -and $Sig.SignerCertificate.Thumbprint -ne $Plan.Thumbprint) {
      throw "$Name is signed by $($Sig.SignerCertificate.Thumbprint), not by $($Plan.Thumbprint)"
    }
    Write-Host "  signed $Name"
  }
}
# <<< signing

# >>> version (tests/test_release_version.py runs this block on its own)
# One version for a release, as scripts/ci/release_version.py checks it:
# heffy.exe's own (clients/Cargo.toml, what it compares updates against), the
# brain's (pyproject.toml, src/heffy/__init__.py) and the MSI's must agree,
# or an installed Heffy would offer itself the same release again every day.
function Read-TreeVersion([string] $Path, [string] $Pattern) {
  $m = [regex]::Match([IO.File]::ReadAllText($Path), $Pattern, [Text.RegularExpressions.RegexOptions]::Multiline)
  if (-not $m.Success) { throw "no version in $Path" }
  $m.Groups[1].Value
}

function Get-ReleaseVersion([string] $Root, [string] $Given) {
  $found = [ordered]@{
    'clients/Cargo.toml'       = Read-TreeVersion (Join-Path $Root 'clients/Cargo.toml') '\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"'
    'pyproject.toml'           = Read-TreeVersion (Join-Path $Root 'pyproject.toml') '\[project\][^\[]*?^version\s*=\s*"([^"]+)"'
    'src/heffy/__init__.py' = Read-TreeVersion (Join-Path $Root 'src/heffy/__init__.py') '^__version__\s*=\s*"([^"]+)"'
  }
  $tree = @($found.Values | Sort-Object -Unique)
  if ($tree.Count -ne 1) {
    throw ("the versions differ: " + (($found.Keys | ForEach-Object { "$_ $($found[$_])" }) -join ', '))
  }
  $tree = $tree[0]
  if (-not [regex]::IsMatch($tree, '^(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})\.(0|[1-9]\d{0,5})$')) { throw "version $tree is not MAJOR.MINOR.PATCH" }
  if ($Given -and $Given -ne $tree) {
    throw "-Version $Given is not the version in the tree ($tree): raise clients/Cargo.toml, pyproject.toml and src/heffy/__init__.py together"
  }
  $tree
}
# <<< version

$Version = Get-ReleaseVersion $Root $Version
Write-Host "Heffy $Version"

$SignPlan = Get-SignPlan $SignCertThumbprint $SignMachineStore.IsPresent $SignAzureDlib $SignAzureMetadata $SignTool $SignTimestampUrl
if ($SignPlan) { Write-Host "signing with $($SignPlan.What), timestamps from $($SignPlan.Timestamp)" }
else { Write-Host "signing: none (no -SignCertThumbprint or -SignAzureDlib); heffy.exe, heffy-cli.exe and the MSI will be unsigned" }

Protect-OutDir $Out

if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "bin"), (Join-Path $Stage "brain") | Out-Null

Write-Host "1/4 desktop app and command-line client (release)"
# No build-machine paths in the binaries: panic locations name the checkout
# and the cargo registry (which holds the user name); map both to neutral names.
# The C runtime is linked in (+crt-static, as .cargo/config.toml at the top,
# which RUSTFLAGS replaces): the exes load their DLLs from System32 only and
# a clean Windows has no VCRUNTIME140.dll there (N6).
# HEFFY_REQUIRE_ICON: heffy-app's build.rs fails instead of building an
# exe without its icon when the Windows SDK's rc.exe is missing.
# Control Flow Guard and CET shadow-stack compatibility (S4f): the linker marks
# both exes GUARD_CF and CETCOMPAT. The prebuilt Rust standard library has no
# CFG checks of its own; our code and the dependencies built here do.
# Cargo's JSON messages name the built exes (wherever CARGO_TARGET_DIR puts
# them) and heffy-app's build-script output folder, which holds the .ico.
$CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$PreviousRustFlags = $env:RUSTFLAGS
$PreviousEncodedRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
$PreviousRequireIcon = $env:HEFFY_REQUIRE_ICON
try {
  # CARGO_ENCODED_RUSTFLAGS would win over RUSTFLAGS and silently drop CFG,
  # CET and the path remapping (U3 N5); the built exes are checked below.
  Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
  $env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$Root=heffy --remap-path-prefix=$CargoHome=cargo -C control-flow-guard -C link-arg=/CETCOMPAT"
  $env:HEFFY_REQUIRE_ICON = "1"
  $CargoMessages = @(cargo build --locked --release --message-format=json-render-diagnostics `
    --manifest-path (Join-Path $Root "clients\Cargo.toml") -p heffy-windows --bin heffy-windows -p heffy-app --bin heffy)
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
  $env:RUSTFLAGS = $PreviousRustFlags
  $env:CARGO_ENCODED_RUSTFLAGS = $PreviousEncodedRustFlags
  $env:HEFFY_REQUIRE_ICON = $PreviousRequireIcon
}
$Built = @{}
$AppPackage = $null
foreach ($Line in $CargoMessages) {
  if (-not $Line.StartsWith("{")) { continue }
  $Msg = $Line | ConvertFrom-Json
  if ($Msg.reason -eq "compiler-artifact" -and $Msg.target.kind -contains "bin" -and $Msg.executable) {
    $Built[$Msg.target.name] = $Msg.executable
    if ($Msg.target.name -eq "heffy") { $AppPackage = $Msg.package_id }
  }
}
# Installed under Heffy's names: the client's cargo target keeps its crate
# name, the file a person finds in bin\ and on PATH is heffy-cli.exe.
$Installed = [ordered]@{ "heffy-windows" = "heffy-cli.exe"; "heffy" = "heffy.exe" }
foreach ($Name in $Installed.Keys) {
  if (-not $Built.ContainsKey($Name)) { throw "cargo did not report $Name.exe" }
  Copy-Item -LiteralPath $Built[$Name] -Destination (Join-Path $Stage "bin\$($Installed[$Name])")
}
# Signed in the stage, before the MSI packs them.
if ($SignPlan) { Invoke-Sign $SignPlan @($Installed.Values | ForEach-Object { Join-Path $Stage "bin\$_" }) }
$AppOut = @($CargoMessages | Where-Object { $_.StartsWith("{") } | ForEach-Object { $_ | ConvertFrom-Json } |
  Where-Object { $_.reason -eq "build-script-executed" -and $_.package_id -eq $AppPackage } | ForEach-Object { $_.out_dir })
if ($AppOut.Count -ne 1) { throw "cargo did not report heffy-app's build-script folder" }
# The installer's icon (Apps and features), the same file build.rs put in the exe.
$IconFile = Join-Path $Out "heffy.ico"
Copy-Item -LiteralPath (Join-Path $AppOut[0] "heffy.ico") -Destination $IconFile -Force
if (-not (Test-Path -LiteralPath (Join-Path $AppOut[0] "heffy-app.res"))) { throw "heffy.exe was built without its icon resource" }

Write-Host "2/4 python.org embeddable Python $PythonVersion, checked and signed"
$PythonUrl = "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip"
$Archive = Join-Path $Out "python-embed.zip"
Invoke-WebRequest -Uri $PythonUrl -OutFile $Archive -UseBasicParsing
$Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Archive).Hash
if ($Actual -ne $PythonSha256.ToUpperInvariant()) { throw "Python archive SHA-256 is $Actual, expected $PythonSha256" }
$PyDir = Join-Path $Stage "brain\python"
# One spelling for a folder, whatever its slashes or a trailing separator, so
# "is this file in the top folder" does not depend on how the path was built.
function Get-FullDir([string] $Path) {
  [IO.Path]::GetFullPath($Path).Replace('/', '\').TrimEnd('\')
}
$PyDirFull = Get-FullDir $PyDir
Expand-Archive -LiteralPath $Archive -DestinationPath $PyDir
$Python = Join-Path $PyDir "python.exe"
if (-not (Test-Path -LiteralPath $Python)) { throw "the archive has no python.exe (use the embed-amd64 zip)" }
# Every executable file python.org ships must carry a valid signature from an
# exact, expected signer: that is what Smart App Control lets run. The two
# Visual C++ runtime DLLs are Microsoft's; everything else is the Python
# Software Foundation's, under one of the certificates python.org used for
# this release. Signers are matched by certificate thumbprint (SHA-1, as
# Windows reports it) and by exact common name, never by substring. The
# SHA-256 pin on the archive above is what fixes the files themselves.
# A version bump can change the signers: the error names every file that did
# not match, with its signer and thumbprint.
$PsfName = "Python Software Foundation"
$PsfThumbprints = @(
  "BC3C0F36FC89EE2CAB2F6A91C724C8C0DB625032",  # python.exe, the core DLLs and the .pyd files
  "D168B1A7474EF0190D23B7CABEB4482986ED73F6",  # libcrypto-3.dll, libssl-3.dll
  "36168EE17C1A240517388540C903BB6717DD2563"   # libffi-8.dll
)
# Microsoft's signer for the runtime DLLs, as exact (thumbprint, name) pairs.
# The file's own signature is "Microsoft Windows Software Compatibility
# Publisher". Windows ships the same runtime DLLs, and on a Windows runner
# Get-AuthenticodeSignature reported the system catalog's "Microsoft Windows"
# signature for vcruntime140_1.dll instead. Any of these is accepted. Newer
# Windows 11 builds (26300) sign their catalog under "Microsoft Windows
# Production PCA 2026", with another "Microsoft Windows" certificate.
$MsSigners = @{
  "2650247AC56048BC7928663C02733D25898A1D6E" = "Microsoft Windows Software Compatibility Publisher"  # embedded
  "AD714D3C4B2B794A95441375C954130E9109EF4C" = "Microsoft Windows"  # Windows system catalog
  "667BBA1E1F478221AA65DE4F75187A751B03A453" = "Microsoft Windows"  # Windows system catalog, PCA 2026
}
$MsFiles = @("vcruntime140.dll", "vcruntime140_1.dll")
$PeFilter = { $_.Extension -in @(".exe", ".dll", ".pyd") }
$SimpleName = [System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName
$PyBinaries = @(Get-ChildItem -LiteralPath $PyDir -Recurse -File | Where-Object $PeFilter)
if ($PyBinaries.Count -lt 10) { throw "too few binaries in the embeddable Python ($($PyBinaries.Count))" }
$Unexpected = @()
foreach ($f in $PyBinaries) {
  $sig = Get-AuthenticodeSignature -LiteralPath $f.FullName
  $cert = $sig.SignerCertificate
  $cn = if ($cert) { $cert.GetNameInfo($SimpleName, $false) } else { "" }
  $thumb = if ($cert) { $cert.Thumbprint.ToUpperInvariant() } else { "" }
  if ($MsFiles -ccontains $f.Name -and (Get-FullDir $f.DirectoryName) -eq $PyDirFull) {
    $ok = $sig.Status -eq "Valid" -and $MsSigners.ContainsKey($thumb) -and $cn -ceq $MsSigners[$thumb]
  } else {
    $ok = $sig.Status -eq "Valid" -and $cn -ceq $PsfName -and $PsfThumbprints -ccontains $thumb
  }
  if (-not $ok) {
    $Unexpected += "$($f.Name): status $($sig.Status), signer '$cn', thumbprint $thumb"
  }
}
if ($Unexpected.Count -gt 0) {
  # Every file at once, so one run shows all of them.
  foreach ($line in $Unexpected) { Write-Host "unexpected signature: $line" }
  throw "$($Unexpected.Count) file(s) in the embeddable Python have an unexpected signature: $($Unexpected -join '; ')"
}
# The ._pth file is the whole sys.path of an embeddable Python (environment
# variables and the registry are ignored). Add site-packages for the brain and
# its dependencies, and import site so their .pth files are read.
$Pth = @(Get-ChildItem -LiteralPath $PyDir -Filter "python*._pth")
if ($Pth.Count -ne 1) { throw "expected one python*._pth file, found $($Pth.Count)" }
$StdlibZip = $Pth[0].BaseName + ".zip"
Set-Content -LiteralPath $Pth[0].FullName -Encoding ascii -Value @($StdlibZip, ".", "Lib\site-packages", "import site")
$SitePackages = Join-Path $PyDir "Lib\site-packages"
New-Item -ItemType Directory -Force -Path $SitePackages | Out-Null

Write-Host "3/4 brain and its hash-locked dependencies (wheels only)"
$Want = ($PythonVersion -split '\.')[0..1] -join '.'
$HostMinor = (& $HostPython -c "import sys; print('%d.%d' % sys.version_info[:2])").Trim()
if ($LASTEXITCODE -ne 0) { throw "cannot run the host Python '$HostPython'" }
if ($HostMinor -ne $Want) { throw "the host Python is $HostMinor; it must be $Want, like the embeddable Python" }
# As the macOS DMG build does (scripts/dmg_brain.py): every dependency is an
# exact pin in pyproject.toml, installed from scripts/brain-lock-windows.txt
# with --require-hashes --no-deps from PyPI only, with no pip config file and
# no PIP_* variable from this machine. The lock must match the pins, and pip's
# report must hold exact pins only. The brain itself is then built offline
# with the setuptools the lock installed into a throwaway build venv
# (--no-build-isolation --no-index), so nothing unhashed is downloaded.
$Lock = Join-Path $Root "scripts\brain-lock-windows.txt"
$LockTool = Join-Path $Root "scripts\dmg_brain.py"
Get-ChildItem env: | Where-Object { $_.Name -like "PIP_*" } | ForEach-Object { Remove-Item -LiteralPath "env:$($_.Name)" }
$env:PIP_CONFIG_FILE = "nul"  # os.devnull on Windows: pip reads no config file
$env:PIP_NO_INPUT = "1"
& $HostPython -I $LockTool check-lock --target windows
if ($LASTEXITCODE -ne 0) { throw "scripts\brain-lock-windows.txt does not match pyproject.toml" }
$BuildVenv = Join-Path $Out "build-venv"
if (Test-Path -LiteralPath $BuildVenv) { Remove-Item -LiteralPath $BuildVenv -Recurse -Force }
& $HostPython -I -m venv $BuildVenv
if ($LASTEXITCODE -ne 0) { throw "cannot create the build venv" }
$Pip = Join-Path $BuildVenv "Scripts\python.exe"
$Common = @("-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-cache-dir", "--no-compile",
  "--no-warn-script-location", "--no-deps")
$Locked = @("--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r", $Lock)
& $Pip @Common @Locked
if ($LASTEXITCODE -ne 0) { throw "pip could not install the locked wheels into the build venv" }
# The venv holds the same locked set: every dependency's own requirements are met.
& $Pip -I -m pip check
if ($LASTEXITCODE -ne 0) { throw "the locked wheels do not satisfy each other's requirements" }
$Report = Join-Path $Out "pip-report.json"
& $Pip @Common @Locked --target $SitePackages --report $Report
if ($LASTEXITCODE -ne 0) { throw "pip could not install the locked wheels" }
& $HostPython -I $LockTool check-report --target windows --report $Report
if ($LASTEXITCODE -ne 0) { throw "pip installed something that is not an exact pin" }
& $Pip @Common --target $SitePackages --no-build-isolation --no-index $Root
if ($LASTEXITCODE -ne 0) { throw "pip install of the brain failed" }
Remove-Item -LiteralPath $BuildVenv -Recurse -Force
# Strip this machine's paths, as the macOS DMG build does:
# - direct_url.json records the checkout this was installed from (file:///...);
# - console-script launchers (site-packages\bin) embed the build-time python.exe path
#   (the brain runs as `python.exe -m heffy.cli`, pip as `python -m pip`);
# - byte-code is compiled once here with the stage folder stripped (-s) and a
#   neutral prefix (-p), and unchecked-hash so it stays valid wherever it lands.
#   -B and -f, as the macOS DMG build does: -I ignores PYTHONDONTWRITEBYTECODE,
#   so the modules compileall and its workers import would be cached with full
#   paths first and then skipped as up to date.
Get-ChildItem -LiteralPath $SitePackages -Recurse -Filter "direct_url.json" | Remove-Item -Force
# Leave out what the brain never runs, as PRUNE_SITE in scripts\dmg_brain.py
# does for the DMG. setuptools only builds the brain above: its unsigned cli
# and gui launchers would ship, and distutils-precedence.pth would run at every
# brain start, even under -I. Of pywin32 the brain uses only what mcp imports
# (mcp\os\win32\utilities.py: pywintypes, win32api, win32con, win32job), so
# Pythonwin, COM, ISAPI, the service host, demos, tests, headers and the other
# extension modules go. The import check below proves what stays still loads.
$Pruned = @()
foreach ($Pattern in @("setuptools", "setuptools-*.dist-info", "_distutils_hack", "distutils-precedence.pth",
    "adodbapi", "isapi", "pythonwin", "win32com", "win32comext", "pythoncom.py",
    "win32\Demos", "win32\test", "win32\scripts", "win32\include", "win32\libs")) {
  foreach ($Item in @(Get-Item -Path (Join-Path $SitePackages $Pattern) -ErrorAction SilentlyContinue)) {
    Remove-Item -LiteralPath $Item.FullName -Recurse -Force
    $Pruned += $Item.Name
  }
}
$Win32Keep = @("win32api.pyd", "win32job.pyd", "_win32sysloader.pyd")
$Win32Dir = Join-Path $SitePackages "win32"
if (-not (Test-Path -LiteralPath (Join-Path $Win32Dir "win32api.pyd"))) { throw "pywin32's win32\win32api.pyd is missing: its layout changed" }
foreach ($Item in @(Get-ChildItem -LiteralPath $Win32Dir -File | Where-Object $PeFilter | Where-Object { $Win32Keep -notcontains $_.Name }) +
    @(Get-ChildItem -LiteralPath (Join-Path $SitePackages "pywin32_system32") -File -Filter "pythoncom*.dll")) {
  Remove-Item -LiteralPath $Item.FullName -Force
  $Pruned += $Item.Name
}
if (-not ($Pruned -contains "setuptools" -and $Pruned -contains "pythonwin")) {
  throw "setuptools or pywin32's pythonwin was not found to leave out: check the prune list ($($Pruned -join ', '))"
}
Write-Host "left out ($($Pruned.Count)): $($Pruned -join ', ')"

# On-device speech (the local-stt extra): ONNX Runtime links the Microsoft
# C++ runtime (msvcp140.dll, msvcp140_1.dll), which the embeddable Python does
# not ship (it has vcruntime140.dll and vcruntime140_1.dll only), and many
# PCs do not have it. The runtime DLLs every shipped .pyd and .dll imports and
# finds neither next to itself nor next to python.exe are copied next to
# python.exe from this machine's Visual Studio redistributable folder (the
# folder Windows searches first for them). Each must be validly signed by
# Microsoft, under a Microsoft root, as Smart App Control needs. dumpbin
# lists the imports.
$VsWhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path -LiteralPath $VsWhere)) { throw "vswhere.exe not found: install the Visual Studio C++ build tools" }
$Vs = (& $VsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1)
if (-not $Vs) { throw "no Visual Studio with the C++ x64 tools (Microsoft.VisualStudio.Component.VC.Tools.x86.x64)" }
$VcTools = (Get-Content -LiteralPath (Join-Path $Vs "VC\Auxiliary\Build\Microsoft.VCToolsVersion.default.txt") -TotalCount 1).Trim()
$VcRedistVersion = (Get-Content -LiteralPath (Join-Path $Vs "VC\Auxiliary\Build\Microsoft.VCRedistVersion.default.txt") -TotalCount 1).Trim()
$Dumpbin = Join-Path $Vs "VC\Tools\MSVC\$VcTools\bin\Hostx64\x64\dumpbin.exe"
$CrtDir = @(Get-ChildItem -LiteralPath (Join-Path $Vs "VC\Redist\MSVC\$VcRedistVersion\x64") -Directory -Filter "Microsoft.VC*.CRT")
if (-not (Test-Path -LiteralPath $Dumpbin)) { throw "dumpbin.exe not found at $Dumpbin" }
# U3 N5: the flags asked for CFG and CET; the staged exes must really have them.
foreach ($Exe in @("heffy.exe", "heffy-cli.exe")) {
  # Each header line trimmed and compared whole (no regex: the signer checks
  # below must stay the only matching, and they match exactly too).
  $Headers = @(& $Dumpbin /nologo /headers (Join-Path $Stage "bin\$Exe") | ForEach-Object { "$_".Trim() })
  if ($LASTEXITCODE -ne 0) { throw "dumpbin failed on $Exe" }
  if ($Headers -cnotcontains "Control Flow Guard") { throw "$Exe was built without Control Flow Guard" }
  if ($Headers -cnotcontains "CET compatible") { throw "$Exe was built without CET compatibility" }
}
if ($CrtDir.Count -ne 1) { throw "expected one Microsoft.VC*.CRT folder in the redistributable $VcRedistVersion, found $($CrtDir.Count)" }
$CrtDir = $CrtDir[0].FullName
$CrtPattern = '^(msvcp140(_\w+)?|vcruntime140(_\w+)?|concrt140|vccorlib140)\.dll$'
$CrtWanted = [Collections.Generic.SortedSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($Pe in @(Get-ChildItem -LiteralPath $SitePackages -Recurse -File | Where-Object { $_.Extension -in @(".dll", ".pyd") })) {
  $Imports = @(& $Dumpbin /nologo /dependents $Pe.FullName | ForEach-Object { $_.Trim() } | Where-Object { [regex]::IsMatch($_, $CrtPattern, "IgnoreCase") })
  if ($LASTEXITCODE -ne 0) { throw "dumpbin failed on $($Pe.FullName)" }
  foreach ($Dll in $Imports) {
    if (-not (Test-Path -LiteralPath (Join-Path $Pe.DirectoryName $Dll)) -and -not (Test-Path -LiteralPath (Join-Path $PyDir $Dll))) {
      [void] $CrtWanted.Add($Dll.ToLowerInvariant())
    }
  }
}
foreach ($Must in @("msvcp140.dll", "msvcp140_1.dll")) {
  if (-not $CrtWanted.Contains($Must)) { throw "no shipped module imports $Must any more: check the C++ runtime step (found: $($CrtWanted -join ', '))" }
}
# The signers Windows reports for these files: the file's own signature
# ("Microsoft Windows Software Compatibility Publisher" or "Microsoft
# Corporation"), or the Windows system catalog's ("Microsoft Windows") for a
# file Windows ships too. Certificates rotate with Visual Studio updates, so
# the chain is pinned instead: it must end at Microsoft Root Certificate
# Authority 2010 or 2011.
$CrtSigners = @("Microsoft Windows Software Compatibility Publisher", "Microsoft Windows", "Microsoft Corporation")
$MsRoots = @("3B1EFD3A66EA28B16697394703A72CA340A05BD5", "8F43288AD272F3103B6FB1428485EA3014C0BCFE")
function Test-MicrosoftSigned([string] $Path) {
  $sig = Get-AuthenticodeSignature -LiteralPath $Path
  if ($sig.Status -ne "Valid" -or -not $sig.SignerCertificate) { return "status $($sig.Status)" }
  $cn = $sig.SignerCertificate.GetNameInfo($SimpleName, $false)
  if ($CrtSigners -cnotcontains $cn) { return "signer '$cn'" }
  $chain = [Security.Cryptography.X509Certificates.X509Chain]::new()
  $chain.ChainPolicy.RevocationMode = "NoCheck"
  [void] $chain.Build($sig.SignerCertificate)
  $root = $chain.ChainElements[$chain.ChainElements.Count - 1].Certificate.Thumbprint.ToUpperInvariant()
  if ($MsRoots -cnotcontains $root) { return "root $root" }
  return $null
}
foreach ($Dll in $CrtWanted) {
  $Src = Join-Path $CrtDir $Dll
  if (-not (Test-Path -LiteralPath $Src)) { throw "$Dll is imported by a shipped module but is not in $CrtDir" }
  $Why = Test-MicrosoftSigned $Src
  if ($Why) { throw "$Src is not signed by Microsoft as expected: $Why" }
  Copy-Item -LiteralPath $Src -Destination $PyDir
}
# The runtime DLLs next to python.exe must be one version set, at least as new
# as the ones python.org shipped: a newer msvcp140.dll next to an older
# vcruntime140.dll is not a combination Microsoft supports.
$CrtVersion = [version] (Get-Item -LiteralPath (Join-Path $CrtDir "msvcp140.dll")).VersionInfo.FileVersion
foreach ($Own in @("vcruntime140.dll", "vcruntime140_1.dll")) {
  $Shipped = [version] (Get-Item -LiteralPath (Join-Path $PyDir $Own)).VersionInfo.FileVersion
  if ($Shipped -lt $CrtVersion) {
    $Why = Test-MicrosoftSigned (Join-Path $CrtDir $Own)
    if ($Why) { throw "$Own in $CrtDir is not signed by Microsoft as expected: $Why" }
    Copy-Item -LiteralPath (Join-Path $CrtDir $Own) -Destination $PyDir -Force
    Write-Host "  $Own $Shipped -> $CrtVersion"
  }
}
Write-Host "C++ runtime $CrtVersion next to python.exe: $($CrtWanted -join ', ')"
# pip --target puts console-script launchers in site-packages\bin.
foreach ($Scripts in @((Join-Path $SitePackages "bin"), (Join-Path $PyDir "Scripts"))) {
  if (Test-Path -LiteralPath $Scripts) { Remove-Item -LiteralPath $Scripts -Recurse -Force }
}
Get-ChildItem -LiteralPath $PyDir -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force
& $Python -I -B -m compileall -f -q -j 0 --invalidation-mode unchecked-hash -s $PyDir -p "brain\python" (Join-Path $PyDir "Lib")
if ($LASTEXITCODE -ne 0) { throw "compileall failed" }
& $Python -I -B -c "import heffy, sys; print('brain', heffy.__name__, sys.version)"
if ($LASTEXITCODE -ne 0) { throw "the bundled brain does not import" }
# The program that runs the model on this PC (llama.cpp's llama-server and
# the 22 libraries it loads, each pinned by SHA-256 in
# src\heffy\local_vision.py): downloaded here, once, and installed into
# Program Files next to the brain's Python. Installed Heffy never downloads a
# program itself, so no other program of the user can add a library to a
# folder the model's runner starts from.
$RunnerOut = Join-Path $Stage "brain\runner"
& $Python -I -B (Join-Path $Here "stage-runner.py") --out $RunnerOut --cache (Join-Path $Out "runner-cache")
if ($LASTEXITCODE -ne 0) { throw "the runner for the model on this PC could not be staged" }
if (-not (Test-Path -LiteralPath (Join-Path $RunnerOut "llama-server.exe"))) { throw "brain\runner has no llama-server.exe" }
# What mcp needs of the pruned pywin32 (Job Objects for stdio child processes).
& $Python -I -B -c "import pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('pywin32 ok')"
if ($LASTEXITCODE -ne 0) { throw "pywin32 as pruned does not import" }
# On-device speech: the engine imports and makes a session, and the C++
# runtime it loaded is the one next to python.exe, not a copy this build
# machine happens to have in System32 (a user's PC may have none).
& $Python -I -B (Join-Path $Here "speech-check.py")
if ($LASTEXITCODE -ne 0) { throw "on-device speech (onnxruntime, onnx_asr, numpy, sherpa-onnx) does not load from the bundled brain" }
# The launchers: heffy-brain.cmd starts the brain on loopback for the
# command-line client; bin\heffy-brain.cmd runs it from PATH, which holds
# only bin\ (public #1105). cmd.exe runs them, so no new program ships for
# them. Written with CRLF line ends: cmd can miss a `goto` label in a file
# with LF only, whatever the checkout's line ends are.
function Test-Ascii([string] $Text) { -not @($Text.ToCharArray() | Where-Object { [int] $_ -gt 127 }) }
foreach ($Launcher in @("heffy-brain.cmd", "bin\heffy-brain.cmd")) {
  $Text = [IO.File]::ReadAllText((Join-Path $Here $Launcher))
  if (-not (Test-Ascii $Text)) { throw "$Launcher must be ASCII" }
  [IO.File]::WriteAllText((Join-Path $Stage $Launcher), ($Text -replace "`r?`n", "`r`n"), [Text.Encoding]::ASCII)
}
# Heffy's own licence (LICENSE.txt, also the installer's license page) and,
# next to it, the licences of what Heffy includes (THIRD-PARTY-NOTICES.txt:
# the project it started from, Python, the brain's packages), which
# Settings > About > Open-source licences opens.
foreach ($Text in @("LICENSE.txt", "THIRD-PARTY-NOTICES.txt")) {
  $Body = [IO.File]::ReadAllText((Join-Path $Here $Text))
  if (-not (Test-Ascii $Body)) { throw "$Text must be ASCII" }
  [IO.File]::WriteAllText((Join-Path $Stage $Text), ($Body -replace "`r?`n", "`r`n"), [Text.Encoding]::ASCII)
}
# The three open-licence faces a person can pick for the question pill and
# the panel (Settings > Appearance > Font), each with its SIL Open Font
# License: fonts\<family>\*.ttf and OFL.txt. heffy.exe carries the same
# files compiled in (the overlay loads them from memory, nothing is installed
# into Windows); these copies ship the faces with their licences, as the OFL
# asks. The pages' web subsets (fonts\<family>\web) are inlined into the
# pages and do not ship as files.
$FontRoot = Join-Path $Root "clients\windows-app\fonts"
foreach ($Family in @("atkinson-hyperlegible", "lexend", "source-sans-3")) {
  $From = Join-Path $FontRoot $Family
  $To = Join-Path $Stage "fonts\$Family"
  $Faces = @(Get-ChildItem -LiteralPath $From -File -Filter "*.ttf")
  if ($Faces.Count -lt 1 -or -not (Test-Path -LiteralPath (Join-Path $From "OFL.txt"))) { throw "fonts\$Family needs its .ttf and OFL.txt" }
  New-Item -ItemType Directory -Force -Path $To | Out-Null
  foreach ($File in @($Faces) + @(Get-Item -LiteralPath (Join-Path $From "OFL.txt"))) {
    Copy-Item -LiteralPath $File.FullName -Destination $To
  }
}

# The installer's license page needs RTF: the LICENSE.txt text, escaped, one
# paragraph per line.
$LicenseText = [IO.File]::ReadAllText((Join-Path $Here "LICENSE.txt"))
$LicenseRtf = Join-Path $Out "license.rtf"
$Body = $LicenseText.Replace('\', '\\').Replace('{', '\{').Replace('}', '\}') -replace "`r?`n", "\par`r`n"
[IO.File]::WriteAllText($LicenseRtf, "{\rtf1\ansi\deff0{\fonttbl{\f0 Tahoma;}}\f0\fs16 " + $Body + "}", [Text.Encoding]::ASCII)

# Nothing in the package may name the checkout or the stage folder: fail the
# build if any file does. The cargo home (the build user's profile) is checked
# in the files we build ourselves: the client, the brain's own package, its
# dist-info and the launcher. Not in the prebuilt PyPI wheels: their Rust
# extensions (cryptography, pydantic-core, rpds-py) are built by their
# maintainers on GitHub-hosted runners and carry that runner's
# C:\Users\runneradmin\.cargo paths, the same string as this runner's cargo
# home but not this machine.
$Needles = @($Root, $Stage) | ForEach-Object { $_; $_.Replace('\', '/') } | Select-Object -Unique
$CargoNeedles = @($CargoHome) | ForEach-Object { $_; $_.Replace('\', '/') } | Select-Object -Unique
$Own = @(Get-ChildItem -LiteralPath (Join-Path $Stage "bin") -Recurse -File) +
  @(Get-ChildItem -LiteralPath $SitePackages -Directory | Where-Object { $_.Name -eq "heffy" -or $_.Name -like "heffy-*.dist-info" } |
    Get-ChildItem -Recurse -File) +
  @(Get-Item -LiteralPath (Join-Path $Stage "heffy-brain.cmd"))
if ($Own.Count -lt 3) { throw "the files to check for the cargo home were not found" }
$Hits = @(Get-ChildItem -LiteralPath $Stage -Recurse -File | Select-String -SimpleMatch -Pattern $Needles -List) +
  @($Own | Select-String -SimpleMatch -Pattern $CargoNeedles -List)
if ($Hits) {
  $Hits | ForEach-Object { Write-Host "build path in: $($_.Path)" }
  throw "build-machine paths left in the package (see above)"
}

# What a person meets in the install folder carries Heffy's name: no file or
# folder outside the brain's Python packages is named after the upstream
# project, and of the texts in the install folder only the licences file
# may name it (its MIT notice must ship with Heffy).
$OldBrand = "free" + "fall"
$OldNames = @(Get-ChildItem -LiteralPath $Stage -Recurse | Where-Object {
  $_.Name.IndexOf($OldBrand, [StringComparison]::OrdinalIgnoreCase) -ge 0 -and
  -not $_.FullName.StartsWith($SitePackages + "\", [StringComparison]::OrdinalIgnoreCase) })
$OldNames += @(Get-ChildItem -LiteralPath $Stage -File | Where-Object { $_.Name -ne "THIRD-PARTY-NOTICES.txt" } |
  Select-String -CaseSensitive -SimpleMatch -Pattern $OldBrand -List | ForEach-Object { Get-Item -LiteralPath $_.Path })
if ($OldNames) {
  $OldNames | ForEach-Object { Write-Host "names the old brand: $($_.FullName.Substring($Stage.Length + 1))" }
  throw "the package shows the old name (see above)"
}

# What still ships unsigned: the app and the client (until there is a
# code-signing certificate) and the compiled parts of some dependency wheels. Smart App
# Control judges these by reputation, not signature.
$Unsigned = @(Get-ChildItem -LiteralPath $Stage -Recurse -File | Where-Object $PeFilter |
  Where-Object { (Get-AuthenticodeSignature -LiteralPath $_.FullName).Status -ne "Valid" })
Write-Host "not signed ($($Unsigned.Count)):"
$Unsigned | ForEach-Object { Write-Host "  $($_.FullName.Substring($Stage.Length + 1))" }

# A clean Windows has no Visual C++ runtime DLL: the client is linked with
# +crt-static above, and this check fails while it still needs one (N6). The
# CI runners have the runtime installed, so only the import tables catch it.
& $HostPython -I (Join-Path $Root "scripts\ci\check_msi.py") imports (Join-Path $Stage "bin\heffy-cli.exe")
if ($LASTEXITCODE -ne 0) { throw "the client needs a Visual C++ runtime DLL (see above): check the +crt-static build flags" }

Write-Host "4/4 MSI (WiX $WixVersion)"
# WiX and its two extensions run at build time and the Util extension's code
# runs inside every install, so each is the exact NuGet package pinned here by
# SHA-256 (S4f): downloaded into out\, checked, and used from there only.
# wix.exe is installed from that folder alone (a NuGet.Config that clears every
# other source); the extensions are passed to wix build as the checked DLLs, so
# no NuGet source and no extension cache is consulted. To move to another WiX
# version, add its three hashes here: nuget.org's catalog lists each package's
# SHA-512; these are the SHA-256 of the same .nupkg files.
$WixPins = @{
  "5.0.2" = @{
    "wix" = "F30EF0C74E2A986126539C5780BE93AC24E8136EAF723B1937B26272703AE173"
    "wixtoolset.ui.wixext" = "5EF2C707614B9F70B6BBADD2D4ABCB4124EFEE215E9B16BFBC80113079A604C7"
    "wixtoolset.util.wixext" = "DDA1CC1B4D3B2305B1246F167C6AF6FCDED5000BE84B3BBFF3DDA4F442BF4740"
  }
}
if (-not $WixPins.ContainsKey($WixVersion)) { throw "no SHA-256 pins for WiX ${WixVersion}: add them to WixPins in this script" }
$Feed = Join-Path $Out ("wix-packages\" + [Uri]::EscapeDataString($WixVersion))
New-Item -ItemType Directory -Force -Path $Feed | Out-Null
$Packages = @{}
foreach ($Id in @("wix", "wixtoolset.ui.wixext", "wixtoolset.util.wixext")) {
  $File = Join-Path $Feed "$Id.$WixVersion.nupkg"
  if (-not (Test-Path -LiteralPath $File)) {
    Invoke-WebRequest -Uri "https://api.nuget.org/v3-flatcontainer/$Id/$WixVersion/$Id.$WixVersion.nupkg" -OutFile $File -UseBasicParsing
  }
  $Got = (Get-FileHash -Algorithm SHA256 -LiteralPath $File).Hash
  $Pin = $WixPins[$WixVersion][$Id].ToUpperInvariant()
  if ($Got -ne $Pin) {
    Remove-Item -LiteralPath $File -Force
    throw "$Id $WixVersion SHA-256 is $Got, expected $Pin"
  }
  $Packages[$Id] = $File
}
# Restore from a fresh folder containing only the verified tool. The
# download cache may also contain packages from an earlier build.
$Restore = Join-Path $Out ("wix-restore-" + [Guid]::NewGuid().ToString("N"))
$Source = Join-Path $Restore "source"
New-Item -ItemType Directory -Path $Source | Out-Null
$ToolPackage = Join-Path $Source "wix.$WixVersion.nupkg"
Copy-Item -LiteralPath ($Packages["wix"]) -Destination $ToolPackage
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ToolPackage).Hash -ne $WixPins[$WixVersion]["wix"]) {
  throw "the WiX package changed during staging"
}
$NuGetConfig = Join-Path $Restore "NuGet.Config"
[IO.File]::WriteAllText($NuGetConfig,
  "<?xml version=`"1.0`" encoding=`"utf-8`"?>`r`n<configuration><packageSources><clear /><add key=`"pinned`" value=`"" +
  [Security.SecurityElement]::Escape($Source) + "`" /></packageSources><fallbackPackageFolders><clear /></fallbackPackageFolders></configuration>`r`n", [Text.UTF8Encoding]::new($false))
# wix.exe is installed afresh from the checked package on every build (U3
# N4): a wix.exe already in the folder, from an older build or put there by
# anything else, is never run.
$Tools = Join-Path $Out ("tools\wix-pinned-" + [Uri]::EscapeDataString($WixVersion))
if (Test-Path -LiteralPath $Tools) { Remove-Item -LiteralPath $Tools -Recurse -Force }
$PreviousNuGetPackages = $env:NUGET_PACKAGES
try {
  $env:NUGET_PACKAGES = Join-Path $Restore "packages"
  dotnet tool install --tool-path $Tools wix --version $WixVersion --configfile $NuGetConfig --no-cache
  if ($LASTEXITCODE -ne 0) { throw "cannot install WiX $WixVersion" }
} finally {
  $env:NUGET_PACKAGES = $PreviousNuGetPackages
  Remove-Item -LiteralPath $Restore -Recurse -Force
}
$Wix = Join-Path $Tools "wix.exe"
$Msi = Join-Path $Out "Heffy-$Version-x64.msi"
# The UI extension (license, options, progress and last pages) and the Util
# extension (ending a running app, saving the options, writing/removing the
# sign-in entry and starting Heffy after install as the user): the DLLs from
# the checked packages, unpacked afresh each build.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$ExtDir = Join-Path $Feed "ext"
if (Test-Path -LiteralPath $ExtDir) { Remove-Item -LiteralPath $ExtDir -Recurse -Force }
foreach ($Id in @("wixtoolset.ui.wixext", "wixtoolset.util.wixext")) {
  [IO.Compression.ZipFile]::ExtractToDirectory($Packages[$Id], (Join-Path $ExtDir $Id))
}
$UiExt = Join-Path $ExtDir "wixtoolset.ui.wixext\wixext5\WixToolset.UI.wixext.dll"
$UtilExt = Join-Path $ExtDir "wixtoolset.util.wixext\wixext5\WixToolset.Util.wixext.dll"
foreach ($Ext in @($UiExt, $UtilExt)) {
  if (-not (Test-Path -LiteralPath $Ext)) { throw "the checked package has no $Ext" }
}
Push-Location -LiteralPath $Out
try {
  & $Wix build (Join-Path $Here "Heffy.wxs") -arch x64 -ext $UiExt -ext $UtilExt `
    -d "Version=$Version" -d "StageDir=$Stage" -d "LicenseRtf=$LicenseRtf" -d "IconFile=$IconFile" -o $Msi
  if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
} finally {
  Pop-Location
}

if ($SignPlan) { Invoke-Sign $SignPlan @($Msi) }

$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Msi).Hash
Write-Host "built $Msi"
Write-Host "sha256 $Hash"
if ($SignPlan) {
  Write-Host "Signed with $($SignPlan.What); not published. Install for a test with: msiexec /i `"$Msi`""
} else {
  Write-Host "Not signed and not published. Install for a test with: msiexec /i `"$Msi`""
}
