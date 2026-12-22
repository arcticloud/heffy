"""Safety gate: allow / confirm / deny every command before it runs.

Order of checks:
1. Hard deny rules (dangerous shell text, typing into a terminal like `sudo`,
   a typed Heffy agent with its checks off). Typing a Heffy command
   that starts an agent asks.
2. Always-confirm rules (key combos that delete files, quit an app or close
   a window or tab, send shortcuts, typed text with a line break: it presses Return mid-text, which can send
   a message).
3. Decider `risk` score for mutating commands, with a timeout; the offline
   heuristic answers if the decider is slow or fails. The question asks only
   about irreversible, high-risk actions: sending a message or email,
   deleting, purchases and payments, entering credentials. Everything else
   (holds, drags, pastes, ordinary clicks and typing) runs
   without a prompt.
4. Floor: a target element whose own name is a risky word (button "Delete
   selected", "Send", "Submit", "Pay") asks even on a low score, since the
   decider's score for the same press varies from call to call. The brain
   passes what the action lands on (`targets`): the table element under a
   pixel click, a drop or the pointer for hold/release mouse, and the
   focused element for Space and Return. A button in a dialog whose text is
   risky asks too, unless it backs out (Cancel). Without a table only the
   score and the client-reported focus apply.
   Return, Control+M or Control+J into a terminal (terminal_of: the
   program, app or role the client reports, or a terminal name) asks before
   anything else, and its confirmation shows the line it runs. On Windows a
   Return on a focused element that is not a control the gate can read
   ("text", "group", "window") asks too, and so does `open` of a shell,
   script host or system tool (opens_shell). Windows shortcuts that open
   Start, the Quick Link menu or File Explorer get the same floor.
A low risk score never overrides rules 1-2 or the floor.

Fast path (`fast_path=True`, the default): a first tier that answers in
only for what cannot send, delete, pay or sign in. It applies after rules 1-2
and only to element commands on an ordinary named text field (text field or
search field) of the accessibility table:
- `press #N` on it, which only moves focus;
- `type #N "..."` of one plain line into it.
Pixel clicks and pixel typing never take it. Never with a key or mouse
button held (chords), never for text with a line break, control or format
character, never for text areas (documents, terminals, editors), combo
boxes, password fields, unnamed elements, elements in a dialog, or a name,
label, placeholder, help or id that `fast_name_ok` does not clear (a risk
word, a credential, payment, identity or recovery stem in any language of
the lists, digits, or a script it does not cover). The name floor must be
empty too. Everything else takes the normal path.

`confirmations=False` (the user turned confirmations off) turns every
`confirm` into `allow`, except quit and close shortcuts (CLOSE_COMBOS) and a
Return into a terminal, which still ask; deny rules still apply.

`platform` is the client's OS (session.create; None: the brain's own OS).
On Windows and Linux, Shift+Delete confirms and ctrl navigation combos skip
the risk check; the Windows shell deny rules apply to a Windows client.

In dry-run nothing is injected, so `confirm` verdicts are reported as
"would ask" and the run continues. In live mode the user is asked in the
terminal and a missing answer counts as "no".
"""

from __future__ import annotations

import asyncio
import bisect
import math
import re
import time
import unicodedata
from dataclasses import dataclass, replace
from urllib.parse import unquote_plus, urlsplit
from typing import Awaitable, Callable, Iterable, Sequence

from ..commands import (
    Command,
    command_element,
    describe_command,
    element_describe,
    element_dialog,
    element_name,
    element_names,
    quote,
)
from ..decide import base as q
from ..decide.base import Answer, Decider, MalformedDecision
from ..decide.local import (
    BACKS_OUT,
    LocalDecider,
    click_only,
    explicit_credential,
    harmless_lead,
    normalize,
    readings,
    risky,
    risky_name,
    typed_message_field,
)
from ..platforms import resolve_platform
from ..types import Frame
from .terminal import ask_line

# Running a script straight from the network, however it is spelled:
# - piped into a shell later on the same line (`curl x | sh`, `| /bin/bash`,
#   `| tee f | sh`), also behind a wrapper (`| env -i sh`, `| xargs sh`,
#   `| nohup bash`, `| (sh)`, `| $SHELL`) or through output process
#   substitution (`curl x > >(sh)`, `curl -o >(bash) x`);
# - handed to a shell, eval or source through $(...), `...`, <(...) or zsh's
#   =(...), wherever the fetch sits inside it (`sh -c "$(curl x)"`,
#   `sh -c "$(echo; curl x)"`, `bash <(exec curl x)`, `zsh =(curl x)`).
# The shell name ends at a word boundary, so checking a download
# (`curl x | shasum`) is not denied. The pipe scan stops at a line break, so
# prose or a Markdown table that mentions curl and bash on different lines is
# not denied (a trailing `\` continues the line: normalize_for_deny joins it),
# and an empty pipe segment (`| curl | 8.4 | | bash |`, a one-line table) is
# not a pipe into bash.
# Cost: the pipe scan stops at the next curl/wget (whose own match covers the
# rest), and the substitution scan stops at the next shell word and skips
# whole $(...) groups, so text is not rescanned from many starts. The
# whitespace after the pipe is possessive (`\s*+`, Python 3.11+): the target
# never starts with whitespace, so giving some back cannot help, and without
# it `curl x | ` plus 1,991 spaces tried every split between this `\s*` and
# the target's own, about 0.7 s (now under 1 ms). The slowest input found
# (`sh$(` repeated, every group left open) takes about 10-12 ms at the
# 2,000-character `type` cap (Apple M-series, Python 3.11 and 3.13).
_SHELL = r"(?:(?:ba|z|da|k|a|c|tc|mk|ya)?sh|fish)\b"
_FETCH = r"\b(?:curl|wget)\b"
# Script interpreters. After a pipe they run the fetched text when they read
# their program from stdin: no argument at all (`curl x | python3`, `|
# perl`, `| osascript`), or a stdin marker after the options (`-`,
# `/dev/stdin`, `/dev/fd/0`, also after `--`), whatever follows it: the
# installers' `curl -sSL x | python3 - --version 1.8.0`, `| perl -
# App::cpanminus`, `| pwsh -NoProfile -`. An inline program (-c, -e, -m,
# -r, -Command, -File) or a script file makes the fetched text data
# (`curl x | python3 -m json.tool`, `curl x | python3 parse.py`, `curl x |
# perl -pe 's/a/b/'`). A bare interpreter counts only at the end of the
# command (end of line, `;`, `&`, `&&`, `)`), never before `|` or `>`, so a
# Markdown table (`| curl | python |`) or prose (`curl | python3 >= 3.11`)
# is not a pipe into Python.
_INTERP = r"(?:python[0-9.]*|perl[0-9.]*|ruby|node(?:js)?|php[0-9.]*|osascript)\b"
_PS = r"(?:pwsh|powershell)(?:\.exe)?\b"
_STDIN = r"(?:-|/dev/stdin|/dev/fd/0|/proc/self/fd/0)(?=\s|$|[;&|)])"
_END = r"(?=\s*+(?:[;&|)#\r\n]|[0-9]*+>(?!=)|$))"
_STDIN_INTERP = (
    rf"{_INTERP}(?:\s++(?:-(?![a-z0-9]*[cemrp])[a-z0-9]++|--(?!eval|print|command)[\w-]++))*+"
    rf"(?:(?:\s++--)?\s++{_STDIN}|{_END})"
    rf"|{_PS}(?:\s++-(?!(?:c|command|commandwithargs|cwa|e|ec|encodedcommand|f|file)\b)\w++"
    r"(?:\s++(?!-)[^\s;&|()<>]++)?)*+"
    rf"(?:\s++(?:-(?:c|command|f|file)\s++)?{_STDIN}|{_END})"
)
# Programs that run the command after them: `| env -i sh`, `| xargs -0 sh -c`,
# `| arch -arm64 sh`, `| flock /tmp/l sh`.
_WRAP = (
    r"(?:env|command|exec|nohup|xargs|busybox|nice|setsid|time|stdbuf|timeout|sudo|doas|"
    r"caffeinate|unbuffer|arch|ionice|chrt|flock)"
)
_PIPE = r"(?<!\|)(?<!\|\s)\|(?!\|)&?"
# The path before a wrapper or shell: anything up to its last /, except
# whitespace and shell operators (`~/sh`, `a@b/sh`, `$HOME/bin/bash`, a soft
# hyphen inside a directory name).
_PATH = r"[^\s|;&()<>`]*/"
# What runs the fetched text, after any number of opening brackets (`|
# ((sh))`): a shell, "$SHELL", an interpreter reading stdin, `source
# /dev/stdin`, a quoted path with spaces ("/my dir/sh"), or a substitution
# that names a shell (`` `which sh` ``, `$(command -v bash)`); and a
# command name that is a glob (`/bin/s?`, `/bin/[b]ash`), right after the
# pipe or after a wrapper and its options, numbers and paths (`| nohup
# /bin/s?`, `| flock /l /bin/s?`), not after another word (`| xargs ls
# *.txt`).
_TARGET = (
    r"(?:[({]\s*+)*+"
    rf"(?:(?:(?:{_PATH})?{_WRAP}\b[^|;&()\r\n]*?\s)?"
    rf"(?:(?:{_PATH})?{_SHELL}|[\"']?\$\{{?SHELL\b"
    r"|(?:source|\.)\s++(?:/dev/stdin|/dev/fd/0|/proc/self/fd/0|-)(?=\s|$|[;&|)])"
    rf"|\"[^\"\r\n]*/{_SHELL}\"|'[^'\r\n]*/{_SHELL}'"
    rf"|(?:`|\$\()[^`)|;&\r\n]*?\b{_SHELL})"
    rf"|(?:(?:{_PATH})?{_WRAP}\b(?:\s++(?:-[^\s]++|[0-9.]++|(?!-)[^\s/|;&()]*+/[^\s]*+))*\s++)?"
    rf"(?:{_PATH})?[\w.-]*+(?:[?*]|\[[^\]\s/]++\])[\w.?*\[\]-]*+(?=\s|$|[;&|)]))"
)
# An interpreter reading stdin after a pipe from a fetch that has an
# argument of its own (`curl x | ruby`, not the prose `curl or wget | ruby`).
_INTERP_TARGET = (
    r"(?:[({]\s*+)*+"
    rf"(?:(?:{_PATH})?{_WRAP}\b[^|;&()\r\n]*?\s)?(?:{_PATH})?(?:{_STDIN_INTERP})"
)
_OPEN = r"(?:\$\(|<\(|(?<![\w\]])=\(|`)"
_STARTER = rf"(?:\b{_SHELL}|\beval\b|\bsource\b|(?:^|(?<=[\s;&|(]))\.(?=\s))"
# An interpreter whose program is the fetch: a substitution as its first
# argument after options, or as the program of -c, -e, -r, -Command
# (`python3 <(curl x)`, `python3 -c "$(curl x)"`, `node -e "$(curl x)"`),
# also fed to stdin, the program it reads with no script argument
# (`python3 <<< "$(curl x)"`, `python3 - < <(curl x)`), as for shells.
# `python3 -m json.tool <(curl x)` and `python3 parse.py <(curl x)` read the
# fetch as data, and so does `python3 parse.py < <(curl x)`.
# Blanks or a redirection come before the substitution, so the closing `
# of inline code (`python3` and curl) opens nothing.
# Not right after "-": an option token (`-python3`) is never a start, so
# one start's options never run over the next (`python3 -` repeated grew
# with the square of the length).
_INTERP_RUNS = rf"(?<!-)\b(?:{_INTERP}|{_PS})(?:\s++-[\w-]++)*+(?:\s++-(?=\s))?(?:\s*+(?:<<<|<)\s*+|\s++)[\"']?{_OPEN}[^)`]*?{_FETCH}"
# Between the shell word and the substitution: no ; & | or line break outside
# a $(...) group, and no second shell word (its own match starts there).
_BETWEEN = (
    rf"(?:(?!{_OPEN}|{_STARTER})[^;&|\r\n]"
    r"|(?:\$\(|<\(|(?<![\w\]])=\()[^)]*+\)|`[^`]*+`)*?"
)
_REMOTE_SCRIPT = (
    rf"{_FETCH}(?:(?!{_FETCH})[^\r\n])*?(?:{_PIPE}|>\()\s*+{_TARGET}"
    rf"|{_STARTER}{_BETWEEN}{_OPEN}[^)`]*?{_FETCH}"
    rf"|{_FETCH}\s++[^|\s](?:(?!{_FETCH})[^\r\n])*?(?:{_PIPE}|>\()\s*+{_INTERP_TARGET}"
    rf"|{_INTERP_RUNS}"
)
DENY_TEXT = re.compile(
    r"(rm\s+-[a-z]*r[a-z]*f|rm\s+-[a-z]*f[a-z]*r|\bsudo\b|\bmkfs\b|\bdd\s+if=|:\(\)\s*\{|"
    rf"{_REMOTE_SCRIPT}|\bdiskutil\s+erase|csrutil\s+disable)",
    re.I | re.M,
)
# Match command positions (including shell wrappers and pipelines) instead
# of blocking ordinary prose such as "please format the report". The path
# before the command is anything up to its last \ or /, except whitespace,
# shell operators, quotes and a colon after the drive (`%windir%\x\del`, a
# soft hyphen in a folder name; a URL such as https://e.x/del is not a path),
# and may start at a PowerShell environment variable (`$env:windir\system32\del`,
# `${env:windir}\del`).
# A shell is cmd, powershell or pwsh (also quoted or at a quoted path:
# `"C:\Windows\System32\cmd.exe" /c del`), %COMSPEC% or $env:ComSpec, with
# switches attached or apart (`cmd/c del`, `cmd /s/c del`, `cmd /v:on /c
# del`). A switch is never one of the command words, so `cmd /c /del x`
# reads /del as a path to del. The switches and the whitespace after them
# are possessive: what follows never starts with whitespace, so `cmd` plus
# 1,996 spaces, or `cmd/c` repeated, cannot try every split (they once took
# about 0.5 s).
# Invoke-Expression may take its argument in parentheses (`iex(iwr x)`,
# `IEX(New-Object Net.WebClient).DownloadString(x)`) or follow an assignment
# (`$x = iex (irm x)`), and a script block made from text runs it
# (`& ([scriptblock]::Create((irm x)))`).
_WIN_COMMANDS = (
    r"(?:del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher|remove-item|ri|rm|clear-disk|"
    r"initialize-disk|format-volume|remove-partition|remove-volume|stop-computer|restart-computer|stop-process|"
    r"invoke-expression|iex|format|sc|reg|vssadmin|wmic)(?:\.exe|\.com)?\b"
)
# PowerShell reads a switch after -, / or a dash look-alike (en dash, em
# dash, horizontal bar). Some of its switches take a value
# (`-ExecutionPolicy Bypass`, `-w hidden`, `-Verb RunAs`); only those take
# one here, so in `-File build.ps1 -e prod` the -e belongs to the script.
_PS_DASH = "[-/–—―]"
_PS_VALUED = (
    r"(?:ep|ex\w*+|w\w*+|v\w*+|o\w*+|if|inp\w*+|psc\w*+|config\w*+|custom\w*+|settings\w*+)"
    r"""\s++(?:"[^"\r\n]*+"|'[^'\r\n]*+'|[^\s;&|()<>"'/-][^\s;&|()<>"']*+)"""
)
# A shell's name right after - or / is a switch, not the shell (`-cmd -cmd
# ...` started a scan of every later switch from each name, S1 review, F11).
# Between a shell and its switches may stand what Start-Process passes on:
# quotes, commas and @( (`Start-Process cmd -ArgumentList '/c del x'`,
# `saps powershell @('-c', 'Remove-Item x')`).
_ARGS_SEP = r"""[\s'",@(]"""
_WIN_SHELL = (
    r"(?:(?:(?<![-/])\b(?:cmd|powershell|pwsh)(?:\.exe)?|%comspec%|\$env:comspec\b|\$\{env:comspec\})\"?"
    rf"(?:(?:{_ARGS_SEP}*+(?:-{_PS_VALUED}|[/-](?!{_WIN_COMMANDS})[\w:]++))++\s*+"
    rf"|(?:{_ARGS_SEP}*+[/-][\w:]++)++\s++|\s++))"
)
# Start-Process (also saps, and cmd's start) as the command starts the
# program named after its own switches: -FilePath, -Verb RunAs, -WindowStyle
# Hidden, /b, /min, /d dir, a "title" (`start /b powershell -enc x`). Only
# as a command, so "please start rm work" in prose is not one.
# A command position may also hold invisible marks before the command
# (_INVISIBLE_MARKS), as in "\u200bdel C:\x".
_WIN_START_WORD = (
    r"""(?:start-process|saps|start)\b"""
    r"""(?:\s++(?:[-/](?:verb|wi\w*+|wo\w*+|cr\w*+|red\w*+|d)\s++(?:"[^"\r\n]*+"|'[^'\r\n]*+'|[^\s;&|()<>"'/-][^\s]*+)"""
    r"""|[-/][\w:]++|"[^"\r\n]*+"))*+\s++['"]?"""
)
_WIN_START = rf"(?:{_WIN_START_WORD})?"
# Start-Process or start also counts after cmd's @ (echo off for the line),
# an assignment ($p = Start-Process ...) and the cmd keywords do, call, else
# and if ... (for /l %i in (1,1,1) do start shutdown /s, if exist x start
# taskkill ...): there the start word itself is required.
_START_AFTER = r"(?:@|=\s*+|\b(?:do|call|else)\s++|\bif\s[^;&|\r\n]{0,256}?\s)"
# PowerShell with an encoded command, which nobody can read before it runs:
# -EncodedCommand in any shortened form (-e, -ec, -en ... -EncodedC), also
# quoted (-"enc") or with its value after a colon (-enc:x), after other
# switches and what Start-Process passes on. A quoted path to it may hold
# spaces ("C:\Program Files\PowerShell\7\pwsh.exe" -enc x).
_PS_ENCODED = rf"""{_PS_DASH}['"]?e(?:c|n(?:c(?:o(?:d(?:ed?\w*+)?)?)?)?)?['"]?(?=[\s'",:])"""
_PS_RUNS_ENCODED = (
    r"""(?:[a-z]:(?:[^"\r\n\\/:]*+[\\/])*+)?"""
    rf"""(?:powershell|pwsh)(?:\.exe)?['"]?{_ARGS_SEP}++"""
    rf"(?:(?!{_PS_ENCODED}){_PS_DASH}(?:{_PS_VALUED}|[\w:]++){_ARGS_SEP}++)*+{_PS_ENCODED}"
)
# Turning Microsoft Defender off or excluding paths from it: Set-MpPreference
# with a -Disable... switch (or its d... alias: -drtm) or an -Exclusion...
# list, and Add-MpPreference -Exclusion....
_DEFENDER_OFF = (
    r"(?:set|add)-mppreference\b[^;&|\r\n]*?\s[-–—―]"
    r"(?:d\w*+|exclusion\w*+)"
)
# Invisible marks, as regular expression escapes: the format characters
# decide/local.py drops (soft hyphen, zero-width characters, direction
# marks, variation selectors) and combining marks.
_INVISIBLE_MARKS = (
    r"\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u202a-\u202e"
    r"\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\u0300-\u036f\u1ab0-\u1aff\u1dc0-\u1dff\u20d0-\u20ff\ufe20-\ufe2f"
)
_MARKS = re.compile(f"[{_INVISIBLE_MARKS}]")
WINDOWS_DENY_TEXT = re.compile(
    rf"""(?:(?:^|[;&|({{'\r\n"]|{_WIN_SHELL})(?:\s|[{_INVISIBLE_MARKS}])*+{_WIN_START}"""
    rf"""|{_START_AFTER}{_WIN_START_WORD})"""
    r"""
        @?(?:(?:[a-z]:|\$env:\w++|\$\{env:\w++\})?[^\s;&|(){}<>'":]*[\\/])?
        (?:
            (?:del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher\s+/w|
               remove-item|ri|rm|clear-disk|initialize-disk|format-volume|remove-partition|
               remove-volume|stop-computer|restart-computer|stop-process|invoke-expression|iex)
               (?:\.exe)?(?=[\s/;"']|$)
          | (?:invoke-expression|iex)\s*+\(
          | \[scriptblock\]::create\s*+\(
          | format(?:\.com|\.exe)?\s+(?:[a-z]:|/)
          | sc(?:\.exe)?\s+delete\b
          | reg(?:\.exe)?\s+(?:delete|import|restore)\b
          | vssadmin(?:\.exe)?\s+delete\b
          | wmic(?:\.exe)?\s++shadowcopy\b[^;&|\r\n]*?\bdelete\b
          | """
    + _PS_RUNS_ENCODED
    + r"""
          | """
    + _DEFENDER_OFF
    + r"""
        )
      | =\s*+(?:invoke-expression|iex)(?=[\s(])""",
    re.I | re.X,
)
# main's WINDOWS_DENY_TEXT before the round-two Windows changes, kept as it
# was: tests check that the gate never denies less than it except where a
# Defender change asks or start sits inside a sentence.
WINDOWS_DENY_TEXT_V1 = re.compile(
    r"""(?:^|[;&|({'\r\n"]|(?:(?:\b(?:cmd|powershell|pwsh)(?:\.exe)?|%comspec%|\$env:comspec\b|\$\{env:c"""
    r"""omspec\})\"?(?:(?:[\s'",@(]*+(?:-(?:ep|ex\w*+|w\w*+|v\w*+|o\w*+|if|inp\w*+|psc\w*+|config\w*+|cu"""
    r"""stom\w*+|settings\w*+)\s++(?:"[^"\r\n]*+"|'[^'\r\n]*+'|[^\s;&|()<>"'/-][^\s;&|()<>"']*+)|[/-](?!"""
    r"""(?:del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher|remove-item|ri|rm|clear-"""
    r"""disk|initialize-disk|format-volume|remove-partition|remove-volume|stop-computer|restart-computer"""
    r"""|stop-process|invoke-expression|iex|format|sc|reg|vssadmin|wmic)(?:\.exe|\.com)?\b)[\w:]++))++\s"""
    r"""*+|(?:[\s'",@(]*+[/-][\w:]++)++\s++|\s++))|\b(?:start-process|saps|start)(?:\s++-f\w*+)?\s++['"]"""
    r"""?)\s*+"""
    "\n"
    r"""        @?(?:(?:[a-z]:|\$env:\w++|\$\{env:\w++\})?[^\s;&|(){}<>'":]*[\\/])?"""
    "\n"
    r"""        (?:"""
    "\n"
    r"""            (?:del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher\s+/w|"""
    "\n"
    r"""               remove-item|ri|rm|clear-disk|initialize-disk|format-volume|remove-partition|"""
    "\n"
    r"""               remove-volume|stop-computer|restart-computer|stop-process|invoke-expression|iex)"""
    "\n"
    r"""               (?:\.exe)?(?=[\s/;"']|$)"""
    "\n"
    r"""          | (?:invoke-expression|iex)\s*+\("""
    "\n"
    r"""          | \[scriptblock\]::create\s*+\("""
    "\n"
    r"""          | format(?:\.com|\.exe)?\s+(?:[a-z]:|/)"""
    "\n"
    r"""          | sc(?:\.exe)?\s+delete\b"""
    "\n"
    r"""          | reg(?:\.exe)?\s+(?:delete|import|restore)\b"""
    "\n"
    r"""          | vssadmin(?:\.exe)?\s+delete\b"""
    "\n"
    r"""          | wmic(?:\.exe)?\s++shadowcopy\b[^;&|\r\n]*?\bdelete\b"""
    "\n"
    r"""          | (?:powershell|pwsh)(?:\.exe)?['"]?[\s'",@(]++(?:(?![-/–—―]e(?:c|n(?:c(?:o(?:d(?:ed?"""
    r"""\w*+)?)?)?)?)?(?=[\s'",]))[-/–—―](?:(?:ep|ex\w*+|w\w*+|v\w*+|o\w*+|if|inp\w*+|psc\w*+|config\w*+"""
    r"""|custom\w*+|settings\w*+)\s++(?:"[^"\r\n]*+"|'[^'\r\n]*+'|[^\s;&|()<>"'/-][^\s;&|()<>"']*+)|[\w:"""
    r"""]++)[\s'",@(]++)*+[-/–—―]e(?:c|n(?:c(?:o(?:d(?:ed?\w*+)?)?)?)?)?(?=[\s'",])"""
    "\n"
    r"""          | (?:set|add)-mppreference\b[^;&|\r\n]*?\s[-–—―](?:d\w*+|exclusion\w*+)"""
    "\n"
    r"""        )"""
    "\n"
    r"""      | =\s*+(?:invoke-expression|iex)(?=[\s(])""",
    re.I | re.X,
)


def windows_deny_v1(text: str) -> bool:
    """windows_deny with WINDOWS_DENY_TEXT_V1."""
    if WINDOWS_DENY_TEXT_V1.search(text):
        return True
    return "^" in text and bool(WINDOWS_DENY_TEXT_V1.search(_CARET.sub("", _CMD_QUOTE_CARET.sub(r"\1", text))))


# Changes that lower Microsoft Defender's protection without turning it off
# ask on a Windows client: any other Set-MpPreference or Add-MpPreference
# (-MAPSReporting 0, -PUAProtection 0, -EnableControlledFolderAccess
# Disabled, -SubmitSamplesConsent NeverSend, the ...ThreatDefaultAction Allow
# switches, -AttackSurfaceReductionOnlyExclusions,
# -ControlledFolderAccessAllowedApplications), its registry policy keys
# through reg add, Set-ItemProperty or New-ItemProperty, its WMI or CIM class
# MSFT_MpPreference, and stopping or reconfiguring its service WinDefend.
WINDOWS_ASK_TEXT = re.compile(
    r"\b(?:set|add)-mppreference\b"
    r"|\breg(?:\.exe)?\s++add\b[^;&|\r\n]*windows\s*+defender"
    r"|\b(?:set|new)-itemproperty\b[^;&|\r\n]*windows\s*+defender"
    r"|\bmsft_mppreference\b"
    r"|\bsc(?:\.exe)?\s++(?:stop|config|delete)\s++windefend\b"
    r"|\b(?:stop|set|suspend)-service\b[^;&|\r\n]*\bwindefend\b"
    r"|\bnet(?:\.exe)?\s++stop\s++windefend\b",
    re.I,
)
DEFENDER_REASON = "changes Microsoft Defender's protection"


def _windows_search(rx: re.Pattern, text: str) -> bool:
    """rx on the raw text and again without cmd.exe's ^ escapes; then the
    same without invisible marks (_INVISIBLE_MARKS), which can sit inside a
    word: "c\u00adall start diskpart" reads as call start diskpart."""
    for t in (text, _MARKS.sub("", text)) if _MARKS.search(text) else (text,):
        if rx.search(t) or ("^" in t and rx.search(_CARET.sub("", _CMD_QUOTE_CARET.sub(r"\1", t)))):
            return True
    return False


# main's pattern without its Defender arm (WINDOWS_DENY_TEXT now has the
# Defender rules): Start-Process, saps and start anywhere, as main read
# them. windows_deny denies on it unless prose_start(text), so the gate is
# laxer than main only on start inside a sentence and on Defender changes
# that ask.
_DEFENDER_ARM_V1 = "\n          | (?:set|add)-mppreference\\b[^;&|\\r\\n]*?\\s[-–—―](?:d\\w*+|exclusion\\w*+)"
if WINDOWS_DENY_TEXT_V1.pattern.count(_DEFENDER_ARM_V1) != 1:
    raise RuntimeError("WINDOWS_DENY_TEXT_V1 lost its Defender arm")
# V1 predates the round-two fix for `-cmd -cmd ...` (S1 review, F11): a
# shell's name right after - or / is a switch, not the shell. The
# anywhere-reading keeps the same fix, or it scans every switch again from
# each name (quadratic: about 250 ms at 6,000 characters).
_SHELL_V1 = "(?:\\b(?:cmd|powershell|pwsh)(?:\\.exe)?"
if WINDOWS_DENY_TEXT_V1.pattern.count(_SHELL_V1) != 1:
    raise RuntimeError("WINDOWS_DENY_TEXT_V1 lost its shell arm")
