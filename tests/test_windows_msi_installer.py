"""What a Windows user sees after installing the MSI (public #920, #925).

The v0.2.0 MSI had no setup screens and no Start menu entry: it copied files
to Program Files and added bin\\ to PATH, so to a new user it looked like
nothing happened. The installer now shows the license, its progress and a
last page that names the install folder; the Start menu entry opens the
desktop app (heffy.exe), which starts its own brain; and Apps and features
lists Heffy with its icon. An install, upgrade or uninstall ends a running app,
and an uninstall removes the app's "Open Heffy when I sign in" value. Heffy is
the Windows desktop app built on Heffy, shipped as its own product. The
CI and release msi jobs install the built MSI, check all of that, start the
installed app against the bundled brain and remove it with the app still
running (check-msi.ps1). These tests read the files; the MSI is built
and installed on Windows in CI.
"""

import re
import xml.etree.ElementTree as ET
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PKG = ROOT / "clients/windows/packaging"
WXS_TEXT = (PKG / "Heffy.wxs").read_text(encoding="utf-8")
SCRIPT = (PKG / "build-msi.ps1").read_text(encoding="utf-8")
CHECK = (PKG / "check-msi.ps1").read_text(encoding="utf-8")
START = (PKG / "heffy-brain.cmd").read_text(encoding="utf-8")  # the launcher of the MSI
WORKFLOWS = {
    name: (ROOT / ".github/workflows" / name).read_text(encoding="utf-8") for name in ("ci.yml", "release.yml")
}
W = "{http://wixtoolset.org/schemas/v4/wxs}"
UI = "{http://wixtoolset.org/schemas/v4/wxs/ui}"


def wxs() -> ET.Element:
    return ET.fromstring(WXS_TEXT)


def test_the_package_keeps_its_identity():
    pkg = wxs().find(f"{W}Package")
    # Heffy's own upgrade code: a new Heffy MSI upgrades the old one in place,
    # and never upstream Heffy's MSI (8CE23E8A-...), which it must not remove.
    assert pkg.get("UpgradeCode") == "59AA94A3-7C72-4B4E-AF03-707EBF9E72F8"
    assert pkg.get("UpgradeCode") != "8CE23E8A-4ACA-422D-93C7-FC73103F1D20"
    assert pkg.get("Scope") == "perMachine" and pkg.get("Name") == pkg.get("Manufacturer") == "Heffy"
    # Nor do its components share upstream's GUIDs.
    guids = {c.get("Guid") for c in wxs().iter(f"{W}Component") if c.get("Guid")}
    assert guids and not guids & {"5B0D6E43-2C55-4B7A-9E0E-4C1E8F0B9A21", "3F6C1B7A-9D2E-4E51-A8C4-6B0F2D9E7C13"}
    assert pkg.find(f"{W}MajorUpgrade") is not None


def test_it_installs_only_under_program_files():
    # S4c: a folder outside Program Files may be writable by ordinary users;
    # whoever can write there can replace heffy.exe or the brain's Python.
    pkg = wxs().find(f"{W}Package")
    (launch,) = pkg.findall(f"{W}Launch")
    # U3 N3: the folders' ids are private properties (a lowercase letter),
    # which msiexec does not take from a command line, in any mode; a
    # per-user install, whose ProgramFiles64Folder is in the profile, is
    # refused.
    assert launch.get("Condition") == "Installed OR (ALLUSERS = 1 AND NOT MSIINSTALLPERUSER)"
    assert "Program Files" in launch.get("Message")
    ids = [d.get("Id") for d in pkg.iter(f"{W}Directory")]
    assert ids == ["InstallDir", "BinDir"]
    assert all(i != i.upper() for i in ids), "private ids only"
    assert "INSTALL" + "FOLDER" not in WXS_TEXT and "BIN" + "FOLDER" not in WXS_TEXT
    (folder,) = [d for d in pkg.iter(f"{W}Directory") if d.get("Id") == "InstallDir"]
    (parent,) = [s for s in pkg.findall(f"{W}StandardDirectory") if folder in list(s)]
    assert parent.get("Id") == "ProgramFiles64Folder"


def test_the_start_menu_entry_opens_the_app():
    pkg = wxs().find(f"{W}Package")
    menu = [d for d in pkg.findall(f"{W}StandardDirectory") if d.get("Id") == "ProgramMenuFolder"]
    assert len(menu) == 1
    (comp,) = menu[0].findall(f"{W}Component")
    assert comp.get("Condition") == "STARTMENUSHORTCUT = 1"
    (link,) = comp.findall(f"{W}Shortcut")
    assert link.get("Name") == "Heffy" and link.get("Target") == "[BinDir]heffy.exe"
    assert link.get("WorkingDirectory") == "BinDir"
    (files,) = [d for d in pkg.findall(f"{W}StandardDirectory") if d.get("Id") == "ProgramFiles64Folder"]
    (install,) = files.findall(f"{W}Directory")
    assert install.get("Id") == "InstallDir" and install.get("Name") == "Heffy"
    assert [(d.get("Id"), d.get("Name")) for d in install.findall(f"{W}Directory")] == [("BinDir", "bin")]
    key = comp.find(f"{W}RegistryValue")
    assert key.get("KeyPath") == "yes" and key.get("Root") == "HKCU"  # ICE43
    feature = pkg.find(f"{W}Feature")
    assert comp.get("Id") in {r.get("Id") for r in feature.findall(f"{W}ComponentRef")}


