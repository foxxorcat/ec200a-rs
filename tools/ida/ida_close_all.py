# -*- coding: utf-8 -*-
"""List & close all ida-mcp databases (persistent worker instances), then optionally open fresh with a processor."""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ida_mcp_client import Client, DEFAULT_CMD, find_obm  # noqa: E402


def call(c, name, args, timeout=180):
    r = c.request("tools/call", {"name": name, "arguments": args}, timeout=timeout)
    res = r.get("result", {})
    txt = "".join(i.get("text", "") for i in res.get("content", []))
    return res.get("isError"), txt


proc = sys.argv[1] if len(sys.argv) > 1 else None
obm = find_obm() if proc else None
c = Client(DEFAULT_CMD)
try:
    r = c.request("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                 "clientInfo": {"name": "probe", "version": "0.1"}}, timeout=120)
    c.notify("notifications/initialized")
    err, txt = call(c, "list_databases", {})
    print("BEFORE:", txt[:600].replace("\n", " "))
    try:
        insts = json.loads(txt).get("instances", [])
    except Exception:
        insts = []
    for it in insts:
        err, t = call(c, "close_database", {"instance_id": it["instance_id"]})
        print("closed", it["instance_id"], "err=", err, t[:200].replace("\n", " "))
    err, txt = call(c, "list_databases", {})
    print("AFTER CLOSE:", txt[:300].replace("\n", " "))
    if proc:
        err, txt = call(c, "open_database", {
            "path": obm, "load_options": {"processor": proc, "file_type": "binary",
                                          "image_base": 0x07800000, "entry_point": 0x07805DA4}})
        print("OPEN(", proc, ") err=", err)
        print(txt[:500].replace("\n", " "))
        inst = None
        try:
            inst = json.loads(txt).get("instance_id")
        except Exception:
            pass
        code = ('import ida_ida, ida_ua; ins=ida_ua.insn_t(); r=ida_ua.decode_insn(ins, 0x07805684); '
                'print("MARK", ida_ida.inf_get_procname(), "is64", ida_ida.inf_is_64bit(), '
                '"decode", r, "size", getattr(ins,"size",None))')
        args = {"code": code}
        if inst:
            args["instance_id"] = inst
        err, txt = call(c, "execute_python", args)
        print("CHECK err=", err, "->", txt[:400].replace("\n", " "))
finally:
    c.close()