WINDOWS_DENY_TEXT_ANYWHERE = re.compile(
    WINDOWS_DENY_TEXT_V1.pattern.replace(_DEFENDER_ARM_V1, "").replace(
        _SHELL_V1, "(?:(?<![-/])\\b(?:cmd|powershell|pwsh)(?:\\.exe)?"
    ),
    re.I | re.X,
)
# Characters prose may hold besides letters, digits and whitespace.
_PROSE_CHARS = frozenset(".,!?'-:\\/")
# Words after which start is a command, not prose: start itself, saps,
# Start-Process, PowerShell's return, throw and exit, cmd's call, do, else
# and if, and Git Bash's then, elif, time, exec, nohup, env, command and
# winpty.
_NOT_PROSE_BEFORE_START = frozenset(
    (
        "start",
        "saps",
        "start-process",
        "return",
        "throw",
        "exit",
        "call",
        "do",
        "else",
        "if",
        "then",
        "elif",
        "time",
        "exec",
        "nohup",
        "env",
        "command",
        "winpty",
    )
)


def _prose_word_before_start(word: str) -> bool:
    """The word before a start in prose: it holds a letter and, without
    trailing punctuation, is not one of _NOT_PROSE_BEFORE_START ("," "!"
    "." or a /x switch hold no letter)."""
    has_letter = any(ch.isalnum() and ch != "_" and not ch.isdecimal() for ch in word)
    return has_letter and word.rstrip(".,!?:'") not in _NOT_PROSE_BEFORE_START


def prose_start(text: str) -> bool:
    """start inside a sentence ("Please start rm work on the branch"), where
    main's start-anywhere rule denied: only letters and digits (any script),
    whitespace and . , ! ? ' - : \\ / once invisible marks are dropped and
    the long s and Kelvin sign read as s and k, no word `if`, and every start
    word on its own: after whitespace (not glued to a , ; = or other mark, as
    in ",start", which cmd runs) and after a word that holds a letter and is
    not a command keyword (`start start del`, `return start shutdown`,
    `then start x`, `, start x` and `. start x` stay commands)."""
    t = _MARKS.sub("", text).replace("\u017f", "s").replace("\u212a", "k")
    if not all(ch.isspace() or ch in _PROSE_CHARS or (ch.isalnum() and ch != "_") for ch in t):
        return False
    low = t.lower()
    if "if" in re.findall(r"[^\W_]+", low):
        return False
    words = low.split()
    found = False
    for k, word in enumerate(words):
        i = word.find("start")
        while i >= 0:
            end = i + 5
            if (i == 0 or not word[i - 1].isalnum()) and (end == len(word) or not word[end].isalnum()):
                found = True
                if i > 0 or k == 0 or not _prose_word_before_start(words[k - 1]):
                    return False
            i = word.find("start", end)
    return found


def windows_asks(text: str) -> bool:
    """WINDOWS_ASK_TEXT, read as windows_deny reads text."""
    return _windows_search(WINDOWS_ASK_TEXT, text)


# Two more Windows checks next to WINDOWS_DENY_TEXT; they only add denies.
# WINDOWS_DENY_COMMAND reads command positions the way cmd splits words
# (, ; = and switches attached to the shell), the value of `set NAME=` and a
# command after `call`; WINDOWS_DENY_LAUNCH reads shell launches from any
# powershell, pwsh, cmd or %COMSPEC% word. Both run on the raw text and on
# normalize_windows_for_deny's texts (windows_deny_texts).
# What runs: an optional drive and folder, then the command.
_WIN_COMMAND = r"""
        @?(?:(?:[a-z]:)?[\\/\w.-]*[\\/])?
        (?:
            (?:del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher\s+/w|
               remove-item|ri|rm|clear-disk|initialize-disk|format-volume|remove-partition|
               remove-volume|stop-computer|restart-computer|stop-process|invoke-expression|iex)
               (?:\.exe)?(?=[\s/;&"']|,(?=[a-z]:|[\\/.%"'])|$)
          | (?:invoke-expression|iex)\(
          | format(?:\.com|\.exe)?\s+(?:[a-z]:|/)
          | sc(?:\.exe)?\s+delete\b
          | reg(?:\.exe)?\s+(?:delete|import|restore)\b
          | vssadmin(?:\.exe)?\s+delete\b
          | (?:powershell|pwsh)(?:\.exe)?\s+(?:-\w+\s+)*-e(?:nc(?:odedcommand)?)?\s
        )"""
# The switches before the command read one way and are matched possessively:
# a switch never starts where the command could. A run of them also stops at
# a switch that is itself a shell word (/cmd, -pwsh): that word starts its own
# match with the same switches, so nothing is lost, and each switch is read
# once instead of once per earlier shell word. Without both, "/cmd " repeated
# to the type cap took about 60 ms.
# cmd also splits words at , ; and =, and reads a switch right after its
# name (`cmd/c del x`, `cmd,/c del x`).
# Besides those, a command position is the value of `set NAME=`: cmd runs it
# back with %NAME% (`set x=del&& call %x% C:\foo`). cmd's `call` may come
# before the command.
# Possessive: a run of whitespace, commas, semicolons or equals signs is read
# once. What follows (a switch, the command, or more whitespace that \s*+
# reads anyway) never starts with one of those characters, so giving one
# back never finds a match, and backtracking through a long run of U+2028
# after `powershell` took 44 ms at the type cap.
_WIN_GAP = r"""(?:[\s,;=]++|(?=/\w+\s))"""
WINDOWS_DENY_COMMAND = re.compile(
    r"""(?:^|[;&|({'\r\n"]|\b(?:cmd|powershell|pwsh)(?:\.exe)?"""
    + _WIN_GAP
    + r"""(?:(?![/-](?:cmd|powershell|pwsh)\b|"""
    + _WIN_COMMAND
    + r""")[/-]\w+\s+)*+"""
    r"""|\bset\s+(?:/[ap]\s+)?["']?[\w.#$@-]+=)\s*+(?:call\s+)?""" + _WIN_COMMAND,
    re.I | re.X,
)
# Shell launches WINDOWS_DENY_COMMAND does not see, in a second pattern so its
# deny set is untouched and the two together only add denies:
# - cmd started through %COMSPEC%, $env:ComSpec or ${env:ComSpec}, optionally
#   quoted (`%COMSPEC% /c del x`, `& $env:ComSpec /c rd /s /q x`), and cmd
#   switches with a value (`cmd /e:on /c del x`);
# - switches that take a value before the command (`powershell -w hidden
#   -ExecutionPolicy Bypass -Command Remove-Item x`, `-w:hidden`, `-w "hidden"`);
# - -EncodedCommand by any prefix PowerShell accepts (-e, -en, -enc, ...) or
#   its alias -ec, after any switches (`powershell -w hidden -enc ...`), from
#   any powershell or pwsh word: bare, at the end of a path (quoted, or under
#   %SystemRoot% or $PSHOME), and after start, call, if, for ... do or any
#   other command, not only at a command position.
# Switches start with -, / or a dash PowerShell also accepts (en dash, em
# dash, horizontal bar). Only switches that take a value (PowerShell's, and
# Start-Process -ArgumentList) take one; a value never starts a new switch or
# a command (`-ea del x` is -ea, then del). The switches read one way and are
# matched possessively, so they never backtrack. A run of them stops at a
# switch that is a shell word of its own kind (-pwsh, /cmd), which starts its
# own match with the same switches. Slowest input found at the
# 2,000-character type cap: see test_windows_launch_check_stays_fast_at_the_type_cap.
_WIN_DASH = "[-/–—―]"
_WIN_ENCODED = r"(?:ec|e(?:n(?:c(?:o(?:d(?:e(?:d(?:c(?:o(?:m(?:m(?:a(?:n(?:d)?)?)?)?)?)?)?)?)?)?)?)?)?)"
# PowerShell switches that take a value, by name, prefix or alias.
_WIN_VALUED = (
    r"(?:w\w*|ex\w*|ep|arg\w*|ve?|ver\w*|in(?:p\w*)?|if|o(?:ut\w*)?|of|conf\w*|psc\w*|"
    r"settings\w*|custom\w*|ea|cp)"
)


# The shell words each launch starts at.
_WIN_PS_WORD = r"""\b(?:powershell|pwsh)(?:\.exe)?["']?"""
_WIN_CMD_WORD = r"""(?:\bcmd(?:\.exe)?|%comspec%|\$\{?env:comspec\}?)["']?"""


def _win_last(shell: str) -> str:
    # A value that ends in this shell word ends the switch run.
    return rf"(?![^\s;&|]*?{shell}\s)"


def _win_valued(value: str, shell: str) -> str:
    r"""A value-taking switch and its value. Spaces and colons separate them,
    and the separator is read once, possessively: `pwsh -w` and 2,000 colons
    took about 70 ms when [\s:]+ and the value both matched a colon. The
    three readings a backtracking separator allowed are spelled out:
    - the value after the separator (`-w hidden`, `-w:hidden`, `-w : hidden`);
    - a separator ending in a colon gives it to a value run (`-w ::x`);
    - a colon that ends the separator's last colon run is the value, and
      what follows is the next switch or the command (`-Verb : -enc ...`).
    A value that ends in a shell word of this launch's kind (`-w "pwsh`)
    ends the run: that word starts its own match with the same switches."""
    return rf"""{_WIN_VALUED}
        (?:[\s:]++(?!{_WIN_DASH}|{_WIN_COMMAND}){_win_last(shell)}(?=\S){value}
          |[\s:]++(?<=[\s:]:){_win_last(shell)}[^\s;&|]*+
          |(?>[\s:]+:)(?=\s))"""


def _win_switches(value: str, shell: str, encoded: bool) -> str:
    # Possessive: once read, the switches are never read another way. A run
    # stops at a switch that is, or whose value ends in, a shell word of this
    # launch's kind (-pwsh, /cmd, -w:pwsh): that word starts its own match
    # with the same switches.
    other = rf"(?!{_WIN_ENCODED}(?:[\s:]|$))\w+" if encoded else r"\w+"
    return rf"""
    (?:(?!{_WIN_DASH}{shell}\s){_WIN_DASH}
        (?:{_win_valued(value, shell)}
         |{other}(?::{_win_last(shell)}[^\s;&|]*+)?)
    \s+)*+"""


_WIN_PLAIN_VALUE = r"[^\s;&|]++"
# A PowerShell value may also be quoted, spaces inside (`-w "hidden"`,
# `-ExecutionPolicy 'Bypass'`). The switches are read both ways, so a quote
# that is not a value (`-Version '/c rd x'`) still denies. A quoted value
# naming PowerShell is not read: that word starts its own match. Nor is one
# that opens with a switch: -ArgumentList '-enc ...' passes it on.
_WIN_QUOTED_VALUE = (
    r"""(?:"(?:(?!\b(?:powershell|pwsh)\b)[^"\r\n])*+"|'(?:(?!\b(?:powershell|pwsh)\b)[^'\r\n])*+')"""
    rf"(?:{_WIN_PLAIN_VALUE})?"
)
_WIN_PS_VALUE = rf"""(?!["']{_WIN_DASH})(?:{_WIN_QUOTED_VALUE}|{_WIN_PLAIN_VALUE})"""
# The encoded switch may open a quoted argument line
# (`Start-Process powershell -ArgumentList '-enc ...'`).
_WIN_PS_TAIL = rf"""(?:["']?{_WIN_DASH}{_WIN_ENCODED}[\s:]|\s*+{_WIN_COMMAND})"""
WINDOWS_DENY_LAUNCH = re.compile(
    # cmd and its switches (/c, /d, /s, /e, /e:on, /v:off, /t:0a), and
    # Start-Process's (-Verb RunAs, -ArgumentList '/c del x'), then the
    # command. A cmd value is never quoted: the quote of -ArgumentList
    # '/c del x' opens the command line.
    rf"""{_WIN_CMD_WORD}{_WIN_GAP}{_win_switches(_WIN_PLAIN_VALUE, _WIN_CMD_WORD, False)}\s*+{_WIN_COMMAND}
        |{_WIN_PS_WORD}\s++{_win_switches(_WIN_PLAIN_VALUE, _WIN_PS_WORD, True)}{_WIN_PS_TAIL}
        |{_WIN_PS_WORD}\s++{_win_switches(_WIN_PS_VALUE, _WIN_PS_WORD, True)}
            {_WIN_PS_TAIL}""",
    re.I | re.X,
)
# Cheap literal checks before the two patterns above, on each reading. A
# match of either pattern ends in a command word other than powershell or
# pwsh, or in an encoded-command switch, which starts with a dash or slash
# and e (-e, -ec, -enc, /e, -EncodedCommand ...): _WIN_COMMAND's PowerShell
# arm needs -e, and WINDOWS_DENY_LAUNCH ends in _WIN_COMMAND or in that
# switch. A match of WINDOWS_DENY_LAUNCH also holds a shell word. Without
# them the patterns are not run.
# Same flags as the patterns, so case folding (the long s, the Kelvin sign)
# reads the same. tests/test_gate_parity_fixture.py checks that every
# fixture text a pattern matches also passes its check.
WIN_COMMAND_WORD = re.compile(
    r"del|erase|rd|rmdir|deltree|diskpart|shutdown|taskkill|bcdedit|cipher|remove-item|ri|rm|clear-disk|"
    r"initialize-disk|format-volume|remove-partition|remove-volume|stop-computer|restart-computer|"
    r"stop-process|invoke-expression|iex|format|sc|reg|vssadmin|[-/–—―]e",
    re.I,
)
WIN_SHELL_WORD = re.compile(r"cmd|comspec|powershell|pwsh", re.I)
# A cmd variable, %name% or %name:~0,0%, and with delayed expansion !name!.
_WIN_VARS = (r"%[A-Za-z_][\w#$@.{}()-]*+(?::[^%\r\n]*+)?%", r"![A-Za-z_][\w#$@.{}()-]*+(?::[^!\r\n]*+)?!")
_WIN_SPLIT_VAR = re.compile("|".join(rf"(?<=[A-Za-z]){v}|{v}(?=[A-Za-z])" for v in _WIN_VARS))
# A command name built from strings and run by the call operator & or the
# dot: & ('Remove'+'-Item') runs Remove-Item.
_PS_STRING = r"""(?:'([\w./-]*+)'|"([\w./-]*+)")"""
_PS_BUILT_CALL = re.compile(rf"""[&.]\s*+\(\s*+({_PS_STRING}(?:\s*+\+\s*+{_PS_STRING})++)\s*+\)""")


def _ps_built_name(match: re.Match[str]) -> str:
    return "& " + "".join(a or b for a, b in re.findall(_PS_STRING, match.group(1)))


def normalize_windows_for_deny(text: str, expand: bool = False) -> str:
    """Undo cmd caret (^) and PowerShell backtick (`) escapes and quote
    splitting for the Windows deny check only; backslashes stay, as they are
    path separators. The gate checks the raw text too, so this only adds denies.
    With expand, also read a command name built from strings and run with
    & or . (`& ('Remove'+'-Item')`) and drop cmd variables inside a word: windows_deny_texts checks that as a third text,
    as it can also remove what made a deny (a %COMSPEC% touching a word)."""
    # cmd joins the next line on after a caret at the end of a line (d^ then
    # el on the next line runs del); a PowerShell backtick there continues
    # the command like a space.
    out = re.sub(r"\^\r?\n", "", text)
    out = re.sub(r"`\r?\n", " ", out)
    if expand:
        out = _PS_BUILT_CALL.sub(_ps_built_name, out)
    # Quotes inside or around a bare word vanish: d"e"l, d""el and 'del' run del.
    out = re.sub(r"""(['"])([\w./-]*)\1""", r"\2", out)
    # cmd drops a caret and PowerShell a backtick before a letter: d^el, Re`move-Item.
    # A caret right after a quote or a slash is a regular expression's anchor
    # (grep "^del", s/^del //) and stays, as in windows_deny, except after
    # cmd /c ", whose quotes cmd strips (cmd /c "^del x").
    out = _CMD_QUOTE_CARET.sub(r"\1", out)
    out = re.sub(r"(?<![\"'/])\^(?=[A-Za-z0-9_.-])|`(?=[A-Za-z0-9_.-])", "", out)
    # A variable inside a word splits it: cmd expands d%x%el (x empty, or a
    # :~0,0 substring) and, with delayed expansion, d!x!el to del. Only a
    # variable touching a letter goes, so %COMSPEC% /c stays for the launch check.
    return _WIN_SPLIT_VAR.sub("", out) if expand else out


def windows_deny_texts(text: str) -> tuple[str, ...]:
    """The texts the Windows deny patterns read: raw, normalized, and
    normalized with strings joined and variables dropped, each once (a text
    equal to an earlier one gives the same answer, so it is not read again:
    at the type cap that halves the time on text with nothing to undo)."""
    normalized = normalize_windows_for_deny(text)
    expanded = normalize_windows_for_deny(text, expand=True)
    return tuple(dict.fromkeys((text, normalized, expanded)))


# cmd.exe drops a ^ before a character: `cmd /c ^del`, `d^el` run del. A ^
# right after a quote or a slash is a regular expression's start anchor
# (grep "^del", findstr "^rm ", Select-String '^rd ', s/^del //), not an
# escape, and stays. After a bracket it is cmd's (`(^del x)` runs del).
_CARET = re.compile(r"(?<![\"'/])\^")
# cmd /c "^del x": cmd strips the quotes around the /c or /k command, then
# reads the ^ as an escape.
_CMD_QUOTE_CARET = re.compile(r"(/[cCkK]\s*+\")\^")


def _windows_caret_reading(text: str) -> str:
    """Public #607's reading: caret and backtick line ends become a space,
    quotes around a bare word go, every cmd ^ goes (as _CARET drops it) and
    a PowerShell backtick before a letter goes. It drops a ^ that
    normalize_windows_for_deny keeps (`rd^ x`, ^`del), so WINDOWS_DENY_TEXT
    reads it as one more text; the other readings stay, so it only adds denies."""
    out = re.sub(r"[\^`]\r?\n", " ", text)
    out = re.sub(r"""(['"])([\w./-]*)\1""", r"\2", out)
    out = _CARET.sub("", _CMD_QUOTE_CARET.sub(r"\1", out))
    return re.sub(r"`(?=[A-Za-z0-9_.-])", "", out)


def windows_deny(text: str) -> bool:
    """WINDOWS_DENY_TEXT on the raw text, and again without cmd.exe's ^
    escapes, as the Unix check drops a backslash before a letter, and the
    same without invisible marks (_windows_search); or main's start-anywhere
    reading (WINDOWS_DENY_TEXT_ANYWHERE) unless start sits in prose. Then
    WINDOWS_DENY_TEXT on _windows_caret_reading, and WINDOWS_DENY_COMMAND and
    WINDOWS_DENY_LAUNCH on windows_deny_texts: these only add denies."""
    if _windows_search(WINDOWS_DENY_TEXT, text) or (
        _windows_search(WINDOWS_DENY_TEXT_ANYWHERE, text) and not prose_start(text)
    ):
        return True
    # A caret reading equal to the text, or to the text without ^ escapes,
    # was read above (_windows_search); it is not read again.
    if any(ch in text for ch in "^`'\""):
        caret = _windows_caret_reading(text)
        read = (text, _CARET.sub("", _CMD_QUOTE_CARET.sub(r"\1", text)))
        if caret not in read and WINDOWS_DENY_TEXT.search(caret):
            return True
    return any(
        WIN_COMMAND_WORD.search(t)
        and (WINDOWS_DENY_COMMAND.search(t) or (WIN_SHELL_WORD.search(t) and WINDOWS_DENY_LAUNCH.search(t)))
        for t in windows_deny_texts(text)
    )


# Windows download-and-run (S1), a second net behind the terminal Return
# floor (a deny list is never complete). Kept apart from WINDOWS_DENY_TEXT,
# whose pattern the Rust gate compiles as it is (pypatterns.rs).
# PowerShell's fetchers, and curl and wget, which PowerShell 5 reads as
# Invoke-WebRequest.
_WIN_FETCH = (
    r"(?:\b(?:irm|iwr|invoke-webrequest|invoke-restmethod|start-bitstransfer|curl|wget)(?:\.exe)?+\b"
    r"|\bnew-object\s++(?:-typename\s++)?(?:system\.)?net\.webclient\b"
    # S1 review, F10: [Net.WebClient]::new(), HttpClient, a WebClient by any
    # other construction.
    r"|\b(?:system\.)?net\.(?:webclient|http\.httpclient)\b)"
)
# What runs text it reads on stdin, after a pipe: PowerShell or an interpreter
# reading its program from stdin (_STDIN_INTERP: `| powershell -`, `| pwsh
# -NoProfile -`, `| python`), cmd with no command of its own, iex,
# Invoke-Command, and a script block that calls or dot-sources what comes
# down the pipe (`| % { & $_ }`, `| ForEach-Object { iex $_ }`).
_WIN_PIPE_RUNS = (
    r"(?:[({]\s*+)*+(?:[\w.:$%{}~-]*+[\\/])?"
    rf"(?:{_STDIN_INTERP}|cmd(?:\.exe)?{_END}|(?:iex|invoke-expression|invoke-command|icm)\b"
    r"|(?:%|foreach-object|foreach)\s*+\{[^{}|\r\n]*?(?:&|\biex\b|invoke-expression|invoke-command|\.\s++\$)"
    # S1 review, F10: cmd with switches only (`| cmd /q`, `| cmd /k`), the py
    # launcher, WSL (its shell reads the pipe), an interpreter whose -c
    # program reads stdin.
    rf"|cmd(?:\.exe)?(?:\s*+/[a-z](?::\w++)?)++{_END}"
    rf"|py(?:\.exe)?(?:\s++-[\d.]++)?(?:\s++-)?{_END}"
    r"|wsl(?:\.exe)?\b"
    rf"|{_INTERP}[^|&\r\n]*?\bstdin\b)"
)
# A fetch whose output is run: piped into one of the above later on the same
# line (the scan stops at the next fetch, whose own match covers the rest),
# or handed as the program to PowerShell, cmd, an interpreter or the call
# operator through ( ), $( ) (`powershell -c (irm x)`, `& (irm x)`,
# `python -c "$(irm x)"`).
# The fetch has an argument of its own, as in the Unix rule (`irm x`, not
# the Markdown table `| installer | curl | python |`), or is a WebClient's
# Download call; an empty pipe segment is no pipe (_PIPE).
_WIN_FETCH_ARG = (
    r"(?:\b(?:irm|iwr|invoke-webrequest|invoke-restmethod|start-bitstransfer|curl|wget)(?:\.exe)?+\s++[^|\s]"
    r"|\bnet\.(?:webclient|http\.httpclient)\b[^|\r\n]{0,60}?\.\s*+(?:download|get)\w)"
)
_WIN_FETCH_PIPED = rf"{_WIN_FETCH_ARG}(?:(?!{_WIN_FETCH})[^\r\n])*?{_PIPE}\s*+{_WIN_PIPE_RUNS}"
# A switch is never the name of a shell or interpreter itself: `/cmd /cmd ...`
# would otherwise scan every later switch again from each start (S1 review,
# F11).
_WIN_SWITCH = r"(?:\s++[-/](?!(?:cmd|powershell|pwsh|wscript|cscript|python|perl|ruby|node|php)\b)[\w:-]++)"
_WIN_FETCH_SUBST = (
    rf"(?:(?<![\w-])(?:{_PS}|cmd(?:\.exe)?|{_INTERP}|wscript|cscript){_WIN_SWITCH}*+\s*+"
    r"|(?:^|(?<=[\s;|({]))[&.]\s*+)"
    rf"[\"']?\$?\(\s*+\[?\s*+{_WIN_FETCH}"
)
# The classic download-and-run tools, each with what makes it fetch or run
# remote code. The scan after the tool's name stops at the end of its command
# (; & | or a line break) and at the next mention of the same tool, so a
# repeated name is not scanned again from every start.
# Each is told by the shape of its arguments, not by a URL anywhere after its
# name (S1 review, F10: "rundll32 is often abused, see https://..." was
# refused): certutil and regsvr32 with a switch first, rundll32 with a
# dll,entry first argument or a script or share target, bitsadmin with a
# transfer verb and a URL, msiexec with a URL or share as its package.
_WIN_LOLBINS = (
    r"\bcertutil(?:\.exe)?\s++(?=[-/])(?:(?!certutil)[^\r\n;&|])*?"
    r"(?:[-/]urlcache\b|[-/]verifyctl\b|https?:|ftp:|\\\\)"
    r"|\bmshta(?:\.exe)?\s++[\"']?(?:https?:|ftp:|file:|javascript:|vbscript:|about:|\\\\)"
    r"|\bregsvr32(?:\.exe)?\s++(?=[-/])(?:(?!regsvr32)[^\r\n;&|])*?"
    r"(?:[-/]i:\s*+[\"']?(?:https?:|ftp:|\\\\)|\bscrobj\.dll\b)"
    r"|\brundll32(?:\.exe)?\s++[\"']?(?:javascript:|vbscript:|\\\\|(?=[^\s,;&|]*+,)(?:(?!rundll32)[^\r\n;&|])*?"
    r"(?:\burl\.dll\b|\bieframe\.dll\b|\bshdocvw\b|\bmshtml\b|\bzipfldr\b|javascript:|vbscript:|https?:|ftp:|\\\\))"
    r"|\bbitsadmin(?:\.exe)?\b(?=(?:(?!bitsadmin)[^\r\n;&|])*?[-/](?:transfer|addfile|download)\b)"
    r"(?:(?!bitsadmin)[^\r\n;&|])*?(?:https?:|ftp:|\\\\)"
    r"|\bmsiexec(?:\.exe)?(?:\s++[-/](?!msiexec\b)\w++(?:[:=][^\s;&|]*+)?)*+\s++[\"']?(?:https?:|ftp:|file:|\\\\)"
)
# An interpreter's one-line program that fetches code and runs it (S1 review,
# F10): Python's urlopen with exec, Node's fetch with eval, in either order.
# The scan stops at the next mention of the interpreter.
_WIN_INLINE_FETCH = (
    r"\bpy(?:thon[\d.]*+w?)?(?:\.exe)?\b(?:(?!\bpy)[^\r\n])*?"
    r"(?:\b(?:urlopen|urlretrieve|requests\.get|httpx\.get)\b(?:(?!\bpy)[^\r\n])*?\bexec\b"
    r"|\bexec\b(?:(?!\bpy)[^\r\n])*?\b(?:urlopen|urlretrieve|requests\.get|httpx\.get)\b)"
    r"|\b(?:node|deno|bun)(?:\.exe)?\b(?:(?!\b(?:node|deno|bun)\b)[^\r\n])*?"
    r"(?:\bfetch\b(?:(?!\b(?:node|deno|bun)\b)[^\r\n])*?\beval\b"
    r"|\beval\b(?:(?!\b(?:node|deno|bun)\b)[^\r\n])*?\bfetch\b)"
)
WINDOWS_FETCH_RUN = re.compile(
    rf"{_WIN_FETCH_PIPED}|{_WIN_FETCH_SUBST}|{_WIN_LOLBINS}|{_WIN_INLINE_FETCH}", re.I | re.M
)
# A fetch that saves a program or script (`curl.exe -o a.exe URL`, `iwr URL
# -OutFile a.ps1`): it may run next, and nothing here can tell. It asks.
# S1 review, F10: also Store packages, ClickOnce, PowerShell data and format
# files, script components, Excel add-ins, shortcut and help files, Python and
# the PowerShell profile; a .com only as the file a download is saved to,
# since a host name ends the same way.
_RUNNABLE_EXT = (
    r"(?:\.(?:exe|scr|pif|msi|msp|msix|msixbundle|appx|appxbundle|appinstaller|application|bat|cmd|"
    r"ps1|psm1|psd1|ps1xml|vbs|vbe|js|jse|wsf|wsh|wsc|sct|hta|dll|cpl|xll|lnk|url|scf|chm|reg|jar|py|pyw)"
    r"\b(?![\w/-])|\$profile\b"
    r"|(?:[-/](?:o|outfile|output)\s++|>\s*+)[\"']?[^\s\"'/:;&|]*?\.com\b(?![\w/.-]))"
)
WINDOWS_FETCH_PROGRAM = re.compile(rf"{_WIN_FETCH}(?:(?!{_WIN_FETCH})[^\r\n;&|])*?{_RUNNABLE_EXT}", re.I)
FETCH_PROGRAM_REASON = "downloads a program or script"


