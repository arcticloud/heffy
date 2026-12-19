"""Who receives the screen, text or audio, from the brain's resolved config.

The brain knows every endpoint it uses, including a server set only in the
user's config file (`[base_urls]` or `stt_base_url`); a client only sees its
own environment and could miss or misname such a server before the first
frame. So `session.created` carries this list, and the clients disclose and
ask consent for exactly these names.

Same words and rules as the Windows client's `clients/core/src/disclosure.rs`:
offline checks, push to talk turned off and speech-to-text on this computer
send nothing; a self-hosted server (Ollama, LM Studio, vLLM, Nemotron,
OpenAI-compatible) is named only when its resolved address is not loopback.
"""

from __future__ import annotations

from urllib.parse import urlsplit

from .audio.stt import voice_stays_local
from .config import Config, _is_loopback, split_spec

# Specs that send nothing anywhere.
OFFLINE = frozenset(
    {"local", "heuristic", "none", "fake", "off", "whisper-local", "parakeet", "canary", "whisper"}
)

_SELF_HOSTED = {
    "ollama": "Ollama",
    "lmstudio": "LM Studio",
    "vllm": "vLLM",
    "nemotron": "Nemotron",
    "openai-compatible": "OpenAI-compatible",
}

_COMPANY = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "openai-responses": "OpenAI",
    "openai-realtime": "OpenAI",
    "realtime": "OpenAI",
    "openai-decisions": "OpenAI",
    "decisions": "OpenAI",
    "chatgpt": "OpenAI",
    "codex": "OpenAI",
    "anthropic": "Anthropic",
    "claude": "Anthropic",
    "gemini": "Google",
    "google": "Google",
    "gemini-live": "Google",
    "gemini-computer-use": "Google",
    "deepseek": "DeepSeek",
    "dashscope": "Alibaba Cloud",
    "qwen": "Alibaba Cloud",
    "qwen-omni": "Alibaba Cloud",
    "vercel": "Vercel",
    "groq": "Groq",
    "jev": "TypeSafe",
    "typesafe": "TypeSafe",
}

# Vendors whose spec name differs from the key their base URL is kept under.
_CONFIG_VENDOR = {
    "openai-responses": "openai",
    "openai-realtime": "openai",
    "realtime": "openai",
    "openai-decisions": "openai",
    "decisions": "openai",
    "claude": "anthropic",
    "google": "gemini",
    "gemini-live": "gemini",
    "gemini-computer-use": "gemini",
    "qwen": "dashscope",
    "qwen-omni": "dashscope",
    "jev": "typesafe",
}

# Each hosted vendor's own official API host, from the providers' default
# base URLs and config.DEFAULT_BASE_URLS. A configured URL on another host
# (or one for a vendor with no known default) is a different server.
_OFFICIAL_HOST = {
    "openai": "api.openai.com",
    "openai-responses": "api.openai.com",
    "openai-realtime": "api.openai.com",
    "realtime": "api.openai.com",
    "openai-decisions": "api.openai.com",
    "decisions": "api.openai.com",
    "chatgpt": "api.openai.com",
    "codex": "api.openai.com",
    "anthropic": "api.anthropic.com",
    "claude": "api.anthropic.com",
    "gemini": "generativelanguage.googleapis.com",
    "google": "generativelanguage.googleapis.com",
    "gemini-live": "generativelanguage.googleapis.com",
    "gemini-computer-use": "generativelanguage.googleapis.com",
    "openrouter": "openrouter.ai",
    "deepseek": "api.deepseek.com",
    "dashscope": "dashscope-intl.aliyuncs.com",
    "qwen": "dashscope-intl.aliyuncs.com",
    "qwen-omni": "dashscope-intl.aliyuncs.com",
    "vercel": "ai-gateway.vercel.sh",
    "groq": "api.groq.com",
    "jev": "api.typesafe.ai",
    "typesafe": "api.typesafe.ai",
}

_MODEL_COMPANY = {
    "google": "Google",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "meta-llama": "Meta",
    "meta": "Meta",
    "mistralai": "Mistral",
    "mistral": "Mistral",
    "qwen": "Alibaba Cloud",
    "x-ai": "xAI",
    "xai": "xAI",
    "deepseek": "DeepSeek",
    "moonshotai": "Moonshot AI",
    "z-ai": "Zhipu AI",
    "amazon": "Amazon",
    "microsoft": "Microsoft",
    "cohere": "Cohere",
}


def _host(url: str) -> str:
    try:
        return urlsplit(url.strip()).hostname or ""
    except ValueError:
        return ""


def _local_host(host: str) -> bool:
    return host.lower() == "localhost" or _is_loopback(host)


def _model_company(rest: str) -> str | None:
    prefix, sep, _ = rest.partition("/")
    return _MODEL_COMPANY.get(prefix.lower()) if sep else None


def recipient(spec: str, cfg: Config) -> str | None:
    """Who `spec` sends data to; None when it stays on this computer."""
    spec = spec.strip()
    if not spec:
        return None
    vendor, rest = split_spec(spec)
    rest = rest.strip()
    if vendor in OFFLINE:
        return None
    if vendor == "structured":
        return recipient(rest, cfg)
    if vendor in ("jev", "typesafe") and rest.lower().startswith("openrouter:"):
        return "OpenRouter"
    if vendor in _SELF_HOSTED:
        label = _SELF_HOSTED[vendor]
        url = cfg.base_url_unchecked(vendor)
        if not url and vendor == "nemotron":
            url = "http://127.0.0.1:8000/v1"
        if not url:
            return None if vendor != "openai-compatible" else f"the {label} server set in the brain's config"
        host = _host(url)
        if _local_host(host):
            return None
        return f"the {label} server at {host}"
    company = _COMPANY.get(vendor)
    if company is None:
        return vendor
    url = cfg.base_url_unchecked(_CONFIG_VENDOR.get(vendor, vendor))
    if url:
        host = _host(url)
        if _local_host(host):
            return None
        if host.lower() != _OFFICIAL_HOST.get(vendor):
            return f"the {company}-compatible server at {host}"
    routed = _model_company(rest)
    if routed is not None and routed != company:
        return f"{company} ({routed} model)"
    return company


def recipients(cfg: Config) -> list[str]:
    """The hosted services the brain's planner, safety check and speech send
    to, in that order, each named once. Empty when all stay here."""
    # `voice_local` (a local planner, or speech on this computer) means the
    # voice does not leave; the client's disclosure skips speech then too.
    voice_local = voice_stays_local(cfg)
    jobs = [cfg.provider, cfg.decider, None if voice_local else cfg.stt]
    out: list[str] = []
    for spec in jobs:
        if not spec:
            continue
        name = recipient(spec, cfg)
        if name is not None and name not in out:
            out.append(name)
    return out
