# -*- coding: utf-8 -*-
"""Minimal MCP stdio client for the official Hex-Rays `ida-mcp` server.

Usage:
  python ida_mcp_client.py --call open_database '{"path":"...","load_options":{"processor":"arm","file_type":"binary","image_base":...,"entry_point":...}}'
  python ida_mcp_client.py --call execute_python '{"code":"import idaapi; print(hex(idaapi.get_imagebase()))"}'
  python ida_mcp_client.py --list-tools
  (multiple --call allowed, executed in order in one session)

Server process:  uvx --from ida-mcp ida-mcp stdio
"""
import argparse
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

UVX = os.environ.get("UVX") or "uvx"
DEFAULT_CMD = [UVX, "--from", "ida-mcp", "ida-mcp", "stdio"]


def find_obm():
    """Locate the archived OBM relative to this checkout or EC200A_FW_DIR."""
    archive = os.environ.get("EC200A_FW_DIR") or Path(__file__).resolve().parents[3] / "ec200a_fw"
    inner = Path(archive).resolve() / "inner"
    for root, _, files in os.walk(inner):
        for name in files:
            path = Path(root) / name
            if path.stat().st_size == 75416:
                return str(path)
    raise FileNotFoundError("OBM not found under inner/. Set EC200A_FW_DIR to the archive root.")


class Client:
    def __init__(self, cmd):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True, encoding="utf-8",
                                  errors="replace", bufsize=1)
        self.nid = 0
        self.err = []
        if os.environ.get("IDA_MCP_TRACE_STDERR"):
            threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self):
        for line in self.p.stderr:
            sys.stderr.write("[srv] " + line)

    def send(self, obj):
        self.p.stdin.write(json.dumps(obj, ensure_ascii=False) + "\n")
        self.p.stdin.flush()

    def request(self, method, params=None, timeout=600):
        self.nid += 1
        mid = self.nid
        msg = {"jsonrpc": "2.0", "id": mid, "method": method}
        if params is not None:
            msg["params"] = params
        self.send(msg)
        t0 = time.time()
        while True:
            if time.time() - t0 > timeout:
                raise TimeoutError(f"timeout waiting for {method}")
            line = self.p.stdout.readline()
            if not line:
                err = ""
                try:
                    err = self.p.stderr.read()[-3000:]
                except Exception:
                    pass
                raise RuntimeError(f"server closed while waiting {method}; stderr tail:\n{err}")
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except Exception:
                sys.stderr.write("[non-json] " + line[:300] + "\n")
                continue
            if obj.get("id") == mid:
                return obj

    def notify(self, method, params=None):
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        self.send(msg)

    def close(self):
        try:
            self.p.stdin.close()
        except Exception:
            pass
        try:
            self.p.terminate()
        except Exception:
            pass
        try:
            self.p.wait(timeout=5)
        except Exception:
            try:
                self.p.kill()
            except Exception:
                pass


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--call", nargs=2, action="append", metavar=("TOOL", "ARGS_JSON"),
                    help="tools/call: TOOL and JSON arguments (repeatable)")
    ap.add_argument("--list-tools", action="store_true")
    ap.add_argument("--timeout", type=int, default=600)
    ap.add_argument("--keep", action="store_true", help="keep database open (don't close_database at end)")
    a = ap.parse_args()

    c = Client(DEFAULT_CMD)
    try:
        r = c.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                     "clientInfo": {"name": "ec200a-ida", "version": "0.1"}},
                      timeout=120)
        if "error" in r:
            print("INIT ERROR:", json.dumps(r["error"], ensure_ascii=False)); return 1
        print("INIT OK:", r.get("result", {}).get("serverInfo"), r.get("result", {}).get("protocolVersion"))
        c.notify("notifications/initialized")
        if a.list_tools:
            r = c.request("tools/list", {}, timeout=120)
            for t in r.get("result", {}).get("tools", []):
                print("-", t["name"], ":", t.get("description", "").splitlines()[0][:120])
        for tool, args in (a.call or []):
            try:
                arguments = json.loads(args)
            except Exception as e:
                print("bad JSON for", tool, e); return 2
            print("=" * 30, "CALL", tool, json.dumps(arguments, ensure_ascii=False)[:240])
            t0 = time.time()
            r = c.request("tools/call", {"name": tool, "arguments": arguments}, timeout=a.timeout)
            dt = time.time() - t0
            if "error" in r:
                print("RPC ERROR:", json.dumps(r["error"], ensure_ascii=False)[:2000])
            else:
                res = r.get("result", {})
                print("isError:", res.get("isError"))
                for item in res.get("content", []):
                    if item.get("type") == "text":
                        print(item.get("text", "")[:12000])
                    else:
                        print("<content type=%s>" % item.get("type"))
            print("  (%.1fs)" % dt)
        if not a.keep:
            try:
                ls = c.request("tools/call", {"name": "list_databases", "arguments": {}}, timeout=60)
                print("list_databases:", json.dumps(ls.get("result", {}), ensure_ascii=False)[:1500])
            except Exception as e:
                print("list_databases failed:", e)
    finally:
        c.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
