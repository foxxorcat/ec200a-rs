# -*- coding: utf-8 -*-
"""Probe which load_options.processor string gives ARM 32-bit mode + working decode."""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ida_mcp_client import Client, DEFAULT_CMD, find_obm  # noqa: E402

obm = find_obm()
print("OBM:", obm)

CHECK = (
    'import ida_ida, ida_ua; ins=ida_ua.insn_t(); '
    'r=ida_ua.decode_insn(ins, 0x07805684); '
    'print("MARK", ida_ida.inf_get_procname(), "is64", ida_ida.inf_is_64bit(), '
    '"decode", r, "size", getattr(ins,"size",None), "base", hex(ida_ida.inf_get_min_ea()))'
)

cands = sys.argv[1:] or ["arm", "arm:metaarm", "metaarm", "arm:ARMv7-A", "ARMv7-A",
                         "arm:ARMv7", "ARM:ARMv7-A", "arm:ARMv6T2", "arm:ARMv7-A:Thumb-2"]

for proc in cands:
    c = Client(DEFAULT_CMD)
    try:
        r = c.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                     "clientInfo": {"name": "probe", "version": "0.1"}}, timeout=120)
        if "error" in r:
            print(proc, "INIT ERR", r["error"]); continue
        c.notify("notifications/initialized")
        r = c.request("tools/call", {"name": "open_database", "arguments": {
            "path": obm,
            "load_options": {"processor": proc, "file_type": "binary",
                             "image_base": 0x07800000, "entry_point": 0x07805DA4}}}, timeout=180)
        res = r.get("result", {})
        ok = not res.get("isError")
        txt = "".join(i.get("text", "") for i in res.get("content", []))
        if not ok:
            print("%-22s OPEN FAIL: %s" % (proc, txt[:160].replace("\n", " ")))
            continue
        inst = json.loads(txt).get("instance_id") if txt.strip().startswith("{") else None
        args = {"code": CHECK}
        if inst:
            args["instance_id"] = inst
        r = c.request("tools/call", {"name": "execute_python", "arguments": args}, timeout=120)
        res = r.get("result", {})
        txt = "".join(i.get("text", "") for i in res.get("content", []))
        if res.get("isError"):
            print("%-22s EXEC FAIL: %s" % (proc, txt[:200].replace("\n", " ")))
        else:
            try:
                d = json.loads(txt)
                out = (d.get("stdout") or "").strip().replace("\n", " | ")
            except Exception:
                out = txt[:200].replace("\n", " ")
            print("%-22s %s" % (proc, out))
    finally:
        c.close()