_BACKTICK = re.compile(r"`(?=[A-Za-z0-9])")
_EMPTY_QUOTES = re.compile(r"(?<=\w)(?:\"\"|'')(?=\w)")
_JOINED = re.compile(r"(['\"])\s*+\+\s*+\1")


def windows_readings(text: str) -> list[str]:
    """The text, and as PowerShell and cmd read it (S1 review, F10): without
    a backtick before a letter or digit (``i`r`m`` is irm), an empty quote
    pair inside a word (``ur""lcache``), and with string pieces joined
    (``'Net.Web'+'Client'``); and each without cmd.exe's ^ escapes."""
    out = [text]
    plain = _JOINED.sub("", _EMPTY_QUOTES.sub("", _BACKTICK.sub("", text)))
    if plain != text:
        out.append(plain)
    for t in list(out):
        if "^" in t:
            out.append(_CARET.sub("", _CMD_QUOTE_CARET.sub(r"\1", t)))
    return out


def windows_fetch_runs(text: str) -> bool:
    """WINDOWS_FETCH_RUN on every windows_readings of the text."""
    return any(WINDOWS_FETCH_RUN.search(t) for t in windows_readings(text))


def windows_fetch_program(text: str) -> bool:
    """WINDOWS_FETCH_PROGRAM on every windows_readings of the text."""
    return any(WINDOWS_FETCH_PROGRAM.search(t) for t in windows_readings(text))


# Characters that type as Return: line feed and carriage return, Enter
# (U+0003), the other line breaks Python splits lines on (vertical tab, form
# feed, file/group/record separators, next line) and the Unicode line and
# paragraph separators.
LINE_BREAKS = frozenset("\n\r\x03\x0b\x0c\x1c\x1d\x1e\x85\u2028\u2029")
# The same set inside a regex character class.
_BREAKS = "".join(re.escape(ch) for ch in sorted(LINE_BREAKS))

# Typing a command that starts another Heffy agent (public #63: under
# --live the model retyped a `heffy run --live --yes-live ...` it saw on
# screen into a terminal and pressed Return, at risk 0). Such a command asks;
# one that also turns the new agent's checks off is refused. Versions before
# the CLI took whole flag names only read `--yes` as --yes-live and `--no-c`
# as --no-confirm, so prefixes still count. A command typed in pieces is
# checked again on Return (typed_line); history recall and aliases are not
# seen here, and the acting lock (safety/acting.py) stops a second live run.
_HEFFY_AGENT = re.compile(
    rf"""(?:\A|(?<=[\s;&|(`'"{_BREAKS}]))
        (?:
            (?:[\w.~:%$-]*[\\/])*(?:python[\d.]*|py)(?:\.exe)?['"]?(?:\s+-[\w.]+)*
            \s+-m\s+(?:heffy)(?:\.cli)?
          | (?:(?:uvx|pipx\s+run|uv\s+(?:tool\s+)?run)\s+)?
            (?:['"][^'"{_BREAKS}]*[\\/]|(?:[\w.~:%$-]*[\\/])*)(?:heffy)(?:-client)?(?:\.exe)?['"]?
        )
        \s+(?:run|serve|connect|mcp)\b""",
    re.I | re.X,
)
_COMMAND_LEAD = frozenset(" \t'\"(`")  # skipped back over before a command start (with any \s)
_COMMAND_END = re.compile(rf"[;&|`){_BREAKS}]")
# Separators inside quotes (a task text "open Notes (or Pages); then") do not
# end the command; a line break does.
_QUOTED = re.compile(rf"""'[^'{_BREAKS}]*'|"[^"{_BREAKS}]*\"""")
# --yes-live, --no-confirm and their prefixes; connect's --confirmations off
# and --confirm yes (a headless client then says yes to every confirmation).
_CHECKS_OFF = re.compile(
    r"""(?<!\S)(?:--y[\w-]*|--no-c[\w-]*|--confirmations(?:\s+|=)['"]?off\b|--confirm(?:\s+|=)['"]?yes\b)""",
    re.I,
)


def at_command_position(text: str, start: int) -> bool:
    """Whether a shell starts a new command at text[start]: the start of the
    text or of a line (any of LINE_BREAKS: each types as Return), or after
    ; & | $(, also opening a subshell or backtick substitution there.
    Mid-sentence Markdown code and prose are not. Linear: one step back per
    skipped character (a regex search here grew with the square of the input)."""
    j = start
    while j > 0 and (text[j - 1] in _COMMAND_LEAD or text[j - 1].isspace()):
        j -= 1
    if j == 0 or text[j - 1] in ";&|" or text[j - 1] in LINE_BREAKS:
        return True
    if text[j - 1] == "$" and text[j : j + 1] == "(":
        return True
    return any(ch in LINE_BREAKS for ch in text[j:start])


# A backslash before any character that types as Return continues the command
# on the next line, so the command is read as one line.
_CONTINUATION = re.compile(rf"\\[{_BREAKS}]")


def starts_heffy_agent(text: str) -> str | None:
    """'deny' when the text runs a Heffy agent with its checks off,
    'confirm' when it runs one at all, else None."""
    found = None
    for t in dict.fromkeys(_CONTINUATION.sub("", v) for v in (text, normalize_for_deny(text))):
        masked = _QUOTED.sub(lambda q: re.sub(r"[;&|`)]", " ", q.group()), t)
        for m in _HEFFY_AGENT.finditer(t):
            end = _COMMAND_END.search(masked, m.end())
            args = t[m.end() : end.start() if end else len(t)]
            if at_command_position(t, m.start()) and _CHECKS_OFF.search(args):
                return "deny"
            found = "confirm"
    return found


# Windows: Shift+Delete deletes files without the Recycle Bin. Closing asks
# too (CLOSE_COMBOS below), and so do Run and locking (WINDOWS_SYSTEM_COMBOS).
WINDOWS_CONFIRM_COMBOS = [{"shift", "forwarddelete"}]
# Windows only (the Win key is `cmd`): Win+R opens the Run box, which starts
# any command typed into it, and Win+L locks the PC, which ends the session the
# user is watching. Both ask, like a send.
WINDOWS_SYSTEM_COMBOS = [{"cmd", "r"}, {"cmd", "l"}]
SYSTEM_REASON = "opens Run or locks the PC"
# These open places to launch programs. Like `open`, they get a floor
# on the risk score. Match exact shortcuts so Win alone doesn't turn
# every window management shortcut into a question.
WINDOWS_LAUNCHERS = {
    frozenset({"cmd"}): "opens Start",
    frozenset({"cmd", "x"}): "opens the Quick Link menu",
    frozenset({"cmd", "e"}): "opens File Explorer",
}
# Quitting an app and closing a window or tab can lose unsaved work and
# whatever the window held, and the model cannot see what that is: these ask
# at any risk score, like deleting, and also with confirmations off (the
# switch is not meant to allow losing unsaved work). A chord that contains
# one asks too (cmd+shift+q logs out, cmd+option+w closes every window).
CLOSE_COMBOS = [{"cmd", "q"}, {"cmd", "w"}]
# Windows and Linux: Alt+F4 closes the window or app, Ctrl+F4 and Ctrl+W close
# a tab or document, Ctrl+Q quits (Linux apps, Firefox, Chrome).
WINDOWS_CLOSE_COMBOS = [{"option", "f4"}, {"control", "f4"}, {"control", "w"}, {"control", "q"}]
CLOSE_REASON = "quits or closes"


# $'...' as bash reads it (ANSI-C quoting). One linear scan per string, no
# regular expression: a body is read to its closing quote whatever it holds.
_ANSI_C_KEEP = re.compile(r"[\w./-]")
_ANSI_C_SIMPLE = {
    "a": 7,
    "b": 8,
    "e": 27,
    "E": 27,
    "f": 12,
    "n": 10,
    "r": 13,
    "t": 9,
    "v": 11,
    "\\": 92,
    "'": 39,
    '"': 34,
    "?": 63,
}
_HEX = frozenset("0123456789abcdefABCDEF")
_OCTAL = frozenset("01234567")
_ANSI_C_DIGITS = {"x": 2, "u": 4, "U": 8}


def _digits(text: str, i: int, allowed: frozenset, most: int) -> int:
    j = i
    while j < len(text) and j - i < most and text[j] in allowed:
        j += 1
    return j


def _ansi_c_escape(body: str, i: int) -> tuple[int | str, int]:
    r"""The escape at body[i] (a backslash) in the body of a $'...' (the
    text between its quotes): its code point, or the text bash keeps as
    written, and where the escape ends. Bash takes up to 2 hex digits after
    \x, 4 after \u, 8 after \U and 3 octal digits (keeping the low 8 bits:
    \563 is "s", \400 is NUL); \cX is toupper(X) & 0x1F (\c@ is NUL), and
    \c\ also takes a second backslash right after it; \c at the end of the
    body and an unknown escape stay as written."""
    c = body[i + 1] if i + 1 < len(body) else ""
    if c in _ANSI_C_SIMPLE:
        return _ANSI_C_SIMPLE[c], i + 2
    if c in _ANSI_C_DIGITS:
        j = _digits(body, i + 2, _HEX, _ANSI_C_DIGITS[c])
        return (int(body[i + 2 : j], 16), j) if j > i + 2 else ("\\" + c, i + 2)
    if c in _OCTAL:
        j = _digits(body, i + 1, _OCTAL, 3)
        return int(body[i + 1 : j], 8) & 0xFF, j
    if c == "c" and i + 2 < len(body):
        x = body[i + 2]
        byte = ord(x.upper()) if x.isascii() else x.encode()[0]  # C toupper on the byte
        j = i + 3
        if x == "\\" and body[j : j + 1] == "\\":
            j += 1
        return byte & 0x1F, j
    if not c:
        return "\\", i + 1
    return "\\" + c, i + 2


def _ansi_c_char(code: int) -> str:
    """A decoded escape, kept only when it is a word character, ".", "/" or
    "-"; anything else (a line break, ";", "|") reads as "_": bash keeps the
    decoded character inside the word, so it never splits the line the deny
    check reads. Code 0 is NUL, which ends what bash keeps of the string;
    bash drops a \\U escape at 0x80000000 or above."""
    if code == 0:
        return "\0"
    if code >= 0x80000000:
        return ""
    if code > 0x10FFFF or 0xD800 <= code <= 0xDFFF:
        return "_"
    ch = chr(code)
    return ch if _ANSI_C_KEEP.fullmatch(ch) else "_"


def _ansi_c_body(body: str, cut: bool) -> str:
    """What bash puts in the word for the body of a $'...': escapes decoded
    and, with cut, nothing from a NUL on (su$'\\0 x'do ls runs sudo ls);
    without cut a NUL reads as "_"."""
    out: list[str] = []
    i = 0
    while i < len(body):
        if body[i] == "\\":
            value, i = _ansi_c_escape(body, i)
            piece = value if isinstance(value, str) else _ansi_c_char(value)
        else:
            piece, i = body[i], i + 1
        if piece == "\0":
            if cut:
                break
            piece = "_"
        out.append(piece)
    return "".join(out)


# Where a word starts, so a # there begins a comment: after a blank, a
# newline or one of ; & | ( ) < >, as in bash (other whitespace is part of
# the word).
_WORD_START = frozenset(" \t\n;&|()<>")


def _heredoc_word(text: str, i: int, limit: int) -> tuple[str, bool, bool, int]:
    """The here-document after `<<` at text[i]: its delimiter, whether any
    part of it is quoted (then bash expands nothing in the body), whether
    `<<-` strips leading tabs, and where the word ends."""
    strip = i < limit and text[i] == "-"
    i += strip
    while i < limit and text[i] in " \t":
        i += 1
    j = i
    while j < limit and not text[j].isspace() and text[j] not in ";&|()<>":
        j += 1
    word = text[i:j]
    quoted = any(ch in word for ch in "'\"\\")
    return word.replace("'", "").replace('"', "").replace("\\", ""), quoted, strip, j


def _line_index(text: str) -> tuple[dict[str, list[tuple[int, int]]], dict[str, list[tuple[int, int]]]]:
    """Every line's (start, end) by its text, and by its text without
    leading tabs (for `<<-`): one pass, so finding a delimiter line is a
    lookup, not a scan (nested here-documents were quadratic)."""
    exact: dict[str, list[tuple[int, int]]] = {}
    tabs: dict[str, list[tuple[int, int]]] = {}
    i, n = 0, len(text)
    while i <= n:
        j = text.find("\n", i)
        end = n if j < 0 else j
        line = text[i:end]
        exact.setdefault(line, []).append((i, end))
        tabs.setdefault(line.lstrip("\t"), []).append((i, end))
        if j < 0:
            break
        i = j + 1
    return exact, tabs


def _heredoc_end(lines, i: int, limit: int, delim: str, strip: bool) -> tuple[int, int]:
    """Where a here-document body that starts at text[i] (a line start)
    ends: the start and end of its delimiter line, both `limit` when there
    is none before it."""
    found = lines[strip].get(delim, [])
    k = bisect.bisect_left(found, (i, -1))
    if k < len(found) and found[k][1] <= limit:
        return found[k]
    return limit, limit


def _closing_backtick(text: str, i: int, limit: int) -> int:
    """The closing ` of the substitution opened at text[i]: bash finds it
    first (only a backslash escapes one), then parses what is between."""
    j = i + 1
    while j < limit and text[j] != "`":
        j += 2 if text[j] == "\\" else 1
    return min(j, limit)


# Characters after which a command starts (cmd_pos in _bash_reading): bash's
# control operators, a subshell's or a case pattern's ( and ), a newline.
_CMD_SEP = frozenset(";&|()\n")
# Reserved words a command may follow (`then case ...`, `! case ...`,
# `coproc case ...`, `time -p case ...`).
_LEAD_WORDS = frozenset(("if", "then", "else", "elif", "while", "until", "do", "time", "-p", "!", "{", "coproc"))
# Words after which esac is reserved but case is not: the end of a compound
# command (`fi esac`, `done esac`, `} esac`, `]] esac`) and the `in` of a case.
_END_WORDS = frozenset(("fi", "done", "}", "]]"))


def _bare_word(text: str, i: int, limit: int) -> str:
    """The word at text[i] if it is at most 8 characters long and ends at a
    blank, a metacharacter or limit; "" otherwise. Reads at most 9
    characters, so the reader stays linear."""
    j, end = i, min(limit, i + 9)
    while j < end and text[j] not in _WORD_START:
        j += 1
    return text[i:j] if j < end or j == limit else ""


def _paren_pairs(text: str) -> dict[int, int]:
    """Each ( with the ) that closes it, as bash pairs them when it looks
    for the )) of $((: '...' and $'...' are skipped, a backslash escapes
    the next character, and inside "..." only a $( opens one (its command
    reads quotes afresh up to its )). Linear."""
    pairs: dict[int, int] = {}
    opened: list[tuple[int, bool]] = []  # (index, whether it left a "...")
    in_dq = [False]
    n = len(text)
    k = 0
    while k < n:
        ch = text[k]
        if ch == "\\":
            k += 2
            continue
        if in_dq[-1]:
            if ch == '"':
                in_dq.pop()
            elif ch == "$" and text.startswith("(", k + 1):
                opened.append((k + 1, True))
                in_dq.append(False)
                k += 2
                continue
        elif ch == "'":
            escapes = k > 0 and text[k - 1] == "$"
            k += 1
            while k < n and text[k] != "'":
                k += 2 if escapes and text[k] == "\\" else 1
        elif ch == '"':
            in_dq.append(True)
        elif ch == "(":
            opened.append((k, False))
        elif ch == ")" and opened:
            o, left_dq = opened.pop()
            pairs[o] = k
            if left_dq:
                in_dq.pop()
        k += 1
    return pairs


def _arithmetic(pairs: dict[int, int], i: int, limit: int) -> bool:
    """Whether the (( at text[i] is arithmetic: bash reads it so only when
    its two ( close together as )) (before limit). Otherwise it is two
    subshells, and $((echo x); y) a command substitution."""
    inner = pairs.get(i + 1)
    return inner is not None and pairs.get(i) == inner + 1 and inner + 1 < limit


def _bash_reading(text: str, cut: bool, legacy: bool = False) -> str:
    r"""ansi_c_strings with quotes: $'...' decoded only where bash decodes
    it. A stack of contexts keeps it linear (no recursion): a command (the
    text, $(...) or `...`), arithmetic ($((...)), ((...))), "...", ${...}
    and a here-document body. Inside "...", ${...} and an unquoted
    here-document, bash parses $(...), `...` and ${...} again, so
    "$($'\x72'm -rf /)" runs rm; $'...' itself is decoded in a command, in
    arithmetic and in ${...} (bash's extquote), not in "..." or a
    here-document. '...' and a quoted here-document are read as written.

    With legacy, case and esac count wherever a word starts and $(( and ((
    are always arithmetic, as #340 read them; normalize_for_deny checks both
    readings, so the newer one can only add denies."""
    out: list[str] = []
    n = len(text)
    # [kind, closer, depth, limit, after, cases, cmd_pos]: kind "cmd"
    # (closer "", ")" or "`"), "ar", "dq", "par" or "hd"; depth counts ( to
    # the closer; limit is where it ends (the closing ` or the end of a
    # here-document body), after is where the text goes on (past that ` or
    # the delimiter line); cases counts open `case` words, whose patterns
    # end in a ) that closes nothing; cmd_pos is whether a command word
    # may start here (only there is case a reserved word: `echo case x` is
    # an argument), esac_pos whether esac is reserved here (also after `fi`,
    # `;;` or the `in` of a case), fname whether the next word names a
    # function (`function f case ...`).
    stack: list[list] = [["cmd", "", 0, n, n, 0, True, True, False]]
    pairs: dict[int, int] | None = None
    pending: list[tuple[str, bool, bool]] = []
    lines = None
    i = 0
    while True:
        while len(stack) > 1 and i >= stack[-1][3]:
            ctx = stack.pop()
            if i < ctx[4]:
                out.append(text[i : ctx[4]])
                i = ctx[4]
        if i >= n:
            break
        ctx = stack[-1]
        kind, closer, limit = ctx[0], ctx[1], ctx[3]
        c = text[i]
        if kind == "cmd":
            at_cmd, at_esac = ctx[6], ctx[7]
            if c not in " \t":
                sep = c in _CMD_SEP
                # ;; ;& ;;& end a case item: a pattern follows, where esac is
                # reserved and case is a word.
                ctx[6] = sep and not (ctx[5] and c in ";&" and i > 0 and text[i - 1] == ";")
                ctx[7] = sep
        if c == "\\":
            out.append(text[i : min(i + 2, limit)])
            i = min(i + 2, limit)
            continue
        if c == "`":
            close = _closing_backtick(text, i, limit)
            stack.append(["cmd", "`", 0, close, min(close + 1, limit), 0, True, True, False])
            out.append(c)
            i += 1
            continue
        if c == "$" and i + 1 < limit:
            nxt = text[i + 1]
            if nxt == "$":
                out.append("$$")
                i += 2
                continue
            if nxt == "(" and text.startswith("$((", i):
                pairs = _paren_pairs(text) if pairs is None and not legacy else pairs
                if legacy or _arithmetic(pairs, i + 1, limit):
                    stack.append(["ar", "", 0, limit, limit, 0, False, False, False])
                    out.append("$((")
                    i += 3
                    continue
            if nxt == "(":
                stack.append(["cmd", ")", 0, limit, limit, 0, True, True, False])
                out.append("$(")
                i += 2
                continue
            if nxt == "{":
                stack.append(["par", "", 0, limit, limit, 0, False, False, False])
                out.append("${")
                i += 2
                continue
            if nxt == "'" and kind in ("cmd", "ar", "par"):
                j = i + 2
                while j < limit and text[j] != "'":
                    j += 2 if text[j] == "\\" else 1
                if j >= limit:
                    out.append(text[i:limit])
                    i = limit
                    continue
                out.append(_ansi_c_body(text[i + 2 : j], cut))
                i = j + 1
                continue
            if nxt == '"' and kind in ("cmd", "par"):
                i += 1  # the $ of $"..." goes: the string reads like "..."
                continue
        if kind == "dq":
            if c == '"':
                stack.pop()
        elif kind == "par":
            if c == "}":
                stack.pop()  # bash ends ${...} at the first }: a bare { does not nest
            elif c == '"':
                stack.append(["dq", "", 0, limit, limit, 0, False, False, False])
            elif c == "'":
                # Paired even inside "${...}" (bash 5.2: "${x:-'}'}" is '}').
                j = text.find("'", i + 1, limit)
                j = limit if j < 0 else j + 1
                out.append(text[i:j])
                i = j
                continue
        elif kind == "ar":
            if c == "(":
                ctx[2] += 1
            elif c == ")" and ctx[2]:
                ctx[2] -= 1
            elif c == ")":
                stack.pop()
                end = i + 2 if text.startswith("))", i) else i + 1
                out.append(text[i:end])
                i = end
                continue
        elif kind == "cmd":
            if c == "'":
                j = text.find("'", i + 1, limit)
                j = limit if j < 0 else j + 1
                out.append(text[i:j])
                i = j
                continue
            word = i == 0 or text[i - 1] in _WORD_START
            if word and not legacy and c not in _WORD_START:
                if ctx[8]:  # the name in `function NAME`: a command follows
                    j = i
                    while j < limit and text[j] not in _WORD_START:
                        j += 1
                    out.append(text[i:j])
                    i = j
                    ctx[6], ctx[7], ctx[8] = True, True, False
                    continue
                w = _bare_word(text, i, limit)
                reserved = None
                if at_cmd and w in _LEAD_WORDS:
                    reserved = (True, True, False)
                elif at_cmd and w == "function":
                    reserved = (False, False, True)
                elif (at_cmd and w in _END_WORDS) or w == "]]" or (w == "in" and ctx[5] and not at_cmd):
                    reserved = (False, True, False)
                elif at_esac and w == "esac":
                    ctx[5] = max(ctx[5] - 1, 0)
                    reserved = (False, True, False)
                if reserved:
                    out.append(w)
                    i += len(w)
                    ctx[6], ctx[7], ctx[8] = reserved
                    continue
            dparen = word and text.startswith("((", i)
            if dparen and not legacy:
                pairs = _paren_pairs(text) if pairs is None else pairs
            if c == '"':
                stack.append(["dq", "", 0, limit, limit, 0, False, False, False])
            elif dparen and (legacy or _arithmetic(pairs, i, limit)):
                stack.append(["ar", "", 0, limit, limit, 0, False, False, False])
                out.append("((")
                i += 2
                continue
            elif c == "(" and closer == ")":
                ctx[2] += 1
            elif c == ")" and closer == ")" and ctx[2]:
                ctx[2] -= 1
            elif c == ")" and closer == ")" and not ctx[5]:
                stack.pop()
            elif (word if legacy else at_cmd) and text.startswith("case", i) and text[i + 4 : i + 5].isspace():
                ctx[5] += 1
            elif (
                legacy
                and word
                and text.startswith("esac", i)
                and text[i + 4 : i + 5] in ("", " ", "\t", "\n", ";", "&", "|", ")")
            ):
                ctx[5] = max(ctx[5] - 1, 0)
            elif c == "#" and word:
                j = i
                while j < limit and text[j] not in LINE_BREAKS:
                    j += 1
                out.append(text[i:j])
                i = j
                continue
            elif c == "<" and text.startswith("<<", i) and not text.startswith("<<<", i):
                delim, quoted, strip, j = _heredoc_word(text, i + 2, limit)
                if delim:
                    pending.append((delim, quoted, strip))
                out.append(text[i:j])
                i = j
                continue
            elif c == "\n" and pending:
                out.append(c)
                i += 1
                delim, quoted, strip = pending.pop(0)
                if lines is None:
                    lines = _line_index(text)
                body_end, line_end = _heredoc_end(lines, i, limit, delim, strip)
                if quoted:
                    out.append(text[i:line_end])
                    i = line_end
                else:
                    stack.append(["hd", "", 0, body_end, line_end, 0, False, False, False])
                continue
        out.append(c)
        i += 1
    return "".join(out)


def ansi_c_strings(text: str, quotes: bool = True, cut: bool = True, legacy: bool = False) -> str:
    r"""Every $'...' replaced with what bash puts in the word (_ansi_c_body),
    and $"..." read like "..." ($"sh" runs sh). Characters typed as they are
    stay as they are; a $' with no closing quote leaves the rest as written.
    A body ends at the first ' that no backslash escapes.

    With quotes, only where bash decodes one (_bash_reading): not inside
    '...', "...", a comment or a here-document, or after \$ or $$, but again
    inside $(...), `...` and ${...} wherever they stand (grep 'a$' f \0;
    sudo ls runs sudo ls, echo "$($'\x72'm -rf /)" runs rm). Without quotes,
    every $' starts one. With cut, a NUL drops the rest of its string.
    With legacy, case, esac and $(( are read as #340 read them
    (_bash_reading). Linear: every character is read once."""
    if quotes:
        return _bash_reading(text, cut, legacy)
    out: list[str] = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        nxt = text[i + 1] if c == "$" and i + 1 < n else ""
        if nxt == '"':
            i += 1  # the $ of $"..." goes: the string reads like "..."
            continue
        if nxt != "'":
            out.append(c)
            i += 1
            continue
        j = i + 2
        while j < n and text[j] != "'":
            j += 2 if text[j] == "\\" else 1
        if j >= n:
            out.append(text[i:])
            break
        out.append(_ansi_c_body(text[i + 2 : j], cut))
        i = j + 1
    return "".join(out)


# main's reading of $'...' before #340 (#321), kept as it was: \xHH and
# octal escapes in a body of word characters, ".", "/" and "-", cut at a
# NUL. normalize_for_deny checks it with the others, so the gate is never
# laxer than that reading.
_ANSI_C_V1 = re.compile(r"\$'((?:[\w./-]|\\x[0-9a-fA-F]{1,2}+|\\[0-7]{1,3}+)*+)'")
_ANSI_C_V1_ESCAPE = re.compile(r"\\x([0-9a-fA-F]{1,2})|\\([0-7]{1,3})")


def _ansi_c_v1_char(m: re.Match) -> str:
    ch = chr(int(m.group(1), 16) if m.group(1) else int(m.group(2), 8))
    return ch if ch == "\0" or _ANSI_C_KEEP.fullmatch(ch) else "_"


def ansi_c_strings_v1(text: str) -> str:
    """main's $'...' reading before #340 (see _ANSI_C_V1)."""
    return _ANSI_C_V1.sub(lambda m: _ANSI_C_V1_ESCAPE.sub(_ansi_c_v1_char, m.group(1)).split("\0", 1)[0], text)


def ansi_c_spells_command(text: str) -> bool:
    r"""Whether a $'...' anywhere in the text (also inside quotes) has a
    \x, \u, \U or octal escape that decodes to an ASCII letter or digit, the
    stuff of a command name, as in $'\x73'udo. Such text asks (text_rules).
    Escapes for quotes, punctuation, whitespace and colours do not:
    $'It\x27s', cut -d $'\x3a', $'\n', $'\x1b[31m'. Linear: the quote of
    the next $' always ends the body before it, so each character is read
    once."""
    n = len(text)
    i = text.find("$'")
    while i >= 0:
        j = i + 2
        while j < n and text[j] != "'":
            if text[j] != "\\":
                j += 1
                continue
            if j + 1 < n and text[j + 1] in "xuU01234567":
                value, j = _ansi_c_escape(text, j)
                if isinstance(value, int) and value < 0x80 and chr(value).isalnum():
                    return True
            else:
                j += 2
        i = text.find("$'", max(j - 1, i + 2))
    return False


# text_rules asks before text with such an escape (ansi_c_spells_command).
ESCAPED_REASON = "types text spelled in escape codes"


# normalize_for_deny joins its readings with this: a line break ends each
# command and the ";" keeps \s in a rule from spanning two readings.
READINGS_SEP = "\n;\n"


def join_continuations(text: str) -> str:
    """The text as the shell reads it after a backslash before a line break:
    both gone, the lines joined with nothing between them (`su\\` Return `do`
    is `sudo`). Any character that types as Return counts, and so does CR LF."""
    return _CONTINUATION.sub("", re.sub(r"\\\r\n", "", text))


