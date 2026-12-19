"""Which providers and deciders a caller may pick (public #957).

An MCP caller can name a provider or a decider for a task (`heffy_run_task`),
and the session client names the Live provider (`live.start`). Both choose
where screen frames and the microphone go, so the brain checks them against
the user's own configuration instead of taking the caller's word:

- the spec the brain itself runs with (`provider`, `decider`,
  `live_provider`), from the user's config, the environment or the launch
  flags;
- the specs the user lists in `allowed_providers` / `allowed_deciders`
  (user config or environment only: a cloned repo's config cannot add any,
  config.CWD_CONFIG_UNTRUSTED). An entry without a model (`openrouter`)
  allows any model of that vendor, and `*` allows any spec (the user opts
  out of the check);
- local ones that send nothing off this computer: the offline deciders, the
  scripted `fake` provider, the model Heffy runs itself (`local:`), and self-hosted servers (Ollama, LM Studio,
  vLLM, OpenAI-compatible, Nemotron) whose configured address is loopback.

Anything else is refused with a ValueError that says what is allowed. It is
never replaced by another backend.
"""

from __future__ import annotations

import json
from pathlib import Path
from urllib.parse import urlsplit

from ..config import Config, _is_loopback, split_spec

# Deciders that never call out: the offline keyword check and the test fake.
OFFLINE_DECIDERS = frozenset({"local", "heuristic", "none", "fake"})
# Providers that send nothing off this computer: the scripted fake, and the
# model Heffy runs itself (local:<model>, local_vision.py), which is reached
# only at 127.0.0.1 and only when its own child process answers.
OFFLINE_PROVIDERS = frozenset({"fake", "local"})
# Vendors that talk to a server the user runs: local only when its configured
# address is loopback (Config.base_url, which the user config sets).
SELF_HOSTED = frozenset({"openai-compatible", "ollama", "lmstudio", "vllm", "nemotron"})


def _loopback_server(cfg: Config, vendor: str) -> bool:
    try:
        url = cfg.base_url(vendor)
    except ValueError:
        return False
    if not url and vendor == "nemotron":
        url = "http://127.0.0.1:8000/v1"  # decide/nemotron.py's default
    return _is_loopback(urlsplit(url).hostname)


def is_local(kind: str, spec: str, cfg: Config) -> bool:
    """True when `spec` keeps everything on this computer."""
    vendor, rest = split_spec(spec)
    if kind == "decider":
        if vendor in OFFLINE_DECIDERS:
            return True
        if vendor == "structured":  # structured:<provider spec>
            return bool(rest) and is_local("provider", rest, cfg)
        return vendor in SELF_HOSTED and _loopback_server(cfg, vendor)
    if vendor in OFFLINE_PROVIDERS:
        return True
    return vendor in SELF_HOSTED and _loopback_server(cfg, vendor)


# Speech-to-text that sends no audio anywhere: the scripted fake, and "off"
# (push to talk refused, audio/stt.py SpeechOff).
OFFLINE_STT = frozenset({"fake", "off"})

# The one authoritative host allowlist: `egress_hosts.json` next to this
# module, shared with the Windows app, which embeds the same file with
# include_str! (`EGRESS_HOSTS_JSON` in clients/windows-app/src/crash_report.rs).
# Nothing else may add a host here. The wheel ships the JSON as package data
# (pyproject.toml [tool.setuptools.package-data]); the same list is compiled in
# below so an install without the data file still starts instead of failing.
EGRESS_HOSTS_FILE = Path(__file__).with_name("egress_hosts.json")
FALLBACK_CRASH_HOSTS = ("REPLACE_WITH_WORKER_HOSTNAME",)


