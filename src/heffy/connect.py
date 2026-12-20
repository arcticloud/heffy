"""Connecting a model from the app: check a provider with a key, list its
models, find a signed-in ChatGPT plan and the model servers on this PC.

`heffy connect check|accounts|local|login` prints one JSON object on
stdout. The Windows app runs it the way it runs `speech-model` (the brain's
own Python, no console, the brain's trimmed environment) and puts only the
key being checked in its environment, under the vendor's usual variable
(OPENAI_API_KEY, OPENAI_COMPATIBLE_API_KEY for a custom endpoint, ...): the
same way keys reach the brain. Nothing here prints, logs or returns a key.

- `check`: the provider's own model list with the key (OpenRouter's list is
  public, so its key is checked at /key), then, when a model is named, the
  smallest real request through the same provider code the planner uses
  (16 output tokens). The answer says connected, or exactly what is wrong:
  the key, the credit, the model, the network, the address, or a server on
  this PC that is not running.
- `accounts`: what `accounts.detect` finds (codex, claude, agy).
- `local`: whether Ollama and LM Studio answer at their configured loopback
  addresses, and which models they have.
- `models`: the ready models each provider offers for the app's dropdown
  (`providers.MODEL_CHOICES`), with the ChatGPT plan's own list read from
  Codex (`model/list`) when the person is signed in.
- `login codex`: `codex login` in a console window of its own (Codex shows
  its own sign-in there and opens the browser), then the new sign-in state.

Connections go through net.py like every provider call: no proxy or roots
from the environment, certifi's bundle, Heffy's own proxy for a remote
host only. A config file may not move a cloud vendor's address here: the
command loads the config the way an app-started brain does (app_owned).
"""

from __future__ import annotations

import asyncio
import json
import os
import re
import subprocess
import sys
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, Callable

import httpx

from . import net
from .config import Config, _is_loopback, check_base_url

TIMEOUT = httpx.Timeout(connect=8.0, read=20.0, write=10.0, pool=8.0)
LOCAL_TIMEOUT = httpx.Timeout(connect=2.0, read=10.0, write=5.0, pool=2.0)
PING_TIMEOUT_S = 45.0
LOCAL_PING_TIMEOUT_S = 150.0  # a local model may have to load first
MAX_BYTES = 16 * 1024 * 1024
MAX_MODELS = 2000
USER_AGENT = "heffy-connect/1"
TESTED_FILE = Path(__file__).with_name("tested_models.json")

NAMES = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Gemini",
    "deepseek": "DeepSeek",
    "groq": "Groq",
    "openai-compatible": "The custom provider",
    "ollama": "Ollama",
    "lmstudio": "LM Studio",
    "vllm": "vLLM",
}
# Where a person gets or tops up a key (shown in the messages as words only).
HOSTS = {
    "openrouter": "openrouter.ai",
    "openai": "platform.openai.com",
    "anthropic": "console.anthropic.com",
    "gemini": "aistudio.google.com",
    "deepseek": "platform.deepseek.com",
    "groq": "console.groq.com",
}
KEY_VENDORS = ("openrouter", "openai", "anthropic", "gemini", "deepseek", "groq", "openai-compatible")
LOCAL_VENDORS = ("ollama", "lmstudio")
VENDORS = KEY_VENDORS + LOCAL_VENDORS
# Providers whose model list can be read although the connect screens do not
# offer them: doctor checks the selected model of a vLLM server as well.
LISTABLE = VENDORS + ("vllm",)

# Model ids that are not chat models (speech, images, embeddings, search):
# left out of OpenAI's, Gemini's and Groq's lists, which do not say.
_NOT_CHAT = re.compile(
    r"embed|tts|whisper|dall-e|davinci|babbage|moderation|transcribe|audio|realtime|"
    r"image|imagen|veo|sora|search|aqa|guard|orpheus|playai|distil",
    re.I,
)


class ConnectError(Exception):
    """A check that failed: `kind` is key, credit, model, network,
    not-running, url, rate, region or other; the message is for people."""

    def __init__(self, kind: str, message: str):
        super().__init__(message)
        self.kind = kind
        self.message = message