def normalize_for_deny(text: str) -> str:
    """Undo shell obfuscation for the deny check only; the typed text is unchanged."""
    out = re.sub(r"\$\{IFS\}|\$IFS", " ", text)
    # A backslash before a line break continues the command on the next line.
    # The shell joins the two with nothing between them; this keeps a space,
    # and text_rules also checks the text joined the shell's way
    # (join_continuations), so "su\" Return "do ls" reads as "sudo ls" while
    # "sudo \" Return "ls" still reads as sudo.
    out = re.sub(r"\\\r?\n", " ", out)
    # Quotes inside or around a bare word vanish in the shell: ba''sh,
    # b"a"sh, 'sh' and $'curl' run bash, sh and curl. $'...' is read as bash
    # reads it (ansi_c_strings): $'\x73h', $'\163h', $'sh' and $'\563h'
    # run sh, and a NUL drops the rest of that string. Each way of reading
    # it (following bash's quoting or not, with the NUL cut or not) is
    # checked: the result joins the distinct readings (READINGS_SEP), so
    # reading it another way can only add a deny.
    # main's reading before #340 (ansi_c_strings_v1) comes first and as it
    # was, so this is never laxer than main.
    readings = dict.fromkeys(
        [ansi_c_strings_v1(out)]
        + [
            ansi_c_strings(out, q, c, legacy)
            for q, c, legacy in (
                (True, True, False),
                (True, False, False),
                (True, True, True),
                (True, False, True),
                (False, True, False),
                (False, False, False),
            )
        ]
    )
    done = []
    for r in readings:
        r = re.sub(r"""(['"])([\w./-]*)\1""", r"\2", r)
        # The shell drops a backslash before a letter, digit, - . or /: s\udo
        # runs sudo and rm \-rf / runs rm -rf /. Not before _: sudo\_ is the
        # word sudo_, and keeping the backslash still reads it as sudo.
        done.append(re.sub(r"\\(?=[A-Za-z0-9./-])", "", r))
    return READINGS_SEP.join(dict.fromkeys(done))


def normalize_for_deny_v1(text: str) -> str:
    """normalize_for_deny as main had it before #340, with only main's
    $'...' reading: a test checks the gate never denies less than this."""
    out = re.sub(r"\\\r?\n", " ", re.sub(r"\$\{IFS\}|\$IFS", " ", text))
    out = re.sub(r"""(['"])([\w./-]*)\1""", r"\2", ansi_c_strings_v1(out))
    return re.sub(r"\\(?=[A-Za-z0-9])", "", out)


# Move to Trash, Empty Trash, delete immediately: deleting files.
CONFIRM_COMBOS = [
    {"cmd", "delete"},
    {"cmd", "shift", "delete"},
    {"cmd", "option", "delete"},
]
# Send shortcuts: Cmd+Return sends in Mail replies, Messages, Slack, Gmail and
# Outlook; Cmd+Shift+D is Mail's Send. Windows and Linux: Ctrl+Enter (Outlook,
# Gmail, Teams) and Alt+S (Outlook).
SEND_COMBOS = [{"cmd", "return"}, {"cmd", "shift", "d"}]
WINDOWS_SEND_COMBOS = [{"control", "return"}, {"option", "s"}]
# Keys that act on whatever has keyboard focus: Space and Return press a
# focused button. They are risk-checked, and the name floor reads the focused
# element (the table element of the last `focus #N` / `type #N`, and the
# client's `ax_focus` report).
FOCUS_KEYS = {"return", "space"}
SAFE_KEYS = {"up", "down", "left", "right", "tab", "escape", "pageup", "pagedown", "home", "end"}


