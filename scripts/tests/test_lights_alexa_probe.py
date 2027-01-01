"""Synthetic-only tests; no Amazon login, home discovery or physical light."""
import importlib.util
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parents[1]))
import unittest
import tempfile
import re
import asyncio
import contextlib
import os
import shutil
import signal
from unittest.mock import AsyncMock, patch

try:
    from aiohttp.test_utils import TestClient, TestServer
except ImportError:
    raise unittest.SkipTest("Install the optional lights-alexa requirements in a virtualenv")

spec = importlib.util.spec_from_file_location("lights_alexa_probe", Path(__file__).parents[1] / "lights-alexa-probe.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class FakeAdapter:
    def __init__(self):
        self.writes = []
        self.authorizations = 0
        self.callback = None
        self.fail_write = self.fail_read = False

    async def begin(self, market, email, base, callback):
        self.callback = callback
        return base

    async def authorize(self):
        self.authorizations += 1
        return [{"entity": "synthetic-light", "name": "Test light"}]

    async def read(self, rows):
        if self.fail_read:
            raise probe.ProviderError("State verification failed.")
        return [{"power": "OFF", "brightness": 50} for _ in rows]

    async def write(self, row, action, brightness):
        self.writes.append((row["entity"], action, brightness))
        if self.fail_write:
            raise probe.ProviderError("Alexa did not acknowledge the change.")

    async def proxy_request(self, request):
        raise probe.web.HTTPNotFound()

    async def close(self):
        pass


class ProbeTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.adapter = FakeAdapter()
        self.app = probe.create_app(self.adapter, "synthetic-session")
        self.client = TestClient(TestServer(self.app))
        await self.client.start_server()
        self.origin = str(self.client.make_url("/")).rstrip("/")
        self.app[probe.BASE]["url"] = self.origin
        self.prefix = self.app[probe.PREFIX]
        page = await (await self.client.get(self.prefix + "/")).text()
        self.csrf = re.search(r'name="csrf" value="([^"]+)"', page).group(1)
        self.headers = {"Origin": self.origin, "X-CSRF-Token": self.csrf}

    async def asyncTearDown(self):
        await self.client.close()

    async def start(self):
        response = await self.client.post(self.prefix + "/start", data={"market": "amazon.in", "email": "account@example.com"}, headers=self.headers, allow_redirects=False)
        self.assertEqual(response.status, 302)
        return self.adapter.callback.removeprefix(self.origin)

    async def authorize(self):
        response = await self.client.get(await self.start(), allow_redirects=False)
        self.assertEqual(response.status, 302)

    async def command(self, data, headers=None):
        return await self.client.post(self.prefix + "/command", json=data, headers=self.headers if headers is None else headers)

    async def test_opening_the_page_does_not_login_or_change_lights(self):
        response = await self.client.get(self.prefix + "/")
        self.assertEqual(response.status, 200)
        self.assertEqual(response.headers["Cache-Control"], "no-store")
        self.assertIn("unofficial", await response.text())
        status = await (await self.client.get(self.prefix + "/status")).json()
        self.assertEqual(status["phase"], "idle")
        self.assertEqual(self.adapter.authorizations, 0)
        self.assertEqual(self.adapter.writes, [])
        self.assertEqual((await self.client.get("/status")).status, 404)

    async def test_auth_discovery_keeps_entity_ids_off_the_local_page_and_sends_no_commands(self):
        await self.authorize()
        response = await self.client.get(self.prefix + "/status")
        raw = await response.text()
        self.assertNotIn("synthetic-light", raw)
        data = await response.json()
        self.assertEqual(data["phase"], "ready")
        self.assertEqual(data["lights"][0]["name"], "Test light")
        self.assertEqual(self.adapter.writes, [])

    async def test_old_and_replayed_login_callbacks_are_rejected(self):
        old = await self.start()
        current = await self.start()
        self.assertEqual((await self.client.get(old)).status, 404)
        self.assertEqual(self.adapter.authorizations, 0)
        self.assertEqual((await self.client.get(current, allow_redirects=False)).status, 302)
        self.assertEqual((await self.client.get(current)).status, 404)
        self.assertEqual(self.adapter.authorizations, 1)

    async def test_privacy_browser_forms_work_with_null_or_missing_origin_and_valid_token(self):
        for headers in [{"Origin": "null"}, {}]:
            response = await self.client.post(self.prefix + "/start", data={"market": "amazon.in", "email": "account@example.com", "csrf": self.csrf}, headers=headers, allow_redirects=False)
            self.assertEqual(response.status, 302)
        self.assertEqual(self.adapter.writes, [])

    async def test_null_origin_never_substitutes_for_the_required_form_token(self):
        for token in [None, "wrong-token"]:
            data = {"market": "amazon.in", "email": "account@example.com"}
            if token is not None:
                data["csrf"] = token
            response = await self.client.post(self.prefix + "/start", data=data, headers={"Origin": "null"}, allow_redirects=False)
            self.assertEqual(response.status, 403)
        self.assertIsNone(self.adapter.callback)

    async def test_cross_origin_unready_invalid_targets_and_reset_commands_cannot_write(self):
        self.assertEqual((await self.command({"action": "on", "index": 0})).status, 409)
        await self.authorize()
        self.assertEqual((await self.command({"action": "on", "index": 0}, {"Origin": "https://example.com"})).status, 403)
        for data in [{"action": "reset", "index": 0}, {"action": "on", "index": True}, {"action": "on", "index": -1}, {"action": "on", "index": 99}, {"action": "brightness", "index": 0, "brightness": 101}]:
            self.assertIn((await self.command(data)).status, (400, 409))
        self.assertEqual(self.adapter.writes, [])

    async def test_command_rejection_and_failed_readback_are_never_success(self):
        await self.authorize()
        self.adapter.fail_write = True
        response = await self.command({"action": "on", "index": 0})
        self.assertEqual(response.status, 502)
        self.assertFalse((await response.json())["ok"])
        self.adapter.fail_write = False
        self.adapter.fail_read = True
        response = await self.command({"action": "on", "index": 0})
        self.assertEqual(response.status, 502)
        self.assertFalse((await response.json())["ok"])

    async def test_only_the_selected_light_gets_a_valid_manual_command(self):
        await self.authorize()
        response = await self.command({"action": "brightness", "index": 0, "brightness": 35})
        self.assertEqual(response.status, 200)
        self.assertEqual(self.adapter.writes, [("synthetic-light", "brightness", 35)])


class MappingTests(unittest.TestCase):
    def test_only_lights_with_entity_mapping_are_included(self):
        light = {"friendlyName": "Current name", "legacyAppliance": {"entityId": "synthetic-light", "friendlyName": "Old name", "applianceTypes": ["LIGHT"]}}
        devices = [None, {}, {"legacyAppliance": []}, {"legacyAppliance": {"entityId": "speaker", "applianceTypes": ["ALEXA_VOICE_ENABLED"]}}, {"legacyAppliance": {"entityId": "plug", "applianceTypes": ["SMARTPLUG"]}}, light, light]
        self.assertEqual(probe.light_rows(devices), [{"entity": "synthetic-light", "name": "Current name"}])

    def test_only_valid_power_and_brightness_states_are_returned(self):
        values = [{"namespace": "Alexa.PowerController", "name": "powerState", "value": "ON"}, {"namespace": "Alexa.BrightnessController", "name": "brightness", "value": 35}, {"namespace": "Other", "name": "secret", "value": "synthetic"}]
        self.assertEqual(probe.public_state(values), {"power": "ON", "brightness": 35})


class AdapterTests(unittest.IsolatedAsyncioTestCase):
    async def test_standard_client_keeps_verification_page_forwarding(self):
        try:
            import aiohttp
            import httpx
            from aiohttp.test_utils import make_mocked_request
            from authcaptureproxy.interceptor import InterceptContext
            from yarl import URL
        except ImportError:
            self.skipTest("The optional AlexaPy client is not installed")
        with tempfile.TemporaryDirectory(prefix="kagaz-alexa-test-") as directory:
            adapter = probe.AlexaAdapter(Path(directory))
            try:
                base = "http://127.0.0.1:1/synthetic/amazon"
                with patch.object(aiohttp.ClientSession, "_request", AsyncMock(side_effect=AssertionError("No network in verification fixture"))):
                    await adapter.begin("amazon.in", "account@example.com", base, "http://127.0.0.1:1/synthetic/authorized/example")
                    upstream = "https://www.amazon.in/ap/cvf/request"
                    markup = '<html><head><script>window.syntheticPage=true;</script></head><body><form method="post" action="verify"><input name="synthetic-field"></form></body></html>'
                    ctx = InterceptContext(make_mocked_request("GET", "/synthetic/amazon/ap/cvf/request"), adapter.proxy, URL(base), URL(upstream), "GET", site=upstream, response=httpx.Response(200, request=httpx.Request("GET", upstream)), content_type="text/html", text=markup)
                    for handler in adapter.proxy.interceptors:
                        await handler.on_page_html(ctx)
                self.assertNotEqual(ctx.text, markup)
                self.assertIn("XMLHttpRequest", ctx.text)
                self.assertLess(ctx.text.index("window.fetch"), ctx.text.index("window.syntheticPage"))
                self.assertIn('name="synthetic-field"', ctx.text)
            finally:
                await adapter.close()

    async def test_real_login_initialization_uses_no_network_or_saved_password(self):
        try:
            import alexapy
            import aiohttp
        except ImportError:
            self.skipTest("The optional AlexaPy client is not installed")
        with tempfile.TemporaryDirectory(prefix="kagaz-alexa-test-") as directory:
            adapter = probe.AlexaAdapter(Path(directory))
            try:
                with patch.object(aiohttp.ClientSession, "_request", AsyncMock(side_effect=AssertionError("No network during initialization"))):
                    url = await adapter.begin("amazon.in", "account@example.com", "http://127.0.0.1:1/synthetic/amazon", "http://127.0.0.1:1/synthetic/authorized/example")
                self.assertTrue(url.startswith("http://127.0.0.1:1/synthetic/amazon"))
                self.assertEqual(adapter.login.password, "")
            finally:
                await adapter.close()

    async def test_non_acknowledged_library_writes_fail_instead_of_looking_successful(self):
        try:
            import alexapy
        except ImportError:
            self.skipTest("The optional AlexaPy client is not installed")
        adapter = probe.AlexaAdapter(Path("unused-private-profile"))
        adapter.login = object()
        adapter.endpoints = []
        for value in [None, False, {"status": 200}]:
            with patch.object(alexapy.AlexaAPI, "set_light_state_gql", AsyncMock(return_value=value)):
                with self.assertRaises(probe.ProviderError):
                    await adapter.write({"entity": "synthetic-light"}, "on", None)


FIREFOX = os.environ.get("KAGAZ_FIREFOX_BINARY") or shutil.which("firefox")


@unittest.skipUnless(os.environ.get("KAGAZ_TEST_FIREFOX") == "1" and FIREFOX, "Opt-in isolated Firefox form test")
class BrowserFormTests(unittest.IsolatedAsyncioTestCase):
    async def test_real_firefox_can_submit_the_no_referrer_login_form(self):
        called = asyncio.Event()

        class BrowserAdapter(FakeAdapter):
            async def begin(self, market, email, base, callback):
                if market == "amazon.in" and email == "account@example.com":
                    called.set()
                return base.removesuffix("/amazon") + "/accepted"

        adapter = BrowserAdapter()
        app = probe.create_app(adapter, "synthetic-browser-session")
        prefix = app[probe.PREFIX]

        @probe.web.middleware
        async def submit_synthetic_form(request, handler):
            response = await handler(request)
            if request.path == prefix + "/" and response.content_type == "text/html":
                response.text += '''<script>document.querySelector('select[name=market]').value='amazon.in';document.querySelector('input[name=email]').value='account@example.com';document.forms[0].submit();</script>'''
            return response

        app.middlewares.append(submit_synthetic_form)
        async def accepted(request):
            return probe.web.Response(text="Synthetic form accepted; no account was contacted.")
        app.router.add_get(prefix + "/accepted", accepted)
        runner = probe.web.AppRunner(app, access_log=None)
        await runner.setup()
        site = probe.web.TCPSite(runner, "127.0.0.1", 0)
        await site.start()
        port = site._server.sockets[0].getsockname()[1]
        app[probe.BASE]["url"] = f"http://127.0.0.1:{port}"
        process = None
        try:
            with tempfile.TemporaryDirectory(prefix="kagaz-alexa-browser-") as directory:
                process = await asyncio.create_subprocess_exec(FIREFOX, "--headless", "--no-remote", "--profile", directory, app[probe.BASE]["url"] + prefix + "/", stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL, start_new_session=True)
                try:
                    await asyncio.wait_for(called.wait(), timeout=35)
                    self.assertEqual(adapter.writes, [])
                finally:
                    with contextlib.suppress(ProcessLookupError):
                        os.killpg(process.pid, signal.SIGTERM)
                    try:
                        await asyncio.wait_for(process.wait(), timeout=5)
                    except TimeoutError:
                        with contextlib.suppress(ProcessLookupError):
                            os.killpg(process.pid, signal.SIGKILL)
                        await process.wait()
        finally:
            await runner.cleanup()


if __name__ == "__main__":
    unittest.main()