@dataclass
class Model:
    id: str
    name: str = ""
    vision: bool | None = None  # None: the list does not say
    price_in: float | None = None  # USD per million input tokens, when the list gives it
    price_out: float | None = None
    context: int = 0
    tested: bool = False
    recommended: bool = False


# ------------------------------------------------------------------ messages
def _name(vendor: str) -> str:
    return NAMES.get(vendor, vendor)


def problem(kind: str, vendor: str, model: str = "", detail: str = "") -> ConnectError:
    n = _name(vendor)
    host = HOSTS.get(vendor)
    where = f" on {host}" if host else ""
    text = {
        "key": f"{n} did not accept this key. Copy the whole key again{where} and paste it here.",
        "credit": f"The key works, but the {n} account has no credit left for this. "
        f"Add credit or a payment method{where}, then check again.",
        "model": f"{n} does not offer the model {model or 'you picked'} to this key. Pick another model from the list.",
        "network": f"Heffy could not reach {n}. Check the internet connection and try again.",
        "not-running": f"{n} is not running on this PC. Start it, load a model, then check again.",
        "url": "Nothing at this address answers like an OpenAI-compatible server. "
        "Check the base URL: it usually ends in /v1.",
        "rate": f"{n} says there are too many requests right now. Wait a minute and check again.",
        "region": f"{n} does not serve this key in your country or region.",
        "timeout": f"{n} did not answer in time. Try again; a model on this PC may still be loading.",
        "other": f"{n} answered with an error" + (f": {detail}" if detail else "."),
    }[kind]
    return ConnectError(kind, text)


_CREDIT = re.compile(r"credit|balance|billing|insufficient|quota|payment|funds", re.I)
_BAD_KEY = re.compile(r"api key not valid|invalid api key|invalid_api_key|incorrect api key|authentication", re.I)
_MODEL = re.compile(
    r"model.*(not found|does not exist|not exist|unknown|invalid|not available|no such)|"
    r"(not found|unknown|invalid).*model|not a valid model",
    re.I,
)
_REGION = re.compile(r"location is not supported|unsupported_country|not available in your (country|region)", re.I)


def classify(status: int | None, text: str, vendor: str, model: str = "", *, listing: bool = False) -> ConnectError:
    """What an HTTP error from a provider means for the person."""
    detail = text.split(": ", 1)[-1].strip()[:160]
    if _REGION.search(text):
        return problem("region", vendor)
    if status in (401,) or (status in (400, 403) and _BAD_KEY.search(text)):
        return problem("key", vendor)
    if status == 402 or (status in (400, 403, 429) and _CREDIT.search(text)):
        return problem("credit", vendor)
    if status == 403:
        return problem("key", vendor)
    if status is None:  # an error inside a 200 answer or a stream (OpenRouter)
        for kind, pattern in (("credit", _CREDIT), ("key", _BAD_KEY), ("model", _MODEL)):
            if pattern.search(text):
                return problem(kind, vendor, model)
    if status == 404 and listing:
        return problem("url" if vendor == "openai-compatible" else "other", vendor, detail=detail)
    if status in (400, 404) and (_MODEL.search(text) or status == 404):
        return problem("model", vendor, model)
    if status == 429:
        return problem("rate", vendor)
    return problem("other", vendor, detail=detail)