def test_the_installer_has_pages_and_says_where_heffy_went():
    pkg = wxs().find(f"{W}Package")
    assert pkg.find(f"{UI}WixUI").get("Id") == "HeffySetup"
    rtf = [v for v in pkg.findall(f"{W}WixVariable") if v.get("Id") == "WixUILicenseRtf"]
    assert rtf and rtf[0].get("Value") == "$(var.LicenseRtf)"
    (last,) = [p for p in pkg.findall(f"{W}SetProperty") if p.get("Id") == "WIXUI_EXITDIALOGOPTIONALTEXT"]
    # Set at run time in the UI sequence, so [InstallDir] is the real folder.
    assert last.get("Sequence") == "ui" and last.get("After") == "CostFinalize"
    assert "[InstallDir]" in last.get("Value") and "Start menu" in last.get("Value")
    assert len(last.get("Value")) <= 120, "the last page has room for about three short lines"


def test_apps_and_features_lists_it_with_links_and_no_modify():
    pkg = wxs().find(f"{W}Package")
    props = {p.get("Id"): p.get("Value") for p in pkg.findall(f"{W}Property")}
    assert props["ARPURLINFOABOUT"] == "https://heffy.dev"
    # S4d: help goes to the owner's repository, not upstream's.
    assert props["ARPHELPLINK"] == "https://github.com/arcticloud/heffy/issues"
    # No Modify button: our custom UI sets ARPNOMODIFY=1; check-msi.ps1 sees
    # the result on Windows.
    assert pkg.find(f"{UI}WixUI").get("Id") == "HeffySetup"
    assert any(p.get("Id") == "ARPNOMODIFY" and p.get("Value") == "1" for p in wxs().iter(f"{W}Property"))


# What our custom <ui:WixUI Id="HeffySetup"/> links in from the WiX 5.0.2 UI
# extension (wixtoolset/wix tag v5.0.2, src/ext/UI/wixlib): Common.wxs,
# Common_x64.wxs / Common_Platform.wxi, the stock dialogs we reference
# (WelcomeDlg, LicenseAgreementDlg, VerifyReadyDlg, ExitDialog,
# MaintenanceWelcomeDlg, MaintenanceTypeDlg, CancelDlg and the error and
# progress dialogs), and the dialogs they publish. A symbol defined both there
# and in Heffy.wxs fails the link: public msi job on 3008523, "WIX0091:
# Duplicate Property with identifier ARPNOMODIFY" (then from WixUI_Minimal).
# The TextStyles, DefaultUIFont and ARPNOMODIFY are ours now, not
# WixUI_Minimal's. Update this when build-msi.ps1 moves to another WiX
# version.
WIXUI_MINIMAL_VERSION = "5.0.2"
WIXUI_MINIMAL_502 = {
    "Property": {
        "BURNMSIMODIFY",
        "BURNMSIREPAIR",
        "BURNMSIUNINSTALL",
        "ErrorDialog",
        "WixUIRMOption",
    },
    "Dialog": {
        "CancelDlg",
        "ErrorDlg",
        "ExitDialog",
        "FatalError",
        "FilesInUse",
        "LicenseAgreementDlg",
        "MaintenanceTypeDlg",
        "MaintenanceWelcomeDlg",
        "MsiRMFilesInUse",
        "OutOfDiskDlg",
        "OutOfRbDiskDlg",
        "PrepareDlg",
        "ProgressDlg",
        "ResumeDlg",
        "UserExit",
        "VerifyReadyDlg",
        "WaitForCostingDlg",
        "WelcomeDlg",
    },
    "TextStyle": set(),
    "Binary": {
        "WixUI_Bmp_Banner",
        "WixUI_Bmp_Dialog",
        "WixUI_Bmp_New",
        "WixUI_Bmp_Up",
        "WixUI_Ico_Exclam",
        "WixUI_Ico_Info",
        "WixUiCa_X64",
    },
    "CustomAction": {"WixUIPrintEula_X64"},
    "UI": {"WixUI_Common", "WixUI_Common_X64"},
}


def test_heffy_wxs_defines_nothing_the_stock_ui_defines():
    assert f'[string] $WixVersion = "{WIXUI_MINIMAL_VERSION}"' in SCRIPT, "re-read the UI wixlib for the new WiX"
    ours = {kind: set() for kind in WIXUI_MINIMAL_502}
    for el in wxs().iter():
        kind = el.tag.removeprefix(W)
        if kind in ours and el.get("Id"):
            ours[kind].add(el.get("Id").split()[-1])
    # SetProperty is a custom action named Set<Id>; the property it sets is not defined.
    clashes = {kind: ours[kind] & WIXUI_MINIMAL_502[kind] for kind in ours}
    assert not any(clashes.values()), clashes
    assert ours["Property"] == {
        "ARPNOMODIFY",
        "ARPURLINFOABOUT",
        "ARPHELPLINK",
        "ARPPRODUCTICON",
        "DefaultUIFont",
        "STARTWITHWINDOWS",
        "CHOICECONFIRMED",
        "DESKTOPSHORTCUT",
        "STARTMENUSHORTCUT",
        "OPENHEFFY",
    }, "the check sees our properties"


