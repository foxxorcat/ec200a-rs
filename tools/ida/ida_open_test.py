# -*- coding: utf-8 -*-
"""Direct idalib test: which CLI args give ARM 32-bit decoding of the OBM raw blob.

Each variant uses a fresh copy (so no existing .i64 is picked up).
Usage:  python ida_open_test.py "ARGS1" "ARGS2" ...
"""
import shutil
import sys
import tempfile
from pathlib import Path

import idapro
from ida_mcp_client import find_obm

obm = find_obm()
scratch = Path(__file__).resolve().parents[1] / "scratch"
scratch.mkdir(exist_ok=True)

variants = sys.argv[1:] or ["-parm -Tbinary -b780000 -i7805DA4"]
for i, a in enumerate(variants):
    with tempfile.TemporaryDirectory(prefix="ida-obm-", dir=scratch) as td:
        fp = str(Path(td) / ("obm_try%d.bin" % i))
        shutil.copyfile(obm, fp)
        r = idapro.open_database(fp, False, a)
        print("=== args: %r  rc: %s" % (a, r))
        if r != 0:
            continue
        try:
            import ida_ida, ida_ua
            print("   procname:", ida_ida.inf_get_procname(), "| is64:", ida_ida.inf_is_64bit())
            ins = ida_ua.insn_t()
            d = ida_ua.decode_insn(ins, 0x07805684)
            print("   decode@0x7805684:", d, "size:", getattr(ins, "size", None))
        except Exception as e:
            print("   check err:", repr(e))
        try:
            idapro.close_database(True)
        except Exception as e:
            print("   close err", e)
