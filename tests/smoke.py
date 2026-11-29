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
        recipe = dict(title="Kwark bowl", servings=1, ingredients=[dict(key="kwark",name="Kwark",amount="150 g")], instructions="Stir.")
        saved = call("save_recipe", {"recipe":recipe})
        recipe["servings"] = 2
        saved = call("save_recipe", {**saved, "recipe":recipe})
        assert call("get_recipe", {"id":saved["id"]})["revision"] == 2
        shared = call("share_recipe", {"id":saved["id"]})
        assert shared["recipe"]["servings"] == 2
        assert call("save_recipe", shared)["id"] != saved["id"]
        target = {"recipe_id":saved["id"],"ingredient_key":"kwark","text":"Try plain kwark."}
        idea = call("save_suggestion",target)
        call("save_suggestion",{**idea,**target,"text":"Compare plain kwark labels."})
        assert call("list_suggestions",{"id":saved["id"]})[0]["text"].startswith("Compare")
        assert "suggestions" not in call("share_recipe",{"id":saved["id"]})["recipe"]
        assert call("delete_suggestion",idea)["deleted"] == 1
        prompts = rpc("prompts/list", {})["prompts"]
        assert "search_products" in rpc("prompts/get", {"name":prompts[0]["name"]})["messages"][0]["content"]["text"]
        if os.getenv("TEST_LIVE_SEARCH"):
            results = call("search_products", {"query": "kwark"})
            products = results["products"]
            assert products and products[0]["sold_in_nl"], results
            assert call("search_products", {"query": "  KWARK "})["cache"] == "fresh"
            label = next(p for p in products if all(isinstance(v,(int,float)) for v in p["per_100g"].values()))
            call("log_product", {"barcode": label["barcode"], "grams": 150, "date": day})
            assert abs(call("list_entries", period)[0]["protein_g"] - 1.5 * label["per_100g"]["protein_g"]) < 0.001
    finally:
        proc.stdin.close()
        proc.wait(timeout=5)