def test_the_build_pins_the_ui_and_util_extensions_and_passes_the_license_and_icon():
    # S4f: wix.exe and both extensions are the exact NuGet packages pinned by
    # SHA-256, wix.exe installed from that checked folder alone, the
    # extensions passed as the checked DLLs (no NuGet source, no cache).
    pins = re.search(r'(?s)\$WixPins = @\{\s*"5\.0\.2" = @\{(.*?)\}\s*\}', SCRIPT).group(1)
    found = dict(re.findall(r'"([\w.]+)" = "([0-9A-F]{64})"', pins))
    assert set(found) == {"wix", "wixtoolset.ui.wixext", "wixtoolset.util.wixext"}
    assert '[string] $WixVersion = "5.0.2"' in SCRIPT
    assert "if ($Got -ne $Pin)" in SCRIPT and "Get-FileHash -Algorithm SHA256 -LiteralPath $File" in SCRIPT
    assert "<clear />" in SCRIPT and "--configfile $NuGetConfig" in SCRIPT
    assert "extension add" not in SCRIPT, "no extension from a NuGet source or cache"
    assert '$UiExt = Join-Path $ExtDir "wixtoolset.ui.wixext\\wixext5\\WixToolset.UI.wixext.dll"' in SCRIPT
    assert '$UtilExt = Join-Path $ExtDir "wixtoolset.util.wixext\\wixext5\\WixToolset.Util.wixext.dll"' in SCRIPT
    assert "-ext $UiExt -ext $UtilExt" in SCRIPT
    # Control Flow Guard and CET shadow-stack compatibility on both exes,
    # asked for, not dropped by CARGO_ENCODED_RUSTFLAGS, and checked in the
    # built files (U3 N5).
    assert "-C control-flow-guard -C link-arg=/CETCOMPAT" in SCRIPT
    assert "Remove-Item Env:CARGO_ENCODED_RUSTFLAGS" in SCRIPT
    assert 'throw "$Exe was built without Control Flow Guard"' in SCRIPT
    assert 'throw "$Exe was built without CET compatibility"' in SCRIPT
    assert 'foreach ($Exe in @("heffy.exe", "heffy-cli.exe"))' in SCRIPT
    # U3 N4: wix.exe is installed afresh from the checked package every
    # build, and out\ is writable by this user, Administrators and SYSTEM only.
    assert "if (Test-Path -LiteralPath $Tools) { Remove-Item -LiteralPath $Tools -Recurse -Force }" in SCRIPT
    assert 'if (-not (Test-Path -LiteralPath (Join-Path $Tools "wix.exe")))' not in SCRIPT
    assert "Protect-OutDir $Out" in SCRIPT and "$Acl.SetAccessRuleProtection($true, $false)" in SCRIPT
    assert SCRIPT.index("Protect-OutDir $Out") < SCRIPT.index("$CargoMessages = @(cargo build")
    assert '-d "LicenseRtf=$LicenseRtf"' in SCRIPT and '-d "IconFile=$IconFile"' in SCRIPT
    assert "{\\rtf1\\ansi" in SCRIPT and ".Replace('{', '\\{').Replace('}', '\\}')" in SCRIPT


def test_the_programs_shipped_are_the_app_and_the_client():
    # Our programs are the two release binaries cargo reports (wherever
    # CARGO_TARGET_DIR puts them); cmd.exe runs the brain launchers.
    assert re.findall(r"Copy-Item -LiteralPath (\S+) -Destination \(Join-Path \$Stage \"bin", SCRIPT) == [
        "$Built[$Name]"
    ]
    # Installed under Heffy's names: the client's cargo target is heffy-windows.
    assert '$Installed = [ordered]@{ "heffy-windows" = "heffy-cli.exe"; "heffy" = "heffy.exe" }' in SCRIPT
    assert '-Destination (Join-Path $Stage "bin\\$($Installed[$Name])")' in SCRIPT
    assert "-p heffy-windows --bin heffy-windows -p heffy-app --bin heffy" in SCRIPT
    assert '$Msi = Join-Path $Out "Heffy-$Version-x64.msi"' in SCRIPT
    assert "--remap-path-prefix=$Root=heffy --remap-path-prefix=$CargoHome=cargo" in SCRIPT
    # The app's icon is compiled in; the build fails rather than ship it without.
    assert '$env:HEFFY_REQUIRE_ICON = "1"' in SCRIPT
    assert "heffy.exe was built without its icon resource" in SCRIPT
    assert 'foreach ($Launcher in @("heffy-brain.cmd", "bin\\heffy-brain.cmd"))' in SCRIPT
    assert '($Text -replace "`r?`n", "`r`n")' in SCRIPT, "launchers are written with CRLF"
    # The old prompt-loop launcher is gone: the app is the Start menu entry.
    assert not (PKG / "heffy.cmd").exists()
    # check-msi.ps1 names the old launcher the way the product spells it:
    # $OldBrand is built in pieces, never the old name in plain text.
    assert "$OldBrand.cmd is still installed" in CHECK


def test_heffy_brain_cmd_works_by_name_from_path():
    """Public #1105: in a new CMD window, the brain launcher was "not
    recognized". The installer puts only bin\\ on PATH, and the brain launcher
    sits one folder up. bin\\heffy-brain.cmd runs it, and the install check
    finds both commands on the new PATH and starts the brain by name."""
    envs = [e for e in wxs().iter(f"{W}Environment") if e.get("Name") == "PATH"]
    assert [e.get("Value") for e in envs] == ["[InstallDir]bin"], "PATH gets bin\\ and nothing else"
    # The machine PATH, taken away on uninstall (public #1131).
    assert envs[0].get("System") == "yes" and envs[0].get("Permanent") == "no"
    shim = (PKG / "bin" / "heffy-brain.cmd").read_text(encoding="utf-8")
    assert shim.isascii()
    code = [ln.strip() for ln in shim.splitlines() if ln.strip() and not ln.strip().lower().startswith("rem")]
    # The real launcher, one folder up, with every argument (--port and the like).
    assert code == ["@echo off", '"%~dp0..\\heffy-brain.cmd" %*']
    brain = (PKG / "heffy-brain.cmd").read_text(encoding="utf-8")
    assert '"%~dp0brain\\python\\python.exe" -I -B -m' in brain, (
        "resolves from its own folder, wherever it is called from"
    )
    for needle in (
        '"bin\\heffy-brain.cmd"',
        '[Environment]::GetEnvironmentVariable("Path", "Machine")',
        "& where.exe $Name",
        '@("heffy-brain.cmd", "heffy-cli.exe")',
        'cmd.exe /d /c "heffy-brain.cmd --help"',
        "$env:Path = $OldPath",
        # Public #1131: bin\ is on the machine PATH and gone after uninstall;
        # by name, from a folder with no launcher, the installed copy answers.
        "machine PATH is missing $BinDir",
        "machine PATH still has $BinDir after uninstall",
        "Push-Location -LiteralPath $env:TEMP",
        "Pop-Location",
        "$Want = Join-Path $BinDir $Name",
    ):
        assert needle in CHECK, needle


