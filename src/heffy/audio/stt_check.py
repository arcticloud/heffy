"""Does a speech-to-text choice work? One request that costs nothing.

`heffy stt-check <spec>` runs this for the app's "Check" button. The key
comes from this process's environment (the app starts the command with that
one key, never on the command line). Each service gets a free, authenticated
GET from its own documentation, never audio:

- OpenAI, Groq, DeepSeek and the user's own server: GET <base>/models, and the
  model must be in the list (Groq and OpenAI list their transcription models);
- Gemini: GET <base>/models/<model>;
- AssemblyAI: GET /v2/transcript?limit=1 (lists recent transcripts; credits
  are spent only by a finished transcription);
- Deepgram: GET /v1/projects.

The answer is one line for a person: what works, or what is wrong and what to
do. It never repeats the key or the server's reply body.
"""

from __future__ import annotations

from dataclasses import dataclass

import httpx

from .. import net
from ..config import Config, split_spec
from . import local_speech
from .stt import DEFAULT_MODELS, VENDOR_LABELS, custom_stt_url


@dataclass
class Result:
    ok: bool
    message: str


def _label(vendor: str) -> str:
    return VENDOR_LABELS.get(vendor, vendor)


def _refused(vendor: str, code: int) -> str:
    who = _label(vendor)
    if code in (401, 403):
        if vendor == "custom-stt":
            return f"Your speech server refused the key (HTTP {code}). Check the key, or leave it empty if the server needs none."
        return f"{who} refused the key (HTTP {code}). Copy it again from your {who} account and paste the whole key."
    if code == 402:
        return (
            f"{who} says the account has no credit left (HTTP 402). Add credit in your {who} account, then check again."
        )
    if code == 429:
        return f"{who} says the limit for now is reached (HTTP 429). The key itself was accepted; wait a minute and check again."
    if code >= 500:
        return f"{who} is not answering properly right now (HTTP {code}). Try again in a few minutes."
    if code == 404 and vendor == "custom-stt":
        return "Your speech server answered, but it has no /models list at that address. Check the address: it usually ends in /v1."
    return f"{who} answered HTTP {code}. Check the key and try again."


def _unreachable(vendor: str, url: str, exc: httpx.HTTPError) -> str:
    host = httpx.URL(url).host
    if isinstance(exc, (httpx.ConnectError, httpx.ConnectTimeout)):
        return f"No connection to {host}. Check the internet connection, then check again."
    if isinstance(exc, httpx.TimeoutException):
        return f"{host} did not answer in time. Try again in a minute."
    return f"Could not reach {host} ({type(exc).__name__}). Try again."


def _model_ids(resp: httpx.Response) -> set[str]:
    try:
        data = resp.json().get("data") or []
        return {str(m.get("id")) for m in data if isinstance(m, dict)}
    except (ValueError, AttributeError):
        return set()


async def check(spec: str, cfg: Config, http: httpx.AsyncClient | None = None) -> Result:
    vendor, model = split_spec(spec)
    model = model or DEFAULT_MODELS.get(vendor, "")
    if local_speech.is_local(spec):
        why = local_speech.problem(spec)
        return Result(why is None, why or "Downloaded and ready on this PC.")
    try:
        base = custom_stt_url(cfg) if vendor == "custom-stt" else cfg.base_url(vendor)
    except ValueError as exc:
        return Result(False, str(exc))
    if not base:
        return Result(False, f"Heffy does not know where {_label(vendor)} is.")
    key = cfg.api_key(vendor)
    if not key and vendor != "custom-stt":
        return Result(False, f"No {_label(vendor)} key saved yet. Paste the key first.")
    headers: dict[str, str] = {}
    if vendor == "assemblyai":
        url, headers["authorization"] = f"{base}/v2/transcript?limit=1", key or ""
    elif vendor == "deepgram":
        url, headers["authorization"] = f"{base}/v1/projects", f"Token {key}"
    elif vendor == "gemini":
        url, headers["x-goog-api-key"] = f"{base}/models/{model}", key or ""
    elif vendor in {"openai", "groq", "deepseek", "custom-stt", "openai-compatible"}:
        url = f"{base}/models"
        if key:
            headers["authorization"] = f"Bearer {key}"
    else:
        return Result(False, f"Heffy cannot check {spec} yet.")
    own = http is None
    c = http or net.async_client(base, timeout=httpx.Timeout(15.0), follow_redirects=False)
    try:
        resp = await c.get(url, headers=headers)
    except httpx.HTTPError as exc:
        return Result(False, _unreachable(vendor, url, exc))
    finally:
        if own:
            await c.aclose()
    if vendor == "gemini" and resp.status_code == 400:
        # Gemini answers a bad key with 400 API_KEY_INVALID.
        return Result(False, _refused(vendor, 401))
    if vendor == "gemini" and resp.status_code == 404:
        return Result(False, f"The key works, but Gemini has no model named {model}.")
    if resp.status_code >= 300:
        return Result(False, _refused(vendor, resp.status_code))
    if vendor in {"openai", "groq"} and model:
        ids = _model_ids(resp)
        if ids and model not in ids:
            return Result(False, f"The key works, but {_label(vendor)} has no model named {model}.")
    if vendor == "custom-stt":
        return Result(True, f"Your speech server at {httpx.URL(base).host} answers.")
    return Result(True, f"Connected. {_label(vendor)} accepted the key.")
