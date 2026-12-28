#!/usr/bin/env python3
"""Opt-in Alexa light compatibility probe, not a shipped Kagaz controller.

Install scripts/lights-alexa-requirements.txt in an isolated virtualenv.
The local page asks for an Amazon marketplace and account, then delegates
interactive sign-in to AlexaPy. No login or light command runs at startup.
Authentication data stays in a private local profile, never in the repo.
"""

import argparse
import asyncio
import contextlib
import html
import json
import logging
import os
from pathlib import Path
import secrets
import tempfile

from aiohttp import web

MARKETS = ("amazon.in", "amazon.com", "amazon.co.uk", "amazon.de", "amazon.ca", "amazon.com.au", "amazon.fr", "amazon.it", "amazon.es", "amazon.co.jp", "amazon.com.br", "amazon.com.mx")


class ProviderError(Exception):
    pass


def light_rows(endpoints):
    """Keep light endpoints with a legacy entity mapping, without duplicate rows."""
    rows, seen = [], set()
    for endpoint in endpoints:
        if not isinstance(endpoint, dict):
            continue
        legacy = endpoint.get("legacyAppliance") or {}
        if not isinstance(legacy, dict):
            continue
        kinds = legacy.get("applianceTypes")
        if not isinstance(kinds, list) or "LIGHT" not in kinds:
            continue
        entity = legacy.get("entityId")
        if not isinstance(entity, str) or not entity or entity in seen:
            continue
        seen.add(entity)
        name = endpoint.get("friendlyName") or legacy.get("friendlyName")
        rows.append({"entity": entity, "name": name if isinstance(name, str) else "Light"})
    return rows


def public_state(values):
    state = {}
    for value in values or []:
        if not isinstance(value, dict):
            continue
        namespace, name, raw = value.get("namespace"), value.get("name"), value.get("value")
        if namespace == "Alexa.PowerController" and name == "powerState" and raw in ("ON", "OFF"):
            state["power"] = raw
        elif namespace == "Alexa.BrightnessController" and name == "brightness" and type(raw) in (int, float) and 0 <= raw <= 100:
            state["brightness"] = raw
    return state


class AlexaAdapter:
    def __init__(self, profile):
        self.profile = profile
        self.login = self.proxy = None
        self.endpoints = []

    async def begin(self, marketplace, email, base, callback):
        from alexapy import AlexaLogin, AlexaProxy
        await self.close()
        self.login = AlexaLogin(marketplace, email, "", lambda name: str(self.profile / Path(name).name), debug=False)
        self.proxy = AlexaProxy(self.login, base)
        self.login.proxy_url = self.proxy.access_url()
        return str(self.proxy.access_url().with_query({"callback_url": callback}))

    async def authorize(self):
        from alexapy import AlexaAPI
        if self.login is None or not await self.login.test_loggedin():
            raise ProviderError("Amazon sign-in was not completed. No lights were changed.")
        await self.login.finalize_login()
        endpoints = await AlexaAPI.get_devices_gql(self.login)
        if not isinstance(endpoints, list):
            raise ProviderError("Alexa device discovery failed. An empty home has not been confirmed.")
        self.endpoints = endpoints
        return light_rows(endpoints)

    async def read(self, rows):
        from alexapy import AlexaAPI
        if not rows:
            return []
        values = await AlexaAPI.get_entity_state_gql(self.login, [r["entity"] for r in rows], endpoints=self.endpoints)
        if not isinstance(values, dict):
            raise ProviderError("Alexa did not return the light states.")
        return [public_state(values.get(r["entity"])) for r in rows]

    async def write(self, row, action, brightness):
        from alexapy import AlexaAPI
        ok = await AlexaAPI.set_light_state_gql(self.login, row["entity"], action != "off", endpoints=self.endpoints,
                                               brightness=brightness if action == "brightness" else None)
        if ok is not True:
            raise ProviderError("Alexa did not acknowledge every requested change. Read the state before retrying; a partial change is possible.")

    async def proxy_request(self, request):
        if self.proxy is None:
            raise web.HTTPNotFound()
        return await self.proxy.all_handler(request)

    async def close(self):
        if self.proxy is not None:
            with contextlib.suppress(Exception):
                await self.proxy.session.aclose()
        if self.login is not None:
            with contextlib.suppress(Exception):
                await self.login.close()
        self.login = self.proxy = None
        self.endpoints = []