def test_a_running_app_is_ended_and_the_sign_in_value_removed():
    pkg = wxs().find(f"{W}Package")
    # The app hides on WM_CLOSE (tray), so it is ended (its brain with it),
    # before Windows Installer looks for files in use: an immediate action
    # before InstallValidate (util:CloseApplication schedules a deferred one,
    # which fails there with error 2762, and after it is too late).
    # S15: only a heffy.exe of this install, found by its full path; never
    # taskkill /IM by name, which also ended other users' apps and any
    # portable copy. Keep directory substitutions out of the command and
    # leave sessions other than the installer's alone.
    (kill,) = [p for p in pkg.findall(f"{W}SetProperty") if p.get("Id") == "WixQuietExecCmdLine"]
    value = kill.get("Value")
    assert value == (
        '"[System64Folder]WindowsPowerShell\\v1.0\\powershell.exe" -NoProfile -NonInteractive -Command '
        "\"Get-CimInstance Win32_Process -Filter 'Name=''heffy.exe''' -OperationTimeoutSec 20 | "
        "Where-Object SessionId -eq (Get-Process -Id $PID -ErrorAction Stop).SessionId | "
        "Where-Object ExecutablePath -eq (Join-Path (Get-ItemPropertyValue -LiteralPath "
        "'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion' -Name ProgramFilesDir -ErrorAction Stop) "
        "'Heffy\\bin\\heffy.exe') | Invoke-CimMethod -MethodName Terminate -OperationTimeoutSec 20\""
    )
    assert "taskkill" not in value and "/IM" not in value
    assert "{" not in value and "}" not in value
    assert re.findall(r"\[[^\]]*\]", value) == ["[System64Folder]"]
    assert kill.get("Before") == "EndHeffyApp" and kill.get("Sequence") == "execute"
    (end,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == "EndHeffyApp"]
    assert end.get("DllEntry") == "WixQuietExec" and end.get("BinaryRef") == "Wix4UtilCA_X64"
    assert end.get("Execute") == "immediate" and end.get("Return") == "ignore"
    customs = [c for seq in pkg.findall(f"{W}InstallExecuteSequence") for c in seq.findall(f"{W}Custom")]
    (early,) = [c for c in customs if c.get("Action") == "EndHeffyApp"]
    assert early.get("Before") == "InstallValidate" and early.get("Condition") is None, (
        "every install, upgrade, uninstall"
    )
    # The Run value the app writes (autostart.rs), removed on a full uninstall
    # for the user who uninstalls, kept on an upgrade.
    autostart = (ROOT / "clients/windows-app/src/autostart.rs").read_text(encoding="utf-8")
    assert 'pub const VALUE_NAME: &str = "Heffy";' in autostart
    assert 'pub const RUN_KEY: &str = r"Software\\Microsoft\\Windows\\CurrentVersion\\Run";' in autostart
    (cmd,) = [p for p in pkg.findall(f"{W}SetProperty") if p.get("Action") == "SetRemoveRunValueData"]
    assert cmd.get("Id") == "RemoveRunValue"
    assert "delete &quot;HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run&quot; /v Heffy /f" in WXS_TEXT
    assert cmd.get("Sequence") == "execute"
    (ca,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == "RemoveRunValue"]
    assert ca.get("Execute") == "deferred" and ca.get("Impersonate") == "yes" and ca.get("Return") == "ignore"
    (run,) = [c for c in customs if c.get("Action") == "RemoveRunValue"]
    assert run.get("Condition") == cmd.get("Condition") == 'REMOVE~="ALL" AND NOT UPGRADINGPRODUCTCODE'
    # The installer itself never writes the Run key.
    assert not [r for r in wxs().iter(f"{W}RegistryValue") if "CurrentVersion\\Run" in (r.get("Key") or "")]
    for needle in (
        "uninstall, with the app and its brain running",
        "the uninstall did not end heffy.exe",
        "still runs after the uninstall",
        "the Open Heffy when I sign in value is still there after uninstall",
        '"--self-test", "--out"',
        "the self-test did not keep its files in a folder of its own under TEMP",
    ):
        assert needle in CHECK, needle


