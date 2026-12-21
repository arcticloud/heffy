"""WebSocket sessions and an owner-only local control channel.

POSIX uses a unix socket in ~/.heffy (0700). Windows has no asyncio unix
server, so there the control channel is a loopback TCP port; its port and a
random per-run token go to ~/.heffy/control-<port>.json (home.py), protected by the
user profile's ACLs, and every request must carry that token.
"""

import asyncio
import functools
import hashlib
import hmac
import itertools
import json
import logging
import os
import secrets
import struct
import sys
import tempfile
import time
from pathlib import Path

from websockets.asyncio.server import serve as listen
from websockets.exceptions import ConnectionClosed, InvalidMessage, InvalidOrigin, InvalidUpgrade

from .dispatch import DryRunOnly, MissingKey
from ..home import ElevatedProcessError, HomeWriteError, ensure_home, home_dir
from .session import Session


def socket_path(port):
    directory = home_dir()
    if sys.platform == "win32":
        try:
            ensure_home(directory)
        except ElevatedProcessError:
            raise
        except OSError as exc:
            raise HomeWriteError(directory, exc) from exc
        return directory / f"control-{port}.json"
    directory.mkdir(mode=0o700, exist_ok=True)
    info = directory.stat()
    if info.st_uid == os.getuid() and info.st_mode & 0o077 and not info.st_mode & 0o022:
        # Made earlier under the default umask: others could read it but never
        # write to it, so nothing can have been planted and tightening is safe.
        directory.chmod(0o700)
        info = directory.stat()
    if info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise PermissionError(f"~/{directory.name} must be private (0700)")
    return directory / f"control-{port}.sock"


# The app that starts this brain puts a fresh random token here (public
# #958). Read once and removed from the environment, so programs the brain
# starts never inherit it; never logged, never written anywhere.
OWNER_TOKEN_ENV = "HEFFY_OWNER_TOKEN"
OWNER_TOKEN_MIN = 32  # `serve` refuses to start with a shorter one

# The token itself never crosses the socket. The app sends a fresh nonce and
# HMAC(token, APP_ROLE + nonce); the brain answers HMAC(token, BRAIN_ROLE +
# nonce) in session.created. Each side proves it holds the token, and the
# two labels keep one side's proof from being replayed as the other's.
OWNER_APP_ROLE = b"heffy owner app\n"
OWNER_BRAIN_ROLE = b"heffy owner brain\n"


def take_owner_token() -> str | None:
    token = os.environ.pop(OWNER_TOKEN_ENV, None)
    return token if token and len(token) >= OWNER_TOKEN_MIN else None


def owner_proof(token: str, role: bytes, nonce: str) -> str:
    return hmac.new(token.encode(), role + nonce.encode(), hashlib.sha256).hexdigest()


# Connections that have not sent their first message yet. Any local user can
# open them, so they get little: at most this many at once (the app needs
# one; a reconnect overlaps the old one briefly), a small first message, and
# no Session object until the owner proof passed. Past the limit a new one
# pushes out the oldest silent one (B2 review, N5): silent sockets cannot
# keep out a client that speaks at once. A connection leaves the count when
# its first message is in or it is refused, before any closing handshake.
MAX_UNPROVEN = 4
FIRST_MESSAGE_MAX = 64 << 10  # session.create is a few hundred bytes
FIRST_MESSAGE_S = 10
# After the proof the session gets the server's normal limit.
MESSAGE_MAX = 8 << 20


def _drop(ws) -> None:
    """Cut a connection that has not spoken, with no closing handshake."""
    transport = getattr(ws, "transport", None)
    if transport is not None:
        transport.abort()


def _valid_nonce(nonce) -> bool:
    return isinstance(nonce, str) and 32 <= len(nonce) <= 128 and nonce.isascii() and nonce.isalnum()


# Task ids stay numeric and fit a JSON safe integer, but each brain process
# starts in its own block: a random 35-bit prefix times the block size. A
# reconnect keeps counting from the same Hub, while an id from before a brain
# restart never names a newer task (public #1159). Hubs in one process get
# successive blocks so their ids cannot collide either.
_TASK_ID_BLOCK = 100_000
_TASK_ID_PREFIX_BITS = 35  # max id ~3.4e15, below 2**53
_PROCESS_TASK_BASE = secrets.randbelow(1 << _TASK_ID_PREFIX_BITS) * _TASK_ID_BLOCK
_HUB_TASK_BLOCKS = itertools.count()


def _task_id_start() -> int:
    # +1: never 0, even when the random prefix is 0 (code reads a task id 0 as no task).
    return _PROCESS_TASK_BASE + next(_HUB_TASK_BLOCKS) * _TASK_ID_BLOCK + 1


