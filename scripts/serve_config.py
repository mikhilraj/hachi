"""Serve the config root over HTTP so structures/explorer.html can fetch real file contents.

file:// pages cannot fetch, so the explorer needs an HTTP origin. Run:

    python3 .code-generation-config/stack/scripts/serve_config.py

then open http://127.0.0.1:8765/_blueprints/structures/explorer.html
"""

import functools
import http.server
import pathlib
import urllib.parse

PORT = 8765
ROOT = pathlib.Path(__file__).resolve().parent.parent


class Handler(http.server.SimpleHTTPRequestHandler):
    def _is_allowed_path(self) -> bool:
        raw_path = urllib.parse.urlsplit(self.path).path
        parts = [p for p in urllib.parse.unquote(raw_path).split("/") if p]
        if any(part.startswith(".") for part in parts):
            return False
        translated = pathlib.Path(self.translate_path(self.path))
        if translated.is_dir():
            # SimpleHTTPRequestHandler serves index.html/index.htm from a directory
            # request, so the file it will actually open is the one to contain: a
            # symlinked index can leave ROOT even when the directory does not.
            for index in ("index.html", "index.htm"):
                candidate = translated / index
                if candidate.is_file():
                    translated = candidate
                    break
        try:
            resolved = translated.resolve(strict=False)
            rel = resolved.relative_to(ROOT)
        except (OSError, ValueError):
            return False
        if any(part.startswith(".") for part in rel.parts):
            return False
        return True

    def send_head(self):
        if not self._is_allowed_path():
            self.send_error(404, "File not found")
            return None
        return super().send_head()

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, fmt, *args):
        pass  # quiet: the page is a read-only viewer


def main() -> None:
    handler = functools.partial(Handler, directory=str(ROOT))
    with http.server.ThreadingHTTPServer(("127.0.0.1", PORT), handler) as httpd:
        print(f"serving {ROOT} on http://127.0.0.1:{PORT}/_blueprints/structures/explorer.html")
        httpd.serve_forever()


if __name__ == "__main__":
    main()
