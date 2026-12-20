#!/usr/bin/env python3
"""Example unofficial connector plugin: yt-dlp info/download.

Args (JSON on stdin): {"op": "info"|"download", "url": "...",
                       "outdir": "...", "template": "%(title)s.%(ext)s"}
Returns JSON. Missing yt-dlp binary is reported, not fatal.
Only download media you have the right to use.
"""
import json
import os
import shutil
import subprocess
import sys


def main():
    try:
        args = json.load(sys.stdin)
    except Exception:
        args = {}
    url = str(args.get("url", "")).strip()
    if not url.startswith(("http://", "https://")) or url.startswith("-"):
        print(json.dumps({"ok": False, "error": "url must be an http(s) URL"}))
        return
    binary = shutil.which("yt-dlp")
    if not binary:
        print(json.dumps({"ok": False, "error": "yt-dlp not installed on this host"}))
        return
    op = args.get("op", "info")
    if op == "download":
        outdir = str(args.get("outdir", "."))
        template = str(args.get("template", "%(title)s.%(ext)s"))
        if ".." in template or template.startswith("/"):
            print(json.dumps({"ok": False, "error": "template must be a relative filename"}))
            return
        os.makedirs(outdir, exist_ok=True)
        out_path = os.path.join(outdir, template)
        r = subprocess.run([binary, "-o", out_path, "--no-warnings", url],
                           capture_output=True, text=True, timeout=590)
        print(json.dumps({
            "ok": r.returncode == 0,
            "op": "download",
            "exit_code": r.returncode,
            "output_tail": (r.stdout + r.stderr)[-2000:],
        }))
        return
    r = subprocess.run([binary, "--dump-single-json", "--no-warnings", url],
                       capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        print(json.dumps({"ok": False, "error": (r.stderr or r.stdout)[-1000:]}))
        return
    try:
        info = json.loads(r.stdout)
    except Exception:
        print(json.dumps({"ok": False, "error": "could not parse yt-dlp output"}))
        return
    print(json.dumps({
        "ok": True,
        "op": "info",
        "id": info.get("id"),
        "title": info.get("title"),
        "uploader": info.get("uploader"),
        "duration": info.get("duration"),
        "webpage_url": info.get("webpage_url"),
        "extractor": info.get("extractor_key"),
    }))


if __name__ == "__main__":
    main()
