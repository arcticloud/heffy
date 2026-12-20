"""Provider registry: "vendor:model" -> Provider instance (lazy imports)."""

from __future__ import annotations

import importlib
import inspect
from typing import Any

from ..config import Config, ConfigError, split_spec
from .base import Frame, Message, Provider, ProviderError, StreamTiming, ToolSpec

__all__ = [
    "get_provider",
    "VENDORS",
    "MODEL_CHOICES",
    "known_models",
    "Provider",
    "Message",
    "Frame",
    "ToolSpec",
    "StreamTiming",
    "ProviderError",
]

# Ready models offered in the app's Model dropdowns, one short list per
# provider: the ones Heffy was checked with, most useful first. The first
# entry marked "recommended" is picked at once; the app adds "Other…" last so
# a person can still type any model id. The model lists are the brain's own
# defaults (cli.DEFAULT_PING_MODELS, config.py, providers/*.py); the app's
# settings page, onboarding and connect step all read them from here.
MODEL_CHOICES: dict[str, tuple[dict[str, Any], ...]] = {
    "openrouter": (
        {"id": "google/gemini-3.1-flash-lite", "name": "Gemini 3.1 Flash Lite", "vision": True, "recommended": True},
        {"id": "anthropic/claude-haiku-5-5", "name": "Claude Haiku 5.5", "vision": True, "recommended": False},
        {"id": "openai/gpt-6-luna", "name": "GPT-6 Luna", "vision": True, "recommended": False},
        {"id": "qwen/qwen2.5-vl-72b-instruct", "name": "Qwen2.5 VL 72B", "vision": True, "recommended": False},
    ),
    "openai": (
        {"id": "gpt-6-luna", "name": "GPT-6 Luna", "vision": True, "recommended": True},
        {"id": "gpt-6", "name": "GPT-6", "vision": True, "recommended": False},
        {"id": "gpt-5.4-mini", "name": "GPT-5.4 Mini", "vision": True, "recommended": False},
    ),
    "anthropic": (
        {"id": "claude-haiku-5-5", "name": "Claude Haiku 5.5", "vision": True, "recommended": True},
        {"id": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5", "vision": True, "recommended": False},
    ),
    "gemini": (
        {"id": "gemini-3.1-flash-lite", "name": "Gemini 3.1 Flash Lite", "vision": True, "recommended": True},
        {"id": "gemini-3.5-flash-lite", "name": "Gemini 3.5 Flash Lite", "vision": True, "recommended": False},
        {"id": "gemini-2.5-flash", "name": "Gemini 2.5 Flash", "vision": True, "recommended": False},
    ),
    "deepseek": (
        {"id": "deepseek-flash", "name": "DeepSeek Flash", "vision": True, "recommended": True},
        {"id": "deepseek-v4-pro", "name": "DeepSeek V4 Pro", "vision": False, "recommended": False},
    ),
    "groq": (
        {"id": "qwen/qwen3.8-27b", "name": "Qwen3.8 27B", "vision": True, "recommended": True},
        {
            "id": "meta-llama/llama-4-scout-17b-16e-instruct",
            "name": "Llama 4 Scout 17B",
            "vision": True,
            "recommended": False,
        },
    ),
    "ollama": (
        {"id": "qwen2.5vl:7b", "name": "Qwen2.5 VL 7B", "vision": True, "recommended": True},
        {"id": "qwen3-vl:8b", "name": "Qwen3 VL 8B", "vision": True, "recommended": False},
    ),
    "lmstudio": (
        {"id": "qwen2.5-vl-7b-instruct", "name": "Qwen2.5 VL 7B Instruct", "vision": True, "recommended": True},
        {"id": "qwen3-vl-8b", "name": "Qwen3 VL 8B", "vision": True, "recommended": False},
    ),
    "local": ({"id": "qwen3-vl-2b", "name": "Qwen3 VL 2B, built into Heffy", "vision": True, "recommended": True},),
    # The ChatGPT plan is read live from Codex (`model/list`); this is only
    # shown before sign-in or when Codex cannot answer, and means "let Codex
    # pick its own default model".
    "chatgpt": ({"id": "", "name": "Codex’s default model", "vision": None, "recommended": True},),
    "codex": ({"id": "", "name": "Codex’s default model", "vision": None, "recommended": True},),
}


def known_models(vendor: str) -> list[dict[str, Any]]:
    """Copies of the ready models for `vendor` (empty for an unknown one)."""
    return [dict(row) for row in MODEL_CHOICES.get(vendor, ())]


# vendor alias -> module name inside heffy.providers
VENDORS: dict[str, str] = {
    "openai": "openai_responses",
    "openai-responses": "openai_responses",
    "openai-realtime": "openai_realtime",
    "realtime": "openai_realtime",
    "anthropic": "anthropic",
    "claude": "anthropic",
    "gemini": "gemini",
    "google": "gemini",
    "gemini-live": "gemini_live",
    "gemini-computer-use": "gemini_computer_use",
    "openrouter": "openrouter",
    "deepseek": "deepseek",
    "groq": "openai_compatible",
    "vercel": "vercel",
    "openai-compatible": "openai_compatible",
    "ollama": "openai_compatible",
    "lmstudio": "openai_compatible",
    "vllm": "openai_compatible",
    "chatgpt": "chatgpt",
    "codex": "chatgpt",
    "fake": "fake",
    # The model Heffy runs itself on this PC (local_vision.py).
    "local": "local_vision",
}


def instantiate(module: Any, suffix: str, rest: str, config: Config, **extra: Any) -> Any:
    """Call module.create(rest, config) or fall back to a `*<suffix>` class."""
    create = getattr(module, "create", None)
    if callable(create):
        return create(rest, config, **extra) if extra else create(rest, config)
    for _, cls in inspect.getmembers(module, inspect.isclass):
        if cls.__module__ == module.__name__ and cls.__name__.endswith(suffix):
            params = inspect.signature(cls).parameters
            kwargs: dict[str, Any] = {}
            if "model" in params:
                kwargs["model"] = rest
            if "config" in params:
                kwargs["config"] = config
            kwargs.update({k: v for k, v in extra.items() if k in params})
            return cls(**kwargs)
    raise ValueError(f"{module.__name__} has no create() or *{suffix} class")


def get_provider(spec: str, config: Config | None = None) -> Provider:
    config = config or Config()
    vendor, model = split_spec(spec)
    mod_name = VENDORS.get(vendor)
    if mod_name is None:
        raise ConfigError(f"unknown provider vendor {vendor!r}; known: {', '.join(sorted(VENDORS))}")
    if not model and vendor not in ("fake", "chatgpt", "codex"):  # chatgpt: = Codex's default model
        raise ConfigError(f"provider spec {spec!r} needs a model, e.g. {vendor}:<model>")
    try:
        module = importlib.import_module(f"{__name__}.{mod_name}")
    except ModuleNotFoundError as exc:
        raise ConfigError(f"provider {vendor!r} is not available in this build ({exc.name})") from exc
    extra = {"vendor": vendor} if mod_name == "openai_compatible" else {}
    return instantiate(module, "Provider", model, config, **extra)