def load_egress_hosts(path: Path | None = None) -> dict:
    """Read the shared allowlist from `path` (default `EGRESS_HOSTS_FILE`);
    a missing or unreadable file falls back to the list compiled into this module."""
    target = EGRESS_HOSTS_FILE if path is None else path
    try:
        loaded = json.loads(target.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        loaded = None
    if not isinstance(loaded, dict):
        return {"crash_reports": list(FALLBACK_CRASH_HOSTS)}
    return loaded


_EGRESS_HOSTS = load_egress_hosts()
CRASH_ALLOWED_HOSTS = frozenset(
    host.strip()
    for host in _EGRESS_HOSTS.get("crash_reports", [])
    if isinstance(host, str) and host.strip()
)
CRASH_HOST = sorted(CRASH_ALLOWED_HOSTS)[0] if len(CRASH_ALLOWED_HOSTS) == 1 else ""


def crash_host_allowed(host: object) -> bool:
    """True only for a host in the single shared crash-report allowlist."""
    return isinstance(host, str) and host.strip().lower() in {h.lower() for h in CRASH_ALLOWED_HOSTS}


def crash_send_allowed(host: object, cfg: Config) -> bool:
    """The shared egress rule for a crash report: the one crash host only,
    and never while strict offline ("Keep it on this PC") is active."""
    return crash_host_allowed(host) and not strict_offline(cfg)


def stt_is_local(spec: str, cfg: Config) -> bool:
    """True when speech-to-text `spec` keeps the voice on this computer."""
    from ..audio import local_speech
    from ..audio.stt import LOCAL_VENDOR

    vendor, _ = split_spec(spec)
    if vendor in OFFLINE_STT or vendor == LOCAL_VENDOR or local_speech.is_local(spec):
        # whisper-local only ever talks to a loopback server (stt.loopback_url).
        return True
    if vendor == "custom-stt":
        # The user's own speech server: local only at a loopback address.
        return _is_loopback(urlsplit(getattr(cfg, "stt_base_url", "") or "").hostname)
    return vendor == "openai-compatible" and _loopback_server(cfg, vendor)


def _heffys_own_stt(spec: str) -> bool:
    """Speech-to-text that is Heffy's own code on this computer: a catalog
    model it runs itself, the scripted fake, or off. Not a server."""
    from ..audio import local_speech

    return split_spec(spec)[0] in OFFLINE_STT or local_speech.is_local(spec)


def keep_local(cfg: Config) -> list[str]:
    """A planner on this computer keeps every job on it (public #1220).

    With Ollama, LM Studio, vLLM or another loopback server as the planner,
    the default safety checker (an OpenAI model) and the default speech-to-text
    (OpenAI) are not used just because a key for them is in the environment.
    The safety check falls back to the offline 'local' checker, and push to
    talk is off until a speech model on this computer is picked. A job the user
    named (config file, HEFFY_* variable or flag, `cfg.named`) keeps
    what they named. Changes `cfg`; returns what it changed, in plain words.
    """
    if not is_local("provider", cfg.provider, cfg):
        return []
    return keep_unnamed_local(
        cfg, f"your model {cfg.provider} runs on this computer", "Settings > Voice, or --stt parakeet:v3"
    )


def keep_unnamed_local(cfg: Config, why: str, voice_hint: str = "--stt parakeet:v3") -> list[str]:
    """The safety check and speech-to-text the user did not name stay on this
    computer: the offline 'local' checker, and push to talk off. Used by
    keep_local, and by `serve --only-named-hosted` (the Windows client's
    bundled brain, which inherits the shell's keys: a key in the environment
    alone never sends anything to that company). `why` starts each note.
    Changes `cfg`; returns what it changed, in plain words.
    """
    notes = []
    # "Keep it on this PC" (a planner Heffy runs itself) promises that nothing
    # leaves the computer, so a hosted checker or speech service named
    # somewhere does not count there.
    strict = strict_offline(cfg)
    # A loopback server is not Heffy's own code: it may forward what it gets.
    decider_here = _heffys_own("decider", cfg.decider) if strict else is_local("decider", cfg.decider, cfg)
    if (strict or "decider" not in cfg.named) and not decider_here:
        notes.append(
            f"{why}, so the safety check uses the offline 'local' "
            f"checker instead of {cfg.decider} (set decider to choose a hosted one)"
        )
        cfg.decider = "local"
    stt_here = _heffys_own_stt(cfg.stt) if strict else stt_is_local(cfg.stt, cfg)
    if (strict or "stt" not in cfg.named) and not stt_here:
        notes.append(
            f"{why}, so push to talk does not send your voice to "
            f"{cfg.stt}: pick a speech model on this computer ({voice_hint}), "
            "or set stt to choose a hosted one"
        )
        cfg.stt = "off"
    return notes


def _same(spec: str, allowed: str) -> bool:
    if allowed.strip() == "*":
        return True
    vendor, rest = split_spec(spec)
    a_vendor, a_rest = split_spec(allowed)
    if not a_vendor or vendor != a_vendor:
        return False
    return not a_rest or rest == a_rest


def configured(kind: str, cfg: Config) -> list[str]:
    """The specs the user chose for `kind`: provider, decider or live provider."""
    if kind == "decider":
        return [cfg.decider, *cfg.allowed_deciders]
    if kind == "live provider":
        return [cfg.live_provider, *cfg.allowed_providers]
    return [cfg.provider, *cfg.allowed_providers]


def strict_offline(cfg: Config) -> bool:
    """The planner is the model Heffy runs itself ("Keep it on this PC")."""
    return split_spec(cfg.provider)[0] == "local"


def _heffys_own(kind: str, spec: str) -> bool:
    """A provider or decider that is Heffy's own code on this computer: the
    runner it started, the scripted fake, an offline decider. A server of
    any kind, even one on 127.0.0.1, is not: it may forward what it gets."""
    vendor, rest = split_spec(spec)
    if kind == "decider":
        if vendor == "structured":
            return bool(rest) and split_spec(rest)[0] in OFFLINE_PROVIDERS
        return vendor in OFFLINE_DECIDERS
    return vendor in OFFLINE_PROVIDERS


def check(kind: str, spec: object, cfg: Config) -> str:
    """`spec` if the user configured it or it is local, else ValueError."""
    if not isinstance(spec, str) or not spec.strip() or len(spec) > 256:
        raise ValueError(f"invalid {kind}")
    spec = spec.strip()
    if kind in ("provider", "decider", "live provider") and strict_offline(cfg) and not _heffys_own(kind, spec):
        # Not even what the user's lists allow: the promise is that nothing
        # leaves this PC, and a server can send a screenshot on.
        raise ValueError(
            f"{kind} {spec!r} is not allowed while Heffy runs its model on this PC: "
            "a caller can choose only the model on this PC and the offline checks"
        )
    allowed = [s for s in configured(kind, cfg) if isinstance(s, str) and s.strip()]
    if any(_same(spec, a) for a in allowed) or is_local(kind, spec, cfg):
        return spec
    setting = "allowed_deciders" if kind == "decider" else "allowed_providers"
    raise ValueError(
        f"{kind} {spec!r} is not allowed: a caller can choose only {', '.join(repr(a) for a in allowed)}"
        f" (add others to {setting} in your config) or one that stays on this computer"
    )
