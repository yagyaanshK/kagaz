#!/usr/bin/env python3
"""Kagaz's Ubuntu Alexa helper. Private JSON lines on stdin/stdout only.

The browser is used only for interactive Amazon sign-in. Cookies and refresh
tokens are passed to Rust on the private pipe for the OS credential store;
they are never written to this helper's profile, browser status, or logs.
"""
import argparse
import asyncio
import contextlib
import json
import logging
from pathlib import Path
import secrets
import sys

from aiohttp import web
from alexapy import AlexaLogin
from alexapy.alexalogin import _serialize_cookie_jar
from lights_alexa import AlexaAdapter, ProviderError

MARKETS = ("amazon.in", "amazon.com", "amazon.co.uk", "amazon.de", "amazon.ca", "amazon.com.au", "amazon.fr", "amazon.it", "amazon.es", "amazon.co.jp", "amazon.com.br", "amazon.com.mx")
MAX_LINE = 2 * 1024 * 1024


class MemoryLogin(AlexaLogin):
    # Pinned AlexaPy normally persists its verified cookies on token refresh.
    # Desktop owns persistence, in the OS vault; even temporary files are avoided.
    async def save_cookiefile(self):
        pass

    async def delete_cookiefile(self):
        pass


class MemoryAdapter(AlexaAdapter):
    def make_login(self, marketplace, email, **options):
        return MemoryLogin(marketplace, email, "", lambda name: str(self.profile / Path(name).name), debug=False, **options)

    def snapshot(self):
        login = self.login
        if login is None or not (login.status or {}).get("login_successful"):
            return None
        return json.dumps({
            "version": 1, "market": login.url, "email": login.email,
            "uuid": login.uuid,
            "oauth": {key: getattr(login, key) for key in ("access_token", "refresh_token", "mac_dms", "expires_in")},
            "cookies": _serialize_cookie_jar(login.session.cookie_jar),
        })

    async def restore(self, secret):
        try:
            saved = json.loads(secret)
            if saved["version"] != 1 or saved["market"] not in MARKETS or not isinstance(saved["email"], str) or not saved["email"]:
                raise ValueError()
            if not isinstance(saved["oauth"], dict) or not isinstance(saved["cookies"], dict) or not isinstance(saved["uuid"], str):
                raise ValueError()
        except (ValueError, TypeError, KeyError):
            raise ProviderError("The saved Alexa session could not be read. Sign in again.") from None
        await self.close()
        self.login = self.make_login(saved["market"], saved["email"], oauth=saved["oauth"], uuid=saved["uuid"])
        cookies = self.login._load_cookie_data(saved["cookies"])
        if not await self.login.test_loggedin(cookies):
            raise ProviderError("Your Alexa session has expired. Connect with Alexa again.")
        await self.login.finalize_login()


