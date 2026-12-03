"""HTTP authentication and MCP transport smoke test. Run after cargo build."""
from oauth_flow import verify_oauth
import http.client
import json
import os
import secrets
import sqlite3
import socket
import subprocess
import tempfile
import time
from urllib.parse import urlencode

secret = secrets.token_hex(32)
with tempfile.TemporaryDirectory() as tmp:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    # Exercise the HTTP port against an existing diary as well as a fresh OAuth grant.
    with sqlite3.connect(tmp + "/db") as db:
        db.execute("CREATE TABLE entries(id INTEGER PRIMARY KEY AUTOINCREMENT,date TEXT NOT NULL,food TEXT NOT NULL,kcal REAL NOT NULL,protein REAL NOT NULL,carbs REAL NOT NULL,fat REAL NOT NULL)")
        db.execute("INSERT INTO entries VALUES(1,'2026-11-22','<Kwark>',78,13.5,6,0)")
    proc = subprocess.Popen(["target/debug/macromcp", "serve"], env={
        **os.environ, "MACROMCP_BIND": f"127.0.0.1:{port}", "MACROMCP_DB": tmp + "/db",
        "MACROMCP_SECRET": secret, "MACROMCP_DOMAIN": ""})
    def request(method, path, body=None, headers=None):
        c = http.client.HTTPConnection("127.0.0.1",port,timeout=3)
        try:
            c.request(method,path,body,headers or {})
            r=c.getresponse()
            return r.status,dict(r.getheaders()),r.read()
        finally:
            c.close()
    try:
        for attempt in range(50):
            try:
                if request("GET","/health")[0] == 200: break
            except OSError: time.sleep(.1)
        assert request("GET","/")[0] == 303
        form={"Content-Type":"application/x-www-form-urlencoded"}
        assert request("POST","/login","secret=wrong",form)[0] == 401
        status,headers,_=request("POST","/login",urlencode({"secret":secret}),form)
        cookie=headers["set-cookie"].split(";")[0]
        assert status==303 and secret not in cookie
        status,_,dashboard=request("GET","/",headers={"Cookie":cookie})
        assert status==200 and b"https://world.openfoodfacts.org/data" in dashboard
        assert b"https://opendatacommons.org/licenses/odbl/1-0/" in dashboard
        status,_,week=request("GET","/?view=week&date=2026-11-22",headers={"Cookie":cookie})
        assert status==200 and b"&lt;Kwark&gt;" in week and b"13.5" in week
        assert week.count(b'class="bar"')==14 and b"Daily fluids" in week
        assert b"<script" not in week
        assert request("POST","/mcp",headers={"Cookie":cookie})[0]==401
        status,headers,body=request("GET","/api/entries?start=2026-11-22&end=2026-11-22",headers={"Cookie":cookie})
        assert status==200 and headers["cache-control"]=="no-store"
        assert json.loads(body)[0]["protein_g"]==13.5
        path="/api/entries?start=2026-11-23&end=2026-11-29"
        assert request("GET",path)[0]==303
        assert json.loads(request("GET",path,headers={"Cookie":cookie})[2])==[]
        assert request("GET","/api/progress?date=2026-11-29")[0]==303
        assert json.loads(request("GET","/api/progress?date=2026-11-29",headers={"Cookie":cookie})[2])["consumed"]["fluid_ml"]==0
        for url in [path.replace("/entries","/plans"),"/api/week?date=2026-11-29"]:
            assert request("GET",url)[0]==303
            assert request("GET",url,headers={"Cookie":cookie})[0]==200
        fluid_path=path.replace("/entries","/drinks")
        assert request("GET",fluid_path)[0]==303
        assert json.loads(request("GET",fluid_path,headers={"Cookie":cookie})[2])["total_ml"]==0
        mcp={"Accept":"application/json, text/event-stream","Content-Type":"application/json"}
        msg=json.dumps(dict(jsonrpc="2.0",id=1,method="initialize",params=dict(protocolVersion="2025-11-25",capabilities={},clientInfo=dict(name="test",version="1"))))
        assert request("POST","/mcp",msg,{**mcp,"Authorization":"Bearer wrong"})[0]==401
        status,_,body=request("POST","/mcp",msg,{**mcp,"Authorization":"Bearer "+secret})
        assert status==200 and "serverInfo" in json.loads(body)["result"], (status,body)
        status,meta_headers,_=request("GET","/.well-known/oauth-authorization-server")
        assert status==200 and meta_headers["cache-control"]=="no-store"
        assert meta_headers["referrer-policy"]=="no-referrer"
        assert "frame-ancestors 'none'" in meta_headers["content-security-policy"]
        assert request("POST","/oauth/register",b" " * 32769,{"Content-Type":"application/json"})[0]==413
        verify_oauth(request,cookie,f"http://127.0.0.1:{port}",secret,mcp,msg)
        assert request("POST","/logout",headers={"Cookie":cookie})[0]==303
        assert request("GET","/",headers={"Cookie":cookie})[0]==303
    finally:
        proc.terminate()
        proc.wait(timeout=3)