def test_the_options_page_and_upgrades_keep_the_choices():
    pkg = wxs().find(f"{W}Package")
    props = {p.get("Id"): p for p in wxs().iter(f"{W}Property")}
    # The four options default to on (the app's installer defaults) and are
    # read back on an upgrade or maintenance from the user's saved answers.
    for prop, value in (
        ("STARTWITHWINDOWS", "StartWithWindows"),
        ("DESKTOPSHORTCUT", "DesktopShortcut"),
        ("STARTMENUSHORTCUT", "StartMenuShortcut"),
        ("OPENHEFFY", "OpenAfterInstall"),
    ):
        p = props[prop]
        assert p.get("Value") == "1" and p.get("Secure") == "yes"
        (search,) = p.findall(f"{W}RegistrySearch")
        assert search.get("Root") == "HKCU"
        assert search.get("Key") == r"Software\Heffy\Installer"
        assert search.get("Name") == value and search.get("Type") == "raw"

    # The options page sits after the license and before the confirmation,
    # with a checkbox for each option.
    (options,) = [d for d in wxs().iter(f"{W}Dialog") if d.get("Id") == "OptionsDlg"]
    boxes = {c.get("Property"): c for c in options.findall(f"{W}Control") if c.get("Type") == "CheckBox"}
    assert set(boxes) == {"STARTWITHWINDOWS", "DESKTOPSHORTCUT", "STARTMENUSHORTCUT", "OPENHEFFY"}
    assert all(c.get("CheckBoxValue") == "1" for c in boxes.values())
    assert "Start Heffy when I sign in to Windows" in boxes["STARTWITHWINDOWS"].get("Text")
    assert "desktop" in boxes["DESKTOPSHORTCUT"].get("Text")
    assert "Start menu" in boxes["STARTMENUSHORTCUT"].get("Text")
    assert "Open Heffy after installation" in boxes["OPENHEFFY"].get("Text")
    (ui,) = [u for u in wxs().iter(f"{W}UI") if u.get("Id") == "file HeffySetup"]
    publishes = [(p.get("Dialog"), p.get("Control"), p.get("Event"), p) for p in ui.findall(f"{W}Publish")]

    def publish(dialog, control, event, **attrs):
        return [
            p
            for d, c, e, p in publishes
            if (d, c, e) == (dialog, control, event) and all(p.get(k) == v for k, v in attrs.items())
        ]

    assert publish("LicenseAgreementDlg", "Next", "NewDialog", Value="OptionsDlg")
    assert publish("OptionsDlg", "Back", "NewDialog", Value="LicenseAgreementDlg")
    confirmed = publish("OptionsDlg", "Next", None, Property="CHOICECONFIRMED", Value="1")
    assert len(confirmed) == 1 and confirmed[0].get("Order") == "1"
    assert [p for _, _, _, p in publishes if p.get("Property") == "CHOICECONFIRMED"] == confirmed
    next_page = publish("OptionsDlg", "Next", "NewDialog", Value="VerifyReadyDlg")
    assert len(next_page) == 1 and next_page[0].get("Order") == "2"
    assert publish("VerifyReadyDlg", "Back", "NewDialog", Value="OptionsDlg", Condition="NOT Installed")

    # A desktop shortcut component, on by default and removable; the Start
    # menu one is removable too.
    desk = [d for d in pkg.findall(f"{W}StandardDirectory") if d.get("Id") == "DesktopFolder"]
    assert len(desk) == 1
    (comp,) = desk[0].findall(f"{W}Component")
    assert comp.get("Condition") == "DESKTOPSHORTCUT = 1"
    (link,) = comp.findall(f"{W}Shortcut")
    assert link.get("Target") == "[BinDir]heffy.exe" and link.get("WorkingDirectory") == "BinDir"
    assert comp.find(f"{W}RegistryValue").get("KeyPath") == "yes"
    feature = pkg.find(f"{W}Feature")
    assert comp.get("Id") in {r.get("Id") for r in feature.findall(f"{W}ComponentRef")}

    # The options are written per user, then the Run value is set or removed;
    # all the actions are deferred and impersonated. An upgrade skips neither
    # the saved options nor the Run value, while a full uninstall removes both.
    deferred_sets = [
        p
        for p in pkg.findall(f"{W}SetProperty")
        if p.get("Before")
        in {
            "SaveStartWithWindows",
            "SaveDesktopShortcut",
            "SaveStartMenuShortcut",
            "SaveOpenAfterInstall",
            "WriteRunValue",
            "DeleteRunValue",
            "RemoveRunValue",
            "RemoveOptions",
            "SaveMachineChoice",
        }
    ]
    sets = {p.get("Action"): p for p in deferred_sets}
    assert len(sets) == 9
    # Windows Installer passes a deferred action the property named after the
    # action itself; a shared CustomActionData property reaches none of them.
    for set_action, ca_id in (
        ("SetSaveStartWithWindowsData", "SaveStartWithWindows"),
        ("SetSaveDesktopShortcutData", "SaveDesktopShortcut"),
        ("SetSaveStartMenuShortcutData", "SaveStartMenuShortcut"),
        ("SetSaveOpenAfterInstallData", "SaveOpenAfterInstall"),
        ("SetWriteRunData", "WriteRunValue"),
        ("SetDeleteRunData", "DeleteRunValue"),
        ("SetRemoveRunValueData", "RemoveRunValue"),
        ("SetRemoveOptionsData", "RemoveOptions"),
        ("SetSaveMachineChoiceData", "SaveMachineChoice"),
    ):
        assert sets[set_action].get("Id") == ca_id
        assert sets[set_action].get("Before") == ca_id
    saves = (
        ("SetSaveStartWithWindowsData", "SaveStartWithWindows", "StartWithWindows", "STARTWITHWINDOWS"),
        ("SetSaveDesktopShortcutData", "SaveDesktopShortcut", "DesktopShortcut", "DESKTOPSHORTCUT"),
        ("SetSaveStartMenuShortcutData", "SaveStartMenuShortcut", "StartMenuShortcut", "STARTMENUSHORTCUT"),
        ("SetSaveOpenAfterInstallData", "SaveOpenAfterInstall", "OpenAfterInstall", "OPENHEFFY"),
    )
    for set_action, ca_id, marker, prop in saves:
        assert sets[set_action].get("Sequence") == "execute"
        assert sets[set_action].get("Condition") == 'NOT REMOVE~="ALL"'
        value = sets[set_action].get("Value")
        assert f"/v {marker} " in value and f"/d [{prop}] " in value
        assert "HKCU\\Software\\Heffy\\Installer" in value
        (ca,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == ca_id]
        assert ca.get("DllEntry") == "WixQuietExec" and ca.get("Execute") == "deferred"
        assert ca.get("Impersonate") == "yes" and ca.get("Return") == "ignore"
    # Each install run writes one atomic per-user SID record to machine-wide
    # HKLM from a single non-impersonated (SYSTEM) action: choice + per-run
    # stamp + confirmation. A normal-user edit of HKCU cannot forge it, one
    # registry value prevents a new stamp paired with an old choice, Date and
    # Time make a repeat/repair of the same package distinct, and the record
    # is bound to the installing user's SID.
    assert props["CHOICECONFIRMED"].get("Value") == "0" and props["CHOICECONFIRMED"].get("Secure") == "yes"
    assert props["CHOICECONFIRMED"].findall(f"{W}RegistrySearch") == [], "HKCU cannot forge confirmation"
    machine_set = sets["SetSaveMachineChoiceData"]
    assert machine_set.get("Id") == "SaveMachineChoice"
    assert machine_set.get("Before") == "SaveMachineChoice"
    value = machine_set.get("Value")
    assert "HKLM\\Software\\Heffy\\Installer\\Users\\[UserSID]" in value
    assert "/v Choice " in value
    assert "v1|[STARTWITHWINDOWS]|[ProductCode][Date][Time]|[CHOICECONFIRMED]" in value
    assert "SetSaveChoiceStampData" not in sets and "SetSaveMachineStartWithWindowsData" not in sets
    (machine_ca,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == "SaveMachineChoice"]
    assert machine_ca.get("DllEntry") == "WixQuietExec" and machine_ca.get("Execute") == "deferred"
    assert machine_ca.get("Impersonate") == "no" and machine_ca.get("Return") == "ignore"
    assert [
        c.get("Id")
        for c in pkg.findall(f"{W}CustomAction")
        if c.get("Id") in ("SaveChoiceStamp", "SaveMachineStartWithWindows")
    ] == []
    # A cleared check box clears its property (null), so each option is
    # normalized to an explicit 0 or 1 before its deferred command is built.
    normalizers = {
        "STARTWITHWINDOWS": ("SetNormalizeStartWithWindows", "SetSaveStartWithWindowsData"),
        "DESKTOPSHORTCUT": ("SetNormalizeDesktopShortcut", "SetSaveDesktopShortcutData"),
        "STARTMENUSHORTCUT": ("SetNormalizeStartMenuShortcut", "SetSaveStartMenuShortcutData"),
        "OPENHEFFY": ("SetNormalizeOpenAfterInstall", "SetSaveOpenAfterInstallData"),
    }
    for prop, (set_action, target) in normalizers.items():
        (normalizer,) = [p for p in pkg.findall(f"{W}SetProperty") if p.get("Action") == set_action]
        assert normalizer.get("Id") == prop and normalizer.get("Value") == "0"
        assert normalizer.get("Before") == target and normalizer.get("Sequence") == "execute"
        assert normalizer.get("Condition") == f'NOT REMOVE~="ALL" AND {prop} <> "1"'
    for action in ("SetWriteRunData", "SetDeleteRunData"):
        assert sets[action].get("Sequence") == "execute"
        assert 'NOT REMOVE~="ALL"' in sets[action].get("Condition")
    write_run = sets["SetWriteRunData"].get("Value")
    assert "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run" in write_run
    # reg.exe gets /d as one argument holding the quoted exe path; the inner
    # quotes are backslash-escaped for CommandLineToArgvW.
    assert '/d "\\"[InstallDir]bin\\heffy.exe\\"" /f' in write_run
    assert 'STARTWITHWINDOWS = "1"' in sets["SetWriteRunData"].get("Condition")
    assert 'STARTWITHWINDOWS <> "1"' in sets["SetDeleteRunData"].get("Condition")
    # A confirmed options page sets/removes Run. A fresh install (NOT
    # Installed with no major upgrade detected) also does; an unconfirmed
    # /passive major upgrade must not touch Run even though the new
    # ProductCode means Installed is false during its install.
    fresh = "(NOT Installed AND NOT WIX_UPGRADE_DETECTED AND NOT UPGRADINGPRODUCTCODE)"
    assert sets["SetWriteRunData"].get("Condition") == (
        f'NOT REMOVE~="ALL" AND STARTWITHWINDOWS = "1" AND (CHOICECONFIRMED = "1" OR {fresh})'
    )
    assert sets["SetDeleteRunData"].get("Condition") == (
        f'NOT REMOVE~="ALL" AND STARTWITHWINDOWS <> "1" AND (CHOICECONFIRMED = "1" OR {fresh})'
    )
    for ca_id in ("WriteRunValue", "DeleteRunValue", "RemoveOptions"):
        (ca,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == ca_id]
        assert ca.get("DllEntry") == "WixQuietExec" and ca.get("Execute") == "deferred"
        assert ca.get("Impersonate") == "yes" and ca.get("Return") == "ignore"
    seq = [c for s in pkg.findall(f"{W}InstallExecuteSequence") for c in s.findall(f"{W}Custom")]
    # WiX requires exactly one scheduling anchor (Before or After) per action.
    for custom in seq:
        assert bool(custom.get("Before")) != bool(custom.get("After")), custom.get("Action")
    by_action = {c.get("Action"): c for c in seq}
    for (_, ca_id, _, _), before in zip(
        saves,
        ["InstallFiles", "SaveMachineChoice", "SaveDesktopShortcut", "SaveStartMenuShortcut"],
    ):
        assert by_action[ca_id].get("Condition") == 'NOT REMOVE~="ALL"'
        assert by_action[ca_id].get("After") == before
    assert by_action["SaveMachineChoice"].get("After") == "SaveStartWithWindows"
    assert by_action["SaveMachineChoice"].get("Before") is None
    assert by_action["SaveDesktopShortcut"].get("After") == "SaveMachineChoice"
    # WiX Custom accepts only one scheduling attribute (Before or After).
    for custom in seq:
        assert not (custom.get("Before") and custom.get("After")), custom.attrib
    assert by_action["WriteRunValue"].get("After") == "SaveOpenAfterInstall"
    assert by_action["DeleteRunValue"].get("After") == "WriteRunValue"
    assert by_action["RemoveRunValue"].get("Before") == "RemoveFiles"
    assert by_action["RemoveOptions"].get("Before") == "RemoveFiles"
    assert by_action["RemoveOptions"].get("Condition") == 'REMOVE~="ALL" AND NOT UPGRADINGPRODUCTCODE'
    assert "HKCU\\Software\\Heffy\\Installer" in sets["SetRemoveOptionsData"].get("Value")

    # Open Heffy starts after install without administrator rights, from the
    # last page, only when the box was left checked.
    (launch,) = [c for c in pkg.findall(f"{W}CustomAction") if c.get("Id") == "LaunchHeffy"]
    assert launch.get("DllEntry") == "WixUnelevatedShellExec" and launch.get("Execute") == "immediate"
    target = [p for p in pkg.findall(f"{W}SetProperty") if p.get("Id") == "WixUnelevatedShellExecTarget"]
    assert len(target) == 1 and target[0].get("Value") == "[BinDir]heffy.exe"
    assert target[0].get("Sequence") == "ui" and target[0].get("After") == "CostFinalize"
    finish = [p for p in ui.findall(f"{W}Publish") if p.get("Dialog") == "ExitDialog" and p.get("Control") == "Finish"]
    do = [p for p in finish if p.get("Event") == "DoAction"]
    assert len(do) == 1 and do[0].get("Value") == "LaunchHeffy"
    assert do[0].get("Condition") == 'OPENHEFFY = "1" AND NOT Installed'

    autostart = (ROOT / "clients/windows-app/src/autostart.rs").read_text(encoding="utf-8")
    assert 'pub const INSTALL_KEY: &str = r"Software\\Heffy\\Installer";' in autostart
    assert 'pub const INSTALL_MACHINE_KEY: &str = r"Software\\Heffy\\Installer\\Users";' in autostart
    assert 'pub const INSTALL_TRANSFER_VALUE: &str = "Choice";' in autostart
    assert 'pub const INSTALL_CHOICE_VALUE: &str = "StartWithWindows";' in autostart
    for needle in (
        "no Heffy desktop shortcut was installed",
        "the installer's sign-in value is",
        "the installer did not save $Option as 1",
        "the desktop shortcut is still there after uninstall",
        "the saved installer choices are still there after uninstall",
    ):
        assert needle in CHECK, needle