def create_app(adapter, nonce=None):
    nonce = nonce or secrets.token_urlsafe(24)
    prefix = "/" + nonce
    csrf = secrets.token_urlsafe(32)
    state = {"phase": "idle", "message": "Sign in to test Alexa discovery. No lights change automatically.", "rows": [], "states": [], "attempt": None}
    lock = asyncio.Lock()

    @web.middleware
    async def guard(request, handler):
        if request.host != app[BASE]["url"].removeprefix("http://") or not request.path.startswith(prefix + "/"):
            raise web.HTTPNotFound()
        if request.method == "POST" and not request.path.startswith(prefix + "/amazon"):
            # A browser may send Origin:null (or omit it) for a form with
            # no-referrer policy. A separate form/header token still proves
            # access to this local page without relaxing cross-origin checks.
            if request.headers.get("Origin") not in (None, "null", app[BASE]["url"]):
                raise web.HTTPForbidden()
            token = request.headers.get("X-CSRF-Token")
            if token is None and request.path == prefix + "/start":
                token = (await request.post()).get("csrf")
            if not isinstance(token, str) or not secrets.compare_digest(token, csrf):
                raise web.HTTPForbidden()
        try:
            response = await handler(request)
        except web.HTTPException as response:
            response.headers["Cache-Control"] = "no-store"
            response.headers["Referrer-Policy"] = "no-referrer"
            raise
        response.headers["Cache-Control"] = "no-store"
        response.headers["Referrer-Policy"] = "no-referrer"
        response.headers["X-Content-Type-Options"] = "nosniff"
        return response

    app = web.Application(middlewares=[guard], client_max_size=256 * 1024)
    app[BASE] = {"url": "http://127.0.0.1:0"}
    app[PREFIX] = prefix

    async def page(request):
        options = '<option value="">Choose your Amazon marketplace</option>' + "".join(f'<option>{html.escape(m)}</option>' for m in MARKETS)
        body = PAGE.replace("__PREFIX__", prefix).replace("__OPTIONS__", options).replace("__CSRF__", csrf)
        return web.Response(text=body, content_type="text/html")

    async def start(request):
        data = await request.post()
        market, email = data.get("market", ""), data.get("email", "").strip()
        if market not in MARKETS or not email or len(email) > 254 or any(c.isspace() or ord(c) < 32 for c in email):
            raise web.HTTPBadRequest(text="Choose your marketplace and enter your Amazon account.")
        async with lock:
            state.update(phase="signing_in", rows=[], states=[], attempt=secrets.token_urlsafe(24), message="Complete Amazon sign-in in this window.")
            try:
                callback = app[BASE]["url"] + prefix + "/authorized/" + state["attempt"]
                url = await adapter.begin(market, email, app[BASE]["url"] + prefix + "/amazon", callback)
            except Exception:
                state.update(phase="failed", message="Could not start Amazon sign-in. No lights were changed.")
                raise web.HTTPFound(prefix + "/")
        raise web.HTTPFound(url)

    async def authorized(request):
        async with lock:
            if request.match_info["attempt"] != state["attempt"] or state["phase"] != "signing_in":
                raise web.HTTPNotFound()
            state["attempt"] = None
            try:
                state["rows"] = await adapter.authorize()
                state["states"] = await adapter.read(state["rows"])
                state.update(phase="ready", message="Alexa discovery completed. Choose a single light below; its existing Wipro pairing stays in place.")
            except ProviderError as error:
                state.update(phase="failed", rows=[], states=[], message=str(error))
            except Exception:
                state.update(phase="failed", rows=[], states=[], message="Alexa authorization or discovery failed. No lights were changed.")
        raise web.HTTPFound(prefix + "/")

    async def status(request):
        lights = [{"index": i, "name": row["name"], "state": state["states"][i] if i < len(state["states"]) else {}} for i, row in enumerate(state["rows"])]
        return web.json_response({"phase": state["phase"], "message": state["message"], "lights": lights})

    async def command(request):
        try:
            data = await request.json()
        except (ValueError, UnicodeError):
            raise web.HTTPBadRequest()
        if not isinstance(data, dict):
            raise web.HTTPBadRequest()
        action, index, brightness = data.get("action"), data.get("index"), data.get("brightness")
        if action not in ("read", "on", "off", "brightness") or type(index) is not int:
            raise web.HTTPBadRequest()
        if action == "brightness" and (type(brightness) is not int or not 1 <= brightness <= 100):
            raise web.HTTPBadRequest()
        async with lock:
            if state["phase"] != "ready" or not 0 <= index < len(state["rows"]):
                raise web.HTTPConflict()
            try:
                if action != "read":
                    await adapter.write(state["rows"][index], action, brightness)
                state["states"] = await adapter.read(state["rows"])
                state["message"] = "State refreshed." if action == "read" else "Alexa acknowledged the command. Reported state is shown below; confirm the physical bulb too."
                return web.json_response({"ok": True})
            except ProviderError as error:
                state["message"] = str(error)
            except Exception:
                state["message"] = "Alexa control or state verification failed. No success has been confirmed."
            return web.json_response({"ok": False}, status=502)

    app.router.add_get(prefix + "/", page)
    app.router.add_post(prefix + "/start", start)
    app.router.add_get(prefix + "/authorized/{attempt}", authorized)
    app.router.add_get(prefix + "/status", status)
    app.router.add_post(prefix + "/command", command)
    app.router.add_route("*", prefix + "/amazon{tail:.*}", adapter.proxy_request)
    async def cleanup(_):
        await adapter.close()
    app.on_cleanup.append(cleanup)
    return app