class Service:
    def __init__(self, adapter):
        self.adapter = adapter
        self.runner = None
        self.phase = "idle"
        self.rows, self.states = [], []
        self.lock = asyncio.Lock()
        self.message = ""
        self.market = self.email = ""

    async def stop_browser(self):
        runner, self.runner = self.runner, None
        if runner:
            await runner.cleanup()

    async def close(self):
        await self.stop_browser()
        await self.adapter.close()

    async def begin(self, market, email):
        if market not in MARKETS or not isinstance(email, str) or not email.strip() or len(email) > 254 or any(c.isspace() or ord(c) < 32 for c in email):
            raise ProviderError("Choose your Amazon marketplace and enter your account email or phone number.")
        await self.stop_browser()
        self.phase, self.rows, self.states = "signing_in", [], []
        self.market, self.email = market, email.strip()
        prefix = "/" + secrets.token_urlsafe(32)
        expected_host = ""

        @web.middleware
        async def guard(request, handler):
            if request.host != expected_host or not request.path.startswith(prefix + "/"):
                raise web.HTTPNotFound()
            response = await handler(request)
            response.headers.update({"Cache-Control": "no-store", "Referrer-Policy": "no-referrer", "X-Content-Type-Options": "nosniff"})
            return response

        async def authorized(request):
            async with self.lock:
                if self.phase != "signing_in":
                    raise web.HTTPNotFound()
                try:
                    async with asyncio.timeout(90):
                        self.rows = await self.adapter.authorize()
                        self.states = await self.adapter.read(self.rows)
                    self.phase = "ready"
                    message = "Alexa is connected. Return to Kagaz to use your lights. You can close this tab."
                except Exception:
                    self.phase = "failed"
                    self.message = "Alexa sign-in or discovery did not finish. Return to Kagaz and try again."
                    message = self.message
            return web.Response(text="<!doctype html><meta charset=utf-8><title>Kagaz · Alexa</title><p>" + message + "</p>", content_type="text/html")

        app = web.Application(middlewares=[guard], client_max_size=256 * 1024)
        app.router.add_get(prefix + "/authorized", authorized)
        app.router.add_route("*", prefix + "/amazon{tail:.*}", self.adapter.proxy_request)
        self.runner = web.AppRunner(app, access_log=None, shutdown_timeout=0.25)
        await self.runner.setup()
        site = web.TCPSite(self.runner, "127.0.0.1", 0)
        await site.start()
        port = site._server.sockets[0].getsockname()[1]
        expected_host = f"127.0.0.1:{port}"
        base = "http://" + expected_host + prefix
        return {"url": await self.adapter.begin(market, email.strip(), base + "/amazon", base + "/authorized")}

    def result(self):
        # Secret is for the private pipe, never the browser or Tauri view.
        return {"phase": self.phase, "message": self.message, "market": self.market, "email": self.email,
                "lights": [{**row, "state": state} for row, state in zip(self.rows, self.states)],
                "secret": self.adapter.snapshot() if self.phase == "ready" else None}

    async def request(self, data):
        if not isinstance(data, dict):
            raise ProviderError("Invalid Alexa request.")
        op = data.get("op")
        # Browser callbacks use the same lock: a replacement/cancel cannot
        # import the result of the previous sign-in into the next account.
        if op in ("begin", "restore", "cancel"):
            await self.stop_browser()
        async with self.lock:
            if op == "begin":
                return await self.begin(data.get("market"), data.get("email"))
            if op == "poll":
                return self.result()
            if op == "restore":
                await self.stop_browser()
                await self.adapter.restore(data.get("secret"))
                self.market, self.email = self.adapter.login.url, self.adapter.login.email
                self.rows = await self.adapter.authorize()
                self.states = await self.adapter.read(self.rows)
                self.phase = "ready"
                return self.result()
            if op == "discover":
                self.require_ready()
                self.rows = await self.adapter.authorize()
                self.states = await self.adapter.read(self.rows)
                return self.result()
            if op == "routines":
                self.require_ready()
                return {"routines": await self.adapter.routines(), "secret": self.adapter.snapshot()}
            if op == "send":
                self.require_ready()
                entity, action, brightness = data.get("entity"), data.get("action"), data.get("brightness")
                row = next((row for row in self.rows if row["entity"] == entity), None)
                if row is None or action not in ("read", "on", "off", "brightness"):
                    raise ProviderError("That light or action is not available through Alexa.")
                if action == "brightness" and (type(brightness) is not int or not 1 <= brightness <= 100):
                    raise ProviderError("Brightness must be between 1 and 100.")
                if action != "read":
                    await self.adapter.write(row, action, brightness)
                states = await self.adapter.read([row])
                if len(states) != 1 or states[0].get("power") not in ("ON", "OFF"):
                    raise ProviderError("Alexa has not returned this light's current state. Try again.")
                return {"state": states[0], "secret": self.adapter.snapshot()}
            if op == "cancel":
                await self.close()
                self.phase, self.rows, self.states = "idle", [], []
                return {}
            raise ProviderError("Invalid Alexa request.")

    def require_ready(self):
        if self.phase != "ready":
            raise ProviderError("Connect with Alexa before controlling its lights.")


async def serve(args):
    service = Service(MemoryAdapter(Path(args.profile)))
    def output(data):
        print(json.dumps(data, ensure_ascii=True), flush=True)
    output({"ready": True, "protocol": 1})
    try:
        while True:
            line = await asyncio.to_thread(sys.stdin.buffer.readline, MAX_LINE + 1)
            if not line or len(line) > MAX_LINE:
                break
            try:
                data = json.loads(line)
                if isinstance(data, dict) and data.get("op") == "close":
                    output({"ok": True})
                    break
                async with asyncio.timeout(100):
                    result = await service.request(data)
                output({"ok": True, **result})
            except ProviderError as error:
                output({"ok": False, "message": str(error), "secret": service.adapter.snapshot()})
            except Exception:
                # Exceptions can contain URLs, cookies and account details.
                output({"ok": False, "message": "Alexa could not complete the request. Check your connection, or connect with Alexa again.", "secret": service.adapter.snapshot()})
    finally:
        await service.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", required=True)
    args = parser.parse_args()
    logging.disable(logging.CRITICAL)
    try:
        asyncio.run(serve(args))
    except KeyboardInterrupt:
        pass
