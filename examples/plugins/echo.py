#!/usr/bin/env python3
"""Example Arena Bridge plugin: echo the args it received.

Contract (see docs/PLUGINS.md): args JSON arrives on stdin (and in
ARENA_BRIDGE_PLUGIN_ARGS); print a JSON value to stdout and exit 0.
"""
import json
import sys

def main():
    try:
        args = json.load(sys.stdin)
    except Exception:
        args = {}
    if not isinstance(args, dict):
        args = {"value": args}
    out = {
        "echo": args,
        "keys": sorted(args.keys()),
        "hello": args.get("hello", ""),
    }
    print(json.dumps(out))

if __name__ == "__main__":
    main()