def test_an_unconfirmed_major_upgrade_leaves_the_run_value_alone():
    """A /passive major upgrade has Installed=false (new ProductCode) and
    CHOICECONFIRMED=0; it must not pass the first-install guard. A confirmed
    options page and a genuinely fresh install still change the Run value."""
    pkg = wxs().find(f"{W}Package")
    sets = {
        p.get("Action"): p
        for p in pkg.findall(f"{W}SetProperty")
        if p.get("Action") in {"SetWriteRunData", "SetDeleteRunData"}
    }
    by_action = {
        c.get("Action"): c for seq in pkg.findall(f"{W}InstallExecuteSequence") for c in seq.findall(f"{W}Custom")
    }
    fresh = "(NOT Installed AND NOT WIX_UPGRADE_DETECTED AND NOT UPGRADINGPRODUCTCODE)"
    for set_action, ca_id, choice in (
        ("SetWriteRunData", "WriteRunValue", 'STARTWITHWINDOWS = "1"'),
        ("SetDeleteRunData", "DeleteRunValue", 'STARTWITHWINDOWS <> "1"'),
    ):
        cond = sets[set_action].get("Condition")
        assert cond == f'NOT REMOVE~="ALL" AND {choice} AND (CHOICECONFIRMED = "1" OR {fresh})'
        assert by_action[ca_id].get("Condition") == cond

        def allowed(*, installed, detected, upgrading, confirmed):
            return confirmed or (not installed and not detected and not upgrading)

        assert allowed(installed=False, detected=True, upgrading=False, confirmed=False) is False
        assert allowed(installed=False, detected=True, upgrading=False, confirmed=True) is True
        assert allowed(installed=False, detected=False, upgrading=False, confirmed=False) is True
        assert allowed(installed=True, detected=False, upgrading=False, confirmed=False) is False


