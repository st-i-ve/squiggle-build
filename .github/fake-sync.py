"""A sync server that takes everything, slowly: for pictures of the sign in the header."""
import json, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SERVER = "0123456789abcdef0123456789abcdef"

class Fake(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, value, status=200, note=""):
        with open(sys.argv[1], "a") as log:
            log.write(f"{time.strftime('%H:%M:%S')} {self.command} {self.path} {note}\n")
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.startswith("/v1/hello"):
            return self.answer({"server": SERVER, "device": "PC", "read_only": False, "max_page": 8000000, "max_file": 200000000, "batch": 200})
        if "/file/" in self.path:
            return self.answer({"error": "not there"}, 404)
        time.sleep(0.4)
        self.answer({"server": SERVER, "next": 0, "more": False, "items": []})

    def do_PUT(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        if "/file/" in self.path:
            return self.answer({})
        sent = json.loads(body)
        if self.path.endswith("/missing"):
            return self.answer([])
        if "/item/" in self.path:
            time.sleep(1)
            return self.answer({"accepted": sent["base"] + 1}, note=f"one:{sent['base']}")
        time.sleep(4)
        note = " ".join(one["kind"] + ":" + str(one["put"]["base"]) for one in sent[:6])
        self.answer([{"accepted": one["put"]["base"] + 1} for one in sent], note=f"{len(sent)} {note}")

ThreadingHTTPServer(("127.0.0.1", 8484), Fake).serve_forever()