class Hub:
    def __init__(self, cfg, owner_token=None):
        self.cfg = cfg
        self.sessions = set()
        # A session that proves this token in session.create is the app that
        # started the brain: it may set the user's settings (Drive,
        # confirmations, the Live provider). A brain started with a token
        # serves that app only; a brain started by hand (no token) serves any
        # local client, and those can only make settings stricter.
        self._owner_token = owner_token
        # Task ids for every session of this brain: a reconnect starts a new
        # session but never reuses an id, so an MCP client polling an id from
        # before it gets "unknown task", not a newer task (public #1039). The
        # starting block is per process, so a task id from before a brain
        # restart cannot name a task of the new process either (public #1159).
        self.task_ids = functools.partial(next, itertools.count(_task_id_start()))
        self._nonces = set()  # owner nonces already used: a proof is good once
        self._waiting: dict = {}  # connections that have not spoken yet, oldest first
        self._control_tasks: set[asyncio.Task] = set()  # control requests in flight

    @property
    def unproven(self) -> int:
        """Connections waiting for their first message."""
        return len(self._waiting)

    @property
    def owner_only(self) -> bool:
        return self._owner_token is not None

    def owner_proof(self, data) -> str | None:
        """The brain's answer when `data` proves the owner token, else None.
        Pops the owner fields so nothing after this sees them."""
        nonce = data.pop("owner_nonce", None)
        presented = data.pop("owner_proof", None)
        data.pop("owner_token", None)  # the old form: the raw token is no longer accepted
        token = self._owner_token
        if token is None or not _valid_nonce(nonce) or not isinstance(presented, str) or nonce in self._nonces:
            return None
        if not hmac.compare_digest(presented.encode(), owner_proof(token, OWNER_APP_ROLE, nonce).encode()):
            return None
        self._nonces.add(nonce)
        return owner_proof(token, OWNER_BRAIN_ROLE, nonce)

    def is_owner(self, data) -> bool:
        return self.owner_proof(data) is not None

    async def websocket(self, ws):
        if ws.request.path != "/v1/session":
            await ws.close(1008, "expected /v1/session")
            return
        while len(self._waiting) >= MAX_UNPROVEN:
            oldest = next(iter(self._waiting))
            del self._waiting[oldest]
            _drop(oldest)
        self._waiting[ws] = None
        s = None
        try:
            _limit_message_size(ws, FIRST_MESSAGE_MAX)
            try:
                async with asyncio.timeout(FIRST_MESSAGE_S):
                    raw = await ws.recv()
            finally:
                self._waiting.pop(ws, None)
            if not isinstance(raw, str):
                raise ValueError
            first = json.loads(raw)
            if not isinstance(first["data"], dict):
                raise ValueError
            if first["type"] != "session.create":
                raise ValueError
            proof = self.owner_proof(first["data"])  # pops the owner fields before anything sees the data
            if proof is None and self.owner_only:
                # The app's brain: another local process or user gets no
                # session, so no planning on the user's keys and no notes.
                await ws.close(1008, "this brain serves only the app that started it")
                return
            # Built only now: nothing of a session exists for a connection
            # that has not passed the owner proof.
            s = Session(self.cfg, ws, task_ids=self.task_ids)
            s.owner = proof is not None
            s.owner_proof = proof
            await s.create(first["data"])
            _limit_message_size(ws, MESSAGE_MAX)
            self.sessions.add(s)
            async for msg in ws:
                try:
                    await s.receive(msg)
                except DryRunOnly as exc:
                    await s.emit("error", code="dry_run_only", message=str(exc))
                except MissingKey as exc:
                    await s.emit("error", code="missing_key", message=str(exc))
                except (
                    ValueError,
                    TypeError,
                    KeyError,
                    AttributeError,
                    RecursionError,
                    OverflowError,
                    SyntaxError,
                    struct.error,
                    OSError,
                ):
                    await s.emit(
                        "error",
                        code="bad_event",
                        message="Invalid event or busy session",
                    )
        except (ValueError, TypeError, KeyError, IndexError, RecursionError, TimeoutError):
            await ws.close(1008, "invalid session.create or missing consent")
        except ConnectionClosed:
            pass
        finally:
            self._waiting.pop(ws, None)
            if s is not None:
                self.sessions.discard(s)
                await s.close()

    async def control(self, reader, writer, *, token=None):
        # Tracked so a brain shutdown can cancel it (cancel_control).
        task = asyncio.current_task()
        self._control_tasks.add(task)
        try:
            try:
                async with asyncio.timeout(5):
                    line = await reader.readline()
                req = json.loads(line)
                if token is not None:  # Windows loopback port: anyone local can connect
                    presented = req.pop("token", None) if isinstance(req, dict) else None
                    if not isinstance(presented, str) or not hmac.compare_digest(presented, token):
                        raise ValueError("unauthorized")
                if not self.sessions:
                    result = {"offline": True}
                elif len(self.sessions) > 1:
                    raise ValueError("connect only one app for MCP control")
                else:
                    result = {"value": await next(iter(self.sessions)).call(**req)}
            except ValueError as exc:
                result = {"error": str(exc)}
            except Exception:
                result = {"error": "control request failed"}
            writer.write(json.dumps(result).encode() + b"\n")
            await writer.drain()
        finally:
            # Also on cancellation, which propagates: nothing is answered then.
            self._control_tasks.discard(task)
            writer.close()

    async def cancel_control(self) -> None:
        """Brain shutdown: cancel the control requests still running and wait
        for them to end. Without this, closing the control server waits for
        each one (Python 3.12 waits for open connections), so a request that
        waits on the app (observe before the first frame) held the shutdown
        for seconds before the app sessions closed (public #974)."""
        tasks = [t for t in self._control_tasks if t is not asyncio.current_task() and not t.done()]
        for t in tasks:
            t.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)


