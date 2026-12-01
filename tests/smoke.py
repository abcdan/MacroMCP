"""Exercise the real stdio transport with an isolated database. Run after cargo build."""
import json
import os
import sqlite3
import subprocess
import tempfile
from pathlib import Path

with tempfile.TemporaryDirectory() as directory:
    db = str(Path(directory) / "test.sqlite")
    proc = subprocess.Popen(["target/debug/macromcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            env={**os.environ, "MACROMCP_DB": db, "MACROMCP_COUNTRY":"NL"}, text=True)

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
        for t, expected in [("08:45","breakfast"),("12:30","lunch"),("19:15","dinner"),("15:30",None)]:
            logged = call("log_food", dict(date=day,local_time=t,food="Test",kcal=0,carbs_g=0,protein_g=0,fat_g=0))
            assert logged["meal_follow_up"]["suggested_meal"] == expected
            call("delete_entry", {"id":logged["id"]})
        assert call("list_entries", period)[0]["food"] == "Kwark"
        assert call("delete_entry", item)["deleted"] == 1
        assert call("list_entries", period) == []
        # Select targets independently, then cross them using both logging paths.
        goals = {"kcal":100, "protein_g":15, "fat_g":0}
        assert call("set_daily_goals", {"effective_date":day,"goals":goals})["goals"] == goals
        assert call("set_daily_goals", {"effective_date":day,"goals":{"carbs_g":8}})["goals"]["kcal"] == 100
        food = dict(date=day, food="Kwark", kcal=60, carbs_g=4, protein_g=10, fat_g=0)
        first = call("log_food", food)
        assert first["daily_progress"]["goals"]["kcal"]["remaining"] == 40
        assert first["daily_progress"]["goals"]["fat_g"]["status"] == "reached"
        label = dict(barcode="test",name="Kwark",per_100g=dict(kcal=80,carbs_g=4,protein_g=12,fat_g=1))
        with sqlite3.connect(db) as c:
            c.execute("INSERT INTO products(code,data) VALUES(?,?)",("test",json.dumps(label)))
        second = call("log_product",dict(date=day,barcode="test",grams=50,meal="snack"))
        assert "meal_follow_up" not in second
        def summary():
            return {m["meal"]:m for m in call("get_meal_summary",period)["meals"]}
        assert summary()["unlabeled"]["protein_g"] == 10 and summary()["snack"]["kcal"] == 40
        call("set_entry_meal", {"id":first["id"],"meal":"lunch"})
        assert set(summary()) == {"lunch","snack"}
        call("set_entry_meal", {"id":second["id"],"meal":"lunch"})
        assert summary()["lunch"] == dict(meal="lunch",entries=2,kcal=100,protein_g=16,carbs_g=6,fat_g=.5)
        call("set_entry_meal", {"id":first["id"],"meal":"unlabeled"})
        assert call("list_entries", period)[0]["meal"] is None
        extra = call("log_food",{**food,"meal":"breakfast","date":"2026-11-28"})
        assert "breakfast" not in summary()
        call("delete_entry",{"id":extra["id"]})
        progress = second["daily_progress"]
        assert progress["goals"]["kcal"]["status"] == "reached"
        assert progress["goals"]["protein_g"] == dict(target=15,status="over",remaining=0,over_by=1)
        assert progress["goals"]["carbs_g"]["remaining"] == 2
        assert call("get_daily_progress",{"date":day}) == progress
        assert call("get_daily_progress",{"date":"2026-11-30"})["consumed"]["kcal"] == 0
        invalid = rpc("tools/call", {"name":"set_daily_goals","arguments":{"goals":{"kcal":80,"protein_g":-1}}})
        assert invalid["isError"] and call("get_daily_progress",{"date":day}) == progress
        assert call("delete_entry",{"id":second["id"]})["deleted"] == 1
        assert call("get_daily_progress",{"date":day}) == first["daily_progress"]
        call("delete_entry",{"id":first["id"]})
        assert call("set_daily_goals", {"effective_date":day,"goals":{"kcal":None,"fat_g":None,"carbs_g":None,"protein_g":None}})["goals"] == {}
        water=call("log_drink",dict(date=day,drink="Water",volume_ml=250))
        assert water["daily_total_ml"] == 250
        coffee=call("log_drink",dict(date=day,drink="Coffee",volume_ml=125.5))
        assert coffee["daily_total_ml"] == 375.5
        assert call("log_drink",dict(date="2026-11-28",drink="Tea",volume_ml=200))["daily_total_ml"] == 200
        fluids=call("list_drinks",period)
        assert fluids["daily_totals_ml"] == {day:375.5} and len(fluids["entries"]) == 2
        assert call("delete_drink",{"id":water["id"]})["deleted"] == 1
        assert rpc("tools/call",{"name":"log_drink","arguments":dict(date=day,drink="Coffee",volume_ml=-5)})["isError"]
        assert call("list_drinks",period)["total_ml"] == 125.5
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
        assert call("preview_recipe",{"id":saved["id"]})["missing"][0]["needs"] == ["grams","per_100g"]
        recipe["ingredients"][0].update(grams=200,barcode="test")
        saved=call("save_recipe",{**saved,"recipe":recipe})
        assert call("preview_recipe",{"id":saved["id"]})["per_serving"]["kcal"]==80
        serving=call("log_recipe",dict(id=saved["id"],servings=1.5,date=day,meal="breakfast"))
        assert serving["logged"] and call("list_entries",period)[0]["kcal"]==120
        call("delete_entry",{"id":serving["id"]})
        args=dict(date=day,grams=150,barcode="test",request_id="retry-portion")
        entry=call("log_product",args)
        assert call("log_product",args)==entry
        fixed=call("correct_entry",dict(id=entry["id"],amount=250))
        assert fixed["nutrition"]["kcal"]==200 and len(call("list_entries",period))==1
        assert rpc("tools/call",{"name":"log_product","arguments":{**args,"grams":30}})["isError"]
        call("delete_entry",{"id":entry["id"]})
        milk=call("log_drink",dict(date=day,drink="Milk",volume_ml=300,label={"per100ml":label["per_100g"]}))
        assert call("get_daily_progress",{"date":day})["consumed"]["kcal"]==240
        call("correct_entry",dict(id=milk["food_entry"]["id"],amount=150))
        assert call("list_drinks",period)["total_ml"]==275.5
        call("delete_drink",{"id":milk["id"]})
        assert call("list_entries",period)==[]
        assert rpc("tools/call",{"name":"log_drink","arguments":dict(date=day,drink="Milk",volume_ml=300,barcode="test")})["isError"]
        assert call("list_drinks",period)["total_ml"]==125.5
        call("set_daily_goals",{"effective_date":day,"goals":{"fluid_ml":1000}})
        assert call("get_daily_progress",{"date":day})["goals"]["fluid_ml"]["remaining"]==874.5
        usual=dict(name="Usual breakfast",meal="breakfast",items={"oats":dict(type="product",barcode="test",grams=100),"tea":dict(type="drink",name="Tea",volume_ml=200)})
        call("save_usual_meal",usual)
        batch=call("log_usual_meal",dict(date=day,name=usual["name"],multipliers={"oats":0.5},request_id="usual-1"))
        assert batch["daily_progress"]["consumed"]["kcal"]==40
        assert call("list_usual_meals",{})[0]["items"]["oats"]["grams"]==100
        assert call("list_drinks",period)["total_ml"]==325.5
        call("delete_entry",{"id":batch["items"]["oats"]["id"]})
        call("set_daily_goals",{"effective_date":day,"goals":{"kcal":120,"protein_g":18}})
        fit=call("suggest_recipe_portions",dict(date=day,meal="dinner"))
        best=fit["suggestions"][0]
        assert best["recipe_id"]==saved["id"] and best["servings"]==1.5
        assert best["kcal_left_after"]==0 and best["protein_g_left_after"]==0
        assert fit["incomplete_recipes"] and call("list_entries",period)==[]
        assert call("lookup_product", {"barcode":"test"})["attribution"]["source_url"]=="https://world.openfoodfacts.org/data"
        call("save_product_label",dict(barcode="test",name="Own kwark",label={"per100g":dict(kcal=90,protein_g=10,carbs_g=8,fat_g=2)}))
        assert "attribution" not in call("lookup_product",{"barcode":"test"})
        assert call("lookup_product",{"barcode":"test"})["per_100g"]["kcal"]==90
        assert call("remove_product_label",{"barcode":"test"})["removed"]
        assert call("lookup_product",{"barcode":"test"})["per_100g"]["kcal"]==80
        counted=call("log_product",dict(date=day,meal="snack",barcode="test",grams=43))
        assert call("recent_products",{"meal":"snack"})[0]["amount"]==43
        call("delete_entry",{"id":counted["id"]})
        assert call("recent_products",{})==[]
        call("set_daily_goals",{"effective_date":"2027-01-01","goals":{"kcal":None}})
        assert "kcal" not in call("get_daily_progress",{"date":"2027-01-01"})["goals"]
        assert call("get_daily_progress",{"date":day})["goals"]["kcal"]["target"]==120
        call("set_day_complete",dict(date=day,complete=True))
        week=call("get_weekly_review",{"date":day})
        assert week["current"]["metrics"]["fluid_ml"]["completed_average"]==325.5
        assert week["previous"]["metrics"]["fluid_ml"]["completed_average"] is None
        call("set_day_complete",dict(date=day,complete=False))
        assert call("get_weekly_review",{"date":day})["current"]["completed_days"]==0
        schedule=dict(recipe_id=saved["id"],date=day,meal="lunch",servings=2)
        cancelled=call("schedule_recipe",schedule)
        pid={"plan_id":cancelled["plan_id"]}
        call("reschedule_planned_meal",dict(**pid,date=day,meal="dinner",servings=3))
        call("cancel_planned_meal",pid)
        assert call("list_planned_meals",period)[0]["status"]=="cancelled"
        assert call("list_entries",period)==[]
        first_plan=call("schedule_recipe",dict(**schedule,request_id="plan-one"))
        other=call("schedule_recipe",{**schedule,"servings":0.5})
        shopping=call("get_shopping_list",period)
        assert shopping["weighed"][0]["barcode"]=="test" and shopping["weighed"][0]["grams"]==250
        call("cancel_planned_meal",{"plan_id":other["plan_id"]})
        assert call("get_shopping_list",period)["weighed"][0]["grams"]==200
        call("save_recipe",{**saved,"recipe":{**recipe,"servings":4}})
        log_args=dict(plan_id=first_plan["plan_id"],actual_servings=1.5,request_id="plan-log")
        logged=call("log_planned_meal",log_args)
        assert call("log_planned_meal",{**log_args,"request_id":"another"})["id"]==logged["id"]
        assert call("list_entries",period)[0]["kcal"]==120
        assert call("get_shopping_list",period)["weighed"]==[]
        call("delete_entry",{"id":logged["id"]})
        assert call("get_shopping_list",period)["weighed"][0]["grams"]==200
        again=call("log_planned_meal",log_args)
        assert again["id"]!=logged["id"]
        call("delete_entry",{"id":again["id"]})
        assert call("get_product_country",{})=={"country":"NL"}
        rows=[dict(barcode="region-nl",country_tags=["en:netherlands"]),dict(barcode="region-be",country_tags=["en:belgium"])]
        with sqlite3.connect(db) as c:
            for country in ("NL","BE"):
                c.execute("INSERT INTO regional_searches VALUES(?,?,?,unixepoch())",(country,"regional",json.dumps(rows)))
        for country in ("be","nl"):
            assert call("set_product_country",{"country":country})=={"country":country.upper()}
            assert call("get_product_country",{})["country"]==country.upper()
            hits=call("search_products",{"query":"regional"})
            assert hits["cache"]=="fresh" and hits["products"][0]["barcode"]=="region-"+country
            assert hits["attribution"]["license_url"]=="https://opendatacommons.org/licenses/odbl/1-0/"
            assert len(hits["products"])==2 and hits["products"][0]["sold_in_preferred_country"]
        assert rpc("tools/call",{"name":"set_product_country","arguments":{"country":"ZZ"}})["isError"]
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
