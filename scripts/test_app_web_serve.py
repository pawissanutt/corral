#!/usr/bin/env python3
"""HTTP regressions for serving the packaged app."""

from functools import partial
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread
import unittest

from app_web_serve import AppHandler


class AppServeTest(unittest.TestCase):
    def setUp(self):
        self.directory = Path(self.enterContext(TemporaryDirectory()))
        handler = partial(AppHandler, directory=str(self.directory))
        self.server = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), handler))
        thread = Thread(target=self.server.serve_forever)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.server.shutdown)

    def request(self, method, path, headers):
        conn = HTTPConnection(*self.server.server_address, timeout=5)
        try:
            conn.putrequest(method, path, skip_accept_encoding=True)
            for name, value in headers.items():
                conn.putheader(name, value)
            conn.endheaders()
            response = conn.getresponse()
            return response.status, response.headers, response.read()
        finally:
            conn.close()

    def test_html_navigation_falls_back_without_masking_missing_assets(self):
        (self.directory / "index.html").write_bytes(b"app shell")
        (self.directory / "app.js").write_bytes(b"script")
        for path, accept, expected_status, expected_body in [
            ("/sessions", "text/html", 200, b"app shell"),
            ("/session/B-1/child/bot%2Ev2?from=link", "text/html, */*", 200, b"app shell"),
            ("/app.js", "text/html", 200, b"script"),
            ("/missing.js", "text/html", 404, None),
            ("/sessions", "*/*", 404, None),
            ("/sessions", "text/html;q=0, */*", 404, None),
        ]:
            with self.subTest(path=path, accept=accept):
                status, headers, body = self.request(
                    "GET", path, {"Accept": accept, "Accept-Encoding": "br, gzip"}
                )
                self.assertEqual(status, expected_status)
                self.assertIsNone(headers.get("Content-Encoding"))
                if expected_body is not None:
                    self.assertEqual(body, expected_body)

    def test_wasm_negotiates_available_precompressed_representations(self):
        variants = {None: b"wasm", "br": b"brotli variant", "gzip": b"gzip variant"}
        for name, encoding in [("app.wasm", None), ("app.wasm.br", "br"), ("app.wasm.gz", "gzip"),
                               ("gzip-only.wasm", None), ("gzip-only.wasm.gz", "gzip")]:
            (self.directory / name).write_bytes(variants[encoding])
        for method, path, accept, expected_status, encoding in [
            ("GET", "/app.wasm?v=1", "gzip, BR", 200, "br"),
            ("GET", "/app.wasm", "br;q=0.4, gzip;q=0.9", 200, "gzip"),
            ("GET", "/app.wasm", "br;q=0, *;q=0.5", 200, "gzip"),
            ("GET", "/app.wasm", "br;q=oops, *;q=0.5", 200, "gzip"),
            ("GET", "/app.wasm", None, 200, None),
            ("GET", "/app.wasm", "", 200, None),
            ("GET", "/app.wasm", "zstd, br;q=0, gzip;q=0", 200, None),
            ("GET", "/app.wasm", "gzip;q=0.5, identity;q=1", 200, None),
            ("GET", "/app.wasm", "*;q=0", 406, None),
            ("GET", "/missing.wasm", "br", 404, None),
            ("GET", "/gzip-only.wasm", "br, gzip", 200, "gzip"),
            ("GET", "/gzip-only.wasm", "br", 200, None),
            ("HEAD", "/app.wasm", "br", 200, "br"),
        ]:
            with self.subTest(method=method, path=path, accept=accept):
                status, headers, body = self.request(
                    method, path, {} if accept is None else {"Accept-Encoding": accept}
                )
                self.assertEqual(status, expected_status)
                self.assertEqual(headers.get("Content-Encoding"), encoding)
                self.assertEqual(
                    {item.strip().lower() for value in headers.get_all("Vary", [])
                     for item in value.split(",")},
                    {"accept", "accept-encoding"},
                )
                if status == 200:
                    self.assertEqual(headers.get("Content-Type"), "application/wasm")
                    self.assertEqual(int(headers["Content-Length"]), len(variants[encoding]))
                    self.assertEqual(body, variants[encoding] if method == "GET" else b"")


if __name__ == "__main__":
    unittest.main()