def test_on_device_speech_ships_with_its_cpp_runtime():
    # ONNX Runtime needs msvcp140.dll and msvcp140_1.dll, which the embeddable
    # Python lacks; the build copies what the shipped modules import from the
    # Visual Studio redistributable, signed by Microsoft, and both scripts run
    # the speech check with the bundled Python.
    assert 'foreach ($Must in @("msvcp140.dll", "msvcp140_1.dll"))' in SCRIPT
    assert "/dependents" in SCRIPT and "Microsoft.VCRedistVersion.default.txt" in SCRIPT
    assert "$Why = Test-MicrosoftSigned $Src" in SCRIPT
    assert '& $Python -I -B (Join-Path $Here "speech-check.py")' in SCRIPT
    assert '& $Python -I -B (Join-Path $PSScriptRoot "speech-check.py")' in CHECK
    assert '"brain\\python\\msvcp140.dll", "brain\\python\\msvcp140_1.dll"' in CHECK
    check = (PKG / "speech-check.py").read_text(encoding="utf-8")
    assert "import onnxruntime" in check and "import onnx_asr" in check and "import numpy" in check
    assert '"msvcp140.dll", "msvcp140_1.dll"' in check


def test_ci_and_release_install_check_and_remove_the_msi():
    for name, text in WORKFLOWS.items():
        job = re.search(r"(?ms)^  msi:\n(.*?)(?=^  [\w-]+:\n|\Z)", text).group(1)
        assert job.index("build-msi.ps1") < job.index("check-msi.ps1"), name
    for needle in (
        'DisplayName -ceq "Heffy"',
        "Start Menu\\Programs\\Heffy.lnk",
        '$Want = Join-Path $InstallDir "bin\\heffy.exe"',
        "/qn",
        "/l*v",
        "-notin @(0, 3010, 1641)",
        "still lists Heffy after uninstall",
        "is still there after uninstall",
        "import heffy.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities",
    ):
        assert needle in CHECK, needle


