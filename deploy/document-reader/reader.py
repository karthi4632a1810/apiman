"""Network-isolated WATI text extractor. Receives raw bytes, never credentials or URLs."""
import json
import os
import re
import resource
import subprocess
import tempfile
import time
import zipfile
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from xml.etree import ElementTree

LIMIT = 16 * 1024 * 1024
MAX_TEXT = 180000


def limits():
    resource.setrlimit(resource.RLIMIT_FSIZE, (32 * 1024**2,) * 2)
    resource.setrlimit(resource.RLIMIT_CPU, (25, 25))


def run(directory, deadline, *args):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError
    with tempfile.TemporaryFile(dir=directory) as output:
        subprocess.run(args, cwd=directory, stdin=subprocess.DEVNULL,
                       stdout=output, stderr=subprocess.DEVNULL, check=True,
                       env={"PATH": "/usr/bin:/bin", "OMP_THREAD_LIMIT": "1"},
                       preexec_fn=limits, timeout=min(remaining, 25))
        output.seek(0)
        return output.read(1024 * 1024).decode("utf-8", "replace")


def office(data):
    with zipfile.ZipFile(data) as archive:
        names = sorted(n for n in archive.namelist()
                       if n == "word/document.xml" or re.fullmatch(r"ppt/slides/slide\d+\.xml", n))
        if not names or len(names) > 50:
            return []
        if sum(archive.getinfo(n).file_size for n in names) > 4000000:
            return []
        result = []
        for name in names:
            xml = archive.read(name)
            if b'<!DOCTYPE' in xml or b'<!ENTITY' in xml:
                raise ValueError
            tree = ElementTree.fromstring(xml)
            result.append("\n".join("".join(p.itertext()) for p in tree.iter()
                                    if p.tag.endswith("}p")))
        return result


def read(data):
    deadline = time.monotonic() + 90
    pages = []
    remaining = MAX_TEXT
    partial = False

    def append(text, label, method):
        nonlocal remaining, partial
        if len(text) > remaining:
            partial = True
        text = text[:remaining].strip()
        if text:
            pages.append({"label": label, "method": method, "text": text})
            remaining -= len(text)

    try:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            source.write_bytes(data)

            def command(*args):
                return run(tmp, deadline, *args)

            def ocr(name):
                return command("tesseract", name, "stdout", "-l", "eng+tam", "--psm", "6")

            if data.startswith(b"%PDF-"):
                text = command("pdftotext", "-layout", "-f", "1", "-l", "51", "source", "-")
                chunks = text.split("\f")
                if not chunks[-1].strip():
                    chunks.pop()
                partial = len(chunks) > 50
                for page, chunk in enumerate(chunks[:50], 1):
                    if not remaining:
                        partial = True
                        break
                    if len(chunk.strip()) >= 16:
                        append(chunk, f"Page {page}", "PDF text")
                    else:
                        command("pdftoppm", "-f", str(page), "-singlefile", "-scale-to", "2000",
                                "-png", "source", "scan")
                        append(ocr("scan.png"), f"Page {page}", "OCR")
            elif data.startswith((b"\x89PNG", b"\xff\xd8", b"II*\x00", b"MM\x00*", b"GIF")) or data[8:12] == b"WEBP":
                append(ocr("source"), "Image", "OCR")
            elif data[4:8] == b"ftyp" or data.startswith(b"\x1aE\xdf\xa3") or data[8:12] == b"AVI ":
                partial = True
                command("ffmpeg", "-nostdin", "-protocol_whitelist", "file", "-threads", "1",
                        "-format_whitelist", "mov,matroska,avi", "-i", "source",
                        "-vf", "fps=1/5:start_time=0:round=up,scale=1280:-2",
                        "-frames:v", "12", "frame%02d.jpg")
                for i, image in enumerate(sorted(root.glob("frame*.jpg"))):
                    append(ocr(image.name), f"Frame {i+1}", "Sampled video OCR")
            elif data.startswith(b"PK\x03\x04"):
                chunks = office(source)
                if not chunks:
                    return {"status": "unsupported", "pages": []}
                for i, chunk in enumerate(chunks):
                    append(chunk, f"Section {i+1}", "Office text")
            elif b"\0" not in data and not data.lstrip().lower().startswith((b"<html", b"<!doctype")):
                append(data.decode("utf-8"), "Text", "UTF-8")
            else:
                return {"status": "unsupported", "pages": []}
    except (ValueError, OSError, subprocess.SubprocessError, ElementTree.ParseError, zipfile.BadZipFile):
        partial = True
    status = ("partial" if partial else "indexed") if pages else "unreadable"
    return {"status": status, "pages": pages}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        self.connection.settimeout(15)
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= LIMIT:
                return self.send_error(413)
            result = json.dumps(read(self.rfile.read(length)), ensure_ascii=False).encode()
        except Exception:
            return self.send_error(422)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(result)))
        self.end_headers()
        self.wfile.write(result)


if __name__ == "__main__":
    HTTPServer(("0.0.0.0", 8090), Handler).serve_forever()
