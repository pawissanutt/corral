#!/usr/bin/env python3
"""Serve the Corral web package on loopback."""

import argparse
import re
from functools import partial
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from os.path import exists, isfile


def accepts_html(header):
    for item in header.split(","):
        media_type, *params = item.split(";")
        if media_type.strip().lower() != "text/html":
            continue
        for param in params:
            name, _, value = param.partition("=")
            if name.strip().lower() == "q":
                try:
                    if not 0 < float(value) <= 1:
                        break
                except ValueError:
                    break
        else:
            return True
    return False


def encoding_weights(headers):
    weights = {}
    for header in headers:
        for item in header.split(","):
            coding, sep, weight = item.partition(";")
            match = re.fullmatch(
                r"\s*q\s*=\s*(0(?:\.[0-9]{0,3})?|1(?:\.0{0,3})?)\s*", weight, re.I
            )
            weights[coding.strip().lower()] = float(match[1]) if match else (0 if sep else 1)
    return weights


class AppHandler(SimpleHTTPRequestHandler):
    wasm_variant = None

    def send_head(self):
        self.wasm_variant = None
        # Use the URL, not the decoded file path: the app escapes dots in record IDs.
        path = self.path.partition("?")[0].rstrip("/")
        file_path = super().translate_path(self.path)
        if (
            accepts_html(self.headers.get("Accept", ""))
            and "." not in path.rsplit("/", 1)[-1]
            and not exists(file_path)
        ):
            self.path = "/index.html"
        elif file_path.endswith(".wasm") and isfile(file_path):
            weights = encoding_weights(self.headers.get_all("Accept-Encoding", []))
            wildcard = weights.get("*", 0)
            # Prefer br on a tie. Consider unlisted identity only as a fallback.
            candidates = [
                (weights.get("br", wildcard), "br", file_path + ".br"),
                (weights.get("gzip", wildcard), "gzip", file_path + ".gz"),
                (weights.get("identity", 0), None, file_path),
            ]
            for quality, encoding, candidate in sorted(candidates, key=lambda entry: -entry[0]):
                if quality > 0 and isfile(candidate):
                    if encoding:
                        self.wasm_variant = (encoding, candidate)
                    break
            else:
                if weights.get("identity", weights.get("*", 1)) == 0:
                    self.send_error(HTTPStatus.NOT_ACCEPTABLE)
                    return None
        return super().send_head()

    def translate_path(self, path):
        # Let the base handler stream the selected file and handle HEAD and revalidation.
        return self.wasm_variant[1] if self.wasm_variant else super().translate_path(path)

    def guess_type(self, path):
        if self.wasm_variant or path.endswith(".wasm"):
            return "application/wasm"
        return super().guess_type(path)

    def send_response(self, code, message=None):
        super().send_response(code, message)
        if code == HTTPStatus.OK and self.wasm_variant:
            self.send_header("Content-Encoding", self.wasm_variant[0])

    def end_headers(self):
        self.send_header("Vary", "Accept, Accept-Encoding")
        super().end_headers()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", required=True)
    parser.add_argument("port", type=int, nargs="?", default=8890)
    args = parser.parse_args()
    handler = partial(AppHandler, directory=args.directory)
    with ThreadingHTTPServer(("127.0.0.1", args.port), handler) as server:
        server.serve_forever()


if __name__ == "__main__":
    main()