def test_only_what_the_brain_runs_is_shipped():
    for name in ('"setuptools"', '"_distutils_hack"', '"distutils-precedence.pth"', '"pythonwin"', '"win32comext"'):
        assert name in SCRIPT, name
    assert '$Win32Keep = @("win32api.pyd", "win32job.pyd", "_win32sysloader.pyd")' in SCRIPT
    # The build proves the pruned pywin32 still loads what mcp imports.
    assert "import pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities" in SCRIPT
    prune = SCRIPT.index("$Win32Keep")
    assert prune < SCRIPT.index("import pywintypes, win32api") and prune < SCRIPT.index("-m compileall")


def test_mcp_needs_no_more_of_pywin32_than_is_kept():
    import mcp

    utilities = Path(mcp.__file__).parent / "os" / "win32" / "utilities.py"
    imported = set(re.findall(r"^\s*import (\w+)", utilities.read_text(encoding="utf-8"), re.M))
    pywin32 = {m for m in imported if m.startswith(("win32", "pywin", "pythoncom"))}
    assert pywin32 == {"pywintypes", "win32api", "win32con", "win32job"}


def test_the_lock_tool_reads_and_writes_utf8():
    # The Windows build runs check-lock and check-report, where the default
    # encoding is the ANSI code page.
    tool = (ROOT / "scripts/dmg_brain.py").read_text(encoding="utf-8")
    calls = re.findall(r"\.(?:read|write)_text\((.*)", tool)
    assert len(calls) >= 8
    for call in calls:
        assert 'encoding="utf-8"' in call, call


def test_the_readme_check_names_the_released_file_and_fails_closed():
    # U3-9: the README's hash check must name the file the release publishes,
    # and every failure (no file, no line, two lines, another hash) is STOP;
    # the attestation must come from the release workflow itself.
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    released = re.search(r"out/(Heffy-windows-x64\.msi)", WORKFLOWS["release.yml"]).group(1)
    (snippet,) = re.findall(r"```powershell\n(\$f = .*?)```", readme, re.S)
    assert f'$f = "{released}"' in snippet
    assert "Test-Path -LiteralPath $f" in snippet and "$line.Count -eq 1" in snippet
    assert "if ($hash -and $line.Count -eq 1 -and" in snippet
    assert snippet.count('"OK: matches SHA256SUMS"') == 1
    assert (
        f"gh attestation verify {released} --repo arcticloud/heffy "
        "--signer-workflow arcticloud/heffy/.github/workflows/release.yml" in readme
    )
    # Windows readers are sent to this repository's releases, not upstream's.
    for line in readme.splitlines():
        if "Windows" in line and "/releases" in line:
            assert "walidboulanouar/heffy/releases" not in line, line


def test_cleanup_uses_only_checker_made_paths_and_verifies_before_pass():
    # Sol findings 1 and 4 on PR #64: the elevated checker never deletes a
    # path read from the standard-user trace; it removes the temporary
    # profile by SID, keeps the launcher admin-owned and read-only for the
    # test account, and reports PASS only after cleanup proved the account
    # and its profile are gone.
    assert "Remove-Item -LiteralPath $script:SelfTestHome" not in CHECK
    assert "Get-CimInstance Win32_UserProfile | Where-Object { $_.SID -eq $sid }" in CHECK
    assert "Remove-CimInstance -InputObject $ProfileInfo -Confirm:$false -ErrorAction Stop" in CHECK
    assert 'icacls.exe $AppHome /grant "$($script:SelfTestUser):(OI)(CI)M"' in CHECK
    assert "icacls.exe $ScriptDir /grant" in CHECK and ":(OI)(CI)RX" in CHECK
    assert "Get-LocalUser -Name $User -ErrorAction Stop" in CHECK
    assert "net user $User /delete *> $null" not in CHECK and "net user $script:SelfTestUser /delete *>" not in CHECK
    tail = CHECK[CHECK.rindex("} finally {") :]
    assert "Remove-SelfTestUser" in tail
    assert tail.index("Remove-SelfTestUser") < tail.index('"install check: PASS"')


def test_uninstall_waits_for_the_recorded_app_and_brain_pids():
    # Sol finding 3 on PR #64: record both process identities, require both
    # to be alive immediately before the uninstall, and check those exact
    # PIDs are gone afterwards (not just any heffy.exe or python.exe).
    assert "$SelfTestPids" in CHECK and "$BrainPids" in CHECK
    before = CHECK.index('Write-Host "uninstall, with the app and its brain running"')
    uninstall = CHECK.index('$Code = Invoke-Msiexec @("/x"')
    assert "Get-Process -Id $ProcId -ErrorAction SilentlyContinue" in CHECK[before:uninstall]
    after = CHECK[uninstall:]
    assert "Get-Process -Id $_ -ErrorAction SilentlyContinue" in after
    assert after.index("$SelfTestPids") < after.index('throw "the uninstall did not end heffy.exe')
