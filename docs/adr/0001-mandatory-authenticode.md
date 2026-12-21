# ADR 0001: Mandatory Authenticode signing for Windows releases

Status: Proposed for the owner's decision.

## Context

Heffy's Windows installer and launchers ship unsigned by default today. The build script
`clients/windows/packaging/build-msi.ps1` already supports optional Authenticode signing through
`-SignCertThumbprint` (a certificate in the Windows certificate store, including a hardware token's
certificate) or through `-SignAzureDlib` and `-SignAzureMetadata` (Azure Artifact Signing, formerly
Trusted Signing, through `signtool`). With a signing plan the script signs `heffy.exe`, `heffy-cli.exe`
and the MSI with SHA-256 file digests and an RFC 3161 timestamp, then checks each file with
`signtool verify /pa` and `Get-AuthenticodeSignature`. It also rejects a signature without a timestamp
or from a different certificate thumbprint. Without a signing plan it builds all three unsigned and
prints that the output is unsigned.

The release workflow `.github/workflows/release.yml` calls `build-msi.ps1` in the `msi` job without
any signing flag, runs `clients/windows/packaging/check-msi.ps1`, and uploads
`Heffy-windows-x64.msi` to the draft release. The draft release also gets `SHA256SUMS` and GitHub
build provenance attestations. Those prove the release pipeline built a file, but Windows does not
treat them as a publisher signature.

The update manifest signing script `scripts/release-sign-manifest.py` already requires a valid,
timestamped Authenticode signature and a pinned certificate thumbprint when it is called with
`--publisher`. Without a certificate it can still be called with `--allow-unsigned`, and that is what
`docs/releasing-updates.md` tells the key holder to do. That means the signed update manifest can
currently attest to an unsigned installer. `README.md` tells users the installer is unsigned and asks
them to compare `SHA256SUMS` or run `gh attestation verify`, and `SECURITY.md` repeats that the MSI is
not signed yet. The embedded Python and Microsoft Visual C++ runtime DLLs are already checked for
signatures from the Python Software Foundation and Microsoft by the build script.