# ------------------------------------------------------------------ lists
def tested_ids(vendor: str, path: Path | None = None) -> set[str]:
    try:
        data = json.loads((path or TESTED_FILE).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return set()
    models = data.get("models") if isinstance(data, dict) else None
    ids = models.get(vendor) if isinstance(models, dict) else None
    return {i for i in ids if isinstance(i, str)} if isinstance(ids, list) else set()


def _per_million(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return round(f * 1_000_000, 4) if f >= 0 else None


def _rows(body: Any, key: str = "data") -> list[dict]:
    rows = body.get(key) if isinstance(body, dict) else None
    if not isinstance(rows, list):
        raise ConnectError("url", "")
    return [r for r in rows[:MAX_MODELS] if isinstance(r, dict)]


def parse_openrouter(body: Any) -> list[Model]:
    out = []
    for e in _rows(body):
        arch = e.get("architecture") or {}
        if "text" not in (arch.get("output_modalities") or ["text"]) or not e.get("id"):
            continue
        price = e.get("pricing") or {}
        out.append(
            Model(
                id=str(e["id"]),
                name=str(e.get("name") or e["id"]),
                vision="image" in (arch.get("input_modalities") or []),
                price_in=_per_million(price.get("prompt")),
                price_out=_per_million(price.get("completion")),
                context=int(e.get("context_length") or 0),
            )
        )
    return out


def parse_plain(body: Any, *, chat_only: bool = True) -> list[Model]:
    """OpenAI, DeepSeek, Groq and OpenAI-compatible servers: `data[].id`.
    DeepSeek's list also says which models take images (`input_modalities`)."""
    out = []
    for e in _rows(body):
        mid = str(e.get("id") or "").strip()
        if not mid or (chat_only and _NOT_CHAT.search(mid)) or e.get("active") is False:
            continue
        mods = e.get("input_modalities")
        ctx = e.get("context_window") or e.get("context_length") or 0
        out.append(
            Model(
                id=mid,
                name=str(e.get("display_name") or e.get("name") or mid),
                vision=("image" in mods) if isinstance(mods, list) else None,
                context=int(ctx or 0),
            )
        )
    return out


def parse_anthropic(body: Any) -> list[Model]:
    out = []
    for e in _rows(body):
        if not e.get("id"):
            continue
        image = (
            ((e.get("capabilities") or {}).get("image_input") or {}) if isinstance(e.get("capabilities"), dict) else {}
        )
        supported = image.get("supported") if isinstance(image, dict) else None
        out.append(
            Model(
                id=str(e["id"]),
                name=str(e.get("display_name") or e["id"]),
                vision=supported if isinstance(supported, bool) else None,
                context=int(e.get("max_input_tokens") or 0),
            )
        )
    return out


def parse_gemini(body: Any) -> list[Model]:
    out = []
    for e in _rows(body, "models"):
        name = str(e.get("name") or "")
        mid = name.removeprefix("models/")
        if not mid or "generateContent" not in (e.get("supportedGenerationMethods") or []) or _NOT_CHAT.search(mid):
            continue
        out.append(Model(id=mid, name=str(e.get("displayName") or mid), context=int(e.get("inputTokenLimit") or 0)))
    return out


def parse_lmstudio(body: Any) -> list[Model]:
    """LM Studio's REST list: v1 (`models[].key`, `capabilities.vision`),
    v0 (`data[].id`, type `vlm`), or the OpenAI-compatible one."""
    if isinstance(body, dict) and isinstance(body.get("models"), list):
        out = []
        for e in _rows(body, "models"):
            key = e.get("key") or e.get("id")
            if not key or e.get("type") not in (None, "llm", "vlm"):
                continue
            caps = e.get("capabilities") if isinstance(e.get("capabilities"), dict) else {}
            vision = caps.get("vision")
            out.append(
                Model(
                    id=str(key),
                    name=str(e.get("display_name") or key),
                    vision=vision if isinstance(vision, bool) else None,
                    context=int(e.get("max_context_length") or 0),
                )
            )
        return out
    out = []
    for e in _rows(body):
        kind = e.get("type")
        if not e.get("id") or kind in ("embeddings", "embedding") or (kind is None and _NOT_CHAT.search(str(e["id"]))):
            continue
        out.append(
            Model(
                id=str(e["id"]),
                name=str(e["id"]),
                vision=True if kind == "vlm" else (False if kind == "llm" else None),
                context=int(e.get("max_context_length") or 0),
            )
        )
    return out


def parse_ollama(body: Any) -> list[Model]:
    return [
        Model(id=str(e.get("model") or e["name"]), name=str(e["name"]))
        for e in _rows(body, "models")
        if e.get("name") and "embed" not in str(e["name"]).lower()
    ]


def ranked(models: list[Model], vendor: str, tested_path: Path | None = None) -> list[Model]:
    """Tested with Heffy first, then models that see images, then the rest;
    each part by name."""
    tested = tested_ids(vendor, tested_path)
    seen: set[str] = set()
    out = []
    for m in models:
        if m.id in seen:
            continue
        seen.add(m.id)
        m.tested = m.id in tested
        out.append(m)
    return sorted(out, key=lambda m: (not m.tested, m.vision is not True, m.id.lower()))


# ------------------------------------------------------------------ ready models
def _as_models(rows: list[dict[str, Any]]) -> list[Model]:
    out: list[Model] = []
    seen: set[str] = set()
    for row in rows:
        if not isinstance(row, dict):
            continue
        mid = str(row.get("id") or "")
        if mid in seen:
            continue
        seen.add(mid)
        vision = row.get("vision") if isinstance(row.get("vision"), bool) else None
        out.append(
            Model(
                id=mid,
                name=str(row.get("name") or mid),
                vision=vision,
                recommended=bool(row.get("recommended") or row.get("isDefault") is True or row.get("default") is True),
            )
        )
    return out


def _codex_models(cfg: Config) -> list[dict[str, Any]]:
    """The models the signed-in ChatGPT plan offers, from Codex's app-server
    (`model/list`). Empty when Codex is missing, signed out, or cannot answer;
    the static fallback in `providers.MODEL_CHOICES` is then shown."""
    from .providers import chatgpt

    exe = chatgpt.find_codex(cfg)
    if not exe or chatgpt.login_status(exe) != "chatgpt":
        return []
    workdir = Path(cfg.data_dir).expanduser() / "chatgpt-workdir"
    try:
        workdir.mkdir(mode=0o700, parents=True, exist_ok=True)
    except OSError:
        pass

    async def run() -> list[dict[str, Any]]:
        try:
            return await chatgpt.available_models(exe, workdir=str(workdir))
        finally:
            await chatgpt.close_all()

    try:
        return asyncio.run(run())
    except Exception:
        return []


def choices(cfg: Config, *, codex_models: list[dict[str, Any]] | None = None) -> dict[str, list[dict[str, Any]]]:
    """Ready models per vendor for the app's Model dropdowns. Static lists
    come from `providers.MODEL_CHOICES`; the ChatGPT plan gets the live list
    from Codex when it is signed in (or `codex_models` is passed for a test)."""
    from . import providers

    out: dict[str, list[dict[str, Any]]] = {}
    for vendor in providers.MODEL_CHOICES:
        rows = _as_models(providers.known_models(vendor))
        if rows and not any(m.recommended for m in rows):
            rows[0].recommended = True
        out[vendor] = [asdict(m) for m in rows]
    live = codex_models if codex_models is not None else _codex_models(cfg)
    live_rows = _as_models(live)
    if live_rows:
        if not any(m.recommended for m in live_rows):
            live_rows[0].recommended = True
        live_rows.sort(key=lambda m: not m.recommended)
        data = [asdict(m) for m in live_rows]
        out["chatgpt"] = data
        out["codex"] = [dict(row) for row in data]
    return out


# ------------------------------------------------------------------ HTTP
def _base(vendor: str, cfg: Config, base_url: str | None) -> str:
    if vendor == "openai-compatible":
        url = (base_url or "").strip().rstrip("/")
        if not url:
            raise ConnectError("url", "Type the provider's base URL, for example https://api.example.com/v1.")
        check_custom_url(url)
        return url
    return cfg.base_url(vendor)


def check_custom_url(url: str) -> None:
    """The rules for a custom endpoint, in people's words: https (or http on
    this PC only), a host, no name or password, query or fragment."""
    try:
        parts = httpx.URL(url)
    except (httpx.InvalidURL, ValueError):
        raise ConnectError("url", "That is not a web address. It looks like https://api.example.com/v1.") from None
    if parts.query or parts.fragment or "?" in url or "#" in url:
        raise ConnectError("url", "The base URL cannot have a ? or # part. Put the key in the key field instead.")
    try:
        check_base_url("openai-compatible", url)
    except ValueError:
        if parts.scheme == "http" and parts.host and not _is_loopback(parts.host):
            raise ConnectError(
                "url",
                "Use an https:// address. Plain http:// is only for a server on this PC, such as http://127.0.0.1:8000/v1.",
            ) from None
        raise ConnectError(
            "url", "Use an address like https://api.example.com/v1, with no name or password in it."
        ) from None


def _auth(vendor: str, key: str | None) -> dict[str, str]:
    h = {"user-agent": USER_AGENT, "accept": "application/json"}
    if not key:
        return h
    if vendor == "anthropic":
        h.update({"x-api-key": key, "anthropic-version": "2023-06-01"})
    elif vendor == "gemini":
        h["x-goog-api-key"] = key
    else:
        h["authorization"] = f"Bearer {key}"
    return h


def _get(
    url: str, headers: dict[str, str], transport: httpx.BaseTransport | None, timeout: httpx.Timeout
) -> httpx.Response:
    with net.sync_client(url, timeout=timeout, transport=transport, follow_redirects=False, headers=headers) as c:
        return c.get(url)


def _post(url: str, payload: dict, transport: httpx.BaseTransport | None, timeout: httpx.Timeout) -> httpx.Response:
    headers = {"user-agent": USER_AGENT, "accept": "application/json"}
    with net.sync_client(url, timeout=timeout, transport=transport, follow_redirects=False, headers=headers) as c:
        return c.post(url, json=payload)


def _json(resp: httpx.Response, vendor: str) -> Any:
    kind = "url" if vendor == "openai-compatible" else "other"
    if len(resp.content) > MAX_BYTES:
        raise problem(kind, vendor, detail="the model list is too large")
    try:
        return resp.json()
    except ValueError:
        raise problem(kind, vendor, detail="the answer was not JSON") from None


def _error_text(resp: httpx.Response) -> str:
    from .providers._http import _safe_error_text

    return _safe_error_text(resp.content)


def _network(vendor: str, exc: Exception) -> ConnectError:
    if vendor in LOCAL_VENDORS or vendor == "vllm":
        return problem("not-running", vendor)
    if isinstance(exc, httpx.TimeoutException):
        return problem("timeout", vendor)
    return problem("network", vendor)


def _openrouter_limit(resp: httpx.Response) -> None:
    """OpenRouter answers 200 for a key whose spending limit is used up. The
    key's own page says how much is left (`limit_remaining`, and
    `effective_budget.remaining_usd` for guardrail and workspace budgets).
    No limit on the key (null or absent) is fine. The account balance itself
    needs a management key, so it is not read here."""
    try:
        data = resp.json().get("data")
    except (ValueError, AttributeError):
        return
    if not isinstance(data, dict):
        return
    budget = data.get("effective_budget")
    for left in (data.get("limit_remaining"), budget.get("remaining_usd") if isinstance(budget, dict) else None):
        if isinstance(left, (int, float)) and not isinstance(left, bool) and left <= 0:
            raise ConnectError(
                "credit",
                "The key works, but its spending limit on OpenRouter is used up. "
                f"Raise the limit or add credit on {HOSTS['openrouter']}, then check again.",
            )


def list_models(
    vendor: str,
    cfg: Config,
    *,
    key: str | None = None,
    base_url: str | None = None,
    transport: httpx.BaseTransport | None = None,
) -> list[Model]:
    """The provider's own list, asked with the key (which it checks)."""
    if vendor not in LISTABLE:
        raise ConnectError("other", f"Heffy cannot list the models of {vendor}.")
    if vendor in KEY_VENDORS and vendor != "openai-compatible" and not key:
        raise problem("key", vendor)
    base = _base(vendor, cfg, base_url)
    timeout = LOCAL_TIMEOUT if vendor in LOCAL_VENDORS else TIMEOUT
    root = base.removesuffix("/v1")
    try:
        if vendor == "openrouter":
            # The list is public: the key is checked on its own page first.
            resp = _get(f"{base}/key", _auth(vendor, key), transport, timeout)
            if resp.status_code >= 400:
                raise classify(resp.status_code, _error_text(resp), vendor)
            _openrouter_limit(resp)
            resp = _get(f"{base}/models", _auth(vendor, None), transport, timeout)
        elif vendor == "gemini":
            resp = _get(f"{base}/models?pageSize=1000", _auth(vendor, key), transport, timeout)
        elif vendor == "anthropic":
            resp = _get(f"{base}/models?limit=1000", _auth(vendor, key), transport, timeout)
        elif vendor == "ollama":
            resp = _get(f"{root}/api/tags", _auth(vendor, None), transport, timeout)
        elif vendor == "lmstudio":
            # The v1 list says which models see images; older versions have
            # v0, and the oldest only the OpenAI-compatible list.
            resp = _get(f"{root}/api/v1/models", _auth(vendor, None), transport, timeout)
            for older in (f"{root}/api/v0/models", f"{base}/models"):
                if resp.status_code != 404:
                    break
                resp = _get(older, _auth(vendor, None), transport, timeout)
        else:
            resp = _get(f"{base}/models", _auth(vendor, key), transport, timeout)
    except httpx.HTTPError as exc:
        raise _network(vendor, exc) from None
    if resp.status_code >= 400:
        raise classify(resp.status_code, _error_text(resp), vendor, listing=True)
    body = _json(resp, vendor)
    try:
        if vendor == "openrouter":
            models = parse_openrouter(body)
        elif vendor == "anthropic":
            models = parse_anthropic(body)
        elif vendor == "gemini":
            models = parse_gemini(body)
        elif vendor == "lmstudio":
            models = parse_lmstudio(body)
        elif vendor == "ollama":
            models = parse_ollama(body)
            _ollama_vision(models, root, transport)
        else:
            models = parse_plain(body, chat_only=vendor not in ("openai-compatible", "vllm"))
    except ConnectError:
        raise problem(
            "url" if vendor == "openai-compatible" else "other", vendor, detail="no model list in the answer"
        ) from None
    except (TypeError, ValueError, KeyError):
        raise problem("other", vendor, detail="the model list did not make sense") from None
    return ranked(models, vendor)


def _ollama_vision(models: list[Model], root: str, transport: httpx.BaseTransport | None) -> None:
    """Ollama says per model whether it sees images (`/api/show` capabilities)."""
    for m in models[:40]:
        try:
            resp = _post(f"{root}/api/show", {"model": m.id}, transport, LOCAL_TIMEOUT)
            caps = resp.json().get("capabilities") if resp.status_code < 400 else None
        except (httpx.HTTPError, ValueError, AttributeError):
            continue
        if isinstance(caps, list):
            m.vision = "vision" in caps


# ------------------------------------------------------------------ ping
def _ping(spec: str, cfg: Config) -> None:
    """The smallest real request through the planner's own provider code."""
    from .providers import Message, get_provider
    from .providers._http import aclose_all

    vendor = spec.split(":", 1)[0]
    limit = LOCAL_PING_TIMEOUT_S if vendor in LOCAL_VENDORS else PING_TIMEOUT_S

    async def run() -> None:
        try:
            async with asyncio.timeout(limit):
                p = get_provider(spec, cfg)
                msgs = [Message("system", "Reply with the word OK."), Message("user", "Say OK.")]
                async for _ in p.stream(msgs, max_tokens=16):
                    break
        finally:
            await aclose_all()

    asyncio.run(run())


_STATUS = re.compile(r"HTTP (\d{3})")


def ping(vendor: str, model: str, cfg: Config) -> None:
    from .providers import ProviderError

    try:
        _ping(f"{vendor}:{model}", cfg)
    except (asyncio.TimeoutError, TimeoutError):
        raise problem("timeout", vendor) from None
    except httpx.HTTPError as exc:
        raise _network(vendor, exc) from None
    except ProviderError as exc:
        text = str(exc)
        m = _STATUS.search(text)
        raise classify(int(m.group(1)) if m else None, text, vendor, model) from None
    except ValueError as exc:  # a spec the provider refuses
        raise problem("other", vendor, detail=str(exc)[:160]) from None


def check(
    vendor: str,
    cfg: Config,
    *,
    model: str = "",
    key: str | None = None,
    base_url: str | None = None,
    do_ping: bool = True,
    transport: httpx.BaseTransport | None = None,
    pinger: Callable[[str, str, Config], None] = ping,
) -> dict[str, Any]:
    """{"ok": true, "models": [...]} or {"ok": false, "problem": kind, "message": text}."""
    out: dict[str, Any] = {"vendor": vendor, "model": model}
    try:
        models = list_models(vendor, cfg, key=key, base_url=base_url, transport=transport)
        out["models"] = [asdict(m) for m in models]
        if vendor in LOCAL_VENDORS and not models:
            raise ConnectError(
                "model",
                f"{_name(vendor)} is running but has no models yet. Download a model that sees images in "
                f"{_name(vendor)}, then check again.",
            )
        if model and do_ping:
            if vendor == "openai-compatible":
                # The address checked above, and no variable that could move it.
                os.environ.pop("HEFFY_OPENAI_COMPATIBLE_BASE_URL", None)
                cfg.base_urls["openai-compatible"] = _base(vendor, cfg, base_url)
            pinger(vendor, model, cfg)
    except ConnectError as exc:
        out.update({"ok": False, "problem": exc.kind, "message": exc.message})
        return out
    out.update({"ok": True, "problem": None, "message": ""})
    return out


# ------------------------------------------------------------------ local, accounts, login
def local(cfg: Config, transport: httpx.BaseTransport | None = None) -> dict[str, Any]:
    out: dict[str, Any] = {}
    for vendor in LOCAL_VENDORS:
        try:
            models = list_models(vendor, cfg, transport=transport)
            out[vendor] = {"running": True, "models": [asdict(m) for m in models]}
        except ConnectError as exc:
            out[vendor] = {"running": exc.kind != "not-running", "models": [], "message": exc.message}
    return out


def accounts() -> dict[str, str]:
    from . import accounts as acc

    return acc.detect()


def login_codex(run: Callable[..., Any] | None = None) -> dict[str, str]:
    """`codex login` in a console window of its own, then the new state.
    Codex signs in by itself (browser and its own local callback); Heffy
    reads no token, only `codex login status` afterwards."""
    from . import accounts as acc
    from .providers import chatgpt

    exe = acc.find(acc.CLIS[0])
    if not exe:
        return {"codex": acc.MISSING}
    if run is None:
        flags = getattr(subprocess, "CREATE_NEW_CONSOLE", 0)

        def run(argv: list[str]) -> None:
            try:
                subprocess.run(
                    argv,
                    env=chatgpt.child_env(exe),
                    cwd=str(Path.home()),
                    creationflags=flags,
                    timeout=15 * 60,
                )
            except (OSError, subprocess.SubprocessError):
                pass

    run([exe, "login"])
    return {"codex": acc.check(acc.CLIS[0])}


# ------------------------------------------------------------------ CLI
def add_parser(sub: Any) -> None:
    c = sub.add_parser(
        "connect", help="for the app: check a provider and list its models, find sign-ins and local servers"
    )
    csub = c.add_subparsers(dest="connect_cmd", required=True)
    ch = csub.add_parser("check", help="check the key in the vendor's environment variable; list its models")
    ch.add_argument("--vendor", required=True, choices=VENDORS)
    ch.add_argument("--model", default="")
    ch.add_argument("--base-url", default="", help="the custom endpoint (openai-compatible only)")
    ch.add_argument("--no-ping", action="store_true", help="list only; no request to the model")
    csub.add_parser("accounts", help="signed-in agent CLIs (codex, claude, agy)")
    csub.add_parser("models", help="ready models each provider offers for the app's Model dropdowns")
    csub.add_parser("local", help="Ollama and LM Studio on this PC and their models")
    lg = csub.add_parser("login", help="sign in to the ChatGPT plan with the Codex CLI")
    lg.add_argument("cli", choices=["codex"])
    c.set_defaults(func=cmd_connect)


def cmd_connect(args: Any) -> int:
    from .config import load_config

    # Like an app-started brain: files and HEFFY_* variables may not move
    # a provider's address or name another key variable.
    cfg = load_config(None, None, app_owned=True)
    cmd = args.connect_cmd
    if cmd == "check":
        vendor = args.vendor
        key_vendor = vendor if vendor in cfg.key_envs else "openai-compatible"
        key = cfg.api_key(key_vendor) if vendor in KEY_VENDORS else None
        result = check(
            vendor,
            cfg,
            model=args.model.strip(),
            key=key,
            base_url=args.base_url or None,
            do_ping=not args.no_ping,
        )
    elif cmd == "accounts":
        result = accounts()
    elif cmd == "models":
        result = {"models": choices(cfg)}
    elif cmd == "local":
        result = local(cfg)
    else:
        result = login_codex()
    sys.stdout.write(json.dumps(result) + "\n")
    sys.stdout.flush()
    return 0
