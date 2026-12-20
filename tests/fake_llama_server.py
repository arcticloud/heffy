"""A stand-in for llama-server in tests: stdlib only, 127.0.0.1 only.

    python fake_llama_server.py [--plan TEXT] [--point TEXT] [--log FILE] [--slow-start S] --port N

Needs `authorization: Bearer $LLAMA_API_KEY` on every route but /health,
like llama-server with LLAMA_API_KEY set. A streamed chat request gets
--plan as SSE chunks (plans split by "||": one per streamed request, the
last one repeats), a plain one gets --point as the message. --log gets
one JSON line per request (stream, the text parts and the image URLs it was
sent). --slow-start waits that long before it listens (a big model loading)."""

import argparse
import json
import os
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ap = argparse.ArgumentParser()
ap.add_argument("--plan", default='click "Save button"\ndone "saved"\n')
ap.add_argument("--point", default="[687, 703]")
ap.add_argument("--log", default="")
ap.add_argument("--slow-start", type=float, default=0.0)
ap.add_argument("--port", type=int, required=True)
a = ap.parse_args()
KEY = os.environ.get("LLAMA_API_KEY", "")
PLANS = a.plan.split("||")
streamed = [0]


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _send(self, code, body, kind="application/json"):
        data = body.encode()
        self.send_response(code)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/health":
            return self._send(200, '{"status":"ok"}')
        self._send(404, "{}")

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if not KEY or self.headers.get("authorization") != f"Bearer {KEY}":
            return self._send(401, '{"error":{"message":"Invalid API Key"}}')
        texts, images = [], []
        for m in body.get("messages", []):
            parts = m["content"] if isinstance(m["content"], list) else [{"type": "text", "text": m["content"]}]
            for p in parts:
                if p.get("type") == "text":
                    texts.append(p["text"])
                else:
                    images.append(p["image_url"]["url"])
        if a.log:
            with open(a.log, "a", encoding="utf-8") as f:
                f.write(
                    json.dumps(
                        {"stream": bool(body.get("stream")), "texts": texts, "images": len(images), "urls": images}
                    )
                    + "\n"
                )
        if not body.get("stream"):
            return self._send(200, json.dumps({"choices": [{"message": {"content": a.point}}]}))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("transfer-encoding", "chunked")
        self.end_headers()

        def chunk(s):
            data = s.encode()
            self.wfile.write(f"{len(data):x}\r\n".encode() + data + b"\r\n")
            self.wfile.flush()

        plan = PLANS[min(streamed[0], len(PLANS) - 1)].replace("\\n", "\n")
        streamed[0] += 1
        for i in range(0, len(plan), 7):
            ev = {"choices": [{"delta": {"content": plan[i : i + 7]}}]}
            chunk(f"data: {json.dumps(ev)}\n\n")
        chunk("data: [DONE]\n\n")
        self.wfile.write(b"0\r\n\r\n")


time.sleep(a.slow_start)
ThreadingHTTPServer(("127.0.0.1", a.port), H).serve_forever()