Official Microsoft documentation says Authenticode signatures identify the publisher and detect
changes to the file ([Authenticode digital signatures](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/authenticode),
[Introduction to code signing](https://learn.microsoft.com/en-us/windows/win32/seccrypto/cryptography-tools)).
Microsoft recommends SHA-256 digests and RFC 3161 timestamps, and says a signature without a timestamp
becomes invalid when the signing certificate expires
([Time Stamping Authenticode Signatures](https://learn.microsoft.com/en-us/windows/win32/seccrypto/time-stamping-authenticode-signatures)).
`signtool verify /pa` checks a signature against the default authentication verification policy
([Use SignTool to Verify a File Signature](https://learn.microsoft.com/en-us/windows/win32/seccrypto/using-signtool-to-verify-a-file-signature)).
Microsoft's SmartScreen page says a valid OV or EV certificate still shows a warning on the first
download until reputation accumulates, while showing the verified publisher name; unsigned files must
build reputation from zero for every new version; EV certificates no longer bypass SmartScreen; and an
unsigned file can be blocked entirely by enterprise policy
([SmartScreen reputation for Windows app developers](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)).
That page also names Artifact Signing as Microsoft's recommended signing service for non-Store
distribution.

The open question is which signing provider and identity the owner chooses and which CI secret or
account must be created. The issue is tracked as issue #4 at
https://github.com/arcticloud/heffy/issues/4. At the time of writing, `gh release view` for
`arcticloud/heffy` reports "release not found" and `gh release list` returns no published release, so
Heffy has no published release yet even though `README.md` points at the releases page.

## Options

### Option 1: Sign through SignPath Foundation for open source projects

SignPath Foundation issues a code signing certificate to qualifying open source projects and signs
artifacts through SignPath.io, keeping the private key in a hardware security module. The official
SignPath Foundation page states that its services are free of charge for open source projects
(https://signpath.org/). The official terms page lists the eligibility conditions: an OSI-approved
open source licence with no commercial dual licensing for all components, no proprietary components
except system libraries, active maintenance, an existing release in the form to be signed, public
documentation, no hacking tools, and signing only the project's own binaries built from its own source
and build scripts (https://signpath.org/terms). The terms page also lists "Released" as a condition:
the project must already be released in the form that should be signed
(https://signpath.org/terms). The official application form asks for the repository, homepage,
download page, privacy policy when user data is collected, build system, and reputation
(https://signpath.org/apply).

- **What it costs.** There is no per-signature price stated on the official SignPath Foundation pages,
  which say the service is free of charge for OSS projects. The real costs are the application and
  review time, a SignPath account and CI token stored as a release secret, maintaining a SignPath
  signing policy that matches the release build, and adding the required statement on the download page
  that the project uses SignPath Foundation. The certificate is issued to SignPath Foundation, so the
  publisher name Windows shows is SignPath Foundation rather than Heffy, and SignPath reserves the right
  to pause or revoke the certificate if its rules are violated. The official terms also require an
  existing release in the form to be signed, and Heffy has no published release yet, so SignPath is a
  follow-up path after the first public release rather than the path for the 0.2.6 launch.
- **What it protects against.** It protects the MSI and launchers from tampering after signing, gives
  users a verified publisher name instead of an unknown publisher, and keeps the private key in
  SignPath's HSM instead of a runner or a maintainer's token. SignPath policy checks which repository,
  branch and build produced the artifact before signing it. A timestamp keeps the signature valid after
  certificate expiry. SmartScreen still warns on first downloads until reputation builds, as Microsoft
  notes for any valid OV or EV certificate.
- **What the user sees (Rule zero).** The normal path adds no question, click or wait. Users still see
  the SmartScreen warning on the first downloads until reputation accumulates, but the warning shows a
  verified publisher name. The publisher text is "SignPath Foundation", which is accurate but does not
  carry the Heffy name.
- **What changes in code and CI.** The release workflow `.github/workflows/release.yml` adds a
  SignPath signing step for the staged `heffy.exe`, `heffy-cli.exe` and the final MSI, using a SignPath
  GitHub integration and a release secret for the SignPath token. The build must either let SignPath
  sign the launchers before WiX packs them or use SignPath nested artifact support for the MSI. The
  release job fails unless every expected file passes `signtool verify /pa` and
  `Get-AuthenticodeSignature` with a timestamp. The release script
  `scripts/release-sign-manifest.py` is called with `--publisher` pinned to the SignPath certificate
  thumbprint, and the verification instructions in `README.md`, `SECURITY.md` and
  `docs/releasing-updates.md` name that signer. No new runtime dependency is added.

### Option 2: Sign with Azure Artifact Signing (formerly Trusted Signing)

Azure Artifact Signing is Microsoft's fully managed signing service. The official overview says it
manages certificate lifecycle inside FIPS 140-3 level 3 certified HSMs, supports integration with
developer tools and external timestamp services, and does not send the file itself to the service
(https://learn.microsoft.com/en-us/azure/trusted-signing/overview). The quickstart says the owner
needs a Microsoft Entra tenant, an Azure subscription, an Artifact Signing account, identity validation
and a certificate profile. The quickstart says Public Trust certificates are available to
organizations in the United States, Canada, the European Union, the United Kingdom, Australia, New
Zealand, Japan, South Korea, Singapore, Switzerland, Norway and Israel, while individual developers
must be in the United States or Canada
(https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart). The official pricing page lists
a Basic tier with 5,000 signatures a month and a Premium tier with 100,000 signatures a month, and
says displayed prices are estimates that depend on agreement, date and currency
(https://azure.microsoft.com/en-us/pricing/details/trusted-signing/). Microsoft's SmartScreen page
states that Artifact Signing starts at 9.99 USD per month
(https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation).

- **What it costs.** A monthly Azure service bill, a one-time identity validation, an Azure
  subscription and Entra tenant, a certificate profile, and CI credentials or GitHub OIDC federation
  for `DefaultAzureCredential`. The current `build-msi.ps1` needs the `Azure.CodeSigning.Dlib.dll`
  library and a metadata JSON file that holds only `Endpoint`, `CodeSigningAccountName`,
  `CertificateProfileName`, `CorrelationId` and `ExcludeCredentials`, with the sign-in coming from the
  environment. The owner must be in an eligible country for a Public Trust certificate. Signing quotas
  and renewal are managed by Microsoft.
- **What it protects against.** It protects the same tampering and unknown-publisher problems as any
  Authenticode certificate, with the private key held in Microsoft's managed HSM and the publisher
  identity validated by Microsoft. It removes the hardware token and manual certificate renewal from
  the release process, and the existing script already verifies the signature, timestamp and thumbprint.
  As Microsoft notes, SmartScreen still warns on the first downloads until reputation accumulates.
- **What the user sees (Rule zero).** No new question, click or wait during normal use. The first
  downloads can still show a SmartScreen warning with the verified publisher name of the validated
  identity. Setup and identity validation are one-time owner tasks, not user tasks.
- **What changes in code and CI.** The `msi` job in `.github/workflows/release.yml` logs in to Azure
  through a release environment secret or OIDC, downloads the signing dlib and writes the metadata
  file, then calls `clients/windows/packaging/build-msi.ps1` with `-SignAzureDlib` and
  `-SignAzureMetadata`. The job fails if `Invoke-Sign` fails, if `signtool verify /pa` fails, if
  `Get-AuthenticodeSignature` is not valid, or if the timestamp is missing. The workflow must also
  make the currently optional signing flags mandatory for a release. The certificate thumbprint for
  `scripts/release-sign-manifest.py --publisher` and the signer identity in `README.md`, `SECURITY.md`
  and `docs/releasing-updates.md` must be pinned and updated when the certificate profile rotates.
  No new runtime dependency is added.

### Option 3: Buy an OV or EV certificate and use a hardware token or HSM in CI

The owner buys a code signing certificate from a certificate authority, keeps the private key in a
hardware token or a hardware security module, and signs on a self-hosted Windows runner or on the
owner's own Windows PC. The existing `build-msi.ps1` already supports this route with
`-SignCertThumbprint`, because a hardware token's certificate appears in the Windows certificate
store. The official SignTool page documents `signtool` as part of the Windows SDK and requires `/fd`
and `/td` digest options for newer SDK versions
(https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool). Microsoft's SmartScreen page
says EV certificates no longer bypass SmartScreen and may still matter for enterprise procurement
(https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation).

- **What it costs.** The certificate authority's fee, identity validation, a hardware token or HSM,
  and either a self-hosted Windows runner with the token attached or keeping the manual build and
  upload step on the owner's PC as `docs/releasing-updates.md` describes today. Renewal means buying or
  reissuing the certificate and updating the pinned thumbprint in the release instructions and the
  manifest signer step. The official Microsoft pages linked here do not state a certificate price, so
  no price is written here.
- **What it protects against.** It protects binaries from tampering and shows a publisher identity
  owned by the project or owner instead of a foundation or cloud vendor. The private key can stay
  non-exportable in a token or HSM. Building and signing on the owner's PC keeps the signing key off
  GitHub entirely, which matches the current update manifest key custody model. If a self-hosted runner
  holds the token, that runner becomes part of the trust boundary.
- **What the user sees (Rule zero).** No new question, click or wait. SmartScreen still warns on first
  downloads until reputation accumulates, and the verified publisher name is the owner's or project's
  name. Enterprise users may also get a clearer publisher name for procurement.
- **What changes in code and CI.** If signing moves to CI, the `msi` job in
  `.github/workflows/release.yml` runs on a self-hosted Windows runner with the token or HSM, provides
  the token PIN from a release secret, and calls `build-msi.ps1` with `-SignCertThumbprint`. If signing
  stays manual, the workflow must still fail when the uploaded MSI is unsigned, for example by running
  `Get-AuthenticodeSignature` and `signtool verify /pa` on the release artifact before the draft is
  accepted. `scripts/release-sign-manifest.py` uses `--publisher` with the pinned thumbprint instead of
  `--allow-unsigned`, and `README.md`, `SECURITY.md` and `docs/releasing-updates.md` document the
  thumbprint and verification commands. No new runtime dependency is added.

## Recommendation

For the 0.2.6 launch path, choose Azure Artifact Signing first if the owner is in an eligible country
for a Public Trust certificate, because the build script already supports the dlib and metadata flow,
Microsoft manages certificate lifecycle in an HSM, and Microsoft's official pages state a starting
price of 9.99 USD per month plus the Basic tier quota of 5,000 signatures a month. SignPath Foundation
is a follow-up after the first public release, not the 0.2.6 launch path, because the official terms
require the project to be already released in the form to be signed and `gh release view` currently
finds no published release for Heffy. Once Heffy has a published release, apply to SignPath Foundation,
which states that its services are free of charge for OSS projects; Heffy is MIT licensed and open
source, so the remaining checks are the documentation, own-binary and bundled-component conditions. A
directly owned OV or EV certificate is the fallback for an owner who is outside the Azure Public Trust
countries or wants full control of the publisher identity, and it accepts the token or HSM and runner
work. Whichever route the owner picks, engineering should make signing mandatory in the release
workflow, remove the `--allow-unsigned` path from the release steps, and document one pinned signer
identity for verification.
