# tools/ida — IDA MCP helper scripts (read-only analysis)

These scripts are **read-only reverse-engineering helpers** for the archived
IDA databases.  They are not part of the build pipeline; `tools/build.ps1` never
calls them.

| Script | Purpose |
|---|---|
| `ida_mcp_client.py` | Minimal stdio client for the official Hex-Rays `ida-mcp` server (`uvx --from ida-mcp ida-mcp stdio`). |
| `ida_eval.py` | Run an IDAPython snippet against a preset target (`obm`, `oslo_p0..p5`, or a raw blob) via `ida-mcp`. |
| `ida_close_all.py` | List / close all open ida-mcp databases (persistent worker instances). |
| `ida_open_test.py` | Probe which idalib load arguments decode the OBM raw blob as ARM 32-bit. |
| `ida_probe_procs.py` | List procedures of an open database. |

## Read-only rules

* **Never** save, patch, rename or write to the `.i64` databases or the raw
  binaries through these scripts.  They are for disassembly, decompilation and
  cross-reference queries only.
* Analysis targets live in the read-only archive
  `ec200a_fw/` (e.g. `decomp/app.dec.i64`,
  `oslo/oslo_p2.bin.i64`, `oslo/oslo_p3.bin.i64`, `oslo/oslo_p4.bin.i64`,
  `oslo/oslo_p0..p5.bin`, `dldiag/obm_0x07800000.bin`).
* The presets in `ida_eval.py` / `ida_open_test.py` are relative to the
  **archive workspace root** (`ec200a_fw/`), not to this repository.
  Run them from there, or pass explicit `--raw-path` / `--base` values.
* Requires `uvx` + the `ida-mcp` package and an IDA installation with idalib.

Example (from the archive root):

```powershell
python tools/ida/ida_eval.py --target oslo_p2 --code "print(hex(idc.get_name_ea_simple('ql_rtos_task_create')))"
```