class _WindowsControl:
    """Loopback control server plus its endpoint file, removed on exit."""

    def __init__(self, server, path):
        self.server = server
        self.path = path

    async def __aenter__(self):
        return self

    async def __aexit__(self, *exc):
        self.path.unlink(missing_ok=True)
        self.server.close()
        await self.server.wait_closed()
        return False


async def _start_windows_control(hub, path):
    token = secrets.token_hex(32)
    server = await asyncio.start_server(lambda r, w: hub.control(r, w, token=token), "127.0.0.1", 0, limit=256 << 10)
    path = Path(path)
    tmp = None
    try:
        fd, name = tempfile.mkstemp(dir=str(path.parent), prefix=path.name + ".", suffix=".tmp")
        tmp = Path(name)
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(json.dumps({"port": server.sockets[0].getsockname()[1], "token": token}))
        os.replace(tmp, path)
    except BaseException:
        if tmp is not None:
            tmp.unlink(missing_ok=True)
        server.close()
        await server.wait_closed()
        raise
    return _WindowsControl(server, path)


class _ProbeFilter(logging.Filter):
    """Drop websockets' "opening handshake failed" traceback when the peer was
    only checking the port: the macOS app connects and closes to see whether a
    brain is listening, and plain HTTP clients send `Connection: close`.

    A connection refused for its Origin (a web page in a browser) becomes one
    short line, at most one every ORIGIN_EVERY_S seconds with a count of the
    ones in between: a page that retries in a loop must not fill brain.log
    with tracebacks and rotate away what matters. Any other handshake failure
    keeps its traceback."""

    ORIGIN_EVERY_S = 60.0

    def __init__(self) -> None:
        super().__init__()
        self._origin_last = float("-inf")
        self._origin_quiet = 0

    def filter(self, record: logging.LogRecord) -> bool:
        if record.getMessage() != "opening handshake failed" or not record.exc_info:
            return True
        exc = record.exc_info[1]
        if isinstance(exc, InvalidOrigin):
            now = time.monotonic()
            if now - self._origin_last < self.ORIGIN_EVERY_S:
                self._origin_quiet += 1
                return False
            quiet, self._origin_quiet, self._origin_last = self._origin_quiet, 0, now
            origin = str(getattr(exc, "value", "") or "")[:80]
            record.msg = "refused a connection from a web page (Origin %r)%s"
            record.args = (origin, f"; {quiet} more since the last line" if quiet else "")
            record.exc_info = None
            record.exc_text = None
            return True
        probe = isinstance(exc, InvalidUpgrade) or (
            isinstance(exc, InvalidMessage) and isinstance(exc.__cause__, EOFError)
        )
        return not probe


def ws_logger() -> logging.Logger:
    log = logging.getLogger("heffy.server.ws")
    if not any(isinstance(f, _ProbeFilter) for f in log.filters):
        log.addFilter(_ProbeFilter())
    return log


def _limit_message_size(ws, limit: int) -> None:
    """The largest message `ws` accepts from now on (websockets reads the
    limit for every frame it parses)."""
    protocol = getattr(ws, "protocol", None)
    if protocol is not None and hasattr(protocol, "max_size"):
        protocol.max_size = limit


async def serve(host, port, cfg):
    hub = Hub(cfg, owner_token=take_owner_token())
    path = socket_path(port)
    async with listen(hub.websocket, host, port, max_size=MESSAGE_MAX, origins=[None], logger=ws_logger()):
        if sys.platform == "win32":
            try:
                control = await _start_windows_control(hub, path)
            except PermissionError as exc:
                raise HomeWriteError(path.parent, exc) from exc
        else:
            control = await asyncio.start_unix_server(hub.control, path)
        async with control:
            try:
                await asyncio.Future()
            finally:
                # Before the control server closes: it would wait for them.
                await hub.cancel_control()
