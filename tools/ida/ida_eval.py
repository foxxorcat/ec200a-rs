# -*- coding: utf-8 -*-
"""Run an IDAPython snippet through the official Hex-Rays ida-mcp server (idalib headless).

Usage:
  python ida_eval.py --target obm --code-file code.py
  python ida_eval.py --target obm --code "print(1)"
  python ida_eval.py --target oslo_p2 --code-file code.py
  python ida_eval.py --target <preset> --raw-path <file> --base 0x... --processor arm:ARMv7-A --entry 0x... --code-file ...

Presets (path relative to workspace):
  obm      dldiag/obm_0x07800000.bin   base 0x07800000  entry 0x07805DA4  arm:ARMv7-A
  oslo_p0..p5  oslo/oslo_pN.bin      bases p0=0x06002000 p1=0x062AA000 p2=0x06570000 p3=0x06720000 p4=0x069F0000 p5=0x06B02F58
Note: if a `<file>.i64` exists next to the raw file, it is reused (open options ignored).
      To force ARM32 you must open with processor="arm:ARMv7-A" on a fresh path (no .i64).
"""
import argparse
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
W = os.path.dirname(os.path.dirname(HERE))  # workspace root
FW = os.path.join(W, "ec200a_fw")

PRESETS = {
    "obm": dict(path=os.path.join(FW, "dldiag", "obm_0x07800000.bin"), base=0x07800000, entry=0x07805DA4),
    "app": dict(path=os.path.join(FW, "decomp", "app.dec"), base=0x07330000, entry=0x07394020),
}
oslo_bases = {"oslo_p0": 0x06002000, "oslo_p1": 0x062AA000, "oslo_p2": 0x06570000,
              "oslo_p3": 0x06720000, "oslo_p4": 0x069F0000, "oslo_p5": 0x06B02F58}
for k, b in oslo_bases.items():
    PRESETS[k] = dict(path=os.path.join(FW, "oslo", k + ".bin"), base=b, entry=None)

sys.path.insert(0, HERE)
from ida_mcp_client import Client, DEFAULT_CMD  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", default="obm")
    ap.add_argument("--raw-path")
    ap.add_argument("--base", type=lambda s: int(s, 0))
    ap.add_argument("--entry", type=lambda s: int(s, 0))
    ap.add_argument("--processor", default="arm:ARMv7-A")
    ap.add_argument("--code")
    ap.add_argument("--code-file")
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--keep-open", action="store_true")
    a = ap.parse_args()

    if a.target in PRESETS:
        p = PRESETS[a.target]
        path, base, entry = p["path"], p["base"], p["entry"]
    else:
        path, base, entry = a.raw_path, a.base, a.entry
        assert path, "unknown target; give --raw-path/--base"
    if a.raw_path:
        path = a.raw_path
    if a.base is not None:
        base = a.base
    if a.entry is not None:
        entry = a.entry
    code = a.code if a.code is not None else open(a.code_file, encoding="utf-8").read()

    lo = {"processor": a.processor, "file_type": "binary", "image_base": base}
    if entry:
        lo["entry_point"] = entry

    c = Client(DEFAULT_CMD)
    try:
        r = c.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                     "clientInfo": {"name": "lead-ida-eval", "version": "0.1"}}, timeout=120)
        if "error" in r:
            print("INIT ERR", r["error"]); return 1
        c.notify("notifications/initialized")
        r = c.request("tools/call", {"name": "open_database", "arguments": {"path": path, "load_options": lo}},
                      timeout=300)
        res = r.get("result", {})
        txt = "".join(i.get("text", "") for i in res.get("content", []))
        if res.get("isError"):
            print("OPEN FAIL:", txt[:800]); return 2
        inst = None
        try:
            inst = json.loads(txt).get("instance_id")
        except Exception:
            pass
        args = {"code": code, "timeout": a.timeout}
        if inst:
            args["instance_id"] = inst
        r = c.request("tools/call", {"name": "execute_python", "arguments": args}, timeout=a.timeout + 60)
        res = r.get("result", {})
        txt = "".join(i.get("text", "") for i in res.get("content", []))
        if res.get("isError"):
            print("EXEC FAIL:")
            print(txt[:4000])
            return 3
        try:
            d = json.loads(txt)
            out, err = d.get("stdout") or "", d.get("stderr") or ""
            if out:
                print(out, end="" if out.endswith("\n") else "\n")
            if err:
                print("--- stderr ---"); print(err[:3000])
            if d.get("result") is not None:
                print("--- result ---"); print(json.dumps(d["result"], ensure_ascii=False)[:4000])
        except Exception:
            print(txt[:6000])
    finally:
        c.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