BASE = web.AppKey("base", dict)
PREFIX = web.AppKey("prefix", str)

PAGE = '''<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Kagaz Alexa light test</title>
<style>body{font:17px system-ui;background:#202124;color:#eee;max-width:850px;margin:40px auto;padding:20px}button,input,select{font:inherit;padding:10px;margin:5px}button{cursor:pointer}article{border:1px solid #666;border-radius:12px;margin:16px 0;padding:16px}small{color:#bbb}pre{white-space:pre-wrap}</style>
<h1>Kagaz · Alexa light test</h1><p>This optional development probe uses the unofficial AlexaPy client and Alexa’s existing Wipro connection. It requires internet access and leaves bulb pairings in place.</p>
<p>Only the On, Off and Apply buttons below send changes, to the selected light. Sign-in and discovery do not change bulbs.</p>
<form method="post" action="__PREFIX__/start"><input type="hidden" name="csrf" value="__CSRF__"><select name="market" required>__OPTIONS__</select><input name="email" autocomplete="username" placeholder="Amazon account" required><button>Sign in to Amazon</button></form>
<small>Sign-in uses a temporary local AlexaPy proxy that relays Amazon’s login page. Credentials pass through this local process; this probe does not save your password. Complete verification and consent prompts yourself. Session data stays in the private local test profile.</small>
<p id="message" role="status"></p><main id="lights"></main>
<script>
const prefix=__PREFIX_JSON__;
const csrf="__CSRF__";
async function send(index,action,brightness){try{await fetch(prefix+'/command',{method:'POST',headers:{'Content-Type':'application/json','X-CSRF-Token':csrf},body:JSON.stringify({index,action,brightness})});await refresh();}catch(_){document.getElementById('message').textContent='The local probe could not be reached.';}}
async function refresh(){const r=await fetch(prefix+'/status');const s=await r.json();document.getElementById('message').textContent=s.message;const parent=document.getElementById('lights');parent.replaceChildren();for(const l of s.lights){const a=document.createElement('article'),h=document.createElement('h2'),p=document.createElement('pre');h.textContent=l.name;p.textContent=JSON.stringify(l.state,null,2);a.append(h,p);for(const [label,action] of [['Read state','read'],['On','on'],['Off','off']]){const b=document.createElement('button');b.textContent=label;b.onclick=()=>send(l.index,action);a.append(b);}const n=document.createElement('input');n.type='number';n.min=1;n.max=100;n.value=l.state.brightness||50;n.setAttribute('aria-label','Brightness percent');const b=document.createElement('button');b.textContent='Apply brightness';b.onclick=()=>send(l.index,'brightness',Number(n.value));a.append(n,b);parent.append(a);}}
refresh().catch(()=>document.getElementById('message').textContent='The local probe could not be reached.');
</script>'''.replace("__PREFIX_JSON__", '"__PREFIX__"')


async def serve(args):
    os.umask(0o077)
    profile = Path(args.profile) if args.profile else Path(tempfile.mkdtemp(prefix="kagaz-alexa-"))
    profile.mkdir(parents=True, exist_ok=True, mode=0o700)
    profile.chmod(0o700)
    adapter = AlexaAdapter(profile)
    app = create_app(adapter)
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    site = web.TCPSite(runner, "127.0.0.1", args.port)
    await site.start()
    port = site._server.sockets[0].getsockname()[1]
    app[BASE]["url"] = f"http://127.0.0.1:{port}"
    url = app[BASE]["url"] + app[PREFIX] + "/"
    if args.ready_file:
        ready = Path(args.ready_file)
        ready.write_text(json.dumps({"url": url, "pid": os.getpid()}))
        ready.chmod(0o600)
    print("Kagaz Alexa compatibility probe is listening on loopback only.", flush=True)
    try:
        await asyncio.Event().wait()
    finally:
        await runner.cleanup()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", help="Private local folder for the temporary Alexa session")
    parser.add_argument("--ready-file", help="Write the private local page URL here")
    parser.add_argument("--port", type=int, default=0)
    args = parser.parse_args()
    logging.disable(logging.CRITICAL)
    try:
        asyncio.run(serve(args))
    except KeyboardInterrupt:
        pass
