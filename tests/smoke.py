"""Exercise the real stdio transport with an isolated database. Run after cargo build."""
import json
import os
import subprocess
import tempfile
from pathlib import Path

with tempfile.TemporaryDirectory() as directory:
    db = str(Path(directory) / "test.sqlite")
    proc = subprocess.Popen(["target/debug/macromcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            env={**os.environ, "MACROMCP_DB": db}, text=True)

    def rpc(method, params, request_id=1):
        message = dict(jsonrpc="2.0", method=method, params=params)
        if request_id is not None:
            message["id"] = request_id
        proc.stdin.write(json.dumps(message) + "\n")
        proc.stdin.flush()
        if request_id is not None:
            return json.loads(proc.stdout.readline())["result"]

    def call(name, args):
        result = rpc("tools/call", {"name": name, "arguments": args})
        assert not result.get("isError"), result
        return json.loads(result["content"][0]["text"])

    try:
        rpc("initialize", dict(protocolVersion="2025-03-26", capabilities={}, clientInfo=dict(name="smoke", version="1")))
        rpc("notifications/initialized", {}, None)
        assert "log_food" in [t["name"] for t in rpc("tools/list", {})["tools"]]
        day = "2026-11-29"
        item = call("log_food", dict(date=day, food="Kwark", kcal=60, carbs_g=4, protein_g=10, fat_g=0))
        period = dict(start=day, end=day)
        assert call("list_entries", period)[0]["food"] == "Kwark"
        assert call("delete_entry", item)["deleted"] == 1
        assert call("list_entries", period) == []
    finally:
        proc.stdin.close()
        proc.wait(timeout=5)
