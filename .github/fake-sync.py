"""A sync server that takes everything, slowly: for pictures of the sign in the header."""
import json, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SERVER = "0123456789abcdef0123456789abcdef"

class Fake(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def answer(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.startswith("/v1/hello"):
            return self.answer({"server": SERVER, "device": "PC", "read_only": False, "max_page": 8000000, "max_file": 200000000, "batch": 200})
        time.sleep(0.4)
        self.answer({"server": SERVER, "next": 0, "more": False, "items": []})

    def do_PUT(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        if "/file/" in self.path:
            return self.answer({})
        sent = json.loads(body)
        if self.path.endswith("/missing"):
            return self.answer([])
        time.sleep(4)
        self.answer([{"accepted": 1} for _ in sent])

ThreadingHTTPServer(("127.0.0.1", 8484), Fake).serve_forever()
