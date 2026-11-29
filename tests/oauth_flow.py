"""OAuth integration checks used by the hosted smoke test."""
import base64
import hashlib
import html
import json
import re
import secrets
from urllib.parse import parse_qs, urlencode, urlsplit


def verify_oauth(request, cookie, root, secret, mcp_headers, initialize):
    form = {"Content-Type": "application/x-www-form-urlencoded"}
    signed_in = {**form, "Cookie": cookie}
    def post(path, fields, headers=form):
        status, _, raw = request("POST", path, urlencode(fields), headers)
        return status, json.loads(raw)
    challenge = request("POST", "/mcp")[1]["www-authenticate"]
    assert root + "/.well-known/oauth-protected-resource/mcp" in challenge
    assert json.loads(request("GET", "/.well-known/oauth-protected-resource/mcp")[2])["resource"] == root + "/mcp"
    metadata = json.loads(request("GET", "/.well-known/oauth-authorization-server")[2])
    assert metadata["issuer"] == root and "S256" in metadata["code_challenge_methods_supported"]
    callback = "http://127.0.0.1:43321/callback"
    client = {"client_name":"Test agent", "redirect_uris":[callback],"token_endpoint_auth_method":"none"}
    status, _, raw = request("POST","/oauth/register",json.dumps(client),{"Content-Type":"application/json"})
    assert status == 201
    client_id = json.loads(raw)["client_id"]
    verifier = secrets.token_urlsafe(48)
    params = dict(client_id=client_id, response_type="code", redirect_uri=callback,
                  resource=root+"/mcp", scope="mcp", state="agent-state", code_challenge_method="S256",
                  code_challenge=base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("="))
    def auth_url(**changes):
        return "/oauth/authorize?" + urlencode({**params, **changes})
    assert request("GET",auth_url(redirect_uri=callback+"-other"))[0] == 400
    assert request("GET",auth_url(resource=root+"/other"))[0] == 400
    logged_out = request("GET",auth_url())[2].decode()
    action = html.unescape(re.search(r'action="([^"]+)"',logged_out)[1])
    status, headers, _ = request("POST", action, urlencode({"secret":secret}), form)
    assert status == 303 and headers["location"] == auth_url()
    other_session = headers["set-cookie"].split(";")[0]

    def ticket():
        status, _, page = request("GET", auth_url(), headers={"Cookie":cookie})
        assert status == 200 and b"Test agent" in page
        return re.search(rb"name=ticket value='([^']+)'",page)[1].decode()
    def decide(t, decision, session=signed_in):
        return request("POST","/oauth/consent",urlencode({"ticket":t,"decision":decision}),session)
    assert "error=access_denied" in decide(ticket(),"deny")[1]["location"]
    pending = ticket()
    assert decide(pending,"allow",{**form,"Cookie":other_session})[0] == 400
    callback_url = decide(pending,"allow")[1]["location"]
    assert decide(pending,"allow")[0] == 400
    returned = parse_qs(urlsplit(callback_url).query)
    assert returned["state"] == ["agent-state"]
    args = dict(client_id=client_id,grant_type="authorization_code",code=returned["code"][0],
                redirect_uri=callback,code_verifier=verifier,resource=root+"/mcp")
    def exchange(fields):
        return post("/oauth/token",fields)
    assert exchange({**args,"code_verifier":"a"*43})[0] == 400
    status, tokens = exchange(args)
    assert status == 200 and exchange(args)[0] == 400
    refresh = dict(client_id=client_id,grant_type="refresh_token",refresh_token=tokens["refresh_token"])
    status, rotated = exchange(refresh)
    assert status == 200 and exchange(refresh)[0] == 400
    status, _, raw = request("POST","/mcp",initialize,{**mcp_headers,"Authorization":"Bearer "+rotated["access_token"]})
    assert status == 200 and "serverInfo" in json.loads(raw)["result"]
    assert request("GET","/connections")[0] == 303
    assert b"Test agent" in request("GET","/connections",headers=signed_in)[2]
    assert request("POST","/connections",urlencode({"id":client_id}),signed_in)[0] == 403
    assert request("POST","/connections",urlencode({"id":client_id}),{**signed_in,"Origin":root})[0] == 303
    assert request("POST","/mcp",initialize,{**mcp_headers,"Authorization":"Bearer "+rotated["access_token"]})[0] == 401
    assert exchange({**refresh,"refresh_token":rotated["refresh_token"]})[0] == 400