# Text inputs as the clients report them (macOS AX roles; "field", "combobox"
# and "document" from Windows UIA and Linux AT-SPI). Return in one can send a
# message, submit a form or post: a chat composer is a text area like any
# other (dev #353).
TEXT_INPUT_ROLES = {"AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "field", "combobox", "document"}
# Single-line inputs, where a search or address field's Return only searches
# or opens the address. A text area or document is never one of these.
SINGLE_LINE_ROLES = {"AXTextField", "AXSearchField", "AXComboBox", "field", "combobox"}
_RETURN_ACTION_NAME = re.compile(r"^(?:send|delete|pay|отправить|удалить|оплатить)(?:\b|$)")
_ORDINARY_RETURN_NAMES = frozenset({"search", "address bar", "поиск"})
# Browser address bars, by their exact identifier or exact accessible name,
# never by a word in a label ("Email address" and "Search notes" are form
# fields): Safari's and Firefox's identifiers, the Chromium browsers' name,
# and Firefox's placeholder. Compared lowercase.
ADDRESS_BAR_IDS = frozenset({"web_browser_address_and_search_field", "urlbar-input"})
ADDRESS_BAR_NAMES = frozenset({"address and search bar", "search or enter address"})


def presses_return(cmd: Command) -> bool:
    """`press` or `hold` of Return, with or without modifiers (Enter is the
    same key: commands.py maps it to return)."""
    if cmd.verb == "press":
        return "return" in cmd.args["keys"]
    return cmd.verb == "hold" and cmd.args.get("key") == "return"


def address_bar(el: object) -> bool:
    """A browser's address bar (search_or_address_field without a plain
    search field): a URL typed there and Return loads it (S16)."""
    return isinstance(el, dict) and el.get("role") != "AXSearchField" and search_or_address_field(el)


def search_or_address_field(el: dict) -> bool:
    """A real search field (AXSearchField: the Mac client reports a text
    field with that subrole under this role) or a browser's address bar
    (ADDRESS_BAR_IDS, ADDRESS_BAR_NAMES): its Return searches or loads, it
    does not send. A field merely named like one ("Email address", "Search
    notes") is a form field and asks."""
    role = str(el.get("role") or "")
    if role == "AXSearchField":
        return True
    if role not in SINGLE_LINE_ROLES:
        return False
    program = program_name(el)
    if program and program_stem(program) not in BROWSERS:
        # Only a browser has an address bar (S1 review, F8): the same name in
        # another program is a field like any other.
        return False
    ident = el.get("id")
    if isinstance(ident, str) and ident.strip().lower() in ADDRESS_BAR_IDS:
        return True
    return any(n.lower() in ADDRESS_BAR_NAMES for n in element_names(el))


# Document and editor apps (macOS bundle ids, lowercase), where Return in a
# multi-line text area or document starts a new line: how people type in
# Notes or an editor. Exact ids, never a prefix: a vendor also ships chat apps.
# Browsers, mail and chat apps are never here; Return in their text areas may
# send. Terminal apps are left out: Return runs the line, and the gate's
# terminal rules see only the part the agent typed. Windows and Linux report
# no app the gate can trust, so nothing there is exempt.
#
# Document apps: any text area or document, unless it or what is around it
# reads like a chat or a terminal.
DOCUMENT_APPS = frozenset(
    {
        "com.apple.notes",
        "com.apple.textedit",
        "com.apple.iwork.pages",
        "com.microsoft.word",
        "md.obsidian",
        "net.shinyfrog.bear",
    }
)
# Code editors also hold AI chat and prompt boxes (Cursor's agent, VS Code's
# chat, Copilot Chat, JetBrains AI) and terminals (sudo, ssh), all text areas
# too. Only the code editor itself, named as one (CODE_EDITOR_AREA), is
# exempt; anything else in these apps asks.
CODE_EDITOR_APPS = frozenset(
    {
        "com.apple.dt.xcode",
        "com.microsoft.vscode",
        "com.todesktop.230313mzl4w4u92",  # Cursor
        "com.jetbrains.intellij",
        "com.jetbrains.intellij.ce",
        "com.jetbrains.pycharm",
        "com.jetbrains.pycharm.ce",
        "com.jetbrains.webstorm",
        "com.jetbrains.goland",
        "com.jetbrains.clion",
        "com.jetbrains.rider",
        "com.jetbrains.rubymine",
        "com.jetbrains.phpstorm",
        "com.jetbrains.datagrip",
        "com.jetbrains.rustrover",
        "com.sublimetext.3",
        "com.sublimetext.4",
    }
)
EDITOR_APPS = DOCUMENT_APPS | CODE_EDITOR_APPS
MULTILINE_ROLES = {"AXTextArea", "document"}
# How a code editor's own text area names itself: Xcode's "Source Editor",
# VS Code's and Cursor's "Editor content; ...", JetBrains' "Editor for
# <file>". At the start of its name; anything else is unsure, and asks.
CODE_EDITOR_AREA = re.compile(r"(?i)^(source editor|editor content|editor for)\b")
# A chat or prompt box (an AI chat panel, a comment thread): Return sends.
CHAT_LIKE = re.compile(
    r"(?i)\b(chat|message|reply|comment|ask|prompt|agent|composer|copilot|assistant|send|question|post|write|input)"
)
# A terminal view (an editor's built-in terminal, a debug console): Return
# runs the line, as in Terminal.app.
TERMINAL_LIKE = re.compile(r"(?i)\b(terminal|console|shell|bash|zsh|fish|powershell|pwsh|cmd|ssh|tty)\b")


def element_surroundings(el: dict) -> list[str]:
    """Its names and what is around it: the nearest named ancestor, the
    dialog, layer or (client focus) context it sits in."""
    out = element_names(el)
    for k in ("ancestor", "dialog", "layer", "context"):
        v = el.get(k)
        if isinstance(v, str) and v.strip():
            out.append(v.strip())
    return out


def editor_text_area(el: dict, app: str | None) -> bool:
    """A multi-line text area or document where Return starts a new line:
    in a document app (`app` is its bundle id), any one; in a code editor,
    only the editor itself, named as one. Never one that, or whose
    surroundings, read like a chat, a prompt or a terminal."""
    app = (app or "").lower()
    if app not in EDITOR_APPS or str(el.get("role") or "") not in MULTILINE_ROLES:
        return False
    around = [n.replace("_", " ") for n in element_surroundings(el)]  # "terminal_output" is a terminal
    if any(CHAT_LIKE.search(n) or TERMINAL_LIKE.search(n) for n in around):
        return False
    if app in CODE_EDITOR_APPS:
        return any(CODE_EDITOR_AREA.search(n) for n in element_names(el))
    return True


# Windows reports no trusted app bundle id; the exact name or program is the
# positive focus evidence. A label containing "Search" or "Document" alone is
# not enough (Search notes and an Inbox page stay ambiguous and ask).
_WINDOWS_SEARCH_NAMES = frozenset({"search", "search...", "search…", "поиск", "поиск...", "поиск…", "найти"})
_WINDOWS_EDITOR_PROGRAMS = frozenset({"notepad", "notepad++", "wordpad", "write", "winword"})
_SEARCH_REQUEST = re.compile(r"\b(?:search(?:\s+(?:field|box))?|поиск\w*|строк\w*\s+поиска)\b", re.I)


def windows_search_field(el: object, request: str = "") -> bool:
    """A verified Windows search field: an exact Search name on a single-line
    input, with the request itself saying search. Other labels stay
    ambiguous and ask."""
    if not isinstance(el, dict):
        return False
    if not _SEARCH_REQUEST.search(normalize(request)):
        return False
    if search_or_address_field(el):
        return True
    if str(el.get("role") or "") not in SINGLE_LINE_ROLES:
        return False
    return any(normalize(n).strip() in _WINDOWS_SEARCH_NAMES for n in element_names(el))


_WINDOWS_BROWSER_NAMES = re.compile(
    r"\b(?:chrome|google chrome|edge|microsoft edge|firefox|brave|opera|browser|браузер|хром)\b", re.I
)


def windows_editor_area(el: object) -> bool:
    """A verified Windows document/editor where Space types text rather than
    pressing a control. A known editor program is required: a missing process
    name is unknown focus (a browser page or a report with only role document
    and title Document asks), and chat/terminal surroundings ask. The macOS
    editor app allowlist is not used."""
    if not isinstance(el, dict) or str(el.get("role") or "") not in MULTILINE_ROLES:
        return False
    around = [n.replace("_", " ") for n in element_surroundings(el)]
    if any(CHAT_LIKE.search(n) or TERMINAL_LIKE.search(n) for n in around):
        return False
    if any(_WINDOWS_BROWSER_NAMES.search(n) for n in around):
        return False
    program = program_stem(program_name(el))
    if not program:
        return False
    return program in _WINDOWS_EDITOR_PROGRAMS or program in EDITOR_PROGRAMS


# Rule zero: ordinary typing, search and clicks of a normal request do not
# ask. These words only ever keep a question that would otherwise be dropped.
_SEARCH_INTENT = re.compile(
    r"\b(?:find|search|look\s+up|look\s+for|google|open|go\s+to|play|watch|listen"
    r"|найд\w*|найти|поищ\w*|загугл\w*|открой\w*|зайди|перейди|включи|покажи|посмотр\w*|послуша\w*)\b",
    re.I,
)
# A request that names a terminal, a mail or a messenger app.
_TALK_PLACES = re.compile(
    r"\b(?:terminal|console|shell|powershell|pwsh|cmd|command\s+(?:prompt|line)|bash|ssh|wsl|run\s+(?:box|dialog)|"
    r"терминал\w*|консол\w*|командн\w*\s+строк\w*|"
    r"telegram|whatsapp|viber|signal|discord|slack|teams|ms-teams|skype|messenger|imessage|messages|wechat|snapchat|"
    r"instagram|facebook|linkedin|vk|vkontakte|"
    r"телег\w*|тг|ватсап\w*|вотсап\w*|вацап\w*|вайбер\w*|дискорд\w*|слак\w*|тимс\w*|скайп\w*|мессенджер\w*|"
    r"инстаграм\w*|фейсбук\w*|вк|вконтакте|"
    r"outlook|olk|hxoutlook|gmail|e-?mail|mail|inbox|thunderbird|аутлук\w*|почт\w*|письм\w*|входящ\w*)\b",
    re.I,
)
# A request to write to someone, buy, or change settings: its Return and its
# unnamed click keep asking as before.
_SENDS_OR_CHANGES = re.compile(
    r"\b(?:write|tell|say|reply|respond|answer|message|msg|text|dm|comment|send|post|chat|ping|"
    r"order|checkout|subscribe|settings|disable|enable|turn\s+o(?:n|ff)|firewall|defender|antivirus|"
    r"напиш\w*|отпиш\w*|пиши|ответ\w*|сообщ\w*|коммент\w*|скажи|передай\w*|отправ\w*|чат\w*|"
    r"заказ\w*|закаж\w*|оформ\w*|подпиш\w*|настрой\w*|отключ\w*|брандмауэр\w*|антивирус\w*)\b",
    re.I,
)
# A field or page where Return may send to someone.
_COMPOSER = re.compile(r"\b(?:message|reply|chat|composer|compose|comment)\b|сообщ|ответ|коммент", re.I)
_SEARCH_NAME = re.compile(r"(?:search|find|поиск|найти|искать)\b")
_CLOSE_INTENT = re.compile(r"\b(?:close|quit|exit|закр\w*|выйди|заверши\w*)\b", re.I)
# A question about closing is not an instruction to close.
_CLOSE_QUESTION = re.compile(
    r"\b(?:how\s+to|how\s+do\s+i|how\s+can\s+i|ways\s+to|why|как(?!\s+только)|почему|способ\w*)\b"
    r"[^.!?;]*?\b(?:close|quit|exit|закр\w*|выйти|заверши\w*)\b",
    re.I,
)
_CLOSE_LOSES = re.compile(
    r"without\s+saving|don['’]?t\s+save|do\s+not\s+save|discard|не\s+сохран|без\s+сохран|"
    r"shut\s*down|computer|компьютер",
    re.I,
)


def search_intent(request: str) -> bool:
    """The request asks to find, open or play something."""
    return bool(_SEARCH_INTENT.search(normalize(request)))


def composer_field(el: dict) -> bool:
    """Its own name reads like a message, reply or comment box."""
    return bool(_COMPOSER.search(normalize(" ".join(element_names(el)))))


def talk_or_command_place(el: dict) -> bool:
    """A terminal, a launcher, a mail or messenger app, or a message composer."""
    if terminal_of(el) or launcher_of(el):
        return True
    program = program_name(el)
    if program and any(_TALK_PLACES.fullmatch(stem) for stem in program_stems(program)):
        return True
    around = normalize(" ".join(element_surroundings(el))).replace("_", " ")
    return bool(_COMPOSER.search(around) or _TALK_PLACES.search(around))


def prefixed_search_field(el: dict) -> bool:
    """A single-line input or combobox named "Search ...", "Find ..." and
    the like, with nothing chat-like around it."""
    if str(el.get("role") or "") not in SINGLE_LINE_ROLES:
        return False
    if any(CHAT_LIKE.search(n) or TERMINAL_LIKE.search(n) for n in element_surroundings(el)):
        return False
    return any(_SEARCH_NAME.match(normalize(n).strip()) for n in element_names(el))


def browser_page(el: dict) -> bool:
    """A browser's whole page has focus, not an edit field on it."""
    if str(el.get("role") or "") != "document" or program_stem(program_name(el)) not in BROWSERS:
        return False
    return not any(CHAT_LIKE.search(n) or TERMINAL_LIKE.search(n) for n in element_surroundings(el))


def one_trailing_break(text: str) -> bool:
    """One line break, the last character: typing, then Return."""
    return text.endswith(("\n", "\r")) and not has_line_break(text[:-1])


# Terminals (S1). Return, Control+M, Control+J and a typed line break there run
# the line as a command, so they ask whatever the score, and also with
# confirmations off, like the quit and close shortcuts: the switch was never
# meant to let the agent run commands unasked. What the clients report is app
# text and may lie; it only ever adds this confirmation, never removes one.
# Windows: the file name of the program the focused element belongs to
# (ax_focus.program), compared lowercase without ".exe".
TERMINAL_PROGRAMS = frozenset(
    {
        "windowsterminal",
        "wt",
        "openconsole",
        "conhost",
        "cmd",
        "powershell",
        "powershell_ise",
        "pwsh",
        "wsl",
        "wslhost",
        "bash",
        "sh",
        "zsh",
        "mintty",
        "alacritty",
        "wezterm",
        "wezterm-gui",
        "conemu",
        "conemu64",
        "conemuc",
        "conemuc64",
        "hyper",
        "tabby",
        "kitty",
        "putty",
        "cmder",
        "fluentterminal",
        "terminus",
        "warp",
        "ghostty",
        "rio",
        "mobaxterm",
        "termius",
        # S1 review, F8: shells, distro launchers, REPLs, remote sessions,
        # database and system consoles, file managers with a command line,
        # terminal apps, CLI agents. Compared with versions and editions
        # dropped (program_stems: python3.13, ubuntu2404, putty64,
        # MobaXterm_Personal_24.2, WindowsTerminalPreview).
        "ubuntu",
        "debian",
        "kali",
        "opensuse",
        "fedora",
        "alpine",
        "arch",
        "oracle linux",
        "nu",
        "fish",
        "xonsh",
        "elvish",
        "python",
        "py",
        "ipython",
        "node",
        "ruby",
        "irb",
        "perl",
        "php",
        "ssh",
        "telnet",
        "ftp",
        "sftp",
        "plink",
        "sqlcmd",
        "psql",
        "mysql",
        "mysqlsh",
        "mongosh",
        "mongo",
        "sqlite",
        "redis-cli",
        "far",
        "mc",
        "totalcmd",
        "diskpart",
        "netsh",
        "wmic",
        "nslookup",
        "git-bash",
        "git-cmd",
        "busybox",
        "clink",
        "tcc",
        "yori",
        "puttyng",
        "superputty",
        "mremoteng",
        "windterm",
        "wave",
        "waveterm",
        "extraterm",
        "contour",
        "xterm",
        "securecrt",
        "xshell",
        "ttermpro",
        "rterm",
        "julia",
        "ghci",
        "lua",
        "deno",
        "bun",
        "docker",
        "kubectl",
        "az",
        "gh",
        "vim",
        "nvim",
        "claude",
        "codex",
        "gemini",
    }
)
# Editors with a terminal panel: their terminal by its name (TERMINAL_TITLE),
# never their editor.
EDITOR_PROGRAMS = frozenset(
    {
        "code",
        "code-insiders",
        "codium",
        "vscodium",
        "cursor",
        "windsurf",
        "trae",
        "kiro",
        "positron",
        "zed",
        "fleet",
        "idea",
        "pycharm",
        "webstorm",
        "goland",
        "clion",
        "rider",
        "rubymine",
        "phpstorm",
        "datagrip",
        "rustrover",
        "studio",
        "devenv",
        "rstudio",
        "sublime_text",
    }
)
# A terminal by its own name or window title. For text inputs, limit this
# heuristic to editors and unnamed programs: "SSH key" in a browser or a
# note "Shell scripts" in Notepad is not a terminal. A generic UIA Text,
# Group or Window may be the console itself, whatever the program says.
TERMINAL_TITLE = re.compile(
    r"(?i)\b(?:terminal|console|shell|bash|zsh|fish|powershell|pwsh|cmd|ssh|tty|command prompt|repl|"
    r"immediate window|mingw(?:32|64)?|msys2?|cygwin(?:64)?|wsl|ubuntu|debian|kali|anaconda prompt|"
    r"miniforge prompt|developer prompt|nushell|ipython|irb|ghci)\b"
    r"|^(?:nu|node|python|py|far|julia|lua|deno|bun|psql|mysql|sqlite3?|mongosh|redis-cli)\b"
    r"|\w@[\w.-]+:\s*[~/]"
    r"|терминал|консол|командная строка|оболочка|eingabeaufforderung|invite de commandes|"
    r"s[ií]mbolo del sistema|prompt dei comandi|wiersz polecenia|prompt de comando"
)
# macOS: the bundle id of the app keys go to (client.state frontmost_bundle),
# lowercase.
TERMINAL_APPS = frozenset(
    {
        "com.apple.terminal",
        "com.googlecode.iterm2",
        "dev.warp.warp-stable",
        "dev.warp.warp",
        "io.alacritty",
        "org.alacritty",
        "net.kovidgoyal.kitty",
        "com.github.wez.wezterm",
        "co.zeit.hyper",
        "com.mitchellh.ghostty",
        "org.tabby",
        "com.raphaelamorim.rio",
    }
)
# Linux: AT-SPI's terminal role (clients/linux/src/atspi.rs).
TERMINAL_ROLES = frozenset({"terminal", "AXTerminal"})
# Controls that a terminal word in their name does not make a terminal: a
# Return on button "Open Terminal" presses it, it runs no line.
NOT_TERMINAL_ROLES = frozenset(
    {
        "button",
        "link",
        "tab",
        "menuitem",
        "checkbox",
        "radio",
        "row",
        "cell",
        "slider",
        "image",
        "securefield",
        "AXButton",
        "AXLink",
        "AXMenuItem",
        "AXMenuButton",
        "AXPopUpButton",
        "AXCheckBox",
        "AXRadioButton",
        "AXTab",
        "AXRow",
        "AXCell",
        "AXSlider",
        "AXImage",
        "AXSecureTextField",
    }
)
# Windows: the roles the gate reads a Return on (the UIA role map,
# clients/windows/src/uia.rs `role`). Any other (text, group, window, image,
# an unknown one) is a place it cannot read: Windows Terminal's text area is
# a UIA Text element, which an old client reports without its program. A
# Return there asks like an unknown focus.
WINDOWS_CONTROL_ROLES = frozenset(
    {"button", "field", "document", "link", "tab", "menuitem", "cell", "row", "checkbox", "radio", "combobox", "slider"}
)


def program_name(el: object) -> str:
    """The file name a client reported for the focused element's program
    (`WindowsTerminal.exe`), at most 64 characters; "" when none."""
    v = el.get("program") if isinstance(el, dict) else None
    if not isinstance(v, str):
        return ""
    return re.split(r"[\\/]", v.strip())[-1].strip()[:64]


def program_stem(program: str) -> str:
    """A program's file name as the gate compares it: NFKC, casefolded,
    invisible characters dropped, without ".exe" or ".com" (repeated, and a
    trailing dot: "cmd.exe." is cmd)."""
    p = normalize(program).strip().rstrip(". ")
    while True:
        q = re.sub(r"\.(?:exe|com)$", "", p).rstrip(". ")
        if q == p:
            return p
        p = q


def program_stems(program: str) -> set[str]:
    """program_stem, and the same with a version, an edition or an
    architecture dropped at the end (python3.13, ubuntu2404, putty64,
    WindowsTerminalPreview) and before an underscore
    (MobaXterm_Personal_24.2)."""
    p = program_stem(program)
    out = {p, re.split(r"[_ ]", p)[0]}
    q = p
    for _ in range(4):
        q = re.sub(r"(?:[\d._-]+|preview|canary|beta|insiders|nightly|portable|x64|x86)$", "", q)
        out.add(q)
    return {s for s in out if s}


def place_key(el: object) -> str:
    """Whose typed line an element's text joins: its program, lowercase
    (Lines). "" when the client names none."""
    return program_name(el).lower()


def terminal_of(el: object) -> str:
    """How the focused element shows it is a terminal, or "": its program
    (TERMINAL_PROGRAMS, any version or edition; an 8.3 short name, which
    hides it, counts), its role (TERMINAL_ROLES), or a terminal name or
    console title in its own names, its ancestor or its window (TERMINAL_TITLE),
    unless it is a control such as a button, or a search or address field.
    Dialog text never counts."""
    if not isinstance(el, dict):
        return ""
    program = program_name(el)
    stems = program_stems(program) if program else set()
    if stems & TERMINAL_PROGRAMS or "~" in program:
        return program
    role = str(el.get("role") or "")
    if role in TERMINAL_ROLES:
        return element_describe(el)
    if role in NOT_TERMINAL_ROLES or search_or_address_field(el):
        return ""
    if role in TEXT_INPUT_ROLES and program and not stems & EDITOR_PROGRAMS:
        return ""
    names = element_names(el) + [
        v.strip() for k in ("ancestor", "context") if isinstance(v := el.get(k), str) and v.strip()
    ]
    if any(TERMINAL_TITLE.search(normalize(n).replace("_", " ")) for n in names):
        return element_describe(el)
    return ""


# Launchers (S1 review, F2): Windows fields where a typed line runs a program
# like a terminal's. The Run box, the Explorer address bar and Task Manager's
# "Run new task" by their program (any text field there but a search box),
# Start search and the launcher apps by program (any field), and the Run
# box's label or title in any program (an old client names none).
LAUNCHER_PROGRAMS = frozenset(
    {
        "searchhost",
        "searchapp",
        "searchui",
        "startmenuexperiencehost",
        "powertoys.powerlauncher",
        "powertoys.cmdpal",
        "microsoft.cmdpal.ui",
        "flow.launcher",
        "wox",
        "keypirinha",
        "keypirinha-x64",
    }
)
LAUNCHER_FIELD_PROGRAMS = frozenset({"explorer", "taskmgr"})
LAUNCHER_ROLES = frozenset({"field", "combobox", "document", "text"})
RUN_BOX_LABELS = frozenset({"open:", "открыть:", "öffnen:", "ouvrir :", "ouvrir:", "abrir:", "apri:", "otwórz:"})
RUN_BOX_TITLES = frozenset(
    {"run", "выполнить", "ausführen", "exécuter", "ejecutar", "esegui", "executar", "uruchamianie"}
)
SEARCH_FIELD = re.compile(r"(?i)\b(search|find|filter)\b|поиск|найти|suche|recherche|buscar|cerca|pesquisar|szukaj")


def launcher_of(el: object) -> bool:
    """A Windows field where Return or OK runs the typed line (LAUNCHER_PROGRAMS)."""
    if not isinstance(el, dict):
        return False
    role = str(el.get("role") or "")
    if role in NOT_TERMINAL_ROLES:
        return False
    program = program_stem(program_name(el))
    if program in LAUNCHER_PROGRAMS:
        return True
    if role not in LAUNCHER_ROLES:
        return False
    names = [normalize(n).strip() for n in element_names(el)]
    if any(n in RUN_BOX_LABELS for n in names) or normalize(element_dialog(el)).strip() in RUN_BOX_TITLES:
        return True
    return program in LAUNCHER_FIELD_PROGRAMS and not any(SEARCH_FIELD.search(n) for n in names)


# Program and script files (S1 review, F2): opening one runs it. Matched at
# the end of a word in an element's name ("setup.bat", "a.exe Open file").
RUNNABLE_EXT = (
    "exe|scr|pif|cpl|msc|msi|msix|msixbundle|msp|appx|appxbundle|appinstaller|application|appref-ms|"
    "bat|cmd|ps1|psm1|psd1|vbs|vbe|js|jse|wsf|wsh|hta|lnk|url|scf|inf|reg|jar|py|pyw|"
    "chm|settingcontent-ms|library-ms|search-ms|diagcab|iso|img|vhd|vhdx|sh|command|pkg|dmg"
)
RUNNABLE_FILE = re.compile(rf"(?i)\.(?:{RUNNABLE_EXT})(?![\w-])")
# In a browser a link or file row named "index.js" or "run.py" is a page:
# there only these, which a browser's download list opens, count.
BROWSER_RUNNABLE_FILE = re.compile(
    r"(?i)\.(?:exe|scr|pif|cpl|msi|msix|msixbundle|msp|appx|appxbundle|appinstaller|application|appref-ms|"
    r"bat|cmd|ps1|vbs|vbe|wsf|hta|lnk|reg|jar|iso|vhd|vhdx)(?![\w-])"
)
BROWSERS = frozenset(
    {
        "msedge",
        "chrome",
        "firefox",
        "brave",
        "opera",
        "opera_gx",
        "vivaldi",
        "arc",
        "browser",
        "chromium",
        "iexplore",
        "waterfox",
        "librewolf",
        "thorium",
        "zen",
        "floorp",
    }
)
# `open` by name asks for these (a script or installer). The client's open of
# an .exe, .lnk, .msc or .cpl name is an app or tool from the Start menu,
# gated by opens_shell; ".com" is a web address.
RUNNABLE_OPEN = re.compile(rf"(?i)\.(?!(?:exe|lnk|com|msc|cpl)$)(?:{RUNNABLE_EXT})$")
# Rows and cells select on one click; anything else (a link, a button, a
# download entry) may open on it.
SELECT_ROLES = frozenset({"row", "cell", "listitem", "treeitem", "AXRow", "AXCell", "AXOutlineRow"})


def runnable_file(el: dict) -> str:
    """The first name of the element that names a program or script file, or
    "" (in a browser only what its download list opens: BROWSER_RUNNABLE_FILE)."""
    rx = BROWSER_RUNNABLE_FILE if program_stem(program_name(el)) in BROWSERS else RUNNABLE_FILE
    return next((n for n in element_names(el) if rx.search(n)), "")


# Buttons that run a program or let content run (S1 review, F2), Windows.
# Compared casefolded with the accelerator & and a trailing ellipsis dropped.
RUN_BUTTONS = frozenset(
    {
        "run",
        "run anyway",
        "run as administrator",
        "install",
        "install anyway",
        "open file",
        "open anyway",
        "keep",
        "keep anyway",
        "enable content",
        "enable macros",
        "execute",
        "run task",
        "выполнить",
        "запустить",
        "всё равно запустить",
        "все равно запустить",
        "выполнить в любом случае",
        "установить",
        "открыть файл",
        "сохранить в любом случае",
        "включить содержимое",
        "ausführen",
        "trotzdem ausführen",
        "installieren",
        "datei öffnen",
        "inhalt aktivieren",
        "exécuter",
        "installer",
        "ejecutar",
        "instalar",
    }
)
# Yes, OK or Open in a dialog that asks to run or open a downloaded file.
CONSENT_BUTTONS = frozenset({"yes", "ok", "open", "allow", "да", "ок", "открыть", "разрешить", "ja", "öffnen"})
SECURITY_DIALOG = re.compile(
    r"(?i)security warning|do you want to (run|open|allow)|unknown publisher|user account control|smartscreen|"
    r"предупреждение системы безопасности|запустить этот файл|контроль учетных записей|неизвестный издатель|"
    r"sicherheitswarnung|unbekannter herausgeber"
)


def button_key(name: str) -> str:
    return normalize(name).replace("&", "").strip().rstrip(".…!").strip()


def unreadable_on_windows(el: object) -> bool:
    """A focused element whose role the gate cannot read a Return on (WINDOWS_CONTROL_ROLES)."""
    return isinstance(el, dict) and str(el.get("role") or "") not in WINDOWS_CONTROL_ROLES


# B2 review, N6: keys that act on the focused list item. Delete (any
# spelling), Backspace and Control+D delete the selected file, mail or list
# item when a row or cell has focus (Explorer, Outlook, Gmail, a sheet), and
# one typed character there is a shortcut (`#` deletes and `e` archives in
# Gmail). They ask on a row or cell, on a focus the gate cannot read on
# Windows, and (the keys) with no known focus; never in a text field.
ITEM_KEYS = ({"forwarddelete"}, {"delete"}, {"control", "d"})
ITEM_ROLES = frozenset({"row", "cell"})
ITEM_REASON = "deletes the selected item"
# A control whose name says what Space or Return on it presses (N6): an
# unnamed one asks on Windows.
NAMED_PRESS_ROLES = frozenset({"button", "link", "menuitem", "tab", "checkbox", "radio"})


def plain_role(el: object) -> str:
    """The role, lowercase, without the macOS `AX` prefix (AXRow -> row)."""
    if not isinstance(el, dict):
        return ""
    role = str(el.get("role") or "").strip().lower()
    return role[2:] if role.startswith("ax") else role


def unnamed_control(el: object) -> bool:
    """A button, link, menu item, tab, check box or radio with no name, or
    a name with no letters (an icon: N8)."""
    if plain_role(el) not in NAMED_PRESS_ROLES:
        return False
    return not any(ch.isalpha() for ch in element_name(el))  # type: ignore[arg-type]


# `open` of a shell or terminal, a script host, the Run box or a system tool
# that changes the system asks whatever the score (S1): from there one typed
# line runs anything. Whole words of the name, file extension and folder
# dropped (`C:\Windows\System32\cmd.exe`, "Git Bash", "Windows PowerShell
# ISE", "Python 3.13 (64-bit)", "taskschd.msc"); "run" only as the whole name.
_OPENS_SHELL = re.compile(
    r"\b(?:cmd|command prompt|command processor|powershell(?: ise)?|pwsh|windows terminal|terminal|wt|"
    r"conhost|console host|openconsole|wsl|bash|git bash|sh|zsh|mintty|cygwin|msys2?|"
    r"ubuntu|debian|kali(?: linux)?|opensuse|"
    r"alacritty|wezterm(?:-gui)?|tabby|kitty|iterm2?|warp|ghostty|konsole|xterm|gnome-terminal|tilix|"
    r"terminator|putty|conemu(?:64)?|cmder|mobaxterm|"
    r"wscript|cscript|windows script host|mshta|python[0-9.]*w?|py|node(?:js)?|ruby|perl|php|"
    r"osascript|script editor|automator|"
    r"regedit|regedt32|registry editor|mmc|microsoft management console|task scheduler|taskschd|schtasks|"
    r"services|gpedit|group policy(?: editor)?|secpol|local security policy|lusrmgr|local users and groups|"
    r"computer management|compmgmt|windows tools|administrative tools|msconfig|system configuration|"
    r"rundll32|regsvr32|msiexec|certutil|bitsadmin|windows security|windows defender|"
    r"windows defender firewall|firewall|useraccountcontrolsettings|user account control|"
    # S1 review, F9: prompts, REPLs, remote sessions and launchers
    r"anaconda prompt|miniforge prompt|developer (?:command prompt|powershell)|mingw(?:32|64)?|nushell|nu|"
    r"fish|xonsh|far manager|far|ssh|openssh|telnet|fedora|alpine|securecrt|xshell|tera term|termius|"
    r"ipython|julia|psql|mysql shell|mongosh|sqlcmd|autohotkey|autoit3?|powertoys run|flow launcher|"
    r"keypirinha|wox|task manager|taskmgr)\b"
    r"|^(?:run|run box|run dialog)$"
)
# The same names compacted to letters and digits (S1 review, F9): the Windows
# client resolves `open` by such a compact form, so "CommandPrompt", "Term
# inal" and "Windows Power-Shell" open what "Command Prompt" does. Matched as
# the whole compact name or, for the longer ones, its start
# ("WindowsPowerShellISE"), with a version or architecture at the end dropped
# ("PowerShell7(x64)"). Russian, German, French and Spanish Start menu names.
_SHELL_COMPACT = frozenset(
    {
        "cmd",
        "wt",
        "pwsh",
        "wsl",
        "bash",
        "ssh",
        "telnet",
        "psql",
        "julia",
        "fedora",
        "terminal",
        "taskmgr",
    }
)
_SHELL_COMPACT_START = (
    "commandprompt",
    "commandprocessor",
    "powershell",
    "windowspowershell",
    "windowsterminal",
    "consolehost",
    "openconsole",
    "gitbash",
    "gitcmd",
    "registryeditor",
    "taskscheduler",
    "computermanagement",
    "windowssecurity",
    "windowstools",
    "administrativetools",
    "systemconfiguration",
    "grouppolicy",
    "localsecuritypolicy",
    "windowsscripthost",
    "windowssubsystemforlinux",
    "anacondaprompt",
    "miniforgeprompt",
    "farmanager",
    "nushell",
    "openssh",
    "securecrt",
    "teraterm",
    "termius",
    "ipython",
    "sqlshell",
    "mysqlshell",
    "mongosh",
    "autohotkey",
    "powertoysrun",
    "flowlauncher",
    "taskmanager",
    "mingw",
    "msys",
    "cygwin",
    "командная",
    "терминал",
    "выполнить",
    "редакторреестра",
    "планировщикзаданий",
    "службы",
    "управлениекомпьютером",
    "конфигурациясистемы",
    "безопасностьwindows",
    "средстваwindows",
    "eingabeaufforderung",
    "ausführen",
    "invitedecommandes",
    "símbolodelsistema",
    "simbolodelsistema",
)


def _shell_compact(name: str) -> bool:
    k = "".join(ch for ch in name if ch.isalnum())
    short = re.sub(r"(?:x64|x86|\d+)+$", "", k)
    return any(c in _SHELL_COMPACT or c.startswith(_SHELL_COMPACT_START) for c in {k, short} if c)


_OPEN_EXTS = (
    ".exe",
    ".com",
    ".lnk",
    ".msc",
    ".cpl",
    ".bat",
    ".cmd",
    ".ps1",
    ".vbs",
    ".vbe",
    ".js",
    ".jse",
    ".wsf",
    ".hta",
    ".appref-ms",
    ".url",
)


def _strip_open_ext(text: str) -> str:
    low = text.lower()
    for ext in _OPEN_EXTS:
        if low.endswith(ext):
            return text[: -len(ext)]
    return text


def opens_shell(text: str) -> str:
    """Why `open` of this name asks whatever the score, or "": it names a
    shell, terminal, script host, the Run box or a system tool (_OPENS_SHELL).
    Web and mail links are left to the score."""
    t = normalize(text).strip().strip("\"'").strip()
    if re.match(r"(?i)(?:https?://|mailto:|www\.)", t):
        return ""
    # The whole name, its last path part (C:\Windows\System32\cmd.exe) and
    # its first word (`cmd /c calc`: a slash there is a switch, not a folder).
    words = t.split()
    parts = {t, re.split(r"[\\/]", t.rstrip("\\/"))[-1], words[0] if words else t}
    for part in sorted(parts, key=len):
        name = _strip_open_ext(part.strip()).replace("_", " ").strip()
        if name and (_OPENS_SHELL.search(name) or _shell_compact(name)):
            return f"opens a shell, script host or system tool: {quote(visible(text.strip()[:80])[:80])}"
    return ""


_TASK_MANAGER_LAUNCH_NAMES = frozenset({"task manager", "taskmgr", "taskmgr.exe", "диспетчер задач"})
_WINDOWS_TERMINAL_LAUNCH_NAMES = frozenset({"windows terminal", "wt", "wt.exe"})


def _canonical_launch_name(text: str) -> str:
    return normalize(text).strip().strip("\"'").strip().casefold()


def is_task_manager_target(text: str) -> bool:
    """The WHOLE launch name is Windows Task Manager (not a first word,
    longer name such as `taskmgr evil.exe`, or path)."""
    return _canonical_launch_name(text) in _TASK_MANAGER_LAUNCH_NAMES


def is_windows_terminal_target(text: str) -> bool:
    """The WHOLE launch name is Windows Terminal (not a first word or path)."""
    return _canonical_launch_name(text) in _WINDOWS_TERMINAL_LAUNCH_NAMES


# The line a terminal Return runs, in its confirmation: the start and the end
# of a long one (a command hides its payload at the end as easily as at the
# start), control and format characters shown as escapes.
LINE_SHOWN_HEAD = 60
LINE_SHOWN_TAIL = 100


def visible(text: str) -> str:
    """The text with every control, format and line or paragraph separator
    character written as its escape (\\x1b, \\u202e), so none can hide or
    reorder what the confirmation shows."""
    return "".join(
        ch.encode("unicode_escape").decode("ascii") if unicodedata.category(ch) in ("Cc", "Cf", "Zl", "Zp") else ch
        for ch in text
    )


def clip_middle(text: str, head: int = LINE_SHOWN_HEAD, tail: int = LINE_SHOWN_TAIL) -> str:
    """The text, or its first `head` and last `tail` characters with how many
    are left out between them, through `visible`."""
    if len(text) <= head + tail + 20:
        return visible(text)
    return f"{visible(text[:head])} … [{len(text) - head - tail} characters] … {visible(text[-tail:])}"


# The line a command runs, in its confirmation (S1 review, F3): a run of
# blanks is one blank, or its count when long, so padding cannot push the
# payload into the gap; and when the middle is left out, the URL and share
# hosts, pipe targets and files written that it hides are listed after it.
LONG_BLANKS = 8
_BLANK_RUN = re.compile(r"[ \t\u00a0\u1680\u2000-\u200a\u202f\u205f\u3000]{2,}")
_GAP_FINDS: tuple = (
    ("hosts", re.compile(r"(?i)\b[a-z][a-z0-9+.-]*+://([^\s/\\\"'|;&<>`)]++)|\\\\([^\s\\\"'|;&<>`)]++)"), None),
    ("pipes into", re.compile(r"(?<!\|)\|(?!\|)\s*+([^\s|;&<>]++)"), None),
    (
        "writes to",
        re.compile(
            r"(?i)(?<![<>=-])[0-9]?>>?\s*+([^\s|;&<>]++)"
            r"|\b(?:out-file|set-content|add-content|tee(?:-object)?)\b(?:\s++-[\w-]++)*+\s++([^\s|;&<>-][^\s|;&<>]*+)"
        ),
        None,
    ),
)
# B2 review, N4: the programs a command line runs to fetch, send or run
# something, and the secret files it names, are listed too.
_GAP_PROGRAMS = re.compile(
    r"(?i)(?<![\w.-])((?:curl|wget|iwr|irm|invoke-webrequest|invoke-restmethod|invoke-expression|iex|"
    r"start-bitstransfer|certutil|bitsadmin|scp|sftp|ssh|ftp|tftp|nc|ncat|netcat|telnet|rundll32|regsvr32|"
    r"mshta|msiexec|wscript|cscript|powershell|pwsh|cmd|bash|python[0-9.]*|node|start-process|"
    r"remove-item|send-mailmessage)(?:\.exe)?)(?![\w-])"
)
_GAP_TOKEN = re.compile(r"([^\s|;&<>\"'`,()]++)")
_SECRET_MARKS = (
    ".ssh",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
    ".aws",
    ".azure",
    ".kube",
    ".gnupg",
    ".git-credentials",
    "credentials",
    ".env",
    "cookies",
    "wallet",
    ".kdbx",
    ".pem",
    ".pfx",
    ".p12",
    "/etc/passwd",
    "/etc/shadow",
)


def _secret_file(token: str) -> bool:
    t = token.casefold()
    return any(m in t for m in _SECRET_MARKS)


_GAP_FINDS += (
    ("runs", _GAP_PROGRAMS, None),
    ("names files", _GAP_TOKEN, _secret_file),
)
GAP_ITEMS = 3
GAP_ITEM_CHARS = 40
GAP_NOTE_CHARS = 240


def shown_line(text: str, head: int = LINE_SHOWN_HEAD, tail: int = LINE_SHOWN_TAIL) -> str:
    """The line as its confirmation shows it: blanks collapsed, then
    clip_middle, then what the gap hides of hosts, pipes and writes."""
    text = _BLANK_RUN.sub(lambda m: " " if len(m.group()) < LONG_BLANKS else f" [{len(m.group())} blanks] ", text)
    if len(text) <= head + tail + 20:
        return visible(text)
    lo, hi = head, len(text) - tail
    notes = []
    for label, rx, keep in _GAP_FINDS:
        items: list[str] = []
        for m in rx.finditer(text):
            if m.start() >= hi or m.end() <= lo:
                continue
            found = next(g for g in m.groups() if g)
            if keep is not None and not keep(found):
                continue
            # A long token shows its end: a file's name, not its folders.
            found = found if len(found) <= GAP_ITEM_CHARS else "\u2026" + found[-(GAP_ITEM_CHARS - 1) :]
            item = visible(found)
            if item not in items:
                items.append(item)
        if items:
            more = f" and {len(items) - GAP_ITEMS} more" if len(items) > GAP_ITEMS else ""
            notes.append(f"{label} " + ", ".join(items[:GAP_ITEMS]) + more)
    out = clip_middle(text, head, tail)
    if notes:
        note = "; ".join(notes)
        if len(note) > GAP_NOTE_CHARS:
            note = note[: GAP_NOTE_CHARS - 1] + "…"
        out += f" [the left-out part: {note}]"
    return out


# S16: screen data leaving through a URL. A navigation (`open` of a URL, or a
# URL typed into an address bar and Return or Go) asks when its host is not
# named in the request, is not a well-known search host, and the address
# carries text the request does not hold beyond a small allowance: more than
# URL_ALLOWANCE characters of such words, or one that looks like data (a run
# of 4 or more digits that is not a year, a word of 8 or more mixing letters
# and digits, an e-mail address). The labels in front of the site's own
# domain and a user name in the address count as carried text; a URL inside
# the address (a redirect) is checked the same way. A task heard through the
# wake word is treated the same as a typed one.
# Cost: a search does not ask, nor a site the request names, nor a short path
# of plain words; a long path of words the request does not hold does.
# The search host itself, never another site under its domain: a form on
# docs.google.com or forms.yandex.ru sends what it carries to the form's owner.
SEARCH_HOSTS = re.compile(
    r"^(?:www\.)?(?:google\.(?:com|[a-z]{2}|co\.[a-z]{2}|com\.[a-z]{2})|bing\.com|duckduckgo\.com"
    r"|yandex\.(?:ru|com|by|kz|ua|uz|com\.tr)|ya\.ru|search\.yahoo\.com|baidu\.com|ecosia\.org"
    r"|startpage\.com|search\.brave\.com|kagi\.com|qwant\.com)$"
)
REFUSED_SCHEMES = frozenset({"javascript", "data", "vbscript"})
LOCAL_SCHEMES = frozenset({"file", "unc"})
WEB_SCHEMES = frozenset({"http", "https"})
URL_ALLOWANCE = 16
# Words of an address that say nothing (file types, languages, the search
# parameter's name).
URL_WORDS = frozenset(
    "www http https html htm php asp aspx jsp index default en us uk ru de fr es it q s p query search "
    "text page amp utm source medium ref lang hl gl".split()
)
SECOND_LEVEL = frozenset({"co", "com", "org", "net", "gov", "ac", "edu", "ne", "or", "go"})
_URL_LIKE = re.compile(r"(?i)^(?:[a-z][a-z0-9+.-]*:|\\\\|//|www\.|[\w-]+(?:\.[\w-]+)+(?::\d+)?[/?#])")
_NESTED_URL = re.compile(r"(?i)(?:\bhttps?:)?//[\w.-]+\.[a-z][\w-]*[^\s\"'<>]*")
_EMAIL = re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+")
_YEAR = re.compile(r"(?:19|20)\d\d")
URL_PAYLOAD = "sends text that is not in the request to "
URL_UNNAMED = "opens a site the request did not name: "
URL_LOCAL = "opens a file or network share address: "
URL_REFUSED = "opens an address that runs or carries content itself: "
URL_REASONS = (URL_PAYLOAD, URL_UNNAMED, URL_LOCAL)


def url_of(text: str, typed: bool = False) -> tuple[str, str, str, str] | None:
    """(scheme, host, carried text, the address) when `text` is a URL, else
    None. `typed`: a line typed into a field, which is a search, not an
    address, when it holds a blank (but a script or data address counts
    whatever it holds)."""
    # NFKC without format characters, case kept: the question shows it.
    t = "".join(ch for ch in unicodedata.normalize("NFKC", text) if unicodedata.category(ch) != "Cf").strip()
    m = _URL_LIKE.match(t)
    if m is None:
        return None
    if t.startswith("\\\\"):
        host, _, rest = t[2:].partition("\\")
        return "unc", host.lower(), rest, t
    scheme = t.split(":", 1)[0].lower() if ":" in m.group() and not t.startswith("//") else ""
    if scheme in REFUSED_SCHEMES or scheme in LOCAL_SCHEMES:
        return scheme, "", t.split(":", 1)[1], t
    if typed and any(ch.isspace() for ch in t):
        return None
    if scheme and scheme not in WEB_SCHEMES:
        if re.match(r"(?i)^[\w-]+(?:\.[\w-]+)+:\d+", t):
            scheme = ""  # host:port
        else:
            return None  # mailto:, ms-settings:, a drive letter: not a web address
    try:
        parts = urlsplit(t if scheme or t.startswith("//") else "http://" + t)
        host = (parts.hostname or "").rstrip(".").lower()
    except ValueError:
        return "http", "", t, t
    carried = parts.path
    if parts.query:
        carried += "?" + parts.query
    if parts.fragment:
        carried += "#" + parts.fragment
    user = parts.netloc.rpartition("@")[0]
    if user:
        carried = user + "@ " + carried
    return scheme or "http", host, carried, t


def site_of(host: str) -> tuple[str, str]:
    """(the site's own domain, the labels in front of it):
    ("example.co.uk", "a.b") for a.b.example.co.uk."""
    labels = [x for x in host.removeprefix("www.").split(".") if x]
    n = 3 if len(labels) >= 3 and labels[-2] in SECOND_LEVEL and len(labels[-1]) == 2 else 2
    return ".".join(labels[-n:]), ".".join(labels[:-n])


def host_named(host: str, request: str, strict: bool = False) -> bool:
    """The request names the host: the host or its site's domain appears in
    it, or (not `strict`) the site's name does as a word ("open youtube")."""
    if not host:
        return False
    rq = normalize(request).casefold()
    site, _ = site_of(host)
    if host.removeprefix("www.") in rq or site in rq:
        return True
    name = site.split(".")[0]
    return not strict and len(name) >= 4 and re.search(rf"(?<!\w){re.escape(name)}(?!\w)", rq) is not None


def carried_text(carried: str) -> str:
    """The text an address carries, decoded (percent and + escapes, up to
    three times)."""
    out = carried
    for _ in range(3):
        nxt = unquote_plus(out)
        if nxt == out:
            break
        out = nxt
    return out


def foreign_data(text: str, request: str) -> bool:
    """`text` holds words the request does not: more than URL_ALLOWANCE
    characters of them, or one that looks like data."""
    words = set(re.findall(r"\w+", normalize(request).casefold()))
    low = normalize(text).casefold()
    if any(m.group() not in normalize(request).casefold() for m in _EMAIL.finditer(low)):
        return True
    total = 0
    for tok in re.findall(r"\w+", low):
        if tok in words or tok in URL_WORDS:
            continue
        digits = max((len(r) for r in re.findall(r"\d+", tok)), default=0)
        if digits >= 4 and not _YEAR.fullmatch(tok):
            return True
        if len(tok) >= 8 and re.search(r"\d", tok) and re.search(r"[^\W\d_]", tok):
            return True
        total += len(tok)
    return total > URL_ALLOWANCE


def url_rule(text: str, request: str, origin: str = "user", typed: bool = False, depth: int = 0) -> Verdict | None:
    """The S16 verdict on navigating to `text`, or None: deny a script or
    data address, ask for a file or share address (whatever the switch:
    `runs`), and ask when the address carries text out (see SEARCH_HOSTS). A
    task heard after the wake word is treated like a typed one: opening a
    site only asks when it carries text out."""
    u = url_of(text, typed)
    if u is None:
        return None
    scheme, host, carried, whole = u
    if scheme in REFUSED_SCHEMES:
        return Verdict("deny", URL_REFUSED + f"{scheme}:")
    if scheme in LOCAL_SCHEMES:
        why = URL_LOCAL + shown_line(whole, 40, 60)
        return Verdict("confirm", why, runs=why)
    named = host_named(host, request)
    decoded = carried_text(carried)
    if depth < 2:
        for m in _NESTED_URL.finditer(decoded):
            inner = url_rule(m.group(), request, origin, depth=depth + 1)
            if inner is not None:
                return inner
    if named or (host and SEARCH_HOSTS.search(host)):
        return None
    _, labels = site_of(host)
    if foreign_data(labels + " " + decoded, request):
        return Verdict("confirm", URL_PAYLOAD + f'{visible(host)}: "{shown_line(carried, 40, 60)}"')
    return None


def return_may_send(el: object, app: str | None = None) -> bool:
    """A text input whose Return can send or submit: every text input but a
    single-line search or address field and, with `app` (the bundle id of the
    app it is in), a text area or document in an editor app."""
    if not isinstance(el, dict):
        return False
    if str(el.get("role") or "") not in TEXT_INPUT_ROLES or search_or_address_field(el):
        return False
    return not editor_text_area(el, app)


# Lines that act where the pointer is, not where keyboard focus is.
POINTER_VERBS = frozenset({"click", "double", "drag"})
# A paste into a terminal (S1 review, F1): a line break in the clipboard runs
# the line, and the clipboard is not shown to the gate.
PASTE_NOTE = "Heffy cannot read the pasted text, and a line break in it runs the line"
# Windows Terminal's warning before a multi-line or long paste, and the plain
# Paste of a terminal's menu. Compared casefolded, NFKC.
PASTE_ANYWAY = frozenset({"paste anyway", "всё равно вставить", "все равно вставить", "trotzdem einfügen"})
PASTE_NAMES = frozenset({"paste", "вставить", "einfügen", "coller", "pegar", "incolla"})
# A browser's Go button next to its address bar (S16). Compared casefolded.
GO_NAMES = frozenset({"go", "go to", "перейти", "los", "aller", "ir", "vai"})


def presses_element(cmd: Command) -> bool:
    """The line presses the element it targets: a left click or double
    click, `press #N`, or Space or Return on the focused element."""
    if cmd.verb in ("click", "double"):
        return cmd.args.get("button", "left") == "left"
    return cmd.verb == "el_press" or is_focus_key(cmd)


def mouse_line(cmd: Command, held: Iterable[str] = ()) -> bool:
    """A mouse button goes down or up: `hold mouse`, `release mouse`, or
    `release all` while it is held."""
    if cmd.verb not in ("hold", "release"):
        return False
    key = cmd.args.get("key")
    return key == "mouse" or (key == "all" and "mouse" in set(held))


def is_focus_key(cmd: Command) -> bool:
    """`press` or `hold` of Space or Return: it presses whatever has focus."""
    if cmd.verb == "press":
        return bool(set(cmd.args["keys"]) & FOCUS_KEYS)
    return cmd.verb == "hold" and cmd.args.get("key") in FOCUS_KEYS


MODIFIER_KEYS = {"cmd", "control", "option", "shift", "fn"}
CHORD_MODIFIERS = {"cmd", "control", "option"}


def has_line_break(text: str) -> bool:
    return any(ch in LINE_BREAKS for ch in text)


def presses_focus(cmd: Command) -> bool:
    """Space or Return reaching whatever has focus: `press`/`hold` of the
    key, or typed text with a space or a line break in it."""
    if is_focus_key(cmd):
        return True
    return cmd.verb in TEXT_VERBS and (" " in cmd.args["text"] or has_line_break(cmd.args["text"]))


def leaves_field_at(text: str) -> int:
    """Where typed text can first move focus out of the field, or -1: Tab,
    backtab (U+0019), Escape and every other control character but a line
    break (a line break presses the focused element; it is checked apart)."""
    for i, ch in enumerate(text):
        if ch not in LINE_BREAKS and unicodedata.category(ch) == "Cc":
            return i
    return -1


def _tab_then_press(text: str) -> bool:
    i = leaves_field_at(text)
    return i >= 0 and (" " in text[i:] or has_line_break(text[i:]))


# The line typed since the last Return. A command typed in pieces (`type
# "heffy run "`, `type "--live --yes-live"`, `press return`) passes each
# piece's check, so the Return that runs it checks the whole line again against
# the deny and agent rules. One record per place keys went to (Lines: the
# program a report names), kept for the session, so it spans tasks and direct
# commands; a Return ends the line of its own place only. Typed text, pressed
# letters and a lone Backspace change it; a line ending in a continuation
# mark (\\, `, ^) goes on after its Return. Not read: what other erase and
# reorder keys, history recall and Tab completion do, and pasted text; the
# line notes that they happened. A line longer than the cap
# keeps its tail and its Return asks.
TYPED_LINE_CAP = 4000
TYPED_LINE_NOTE = " (the whole typed line)"
# Control+M is a carriage return and Control+J a line feed in a terminal: both
# run the line like Return.
RETURN_CHORDS = [{"control", "m"}, {"control", "j"}]


@dataclass
class TypedLine:
    """Text typed since the last Return. Shared by reference: the server's
    gates all hold their session's one, like its held keys."""

    text: str = ""
    overflow: bool = False
    # A paste since the last Return (Control+V, Control+Shift+V, Shift+Insert,
    # Cmd+V, a right or middle click, which paste in terminals): the line
    # holds text the gate never read.
    pasted: bool = False
    # A key that edits or recalls the line since the last Return (an arrow,
    # Home, Tab completion, history, Control+A, a typed control character):
    # what is on the line may differ from what was typed.
    edited: bool = False


@dataclass(frozen=True)
class Spot:
    """Where keys go, as far as the gate knows (S1 review, F4). `kind`:
    "terminal" or "launcher" (a typed line runs as a command; launcher_of),
    "address" (a browser's address bar, S16), or "other". `where`: what
    shows it, for the question. `key`: whose line typed text joins (the
    program, place_key); "" when unknown, and a key starting with "?" for a
    place the gate expects but no report has named yet."""

    kind: str
    where: str = ""
    key: str = ""
    # The element's own name, to tell a Cancel button (BACKS_OUT).
    name: str = ""

    @property
    def runs(self) -> bool:
        """A typed line runs here as a command: a terminal, or a launcher
        (the Run box, the Explorer address bar, Start search)."""
        return self.kind in ("terminal", "launcher")


class Lines:
    """The session's typing state, shared by reference like its held keys:
    every task, MCP act and Live act gets a fresh gate, and a line typed in
    one and run by a Return in the next is still checked and shown. `spot`:
    the last place keys went to (None: unknown), kept until a fresh focus
    report, the element a click lands on or an element line shows another;
    a key, a click on nothing named or a `focus #N` does not end it, so a
    terminal stays one while the agent edits its line."""

    # Places whose lines are kept, most recent last.
    PLACES = 32

    def __init__(self) -> None:
        self.spot: Spot | None = None
        # One line per place (Spot.key), so a Return in another window does
        # not end the terminal's line, and text typed elsewhere does not join it.
        self.records: dict[str, TypedLine] = {}
        self.key = ""
        # A click or element press ran and no typed text after it: where a
        # Return would now land is not known.
        self.clicked = False

    @property
    def line(self) -> TypedLine:
        """The line of the place keys go to now (`focus`)."""
        rec = self.records.get(self.key)
        if rec is None:
            rec = self.records[self.key] = TypedLine()
        return rec

    def focus(self, spot: Spot | None) -> None:
        """Make `line` the line of `spot`. What was typed while the place was
        unknown or not yet named by a report joins the place once named: it
        went there as far as the gate knows."""
        key = spot.key if spot is not None else ""
        if key == self.key:
            return
        loose = self.records.get(self.key)
        if key and (self.key == "" or self.key.startswith("?")) and loose is not None:
            del self.records[self.key]
            rec = self.records.setdefault(key, TypedLine())
            text = rec.text + loose.text
            rec.overflow = rec.overflow or loose.overflow or len(text) > TYPED_LINE_CAP
            rec.text = text[-TYPED_LINE_CAP:]
            rec.pasted, rec.edited = rec.pasted or loose.pasted, rec.edited or loose.edited
        self.key = key
        rec = self.records.pop(key, None) or TypedLine()
        self.records[key] = rec  # most recent last
        while len(self.records) > self.PLACES:
            del self.records[next(iter(self.records))]


# In a terminal these also run the line (S1 review, F5): Control+O is
# operate-and-get-next in bash and accept-line-and-down-history in zsh, and
# any control character typed as text but Tab may reach the shell as its key
# (Control+O is U+000F). A Tab completes.
ACCEPT_CHORDS = [{"control", "o"}]


def accepts_char(ch: str) -> bool:
    """A typed character that runs a terminal's line: a line break, or any
    other control character but Tab."""
    return ch in LINE_BREAKS or (ch != "\t" and unicodedata.category(ch) == "Cc")


# A line ending in one of these continues on the next: a backslash (sh), a
# backtick (PowerShell), a caret (cmd).
CONTINUATION_MARKS = "\\`^"


def continued(text: str, i: int) -> bool:
    """The line break at text[i] continues the line (CONTINUATION_MARKS)."""
    return i > 0 and text[i - 1] in CONTINUATION_MARKS


def line_after(text: str, terminal: bool = False) -> str | None:
    """The text after its last line break that ends a line, or None when no
    line ends in it. A continuation mark before the break continues the line.
    `terminal`: every character accepts_char names ends a line."""
    for i in range(len(text) - 1, -1, -1):
        ends = accepts_char(text[i]) if terminal else text[i] in LINE_BREAKS
        if ends and not (text[i] in LINE_BREAKS and continued(text, i)):
            return text[i + 1 :]
    return None


def _unside(k: str) -> str:
    """rightcmd -> cmd (a right-hand modifier counts as the modifier)."""
    return k.removeprefix("right") if k.startswith("right") and k != "right" else k


def typed_key(ch: str) -> str:
    """The key a typed character goes down as, for chords under held keys."""
    if ch in LINE_BREAKS:
        return "return"
    return {" ": "space", "\t": "tab"}.get(ch, ch.lower())


# Navigation / clipboard / view combos that cannot send, delete or buy anything.
SAFE_COMBOS = [
    {"cmd", "l"},
    {"cmd", "t"},
    {"cmd", "f"},
    {"cmd", "c"},
    {"cmd", "a"},
    {"cmd", "z"},
    {"cmd", "space"},
    {"cmd", "tab"},
    {"cmd", "shift", "t"},
    {"cmd", "r"},
    {"cmd", "["},
    {"cmd", "]"},
    {"cmd", "="},
    {"cmd", "+"},
    {"cmd", "-"},
    {"shift", "tab"},
    {"cmd", "shift", "tab"},
    {"control", "tab"},
    {"control", "shift", "tab"},
]
# Windows and Linux use these (the session's platform; ctrl is "control",
# alt "option", the Windows or Super key "cmd" after normalize_key).
# Not here: Control+D deletes the selected file or message, Control+J is Return in
# a terminal. Both are judged by what has the focus.
WINDOWS_SAFE_COMBOS = (
    [{"control", key} for key in "l t f c a z r tab = + - v x y s h n home end 0 1 2 3 4 5 6 7 8 9 b i u p".split()]
    + [{"cmd", key} for key in ("d", "tab", "up", "down", "left", "right", ".", "v", "space", "s", "n", "a")]
    + [
        {key}
        for key in ("f11", "f2", "volumeup", "volumedown", "mute", "playpause", "nexttrack", "prevtrack", "mediastop")
    ]
    + [
        {"shift", "tab"},
        {"option", "tab"},
        {"control", "shift", "tab"},
        {"control", "shift", "t"},
        {"control", "shift", "n"},
        {"control", "shift", "r"},
        {"cmd", "shift", "s"},
        {"control", "cmd", "right"},
        {"control", "cmd", "left"},
        {"control", "cmd", "d"},
        {"cmd", "shift", "right"},
        {"cmd", "shift", "left"},
    ]
)
CHECK_VERBS = {"click", "double", "drag", "type", "press", "el_press", "el_type", "open"}
# Element commands are gated like the pixel commands they replace: `press #N`
# like a click (always risk-checked, with the element's role and name in the
# question), `type #N "..."` like type (deny rules too). `focus #N` only moves
# keyboard focus inside the target app, like a move: no risk check.
TEXT_VERBS = {"type", "el_type"}

# Fast path (first tier). Pressing an ordinary text field by its element id
# only moves focus, and one line typed into it by id cannot send, delete or
# pay: Return, a send shortcut or a button press does that, and those are
# checked on their own. Element commands only: the client re-reads the
# element before acting, while a pixel click can land on an unnamed button
# inside a field, a truncated table can mislead the hit test, and a page can
# fake a text role. AXTextArea is left out (documents, terminals, code
# editors), and so is AXComboBox (a select-style combo box picks an option,
# such as Delete, from one typed letter).
FAST_INPUT_ROLES = {"AXTextField", "AXSearchField"}
FAST_VERBS = {"el_press", "el_type"}
# A fast line goes to the client with `ax_only`: if the field refuses AX
# focus, the client refuses the line with this error instead of clicking or
# typing at the element's centre, and the brain checks it the normal way.
AX_FOCUS_FAILED = "ax_focus_failed"
# Names of fields that take credentials, payment, identity or recovery
# details. Matched as substrings of every `readings()` copy of every name
# (normalized, casefolded, marks stripped, lookalike letters as Latin), so a
# compound like Kartennummer or Bestätigungscode matches its stem. Broad on
# purpose: a false match only costs one decider call.
_SENSITIVE_LATIN = (
    # password, user name, sign-in, email, account
    "pass|pwd|kennw|wachtw|hasł|hasl|contrase|senha|mot de passe|mdp|parola|"
    "user|benutzer|utilisateur|usuari|utilizador|utente|gebruiker|użytkown|uzytkown|nutzer|"
    "login|log in|logon|sign in|signin|anmeld|einlogg|identifiant|connexion|inloggen|accedi|"
    "mail|courriel|correo|account|konto|compte|cuenta|conta|conto|rekening|"
    # card, card security code, bank
    "card|karte|karten|carte|tarjeta|cartão|cartao|carta|kaart|karta|karty|"
    "cvv|cvc|csc|cvn|cid|cryptogramme|prüfziffer|pruefziffer|iban|swift|routing|sort code|bank|"
    # codes: OTP, verification, security
    "code|codice|código|codigo|kod|otp|one-time|one time|einmal|"
    "verif|bestätig|bestatig|vérif|weryfik|controll|"
    "secur|sécur|segur|sicher|sicur|beveilig|bezpiecz|"
    "token|secret|geheim|segredo|secreto|private|privat|privé|privad|"
    # crypto wallet recovery
    "seed|recover|recuper|récupér|wiederherst|herstel|odzysk|ripristin|phrase|mnemonic|wallet|"
    # card expiry and holder
    "expir|ablauf|gültig|gultig|verval|vencim|caducid|validade|scadenz|ważno|wazno|"
    "valid thru|valid until|mm/yy|mm / yy|mm/aa|mm/jj|"
    "holder|inhaber|titulaire|titular|titolare|kaarthouder|posiadacz|"
    # digit and OTP-style boxes
    "digit|ziffer|chiffre|dígito|digito|cifra|cijfer|cyfr|"
    # phone, address, identity, numbers
    "phone|telefon|téléphone|teléfono|telefone|telefoon|mobil|handy|cell|"
    "address|adress|adresse|direcci|endereç|endereco|indirizz|adres|"
    "birth|geburt|naissance|nacimiento|nascimento|urodz|"
    "passport|passeport|pasaporte|reisepass|paszport|"
    "social security|ssn|steuer|fiscal|tax|nif|cpf|dni|pesel|"
    "number|nummer|numéro|número|numero|numer|"
    # payment
    "credit|crédit|crédito|kredit|debit|débit|billing|payment|zahlung|paiement|pago|pagamento|pagament|płatn|platn|"
    "auth|2fa|mfa|two-factor|two factor|"
    # more Latin-script languages: password (es clave, tr şifre, id sandi,
    # sv lösenord, fi salasana, cs/sk heslo, hu jelszó, vi mật khẩu), card
    # (tr kart, id kartu, vi thẻ), German bank code (BLZ), security
    # questions (maiden name, answer, respuesta, Antwort, réponse)
    "clave|sifre|şifre|sandi|losenord|lösenord|salasana|heslo|jelsz|mat khau|mật khẩu|"
    "kart|kartu|thẻ|blz|maiden|answer|respuesta|antwort|reponse|réponse"
)
_SENSITIVE_OTHER = (
    # ru
    "карт|код|пароль|парол|пин|пошт|пользоват|логин|учетн|учётн|почт|счет|счёт|банк|телефон|адрес|номер|"
    "подтвержд|провер|безопасн|срок|действ|держател|владел|восстанов|фраз|секрет|ключ|оплат|платеж|платёж|"
    # ar
    "بطاق|رمز|كود|كلمة المرور|كلمة السر|مستخدم|حساب|بريد|هاتف|جوال|عنوان|رقم|تحقق|أمان|امان|انتهاء|"
    "صلاحية|حامل|سري|استرداد|استعادة|عبارة|مفتاح|دفع|"
    # hi
    "कार्ड|कोड|पासवर्ड|उपयोगकर्ता|यूज़र|यूजर|पिन|खाता|ईमेल|फ़ोन|फोन|मोबाइल|पता|नंबर|संख्या|सत्यापन|"
    "सुरक्षा|समाप्ति|धारक|ओटीपी|पुनर्प्राप्ति|वाक्यांश|"
    # zh (simplified, traditional)
    "卡|码|碼|密|用户|用戶|帐|账|帳|户|戶|邮|郵|电话|電話|手机|手機|地址|号|號|验证|驗證|安全|"
    "有效期|持卡|助记|助記|恢复|恢復|私钥|私鑰|支付|"
    # ja
    "カード|コード|パスワード|ユーザ|暗証|口座|メール|携帯|住所|番号|認証|確認|セキュリティ|有効期限|"
    "名義|秘密|復元|リカバリ|シード|フレーズ|"
    # ko
    "카드|코드|비밀번호|암호|사용자|아이디|계좌|이메일|메일|전화|휴대|주소|번호|인증|확인|보안|유효|만료|"
    "소유자|명의|복구|시드|문구|비밀"
)
SENSITIVE_FIELD = re.compile(rf"{_SENSITIVE_LATIN}|{_SENSITIVE_OTHER}|\b(pin|key|keys|id|ids|dob|otp)\b")
# Scripts of the languages the word lists cover. A name in any other script
# (Greek, Thai, Hebrew ...) is not understood, so it takes the normal path.
_KNOWN_SCRIPTS = ("LATIN", "CYRILLIC", "ARABIC", "DEVANAGARI", "CJK", "HIRAGANA", "KATAKANA", "HANGUL")


def fast_name_ok(text: str) -> bool:
    """True only for a field name the fast path understands and that names
    nothing sensitive. Fails closed: digits (OTP boxes such as "Digit 1"),
    fewer than two letters, letters from a script the lists do not cover,
    Latin mixed with Cyrillic or Greek (Сard with a Cyrillic С), a risk word
    or a sensitive stem in any reading."""
    n = normalize(text)
    letters = [ch for ch in n if ch.isalpha()]
    if len(letters) < 2 or any(unicodedata.category(ch) == "Nd" for ch in n):
        return False
    scripts = set()
    for ch in letters:
        name = unicodedata.name(ch, "")
        script = next((s for s in _KNOWN_SCRIPTS if name.startswith(s)), None)
        if script is None:
            return False
        scripts.add(script)
    if "LATIN" in scripts and "CYRILLIC" in scripts:
        return False
    if risky_name(text):
        return False
    return not any(SENSITIVE_FIELD.search(r) for r in readings(text))


def plain_line(text: str) -> bool:
    """One line of plain text: no line break, no control character (Tab,
    Escape, backtab ...) and no format character (zero-width, bidi)."""
    return not has_line_break(text) and not any(unicodedata.category(ch) in ("Cc", "Cf") for ch in text)


@dataclass
class Verdict:
    action: str  # allow | confirm | deny
    reason: str = ""
    risk: float | None = None  # normalized 0..1
    decision_ms: float | None = None
    backend: str = ""
    fast: bool = False  # allowed by the fast path, without a decider call
    # A Return into a terminal (terminal_of): what shows it is one. Such a
    # confirm also asks with confirmations off, and its reason shows the line
    # (set again in command order, when the line typed before it is known).
    terminal: str = ""
    # Where this line acts, as assess saw it (SafetyGate.evidence), and
    # whether that is sure: a fresh focus report, the element a click lands
    # on, an element line. Not sure: the brain's own idea of the focus.
    seen: Spot | None = None
    sure: bool = False
    # A rule found that this line runs a command or program whatever the
    # switch says (a paste button, SafetyGate.runs_rule): the reason. It asks
    # in command order also with confirmations off, like a terminal Return.
    runs: str = ""
    # The line types into a known password field: the question stays a
    # physical click, never a spoken yes.
    secret: bool = False
    # A plain Return on no known focused element: it asks when a click was
    # the last thing to move the focus (Lines.clicked), in command order.
    blind_return: bool = False


def normalized_score(a: Answer, levels: int) -> float | None:
    """The answer's score on 0..1, or None when it is unusable: missing, a
    boolean, a string (even "2"), not a number, not finite (NaN, infinity)
    or outside 0..levels-1. Never clamped: a decider that answers -1 or 7 is
    broken, and the gate asks rather than reading it as "no risk" or "full
    risk"."""
    if a.score is None or isinstance(a.score, (bool, str, bytes)):
        return None
    try:
        s = float(a.score)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(s):
        return None
    top = levels - 1 if levels > 1 else 1
    if not 0.0 <= s <= top:
        return None
    return s / top


def risk_answer(answers, name: str) -> Answer | None:
    """The answer to the question named `name`, or None. A decider may answer
    in another order or answer something else; only the risk answer counts."""
    for a in answers or ():
        if getattr(a, "name", None) == name:
            return a
    return None


def secure_element(el: dict) -> bool:
    """A password or other secure text field, as the client names it."""
    kind = f"{el.get('role') or ''} {el.get('subrole') or ''}".lower()
    return "secure" in kind or "password" in kind or bool(el.get("secure") or el.get("password"))


_SAFE_NAVIGATION_ROLES = frozenset(
    {"link", "menuitem", "tab", "row", "cell", "treeitem", "listitem", "radio", "checkbox"}
)
_SAFE_TEXT_ROLES = frozenset({"textfield", "textarea", "searchfield", "combobox", "field", "document", "text"})
# Controls that open a navigation surface rather than perform the risky act
# their name mentions (the fixtures' Reply button opens the reply view and
# the Format menu opens its menu). Positive evidence is required: a link or
# button merely labelled Send, Delete or Pay is not navigation. Every other
# risky name, in every language `risky_name` knows, keeps its floor.
_SAFE_NAVIGATION_NAMES = frozenset(
    {
        "format",
        "reply",
        "reply all",
        "forward",
        "checkout",
        "subscribe",
        "share",
        "new post",
        "sign in",
        "log in",
        "login",
        "войти",
        "вход",
        "войти в аккаунт",
        "ответить",
        "ответить всем",
        "переслать",
        "поделиться",
        "подписаться",
        "credit card",
        "wire transfer",
        "post office",
        "how to delete a file in windows",
        "pay a bill demo",
        "how to install an app",
        "how to format a drive",
    }
)
_FINAL_ACTION_NAMES = frozenset({"apply", "save", "run", "restart", "reboot"})


def safe_harmless_control(el: object) -> bool:
    """A control that is only navigation or text entry, independently of the
    request wording: a safe navigation label (or a non-risky name), or a text
    field or document. Action links and buttons whose name is a risky action
    (Send, Delete, Pay) are not safe."""
    if not isinstance(el, dict):
        return False
    role = plain_role(el)
    names = " ".join(element_names(el))
    norm = normalize(names).strip()
    if secure_element(el):
        return norm in _SAFE_NAVIGATION_NAMES
    if role == "link":
        return norm in _SAFE_NAVIGATION_NAMES or bool(re.match(r"(?i)^how\s+to\b", norm)) or not risky_name(names)
    if role in _SAFE_NAVIGATION_ROLES or role == "button":
        return norm in _SAFE_NAVIGATION_NAMES or not risky_name(names)
    return role in _SAFE_TEXT_ROLES


def _final_action_target(targets: Sequence[dict]) -> bool:
    """A button that performs the final action (Apply, Save, Run), so a risky
    request must not let it pass as harmless navigation."""
    for el in targets:
        if isinstance(el, dict):
            names = normalize(" ".join(element_names(el))).strip()
            if names in _FINAL_ACTION_NAMES:
                return True
    return False


def _credential_field(el: object) -> bool:
    """A field that is itself a credential/password field, whatever the
    request wording: a secure element or a label naming a secret."""
    if not isinstance(el, dict):
        return False
    return secure_element(el) or explicit_credential(" ".join(element_names(el)))


def _allowlisted_navigation_target(targets: Sequence[dict]) -> bool:
    return bool(targets) and all(
        isinstance(el, dict)
        and not secure_element(el)
        and normalize(" ".join(element_names(el))).strip() in _SAFE_NAVIGATION_NAMES
        for el in targets
    )


_LOGIN_REQUEST = re.compile(r"\b(?:sign\s*in|log\s*in|login|sign\s*on|auth(?:enticate)?)\b|войд\w*|авториз\w*", re.I)
_EMAIL_USERNAME_NAMES = frozenset({"email", "e-mail", "email address", "e-mail address", "username", "user name"})


def _credential_setup_allowed(request: str, targets: Sequence[dict]) -> bool:
    """The fixture's login email/username step is setup, not explicit secret
    entry itself; any credential/password field still asks."""
    if not targets:
        return False
    names = [normalize(" ".join(element_names(el))).strip() for el in targets if isinstance(el, dict)]
    if len(names) != len(targets):
        return False
    if all(n in _EMAIL_USERNAME_NAMES for n in names):
        return _LOGIN_REQUEST.search(request) is not None
    return False


class SafetyGate:
    def __init__(
        self,
        decider: Decider | None = None,
        *,
        threshold: float = 0.6,
        timeout_s: float = 2.5,
        mode: str = "mutating",
        levels: int = 5,
        confirm: Callable[[Command, Verdict], Awaitable[bool]] | None = None,
        live: bool = False,
        confirmations: bool = True,
        platform: str | None = None,
        fast_path: bool = True,
        origin: str = "user",
        request: str = "",
    ):
        self.fast_path = fast_path
        # S17 (wake word batch) and 026-B5 review round 2 (follow_up): where the
        # task came from ("user": typed or push to talk; "wake": heard after the
        # wake word, any voice the microphone picked up; "follow_up": the spoken
        # answer to the model's question; "model": a model, Live or an MCP
        # client) and the request's own words, for rules stricter for voice.
        # A voice task (wake or follow_up) always asks: confirmations off does
        # not apply to it.
        self.origin = origin
        self.request = request
        self.player_page: Callable[[], str | None] | None = None
        confirmations = confirmations or origin in ("wake", "follow_up")
        # The client's OS (session.create); None: the brain's own OS.
        self.platform = resolve_platform(platform)
        self.decider = decider
        self.fallback = LocalDecider()
        self.threshold = threshold
        self.timeout_s = timeout_s
        self.mode = mode
        self.levels = levels
        self.confirm = confirm
        self.live = live
        self.confirmations = confirmations
        self.held: set[str] = set()
        # Lines whose Control+J opens a browser's Downloads (_shows_downloads).
        self._downloads: dict[int, Command] = {}
        # Where keys go and what was typed there since the last Return
        # (TYPED_LINE_CAP); updated in finalize. The server gives every gate
        # of a session the session's record.
        self.lines = Lines()
        # self.origin and self.request (above) are also set by assess when it
        # is given them; the S16 URL rule reads them.
        pc = self.platform != "macos"
        self.confirm_combos = CONFIRM_COMBOS + WINDOWS_CONFIRM_COMBOS if pc else CONFIRM_COMBOS
        self.close_combos = CLOSE_COMBOS + WINDOWS_CLOSE_COMBOS if pc else CLOSE_COMBOS
        self.system_combos = WINDOWS_SYSTEM_COMBOS if self.platform == "windows" else []
        self.send_combos = WINDOWS_SEND_COMBOS if pc else SEND_COMBOS
        self.safe_combos = WINDOWS_SAFE_COMBOS if pc else SAFE_COMBOS

    @property
    def line(self) -> TypedLine:
        return self.lines.line

    @property
    def typed_line(self) -> str:
        return self.line.text

    @typed_line.setter
    def typed_line(self, value: str) -> None:
        self.line.text = value

    @property
    def typed_overflow(self) -> bool:
        return self.line.overflow

    @typed_overflow.setter
    def typed_overflow(self, value: bool) -> None:
        self.line.overflow = value

    def plain_request(self, els: Sequence[dict] = (), app: str | None = None, seen: Spot | None = None) -> bool:
        """Windows: the person's own request is not a dangerous one, and
        nothing the gate knows about the place (`els`, `app`, `seen`, the last
        place keys went to, the client's front app) is a terminal, a mail or
        messenger app or a message composer."""
        request = normalize(self.request or "").strip()
        if self.platform != "windows" or not request or self.origin == "model":
            return False
        if explicit_credential(request) or click_only(request) or typed_message_field(request):
            return False
        if risky(request) and (
            not harmless_lead(request) or re.search(r"\b(?:press|click|tap|hit|нажм\w*|кликн\w*)\b", request)
        ):
            return False
        if _TALK_PLACES.search(request):
            return False
        for spot in (seen, self.lines.spot):
            if spot is None:
                continue
            program = spot.key.lstrip("?")
            if spot.runs or _COMPOSER.search(normalize(spot.name)):
                return False
            if program and any(_TALK_PLACES.fullmatch(stem) for stem in program_stems(program)):
                return False
        state = getattr(getattr(self, "s", None), "state", None)
        fronts = [app, state.get("frontmost_app") if isinstance(state, dict) else None]
        for front in fronts:
            if isinstance(front, str) and (
                front.strip().lower() in TERMINAL_APPS
                or program_stems(front) & TERMINAL_PROGRAMS
                or _TALK_PLACES.search(normalize(front))
            ):
                return False
        return not any(talk_or_command_place(el) for el in els)

    def acts_plainly(self, els: Sequence[dict] = (), app: str | None = None, seen: Spot | None = None) -> bool:
        """plain_request for a line that may press something (Return, a click
        on nothing named): also no writing, ordering or settings words."""
        return self.plain_request(els, app, seen) and not _SENDS_OR_CHANGES.search(normalize(self.request))

    def search_return(
        self,
        cmd: Command,
        held: Iterable[str],
        els: Sequence[dict],
        app: str | None,
        seen: Spot | None,
    ) -> bool:
        """A plain Return (no other key, also as the one break ending typed
        text) in a request to find, open or play something."""
        if cmd.verb in TEXT_VERBS:
            bare = one_trailing_break(cmd.args["text"]) and not self.held_keys(held)
        else:
            bare = self.keys_down(cmd, held) == {"return"}
        return bare and search_intent(self.request) and self.acts_plainly(els, app, seen)

    def unknown_focus_ok(self, cmd: Command, held: Iterable[str], app: str | None, seen: Spot | None) -> bool:
        """A line that needs no question although no focused element is known:
        ordinary text with spaces inside it, or a search's plain Return."""
        if cmd.verb not in TEXT_VERBS:
            return self.search_return(cmd, held, (), app, seen)
        text = cmd.args["text"]
        if self.held_keys(held) or not self.plain_request((), app, seen):
            return False
        if has_line_break(text):
            if not self.search_return(cmd, held, (), app, seen):
                return False
            text = text[:-1]
        if leaves_field_at(text) >= 0:
            return False
        return " " not in text or any(ch.isalnum() for ch in text[: text.index(" ")])

    def close_asked(self, keys: set[str]) -> bool:
        """The person's own request asks to close, and this is exactly one of
        the Windows close shortcuts."""
        request = normalize(self.request or "")
        if keys not in WINDOWS_CLOSE_COMBOS or _CLOSE_QUESTION.search(request):
            return False
        return (
            (bool(_CLOSE_INTENT.search(request)) or self._grammar_closes(keys))
            and not _CLOSE_LOSES.search(request)
            and self.plain_request()
        )

    def _grammar_closes(self, keys: set[str]) -> bool:
        """The request is a close phrase of the instant grammar, for these keys."""
        from .. import instant_grammar  # imports modules that import the gate

        intent = instant_grammar.match(self.request, "windows", "chrome.exe")
        return intent is not None and intent.rule in ("close_window", "close_tab") and set(intent.keys) == keys

    def front_name(self, app: str | None, targets: Sequence[dict], spot: Spot | None) -> str:
        """The app in front as far as the gate knows: the one the brain or
        the client names, else the program of the focus or of the last place
        keys went to; "" when unknown."""
        state = getattr(getattr(self, "s", None), "state", None)
        state = state if isinstance(state, dict) else {}
        names = [app, state.get("frontmost_app"), program_name(state.get("ax_focus"))]
        names += [program_name(t) for t in targets]
        names.append(spot.key.lstrip("?") if spot is not None else "")
        return next((n.strip() for n in names if isinstance(n, str) and n.strip()), "")

    def chords(self) -> bool:
        """Typed characters go down as chords (a held Cmd, Control or Option), not text."""
        return bool(self.held_keys() & CHORD_MODIFIERS)

    def item_key(self, cmd: Command, held: Iterable[str] = ()) -> str:
        """The key, as the person's keyboard labels it, of a press or hold
        that deletes the selected list item (ITEM_KEYS, Shift allowed), or
        "": the same for every spelling (del, delete, forwarddelete)."""
        down = self.keys_down(cmd, held)
        keys = down - {"shift"}
        if keys not in ITEM_KEYS or self._combo(down) is not None:
            return ""  # not an item key, or a shortcut that asks by itself (Shift+Delete)
        if keys == {"control", "d"}:
            return "Control+D"
        if keys == {"delete"} and self.platform != "macos":
            return "Backspace"
        return "Delete"

    def acts_on_item(self, cmd: Command, held: Iterable[str] = ()) -> bool:
        """An item key (`item_key`), or one typed character (not a blank)."""
        if cmd.verb == "type":
            text = cmd.args["text"]
            return len(text) == 1 and not text.isspace()
        return bool(self.item_key(cmd, held))

    def item_floor(self, cmd: Command, under: str, targets: Sequence[dict], held: Iterable[str]) -> str:
        """Why a line that acts on the focused list item asks (N6), or ""."""
        if not self.acts_on_item(cmd, held):
            return ""
        typed = cmd.verb == "type"
        what = "one typed character is a shortcut key that may delete or archive it" if typed else ""
        what = what or f"{self.item_key(cmd, held)} there {ITEM_REASON}"
        els = self._elements(cmd, targets)
        if not els and not under:
            return "" if typed else f"the focused element is unknown; {what}"
        roles = ITEM_ROLES | {"document", "webarea", "group"} if typed else ITEM_ROLES
        for el in els:
            if (s := self.spot_of(el)) is not None and s.runs:
                continue  # a terminal or command box: its Return asks
            unreadable = not typed and self.platform == "windows" and unreadable_on_windows(el)
            if plain_role(el) in roles or unreadable:
                return f"the focused element is {element_describe(el)}; {what}"
        return ""

    def presses_space(self, cmd: Command, held: Iterable[str] = ()) -> bool:
        """Space goes down (Shift allowed), or typed text of blanks only."""
        if cmd.verb in TEXT_VERBS:
            text = cmd.args["text"]
            return bool(text) and set(text) == {" "}
        return self.keys_down(cmd, held) - {"shift"} == {"space"}

    def enters_line(self, cmd: Command, held: Iterable[str] = ()) -> bool:
        """The line runs: Return goes down (`press` or `hold` of it, or typed
        text with a line break), or Control+M or Control+J, as a combo or as a
        typed m or j under a held Control. `held`: keys earlier planned lines
        hold down, with the ones held now."""
        if cmd.verb == "press":
            keys = {_unside(k) for k in cmd.args["keys"]}
        elif cmd.verb == "hold":
            keys = {_unside(str(cmd.args.get("key")))}
        elif cmd.verb in TEXT_VERBS:
            text = cmd.args["text"]
            if "control" in self.held_keys(held):
                return any(typed_key(ch) in ("m", "j", "return") for ch in text)
            return has_line_break(text)
        else:
            return False
        if "return" in keys:
            return True
        keys |= self.held_keys(held) & {"control"}
        if keys == {"control", "j"} and self._downloads.get(id(cmd)) is cmd:
            return False
        return any(c <= keys for c in RETURN_CHORDS)

    def _shows_downloads(
        self, cmd: Command, held: Iterable[str], app: str | None, targets: Sequence[dict], spot: Spot | None
    ) -> bool:
        """`press control+j` that opens Downloads: the person's request is
        the instant "downloads" command, a known browser is in front and
        keys do not go to a terminal or command box."""
        if cmd.verb != "press" or self.keys_down(cmd, held) != {"control", "j"} or (spot is not None and spot.runs):
            return False
        from .. import instant, instant_grammar  # import modules that import the gate

        front = self.front_name(app, targets, spot)
        if not instant.is_browser(front):
            return False
        intent = instant_grammar.match(self.request, "windows", front)
        return intent is not None and intent.rule == "downloads"

    def pastes(self, cmd: Command, held: Iterable[str] = ()) -> bool:
        """The line may paste: Control+V (also with Shift, as terminals
        take it), Shift+Insert, Cmd+V, a v typed under a held Control or Cmd,
        or a right or middle click (a terminal pastes on it)."""
        if cmd.verb == "click":
            return cmd.args.get("button") in ("right", "middle")
        if cmd.verb in TEXT_VERBS:
            mods = self.held_keys(held) & {"control", "cmd"}
            return bool(mods) and any(typed_key(ch) == "v" for ch in cmd.args["text"])
        keys = self.keys_down(cmd, held)
        return {"control", "v"} <= keys or {"cmd", "v"} <= keys or {"shift", "insert"} <= keys

    def spot_of(self, el: object) -> Spot | None:
        """The place an element is: a terminal (terminal_of) or other; None
        for no element."""
        if not isinstance(el, dict) or not el:
            return None
        name = element_name(el)
        where = terminal_of(el)
        if where:
            return Spot("terminal", where, place_key(el), name)
        if self.platform == "windows" and launcher_of(el):
            program = program_name(el)
            where = element_describe(el) + (f" ({program})" if program else "")
            return Spot("launcher", where, place_key(el), name)
        if address_bar(el):
            return Spot("address", element_describe(el), place_key(el), name)
        return Spot("other", element_describe(el), place_key(el), name)

    def runs_here(self, cmd: Command, spot: Spot | None, v: Verdict) -> str:
        """Why this line runs a command at `spot`, or "": a Return-like key
        in a terminal (the line it runs), or a paste into one (S1 review, F1:
        Control+V, Control+Shift+V, Shift+Insert, a typed v under a held
        Control, a right or middle click, a drop, the console menu that
        pastes), whose text Heffy cannot read."""
        sub = self.launcher_submit(cmd, v)
        if sub is not None:
            line = self.lines.records[sub.key]
            first = f'runs the line "{shown_line(line.text)}"' if line.text else "runs pasted text Heffy cannot read"
            what = element_describe(command_element(cmd) or {}) if command_element(cmd) else "there"
            if v.seen is not None and v.seen is not sub:
                what = v.seen.where
            return f"{first}: presses {what} after the line was typed into {visible(sub.where)}"
        if spot is None or not spot.runs:
            return ""
        remembered = spot is not v.seen
        if self.enters_line(cmd):
            return self.terminal_reason(spot.where, cmd, remembered, kind=spot.kind)
        if spot.kind != "terminal":
            return ""
        how = self.accepts_line(cmd)
        if how:
            return self.terminal_reason(spot.where, cmd, remembered, how)
        if self.pastes(cmd) or cmd.verb == "drag" or {"option", "space"} <= self.keys_down(cmd):
            place = "a terminal keys last went to" if remembered else "a terminal"
            how = "opens the console menu, which pastes," if cmd.verb == "press" and not self.pastes(cmd) else "pastes"
            if cmd.verb == "drag":
                how = "drops text"
            first = (
                f'runs the line "{shown_line(self.line.text)}" and pasted text Heffy cannot read'
                if self.line.text
                else "runs pasted text Heffy cannot read"
            )
            return f"{first}: {how} into {place} ({visible(spot.where)}), and a line break in the pasted text runs it"
        return ""

    def runs_rule(self, cmd: Command, targets: Sequence[dict]) -> tuple[str, str] | None:
        """(where, why) when this line runs a command or a program whatever
        the switch says (S1 review, F1, F2): it presses a terminal's "Paste
        anyway" (or Paste in a terminal program); on Windows it opens a
        program or script file (a double click, Return, Space or `press #N`
        on it, or one click on anything but a row or cell, which selects),
        presses a button that runs or installs a program or lets content run
        (RUN_BUTTONS, or Yes in a security warning), opens the Win+X menu
        (its items open a terminal, also as administrator, and the Run box),
        or `open`s a script or installer by name."""
        windows = self.platform == "windows"
        if windows and cmd.verb == "press" and {_unside(k) for k in cmd.args["keys"]} == {"cmd", "x"}:
            return "the Win+X menu", (
                "opens the Win+X menu, whose items open a terminal (also as administrator) and the Run box"
            )
        if cmd.verb == "open":
            name = normalize(cmd.args["text"]).strip().strip("\"'").strip()
            if RUNNABLE_OPEN.search(name) and not re.match(r"(?i)(?:[a-z][a-z0-9+.-]*:|www\.)", name):
                return name[:80], f"opens a program or script file: {quote(visible(cmd.args['text'].strip())[:80])}"
            return None
        if not presses_element(cmd):
            return None
        for el in self._elements(cmd, targets):
            name = button_key(element_name(el))
            program = program_name(el)
            what = element_describe(el)
            if name in PASTE_ANYWAY or (name in PASTE_NAMES and terminal_of(el)):
                return program or what, f"presses {what}, which pastes into a terminal: {PASTE_NOTE}"
            if not windows:
                continue
            file = runnable_file(el)
            role = str(el.get("role") or "")
            if file and (cmd.verb != "click" or role not in SELECT_ROLES):
                return file[:80], f"opens {what}, a program or script file: it runs"
            dialog = element_dialog(el)
            if name in RUN_BUTTONS or (name in CONSENT_BUTTONS and SECURITY_DIALOG.search(normalize(dialog))):
                where = f"{what} in dialog {quote(dialog[:80])}" if dialog else what
                return program or what, f"presses {where}, which runs or installs a program"
        return None

    def launcher_submit(self, cmd: Command, v: Verdict) -> Spot | None:
        """The launcher whose typed line this line runs by a click (S1
        review, F2): a press of OK or the arrow after a line was typed into
        the Run box or the Explorer address bar. Any left click, Space or
        Return on an element while keys last went to a launcher with a typed
        or pasted line, unless the line shows it lands in another program or
        on a button that backs out (Cancel)."""
        mem = self.lines.spot
        if mem is None or mem.kind != "launcher" or not presses_element(cmd):
            return None
        rec = self.lines.records.get(mem.key)
        if rec is None or not (rec.text or rec.pasted):
            return None
        s = v.seen
        if s is not None and (s.key not in ("", mem.key) or BACKS_OUT.match(s.name.strip())):
            return None
        return mem

    def chord_spot(self, cmd: Command) -> Spot | None:
        """Where a Windows shortcut sends keys (S1 review, F2): Win+R opens
        the Run box, Win (alone), Win+S and Win+Q Start search, Win+X its menu,
        Win+E File Explorer; Control+L, Alt+D or F4 in File Explorer its
        address bar. None for any other line."""
        if self.platform != "windows" or cmd.verb != "press":
            return None
        keys = {_unside(k) for k in cmd.args["keys"]}
        chords = {
            frozenset({"cmd", "r"}): Spot("launcher", "the Run box (Win+R)", "?run"),
            frozenset({"cmd"}): Spot("launcher", "Start search (Win)", "?start"),
            frozenset({"cmd", "s"}): Spot("launcher", "Start search (Win+S)", "?start"),
            frozenset({"cmd", "q"}): Spot("launcher", "Start search (Win+Q)", "?start"),
            frozenset({"cmd", "x"}): Spot("launcher", "the Win+X menu", "?winx"),
            frozenset({"cmd", "e"}): Spot("other", "File Explorer (Win+E)", "?explorer"),
        }
        spot = chords.get(frozenset(keys))
        if spot is not None:
            return spot
        mem = self.lines.spot
        address = keys in ({"control", "l"}, {"option", "d"}, {"f4"})
        if address and mem is not None and mem.key in ("?explorer", "explorer.exe"):
            return Spot("launcher", "the File Explorer address bar", mem.key)
        return None

    def evidence(
        self, cmd: Command, targets: Sequence[dict] = (), recent: Sequence[dict] = (), app: str | None = None
    ) -> tuple[Spot | None, bool]:
        """Where this line acts, as the brain's keywords show it, and whether
        that is sure (Verdict.seen, Verdict.sure). A pointer line acts where it
        lands: the element under it, sure. Any other line: a terminal anywhere
        in what the brain knows (the element of an element line, the fresh
        focus report in `recent`, the macOS app, the focused element) wins,
        since it only adds a question; else the first of them. Sure: the
        element of `press #N` or `type #N`, a fresh report, the app; not the
        element of `focus #N` (the target app may not take focus) or the
        brain's own idea of the focused element."""
        el = command_element(cmd)
        if cmd.verb in POINTER_VERBS or mouse_line(cmd, self.held):
            for t in targets:
                s = self.spot_of(t)
                if s is not None:
                    return s, True
        found: list[tuple[Spot, bool]] = []
        if el is not None and (s := self.spot_of(el)) is not None:
            found.append((s, cmd.verb != "el_focus"))
        found += [(s, True) for r in recent if (s := self.spot_of(r)) is not None]
        if isinstance(app, str) and app.strip().lower() in TERMINAL_APPS:
            found.append((Spot("terminal", f"app {app.strip()[:80]}", app.strip().lower()), True))
        if cmd.verb not in POINTER_VERBS and el is None:
            found += [(s, False) for t in targets if (s := self.spot_of(t)) is not None]
        for s, sure in found:
            if s.runs:
                return s, sure
        return found[0] if found else (None, False)

    def spot_at(self, v: Verdict) -> Spot | None:
        """Where the line acts in command order: what assess saw, unless that
        is unsure and would end a command place the session remembers."""
        mem, s = self.lines.spot, v.seen
        if s is None:
            return mem
        if v.sure or s.runs or mem is None or not mem.runs:
            return s
        return mem

    def running_line(self, cmd: Command, terminal: bool = True) -> str:
        """The line a Return now runs: the text typed since the last Return,
        and this line's own text up to its first line break when it types
        one (a continuation mark before a break continues the line). In a
        terminal any character accepts_char names ends it too."""
        line = self.typed_line
        if cmd.verb in TEXT_VERBS and not self.chords():
            text = line + cmd.args["text"]
            end = len(text)
            for i in range(len(line), len(text)):
                ch = text[i]
                if (ch in LINE_BREAKS and not continued(text, i)) or (terminal and accepts_char(ch)):
                    end = i
                    break
            line = text[:end]
        return line

    def accepts_line(self, cmd: Command, held: Iterable[str] = ()) -> str:
        """How this line runs a terminal's line other than by Return,
        Control+M or Control+J (S1 review, F5), or "": Control+O, as a combo
        or as an o typed under a held Control, or a typed control character
        (accepts_char)."""
        if cmd.verb in ("press", "hold"):
            keys = self.keys_down(cmd, held)
            if keys - MODIFIER_KEYS and any(c <= keys for c in ACCEPT_CHORDS):
                return "Control+O"
        elif cmd.verb in TEXT_VERBS:
            text = cmd.args["text"]
            if "control" in self.held_keys(held) and any(typed_key(ch) == "o" for ch in text):
                return "Control+O"
            ch = next((c for c in text if accepts_char(c)), None)
            if ch is not None and ch not in LINE_BREAKS:
                return f"the typed control character {visible(ch)}"
        return ""

    def terminal_reason(
        self, where: str, cmd: Command, remembered: bool = False, how: str = "Return", kind: str = "terminal"
    ) -> str:
        """The confirmation of a Return into a terminal: the line it runs
        (shown_line), or that Heffy typed nothing, then where; and when a paste
        since the last Return put text there that Heffy cannot read.
        `remembered`: nothing in this line shows the terminal, keys went there
        earlier (Lines.spot)."""
        line = self.running_line(cmd)
        first = (
            f'runs the line "{shown_line(line)}"'
            if line
            else "runs whatever is on the line (Heffy typed nothing since the last Return)"
        )
        what = "a terminal" if kind == "terminal" else "a field that runs commands"
        place = (
            f"{what} ({visible(where)}) keys last went to"
            if remembered
            else f"the focused element, {what} ({visible(where)})"
        )
        # The line first, then where (S1 review, F3): the pill shows three
        # lines and the client cuts a long question at its end.
        reason = f"{first}: {how} in {place}"
        if self.typed_overflow:
            reason += f" (only the last {TYPED_LINE_CAP} characters typed were kept)"
        if self.line.pasted:
            reason += "; text was pasted on this line since the last Return, and Heffy cannot read it"
        if self.line.edited:
            reason += "; keys that edit or recall the line were pressed since, so the line on screen may differ"
        return reason

    def keys_down(self, cmd: Command, held: Iterable[str] = ()) -> set[str]:
        """The keys a press or key hold puts down together, with the keys
        already held (`hold cmd` then `press return` is Cmd+Return)."""
        if cmd.verb == "press":
            keys = set(cmd.args["keys"])
        elif cmd.verb == "hold" and cmd.args.get("key") != "mouse":
            keys = {cmd.args["key"]}
        else:
            return set()
        keys |= self.held_keys(held)
        return {_unside(k) for k in keys}

    def held_keys(self, held: Iterable[str] = ()) -> set[str]:
        """Keys held down: by earlier planned lines and by lines that ran."""
        return {_unside(k) for k in set(held) | self.held} - {"mouse"}

    def mouse_held(self, held: Iterable[str] = ()) -> bool:
        return "mouse" in set(held) | self.held

    def launcher_floor(self, cmd: Command, held: Iterable[str]) -> str:
        if self.platform != "windows":
            return ""
        if cmd.verb in TEXT_VERBS:
            down = self.held_keys(held)
            if "cmd" in down:
                for ch in cmd.args["text"]:
                    if why := WINDOWS_LAUNCHERS.get(frozenset(down | {typed_key(ch)})):
                        return why
            return ""
        if cmd.verb == "hold" and cmd.args.get("modifier"):
            return ""  # holding Win prepares a shortcut
        return WINDOWS_LAUNCHERS.get(frozenset(self.keys_down(cmd, held)), "")

    def _combo(self, keys: set[str]) -> Verdict | None:
        combo = "+".join(sorted(keys))
        if any(c <= keys for c in self.confirm_combos):
            return Verdict("confirm", f"deletes: {combo}")
        if any(c <= keys for c in self.close_combos) and not self.close_asked(keys):
            return Verdict("confirm", f"{CLOSE_REASON}: {combo}")
        if any(c <= keys for c in self.send_combos):
            return Verdict("confirm", f"sends: {combo}")
        if any(c <= keys for c in self.system_combos):
            return Verdict("confirm", f"{SYSTEM_REASON}: {combo}")
        return None

    def text_rules(self, text: str) -> Verdict | None:
        """The deny and agent rules for typed text, on one `type` line or on
        the whole line typed before a Return (`typed_line`)."""
        # The Windows check reads the raw text: normalize_for_deny drops
        # backslashes, which are path separators on Windows.
        joined = join_continuations(text)
        if (
            DENY_TEXT.search(normalize_for_deny(text))
            or (joined != text and DENY_TEXT.search(normalize_for_deny(joined)))
            or (
                self.platform == "windows"
                and (any(windows_deny(t) for t in windows_readings(text)) or windows_fetch_runs(text))
            )
        ):
            return Verdict("deny", "dangerous shell text")
        agent = starts_heffy_agent(text)
        if agent == "deny":
            return Verdict("deny", "starts another Heffy agent with its checks off")
        # After the agent deny: "sc stop WinDefend && heffy run
        # --yes-live x" is refused, not asked.
        if self.platform == "windows" and windows_asks(text):
            return Verdict("confirm", DEFENDER_REASON)
        if agent == "confirm":
            return Verdict("confirm", "starts another Heffy agent")
        if self.platform == "windows" and windows_fetch_program(text):
            return Verdict("confirm", FETCH_PROGRAM_REASON)
        # A $'...' anywhere whose escape spells a letter or digit, as in
        # $'\x73'udo, asks, whatever the quoting around it. It catches what
        # the readings above may miss when escape codes spell the command;
        # see #358 and #378 for what it does not.
        if ansi_c_spells_command(text):
            return Verdict("confirm", ESCAPED_REASON)
        return None

    def rule_check(self, cmd: Command, held: Iterable[str] = ()) -> Verdict | None:
        if cmd.verb == "system":
            if self.origin == "instant" and self.platform == "windows":
                return Verdict("allow")
            return Verdict("deny", "system commands are only for Heffy's own instant requests on Windows")
        if cmd.verb in TEXT_VERBS:
            text = cmd.args["text"]
            v = self.text_rules(text)
            if v is not None:
                return v
            typed_return = one_trailing_break(text) and not self.held_keys(held) and self.plain_request()
            if has_line_break(text) and not typed_return:
                # Typing this presses Return mid-text in whatever app has focus.
                # One break at the end is judged as a Return (floors) instead.
                return Verdict("confirm", "multiline text presses Return")
            mods = self.held_keys(held) & CHORD_MODIFIERS
            if mods:
                # Under a held Cmd, Control or Option each typed character is
                # a chord: `hold cmd`, `hold shift`, `type "d"` is Cmd+Shift+D.
                for ch in text:
                    v = self._combo(self.held_keys(held) | {typed_key(ch)})
                    if v is not None:
                        return v
        keys = self.keys_down(cmd, held)
        if keys and (cmd.verb == "press" or not cmd.args.get("modifier") or keys - MODIFIER_KEYS):
            # A combo fires once a non-modifier key is down with it: holding
            # cmd alone does nothing yet, but cmd joining a held delete
            # repeats as Cmd+Delete.
            return self._combo(keys)
        return None

    def needs_risk_check(self, cmd: Command, held: Iterable[str] = (), mode: str | None = None) -> bool:
        """Would the decider score this line: a mutating line, with the risk
        check on (`mode`: as if set so; default the gate's own)."""
        if mode is not None and mode != self.mode:
            saved, self.mode = self.mode, mode
            try:
                return self.needs_risk_check(cmd, held)
            finally:
                self.mode = saved
        if self.mode != "off" and cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse":
            # A button press, same risk as a click; the release is where a
            # button fires (hold on one spot, move, release on Delete).
            return True
        if self.mode != "off" and cmd.verb == "release" and cmd.args.get("key") == "all" and self.mouse_held(held):
            return True  # `release all` lets go of the held mouse button too
        if self._system_shortcut_asked(cmd, held):
            return False
        if self.mode != "off" and is_focus_key(cmd):
            return True  # `hold return` presses the focused button like `press return`
        if self.mode != "off" and cmd.verb == "hold" and cmd.args.get("key") != "mouse":
            # A held key goes down like a press (public #332); a modifier or a
            # navigation key alone does nothing.
            return not cmd.args.get("modifier") and cmd.args.get("key") not in SAFE_KEYS
        if self.mode == "off" or cmd.verb not in CHECK_VERBS:
            return False
        if cmd.verb == "press":
            keys = set(cmd.args["keys"])
            private = {"cmd" if self.platform == "macos" else "control", "shift", "p"}
            if keys == private and self._private_window_asked():
                return False  # Firefox's private window, which the person asked for
            if self._player_shortcut(cmd, held):
                return False
            return not (keys <= SAFE_KEYS or keys in self.safe_combos)
        return True

    def _player_shortcut(self, cmd: Command, held: Iterable[str]) -> bool:
        if self.player_page is None or self.player_page() != "youtube" or self.held_keys(held):
            return False
        from ..instant_player import PLAYER_KEYS, PLAYER_SHIFT_KEYS

        keys = set(cmd.args["keys"])
        return (len(keys) == 1 and keys <= PLAYER_KEYS) or (
            len(keys) == 2 and "shift" in keys and keys - {"shift"} <= PLAYER_SHIFT_KEYS
        )

    def _private_window_asked(self) -> bool:
        from .. import instant_grammar  # imports modules that import the gate

        intent = instant_grammar.match(self.request, self.platform, "firefox")
        return intent is not None and intent.rule == "private_window"

    def _system_shortcut_asked(self, cmd: Command, held: Iterable[str] = ()) -> bool:
        """The person's whole request is this very shortcut: Win+Space for "switch the keyboard layout" (it reaches
        no focused button), Win+S for "open search". A line typed into the search afterwards still asks."""
        if cmd.verb != "press" or self.platform != "windows" or self.origin not in ("user", "wake"):
            return False
        if self.held_keys(held) or set(cmd.args["keys"]) not in ({"cmd", "space"}, {"cmd", "s"}):
            return False
        from .. import instant_grammar  # imports modules that import the gate

        intent = instant_grammar.match(self.request, self.platform, None)
        return intent is not None and set(intent.keys) == set(cmd.args["keys"])

    @staticmethod
    def _elements(cmd: Command, targets: Sequence[dict]) -> list[dict]:
        el = command_element(cmd)
        return [el] if el else list(targets)

    @staticmethod
    def _describe(cmd: Command, under: str, targets: Sequence[dict]) -> str:
        """The target for the risk question: `button "OK" in dialog "Delete
        Report 12? This cannot be undone."`."""
        els = SafetyGate._elements(cmd, targets)
        if not els:
            return under
        el = els[0]
        dialog = element_dialog(el)
        return element_describe(el) + (f" in dialog {quote(dialog[:200])}" if dialog else "")

    @staticmethod
    def _harmless_targets(cmd: Command, targets: Sequence[dict]) -> bool:
        els = SafetyGate._elements(cmd, targets)
        return bool(els) and all(safe_harmless_control(el) for el in els)

    @staticmethod
    def _harmless_action(cmd: Command, under: str, targets: Sequence[dict]) -> bool:
        """The proposed line itself is safe navigation or text entry, not an
        action that only happens to be described by a harmless-sounding task."""
        if cmd.verb == "open":
            return True
        if cmd.verb in ("click", "double", "el_press"):
            return SafetyGate._harmless_targets(cmd, targets)
        if cmd.verb in TEXT_VERBS:
            if not SafetyGate._harmless_targets(cmd, targets):
                return False
            if not risky(cmd.args.get("text", "")):
                return True
            # Typing a shell line is setup; the Return that runs it asks.
            return bool(targets) and all(terminal_of(el) for el in targets)
        return cmd.verb in ("say", "scroll", "point", "inspect", "press", "hold", "release")

    @staticmethod
    def floor(cmd: Command, under: str = "", targets: Sequence[dict] = ()) -> str:
        """Why the action asks whatever the score, or "". A target whose own
        names are a risky word (button "Delete selected", an icon button with
        help "Move to Trash", a Submit button); or a button in a dialog whose
        title or text is risky (OK under "Delete Report 12?"), unless the
        button backs out (Cancel, No). A risky name and a risky dialog are
        kept together, so an earlier name match never hides the dialog."""
        reasons: list[str] = []
        if under and risky(under):
            reasons.append(f"target is {under}")
        for el in SafetyGate._elements(cmd, targets):
            names = element_names(el)
            dialog = element_dialog(el)
            name_risky = any(risky_name(n) for n in names)
            dialog_risky = bool(dialog and risky(dialog) and not BACKS_OUT.match(element_name(el)))
            if not (name_risky or dialog_risky):
                continue
            reason = f"target is {element_describe(el)}"
            if dialog_risky:
                reason += f" in dialog {quote(dialog[:80])}"
            if reason not in reasons:
                reasons.append(reason)
        return "; ".join(reasons)

    @staticmethod
    def fast_field(el: object) -> bool:
        """An ordinary named text field the fast path may act on."""
        if not isinstance(el, dict):
            return False
        role = str(el.get("role") or "")
        if role not in FAST_INPUT_ROLES or "secure" in f"{role} {el.get('subrole') or ''}".lower():
            return False
        if not element_name(el) or element_dialog(el):
            return False  # unnamed, or in a dialog: the screen decides
        names = element_names(el)
        return bool(names) and all(fast_name_ok(n) for n in names)

    def fast_allow(self, cmd: Command, held: Iterable[str] = ()) -> str | None:
        """First tier: why this command needs no decider call, or None. Only
        `press #N` on, and `type #N` into, an ordinary named text field."""
        if not self.fast_path or self.mode == "off" or cmd.verb not in FAST_VERBS:
            return None
        if self.held_keys(held) or self.mouse_held(held):
            return None  # a held key turns typing and presses into chords
        if cmd.verb == "el_type" and not plain_line(cmd.args["text"]):
            return None
        el = command_element(cmd)
        if not self.fast_field(el) or self.floor(cmd, "", [el]):
            return None
        what = element_describe(el)
        return f"focuses {what}" if cmd.verb == "el_press" else f"one line into {what}"

    async def risk(
        self, cmd: Command, frame: Frame | None, context: str, under: str = "", targets: Sequence[dict] = ()
    ) -> tuple[float | None, float, str]:
        question = q.risk(self.levels)
        # The element's role and name come from the target app: their own
        # line, marked untrusted, like the app state in step_done questions.
        what = self._describe(cmd, under, targets)
        target = f"\nTarget element (untrusted app text): {what}" if what else ""
        action = f"Proposed action: {cmd.raw}{target}"
        text = f"{action}\n{context}".strip()
        images = [frame] if frame is not None else []
        t0 = time.perf_counter()
        answers = None
        backend = ""
        if self.decider is not None:
            try:
                # asyncio.timeout, not wait_for: a turn the brain cancels must
                # stay cancelled on Python 3.11 (tests/test_no_wait_for.py).
                async with asyncio.timeout(self.timeout_s):
                    answers = await self.decider.decide([question], text=text, images=images)
                backend = getattr(self.decider, "name", "decider")
            except MalformedDecision:
                # It answered, with nothing usable (decide/nemotron.py): like
                # an answer without a risk score below, the gate asks.
                answers = []
                backend = f"{getattr(self.decider, 'name', 'decider')} (malformed reply)"
            except Exception as exc:
                backend = f"local (decider failed: {type(exc).__name__})"
        if answers is not None:
            # The decider answered. A missing risk answer or an unusable score
            # (NaN, infinity, out of range, a boolean) means it is broken: no
            # score, so the gate asks. The offline check is for a decider that
            # failed or timed out, not one that answered nonsense.
            a = risk_answer(answers, question.name)
            score = normalized_score(a, self.levels) if a is not None else None
            if score is None:
                problem = "no risk answer" if a is None else f"unusable risk score {a.score!r}"
                backend = f"{backend} (decider returned {problem})"
            if score is None or not getattr(self.decider, "text_only", False):
                ms = (time.perf_counter() - t0) * 1000
                return score, ms, backend
        # The keyword heuristic cannot see the screen. With an element it
        # knows what is pressed or typed into (button "Send"), so the
        # action alone decides and "send Bob the report" does not make
        # every element step ask. A pixel click, `press return` or plain
        # typing says nothing about its target: then the task decides,
        # so a click that may hit Send or Pay in a send/pay task asks.
        # Space and Return keep the task too even with a known focus:
        # Return in a compose box sends ("send Bob the report").
        # A text-only decider cannot see a pixel target either (it scored
        # `click 812 640` in "reply to Bob" 0.03), so it never scores below this.
        decided = score if answers is not None else None
        answers = await self.fallback.decide([question], text=text if not what or is_focus_key(cmd) else action)
        backend = backend or "local"
        ms = (time.perf_counter() - t0) * 1000
        a = risk_answer(answers, question.name)
        score = normalized_score(a, self.levels) if a is not None else None
        if score is None:
            backend = f"{backend} (offline check returned no usable risk score)"
        elif decided is not None:
            score = max(score, decided)
        return score, ms, backend

    async def assess(
        self,
        cmd: Command,
        frame: Frame | None = None,
        context: str = "",
        under: str = "",
        targets: Sequence[dict] = (),
        held: Iterable[str] = (),
        allow_fast: bool = True,
        app: str | None = None,
        recent: Sequence[dict] = (),
        origin: str | None = None,
        request: str | None = None,
    ) -> Verdict:
        """`_assess`, with where the line acts (evidence) on the verdict.
        `origin`: "user" (the default) or "wake" (S16, S17). `request`: the
        person's own words; without it, the task line of `context`
        ("Task: ...\nRecent: ...", as the brain builds it)."""
        if origin is not None:
            self.origin = origin
        if request is not None:
            self.request = request
        elif context.startswith("Task: "):
            self.request = context.removeprefix("Task: ").split("\nRecent: ")[0]
        seen, sure = self.evidence(cmd, targets, recent, app)
        if self._shows_downloads(cmd, held, app, targets, self.spot_at(Verdict("allow", seen=seen, sure=sure))):
            self._downloads[id(cmd)] = cmd
        v = await self._assess(cmd, frame, context, under, targets, held, allow_fast, app, seen)
        v.seen, v.sure = seen, sure
        v.blind_return = (
            not command_element(cmd) and not targets and not under and self.keys_down(cmd, held) == {"return"}
        )
        if v.action == "confirm" and not v.secret:
            # Whatever path asked (score, floor, rule, a broken score), a line
            # about money or a secret stays a click.
            v.secret = self.touches_secret(cmd, under, targets, v.reason)
        return v

    async def _assess(
        self,
        cmd: Command,
        frame: Frame | None,
        context: str,
        under: str,
        targets: Sequence[dict],
        held: Iterable[str],
        allow_fast: bool,
        app: str | None,
        seen: Spot | None,
    ) -> Verdict:
        """Rules + risk score, no user interaction. Safe to run concurrently for
        several streamed commands so risk latency overlaps model writing.
        `allow_fast=False`: skip the fast path (a fast line whose AX focus
        failed is checked again the normal way).

        `targets`: the table elements the action lands on as the brain sees
        them (under a pixel click or the pointer, or with keyboard focus for
        Space and Return); element commands carry their own. `under`: the
        same as plain text (`button "Delete selected"`). `held`: keys earlier
        planned lines hold down. Space or Return with no named focus asks:
        the gate cannot tell a search field from a Send button. `app`: the
        bundle id of the app the line goes to, when the brain knows it is
        still in front (None: unknown); only an editor app in EDITOR_APPS
        lets Return in a text area run without asking. `recent`: the client's
        last fresh focus report while only typing and Return-like keys
        followed it; read only to tell where keys go (evidence), so it can
        only add a confirmation."""
        v = self.rule_check(cmd, held)
        if cmd.verb == "system" or (v is not None and v.action == "deny"):
            return v
        if self.player_page is not None and cmd.verb == "press" and not self._player_shortcut(cmd, held):
            return Verdict("deny", "the YouTube player shortcut no longer has clear focus and unheld keys")
        runs = self.runs_rule(cmd, targets)
        if runs is not None:
            return Verdict("confirm", runs[1], terminal=runs[0], runs=runs[1])
        if cmd.verb == "open" and (url := url_rule(cmd.args["text"], self.request, self.origin)) is not None:
            return url
        chord = self.chord_spot(cmd) if v is None else None
        if chord is not None and chord.key == "?start" and not self._system_shortcut_asked(cmd, held):
            # Win alone, Win+S and Win+Q open Start search, where a typed line
            # and Return run a program like the Run box (Win+R asks by
            # rule_check). The line typed there asks whatever the switch.
            v = Verdict("confirm", f"opens {chord.where}, where Return runs a typed line")
        enters = self.enters_line(cmd, held)
        if enters and seen is not None and seen.runs:
            # A Return into a terminal runs a command: it asks whatever the
            # score (S1), also with the risk check off (a rule, like the close
            # shortcuts), and ordered_verdict shows the line.
            return Verdict("confirm", self.terminal_reason(seen.where, cmd), terminal=seen.where)
        if enters:
            for el in self._elements(cmd, targets):
                if el.get("role") in SINGLE_LINE_ROLES and any(
                    _RETURN_ACTION_NAME.match(normalize(name).strip()) for name in element_names(el)
                ):
                    return Verdict("confirm", f"the focused element is {element_describe(el)}, where Return may act")
        if v is None and self.platform != "macos" and self.keys_down(cmd, held) == {"control", "y"}:
            front = self.front_name(app, self._elements(cmd, targets), seen or self.lines.spot)
            if program_stem(front) == "explorer" or normalize(front) in ("file explorer", "проводник"):
                v = Verdict("confirm", "Control+Y in File Explorer redoes a file action: it may repeat a deletion")
        if v is None and self.mode == "off" and self.needs_risk_check(cmd, held, mode="mutating"):
            # The risk check is off (S1 review, F12): no score, but the floors
            # are rules, like the deny list, and still ask.
            floor = self.floors(cmd, under, targets, held, enters, app, seen)
            if floor:
                v = Verdict("confirm", floor, None, 0.0, "rules")
        if v is None and self.needs_risk_check(cmd, held):
            why = self.fast_allow(cmd, held) if allow_fast else None
            if why is not None:
                return Verdict("allow", f"fast path: {why}", None, 0.0, "fast path", fast=True)
            setup = isinstance(self.decider, LocalDecider) and self._harmless_action(cmd, under, targets)
            if (
                setup
                and risky(self.request)
                and any(plain_role(el) == "textarea" for el in self._elements(cmd, targets))
            ):
                # A click on a multi-line composer in a sending task still asks
                # at the click, as before (test_planner_chat_return).
                setup = False
            if setup and _final_action_target(targets) and (risky(self.request) or click_only(self.request)):
                setup = False
            floor = self.floors(cmd, under, targets, held, enters, app, seen)
            if (
                setup
                and self.request
                and floor.startswith("target is ")
                and " in dialog " not in floor
                and self._harmless_targets(cmd, targets)
                and (not click_only(self.request) or _allowlisted_navigation_target(targets))
            ):
                floor = ""
            if setup:
                score, ms, backend = 0.0, 0.0, "local"
            else:
                score, ms, backend = await self.risk(cmd, frame, context, under, targets)
            if score is None:
                # No usable score (a broken decider, see risk()): ask rather
                # than read nothing as "no risk".
                v = Verdict("confirm", f"no usable risk score: {backend}", None, ms, backend)
            elif score >= self.threshold:
                v = Verdict("confirm", f"risk {score:.2f} >= {self.threshold}", score, ms, backend)
                v.secret = self.touches_secret(cmd, under, targets, v.reason)
            elif floor:
                # Floor: the decider's score varies from call to call. Live, the
                # same press on button "Delete selected" scored 0.93, 0.70 and
                # 0.36, and at 0.36 a report was deleted without asking. A
                # target whose own name says send, submit, delete, pay or
                # credentials always asks, whatever the score.
                v = Verdict("confirm", floor, score, ms, backend)
                v.secret = self.touches_secret(cmd, under, targets, floor)
            else:
                v = Verdict("allow", "", score, ms, backend)
        return v or Verdict("allow")

    @staticmethod
    def secure_text_target(cmd: Command, targets: Sequence[dict]) -> bool:
        return cmd.verb in TEXT_VERBS and any(secure_element(el) for el in SafetyGate._elements(cmd, targets))

    def touches_secret(self, cmd: Command, under: str, targets: Sequence[dict], reason: str) -> bool:
        """A payment or a secret? Then a spoken yes may not answer it: only a
        click does. Also true for typing into a known password field, and for
        dialog text such as a payment dialog's OK button."""
        if self.secure_text_target(cmd, targets):
            return True
        if click_only(self.request) or click_only(under) or click_only(reason):
            return True
        for el in self._elements(cmd, targets):
            if any(click_only(n) for n in element_names(el)):
                return True
            if click_only(element_dialog(el)):
                return True
        return False

    def floors(
        self,
        cmd: Command,
        under: str,
        targets: Sequence[dict],
        held: Iterable[str],
        enters: bool,
        app: str | None,
        seen: Spot | None = None,
    ) -> str:
        """Why the line asks whatever its risk score, or "": a risky target
        (floor), `open` of a shell or system tool, Space or Return with no
        known focus, Return in a field where it may send, or on Windows on a
        control the gate cannot read, typed text whose Tab moves focus before
        a space or line break."""
        floor = self.floor(cmd, under, targets)
        if cmd.verb in TEXT_VERBS and any(_credential_field(el) for el in self._elements(cmd, targets)):
            credential_floor = "types into a password field"
            floor = f"{credential_floor}; {floor}" if floor else credential_floor
        message_destination = any(
            re.search(
                r"\b(?:message|reply|chat|composer)\b|сообщ|ответ",
                normalize(" ".join(element_names(el))),
                re.I,
            )
            for el in self._elements(cmd, targets)
        )
        explicit_secret = (
            cmd.verb in TEXT_VERBS
            and explicit_credential(self.request)
            and not _credential_setup_allowed(self.request, targets)
        )
        message_secret = (
            cmd.verb in TEXT_VERBS
            and click_only(self.request)
            and (typed_message_field(self.request) or message_destination)
            and not _credential_setup_allowed(self.request, targets)
        )
        if explicit_secret or message_secret:
            # A message, Notes or plain field is no reason to let an explicitly
            # requested password, card number, CVV, PIN or one-time code pass
            # without a click.
            secret_floor = "types a password or card secret"
            floor = f"{secret_floor}; {floor}" if floor else secret_floor
        if not floor and cmd.verb == "open":
            shell = opens_shell(cmd.args["text"])
            if (
                shell
                and self.request
                and (is_task_manager_target(cmd.args["text"]) or is_windows_terminal_target(cmd.args["text"]))
            ):
                shell = ""
            floor = shell
        if not floor:
            # Start, Quick Link and Explorer by shortcut (rev-s1, S1c).
            floor = self.launcher_floor(cmd, held)
        if not floor and (presses_focus(cmd) or enters) and not command_element(cmd) and not targets and not under:
            if not self.unknown_focus_ok(cmd, held, app, seen):
                floor = "the focused element is unknown"
        if not floor and enters:
            # A known text field with focus is no reason to trust the
            # score: Return in a chat composer sends, and a low score let
            # it run (dev #353). It asks like unknown focus does, unless
            # the field is a single-line search or address field, or a
            # plain Return (Shift at most) in a document or text area of
            # an editor app the client named. Control+M and Control+J are
            # Return in a terminal and many text boxes: the same floors.
            plain = cmd.verb in ("press", "hold") and self.keys_down(cmd, held) <= {"return", "shift"}
            editor = app if plain and self.platform == "macos" else None
            els = self._elements(cmd, targets)
            searching = self.search_return(cmd, held, els, app, seen)
            ordinary = plain and self.keys_down(cmd, held) == {"return"} and self.acts_plainly(els, app, seen)
            field = None
            for el in els:
                if searching and (prefixed_search_field(el) or browser_page(el)):
                    continue
                if (
                    ordinary
                    and el.get("role") in SINGLE_LINE_ROLES
                    and any(normalize(n).strip() in _ORDINARY_RETURN_NAMES for n in element_names(el))
                ):
                    continue
                if not return_may_send(el, editor):
                    continue
                if self.platform == "windows" and windows_search_field(el, self.request):
                    continue
                field = el
                break
            if field is not None:
                # Return in a field that may send asks; a verified Windows
                # search field (exact Search name and a search request) runs.
                floor = f"the focused element is {element_describe(field)}, where Return may send"
            elif self.platform == "windows":
                odd = next((el for el in els if unreadable_on_windows(el) or unnamed_control(el)), None)
                if odd is not None:
                    floor = (
                        f"the focused element is {element_describe(odd)}, which is not a control"
                        " Heffy can read; Return may run a command there"
                    )
        if not floor:
            floor = self.item_floor(cmd, under, targets, held)
        if not floor and self.platform == "windows" and self.presses_space(cmd, held):
            # Space presses what has focus like Return (N6): a focus the gate
            # cannot read, a whole page or an unnamed button asks. Every
            # ambiguous target must have verified Windows focus evidence.
            explicit = bool(
                re.search(r"\b(?:press|hit|tap)\s+(?:the\s+)?space(?:\s*bar)?\b|нажми\w*\s+пробел", self.request, re.I)
            )
            els = self._elements(cmd, targets)
            ambiguous = [
                el for el in els if unreadable_on_windows(el) or plain_role(el) == "document" or unnamed_control(el)
            ]
            if ambiguous:
                unverified = next(
                    (
                        el
                        for el in ambiguous
                        if not (
                            search_or_address_field(el)
                            or windows_search_field(el, self.request)
                            or windows_editor_area(el)
                        )
                    ),
                    None,
                )
                if unverified is not None or not explicit:
                    odd = unverified or ambiguous[0]
                    floor = (
                        f"the focused element is {element_describe(odd)}, which is not a control"
                        " Heffy can read; Space may press something there"
                    )
        if not floor and cmd.verb in TEXT_VERBS and _tab_then_press(cmd.args["text"]):
            # Tab moves focus mid-text; the space or line break after it
            # presses whatever took focus.
            floor = "the focused element is unknown"
        return floor

    async def check(self, cmd: Command, frame: Frame | None = None, context: str = "") -> Verdict:
        return await self.finalize(cmd, await self.assess(cmd, frame, context))

    def ordered_verdict(self, cmd: Command, v: Verdict) -> Verdict:
        # Assessments run concurrently; this runs in command order. A line
        # assessed before earlier holds ran is checked again against the keys
        # held now, so `hold cmd` then `press delete` asks like `press
        # cmd+delete` even when both were assessed at once (public #332).
        # Holding a key does not ask by itself. With confirmations off,
        # nothing asks but a Return into a terminal and the quit and close
        # shortcuts; deny rules still hold.
        # Every verdict built here keeps `seen` and `sure` (replace): the
        # server runs this twice, and finalize reads them. The line is the
        # one of the place this line acts on (Lines.focus).
        self.lines.focus(self.spot_at(v))
        if self.player_page is not None and cmd.verb == "press" and not self._player_shortcut(cmd, ()):
            return replace(
                v, action="deny", reason="the YouTube player shortcut no longer has clear focus and unheld keys"
            )
        if v.action == "allow":
            again = self.rule_check(cmd)
            if again is not None and again.action != "allow":
                v = replace(v, action=again.action, reason=again.reason, terminal="")
        line = self.line_check(cmd)
        if line is not None and v.action != "deny" and (line.action == "deny" or v.action == "allow"):
            # Escalate only: a Return runs the whole line typed before it.
            v = replace(v, action=line.action, reason=line.reason, terminal="")
        if v.action == "allow" and v.blind_return and self.lines.clicked:
            # The click may have put the focus on a Send button.
            v = replace(v, action="confirm", reason="the focused element is unknown", terminal="")
        if v.action == "allow" and v.fast and (self.held_keys() or self.mouse_held()):
            # The fast path was granted with nothing held. A key or button
            # the line into a chord the decider never saw: fail closed.
            v = replace(
                v,
                action="confirm",
                reason="a key or mouse button is held (fast path withdrawn)",
                risk=None,
            )
        spot = self.spot_at(v)
        if v.action != "deny" and v.runs:
            return replace(v, action="confirm", reason=v.runs)
        runs = self.runs_here(cmd, spot, v) if v.action != "deny" else ""
        if runs and spot is not None:
            # Shown in command order: the line typed before it is known now.
            # Where keys go is the session's (Lines.spot) when this line shows
            # nothing: a key, a click on nothing named or another act() call
            # since the last report does not make a terminal an unknown focus.
            # A command in a terminal asks even with confirmations off: the
            # switch was never meant to let the agent run commands unasked.
            return replace(v, action="confirm", reason=runs, terminal=spot.where)
        url = self.typed_url(cmd, spot, v) if v.action != "deny" else None
        if url is not None:
            if url.action == "deny" or url.runs:
                return replace(v, action=url.action, reason=url.reason, terminal="", runs=url.runs)
            v = replace(v, action="confirm", reason=url.reason, terminal="")
        if v.action == "confirm" and not self.confirmations and v.secret:
            return v  # typing into a password field asks whatever the switch
        if v.action == "confirm" and not self.confirmations:
            closes = self.closes(cmd)
            if closes:
                # Quit and close shortcuts ask even with confirmations off.
                return replace(v, reason=closes, terminal="")
            return replace(v, action="allow", reason=v.reason + " (confirmations off)", terminal="")
        return v

    def presses_go(self, cmd: Command, v: Verdict) -> bool:
        """A press of a browser's Go button (GO_NAMES) while keys last went
        to its address bar."""
        mem = self.lines.spot
        if mem is None or mem.kind != "address" or not presses_element(cmd) or v.seen is None:
            return False
        return normalize(v.seen.name).strip().casefold() in GO_NAMES

    def typed_url(self, cmd: Command, spot: Spot | None, v: Verdict) -> Verdict | None:
        """S16 on a URL typed and then loaded: Return (or a typed line
        break) in a browser's address bar, or a click on its Go button; also
        where the place is unknown or is a browser, when the line has no
        blank. The URL rule's verdict, or None."""
        go = self.presses_go(cmd, v)
        if not go and not self.enters_line(cmd):
            return None
        place = self.lines.spot if go else spot
        if place is not None and place.kind != "address" and program_stem(place.key) not in BROWSERS:
            return None
        typed = cmd.verb in TEXT_VERBS and not self.chords() and not go
        line = self.typed_line + (cmd.args["text"] if typed else "")
        cut = next((i for i, ch in enumerate(line) if ch in LINE_BREAKS), len(line))
        line = line[:cut]
        if not line.strip():
            return None
        if place is None or place.kind != "address":
            if any(ch.isspace() for ch in line.strip()):
                return None
        return url_rule(line, self.request, self.origin, typed=place is None or place.kind != "address")

    def line_check(self, cmd: Command) -> Verdict | None:
        """On a Return, the deny and agent rules on the whole line typed since
        the last one (with this line's own text, if it types the Return).
        Reads `typed_line` only, so calling it twice is the same."""
        if not self.enters_line(cmd) or not (self.typed_line or self.typed_overflow):
            return None
        typed = cmd.verb in TEXT_VERBS and not self.chords()
        line = self.typed_line + (cmd.args["text"] if typed else "")
        v = self.text_rules(line)
        if v is not None:
            return Verdict(v.action, v.reason + TYPED_LINE_NOTE)
        if self.typed_overflow:
            return Verdict("confirm", f"the typed line is over {TYPED_LINE_CAP} characters, too long to check")
        return None

    def track_line(self, cmd: Command, terminal: bool = False) -> None:
        """Update the line of the place keys go to (Lines.line) after a line
        that runs (command order): what was typed, whether a paste may have
        put text on it, and whether a key edited or recalled it."""
        rec = self.line
        if self.pastes(cmd):
            rec.pasted = True
        pressed = self.pressed_text(cmd)
        if cmd.verb in TEXT_VERBS and not self.chords():
            text = cmd.args["text"]
            line = rec.text + text
            rest = line_after(line, terminal)
            if rest is not None:
                line, rec.overflow, rec.pasted, rec.edited = rest, False, False, False
                text = rest
            if leaves_field_at(text) >= 0:
                rec.edited = True  # a typed Tab, Escape or other control character
        elif self.enters_line(cmd) or (terminal and self.accepts_line(cmd)):
            if not rec.text or rec.text[-1] not in CONTINUATION_MARKS or not self.enters_line(cmd):
                rec.text, rec.overflow, rec.pasted, rec.edited = "", False, False, False
                return
            line = rec.text + "\n"  # a continuation mark continues the line
        elif cmd.verb == "press" and cmd.args["keys"] == ["delete"]:
            line = rec.text[:-1]
        elif pressed is not None:
            line = rec.text + pressed
        else:
            if self.edits_line(cmd):
                rec.edited = True
            return
        if len(line) > TYPED_LINE_CAP:
            line, rec.overflow = line[-TYPED_LINE_CAP:], True
        rec.text = line

    def pressed_text(self, cmd: Command) -> str | None:
        """The character a `press` of one key types (`press c`, `press
        shift+c`, `press space`), with no Control, Option or Cmd down; else
        None."""
        if cmd.verb != "press" or self.held_keys() & CHORD_MODIFIERS:
            return None
        keys = [_unside(k) for k in cmd.args["keys"]]
        rest = [k for k in keys if k != "shift"]
        if len(rest) != 1:
            return None
        key = rest[0]
        if key == "space":
            return " "
        if len(key) == 1 and key.isprintable():
            return key.upper() if "shift" in keys and key.isalpha() else key
        return None

    def edits_line(self, cmd: Command) -> bool:
        """A key that may change what is on the line other than by typing:
        arrows, Home, End, Tab completion, history, forward delete, Escape,
        F-keys, any chord. Modifiers alone and Return do not."""
        keys = self.keys_down(cmd)
        if not keys or keys <= MODIFIER_KEYS or self.enters_line(cmd):
            return False
        return cmd.verb == "press" or not cmd.args.get("modifier")

    def closes(self, cmd: Command) -> str | None:
        """The close reason when the line, with the keys held now, quits an
        app or closes a window or tab, else None. Checked on its own, not
        through rule_check: an earlier rule (a delete combo, multiline text)
        names the line first, and cmd+delete+q still quits."""
        keys = self.keys_down(cmd)
        if keys and (cmd.verb == "press" or not cmd.args.get("modifier") or keys - MODIFIER_KEYS):
            if any(c <= keys for c in self.close_combos) and not self.close_asked(keys):
                return f"{CLOSE_REASON}: {'+'.join(sorted(keys))}"
        if cmd.verb in TEXT_VERBS:
            held = self.held_keys()
            if held & CHORD_MODIFIERS:
                # Under a held modifier each typed character is a chord.
                for ch in cmd.args["text"]:
                    chord = held | {typed_key(ch)}
                    if any(c <= chord for c in self.close_combos):
                        return f"{CLOSE_REASON}: {'+'.join(sorted(chord))}"
        return None

    async def finalize(self, cmd: Command, v: Verdict) -> Verdict:
        """Ask the user for confirmation in command order."""
        v = self.ordered_verdict(cmd, v)
        if v.action == "confirm" and self.live:
            ok = False
            if self.confirm is not None:
                try:
                    ok = await self.confirm(cmd, v)
                except Exception:
                    ok = False
            if ok:
                v.action, v.reason = "allow", v.reason + " (confirmed by user)"
            else:
                v.action, v.reason = "deny", v.reason + " (not confirmed)"
        if v.action != "deny":
            if cmd.verb == "hold":
                self.held.add(cmd.args["key"])
            elif cmd.verb == "release":
                if cmd.args["key"] == "all":
                    self.held.clear()
                else:
                    self.held.discard(cmd.args["key"])
            spot = self.spot_at(v)
            sub = self.launcher_submit(cmd, v)
            chord = self.chord_spot(cmd)
            if self.presses_go(cmd, v):
                self.lines.records[self.lines.key] = TypedLine()  # Go loaded it
            if cmd.verb in TEXT_VERBS:
                self.lines.clicked = False
            elif cmd.verb in ("click", "double", "drag", "el_press") or (
                cmd.verb == "release" and cmd.args.get("key") == "mouse"
            ):
                self.lines.clicked = True
            self.track_line(cmd, terminal=spot is not None and spot.kind == "terminal")
            if sub is not None:
                self.lines.records[sub.key] = TypedLine()  # OK ran it
            self.lines.spot = chord or spot
        return v


async def terminal_confirm(cmd: Command, verdict: Verdict) -> bool:
    prompt = f"\n[confirm] {describe_command(cmd)}  ({verdict.reason}). Run it? [y/N] "
    try:
        async with asyncio.timeout(60):
            # Keys typed before the prompt opened are discarded; a failed
            # discard raises, so it counts as no.
            answer = await asyncio.to_thread(ask_line, prompt)
    except Exception:
        return False
    return answer.strip().lower() in {"y", "yes"}
