"""Integrated helper tests use only synthetic accounts, sessions and lights."""
import asyncio
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import AsyncMock, patch

sys.path.insert(0, str(Path(__file__).parents[1]))
try:
    import aiohttp
    from aiohttp import web
    import alexapy
    import lights_alexa
except ImportError:
    raise unittest.SkipTest("Install the optional Alexa requirements")

spec = importlib.util.spec_from_file_location("alexa_helper", Path(__file__).parents[1] / "lights-alexa-helper.py")
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class FakeAdapter:
    def __init__(self):
        self.login = type("Login", (), {"url": "amazon.in", "email": "test@example.test"})()
        self.writes = []
        self.fail_read = False

    async def begin(self, market, email, base, callback):
        self.callback = callback
        return base

    async def authorize(self):
        return [{"entity": "one", "name": "Study"}]

    async def read(self, rows):
        return [{} if self.fail_read else {"power": "ON", "brightness": 35} for _ in rows]

    async def routines(self):
        return [{"name": "Night", "on": True, "says": ["night mode"], "starts": [], "steps": []}]

    async def write(self, row, action, brightness):
        self.writes.append((row["entity"], action, brightness))

    def snapshot(self):
        return "synthetic-session-token"

    async def restore(self, secret):
        if secret != "synthetic-session-token":
            raise helper.ProviderError("Saved session rejected.")

    async def proxy_request(self, request):
        return web.Response(text="synthetic Amazon page")

    async def close(self):
        pass


class ServiceTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.adapter = FakeAdapter()
        self.service = helper.Service(self.adapter)
        self.client = aiohttp.ClientSession()

    async def asyncTearDown(self):
        await self.client.close()
        await self.service.close()

    async def begin(self):
        return await self.service.request({"op": "begin", "market": "amazon.in", "email": "test@example.test"})

    async def authorize(self):
        await self.begin()
        async with self.client.get(self.adapter.callback) as response:
            self.assertEqual(response.status, 200)
            return await response.text()

    async def test_browser_only_authorizes_and_never_receives_session_or_controls(self):
        markup = await self.authorize()
        self.assertIn("Return to Kagaz", markup)
        self.assertNotIn("synthetic-session-token", markup)
        self.assertNotIn("Study", markup)
        self.assertEqual(self.adapter.writes, [])
        result = await self.service.request({"op": "poll"})
        self.assertEqual(result["secret"], "synthetic-session-token")
        self.assertEqual(result["phase"], "ready")
        async with self.client.get(self.adapter.callback) as response:
            self.assertEqual(response.status, 404)

    async def test_browser_host_and_nonce_are_required(self):
        await self.begin()
        async with self.client.get(self.adapter.callback, headers={"Host": "example.test"}) as response:
            self.assertEqual(response.status, 404)
        async with self.client.get(self.adapter.callback.replace("/authorized", "/status")) as response:
            self.assertEqual(response.status, 404)

    async def test_restoring_a_session_discovers_without_changing_a_light(self):
        result = await self.service.request({"op": "restore", "secret": "synthetic-session-token"})
        self.assertEqual(result["phase"], "ready")
        self.assertEqual(len(result["lights"]), 1)
        self.assertEqual(self.adapter.writes, [])

    async def test_invalid_targets_and_unsupported_controls_never_write(self):
        await self.authorize()
        for request in [{"entity": "two", "action": "off"}, {"entity": "one", "action": "colour"},
                        {"entity": "one", "action": "brightness", "brightness": True},
                        {"entity": "one", "action": "brightness", "brightness": 0}]:
            with self.assertRaises(helper.ProviderError):
                await self.service.request({"op": "send", **request})
        self.assertEqual(self.adapter.writes, [])

    async def test_selected_light_only_and_failed_readback_does_not_report_success(self):
        await self.authorize()
        reply = await self.service.request({"op": "send", "entity": "one", "action": "brightness", "brightness": 70})
        self.assertEqual(reply["state"]["power"], "ON")
        self.assertEqual(self.adapter.writes, [("one", "brightness", 70)])
        self.adapter.fail_read = True
        with self.assertRaises(helper.ProviderError):
            await self.service.request({"op": "send", "entity": "one", "action": "read"})

    async def test_cancel_invalidates_authorization_and_clears_devices(self):
        await self.authorize()
        await self.service.request({"op": "cancel"})
        reply = await self.service.request({"op": "poll"})
        self.assertEqual(reply["phase"], "idle")
        self.assertEqual(reply["lights"], [])
        self.assertIsNone(reply["secret"])


    async def test_routines_are_only_read_and_only_when_signed_in(self):
        with self.assertRaises(helper.ProviderError):
            await self.service.request({"op": "routines"})
        await self.authorize()
        reply = await self.service.request({"op": "routines"})
        self.assertEqual(reply["routines"][0]["says"], ["night mode"])
        self.assertEqual(reply["secret"], "synthetic-session-token")
        self.assertEqual(self.adapter.writes, [])


class RoutineTests(unittest.TestCase):
    def test_a_routine_is_told_in_words_without_ids(self):
        node = lambda kind, payload: {"@type": "com.amazon.alexa.behaviors.model.OpaquePayloadOperationNode", "type": kind, "operationPayload": payload}
        lamp, scene = "11111111-2222-3333-4444-555555555555", "AAA_Synthetic1234567890#scene"
        endpoints = [
            {"id": "amzn1.alexa.endpoint." + lamp, "friendlyName": "Study", "legacyAppliance": {"entityId": lamp, "applianceTypes": ["LIGHT"]}},
            {"legacyAppliance": {"applianceId": scene, "friendlyName": "Night scene", "applianceTypes": ["SCENE_TRIGGER"]}},
            {"friendlyName": None, "legacyAppliance": None}, None]
        routine = {
            "automationId": "amzn1.alexa.automation.synthetic", "name": "Night", "status": "ENABLED",
            "triggers": [{"type": "CustomUtterance", "payload": {"customerId": "SYNTHETICOWNER1", "locale": "en-IN", "utterance": "night mode", "utterances": ["night mode", "good night"]}},
                         {"type": "Alexa.Trigger.Alarms.NotificationStopped", "payload": {}}],
            "sequence": {"@type": "com.amazon.alexa.behaviors.model.Sequence", "startNode": {"nodesToExecute": [
                node("Alexa.Operation.SmartHome", {"target": lamp, "customerId": "SYNTHETICOWNER1", "operations": [
                    {"type": "setColorTemperature", "colorTemperatureName": "warm_white"}, {"type": "setBrightness", "brightness": "20%"}]}),
                {"nodesToExecute": [node("Alexa.SmartHome.Batch", {"targets": [scene, "0000-unknown-1234567890"], "operations": [{"type": "activate"}]})]},
                node("Alexa.Speak", {"textToSpeak": "private words", "deviceSerialNumber": "SYNTHETICSERIAL1"})]}},
        }
        rows = lights_alexa.routine_rows([routine, "odd", {"sequence": "{"}, {"name": 5, "status": "DISABLED", "sequence": json.dumps(routine["sequence"])}], endpoints)
        self.assertEqual(len(rows), 3)
        self.assertEqual((rows[0]["name"], rows[0]["on"], rows[0]["says"], rows[0]["starts"]), ("Night", True, ["night mode", "good night"], ["notification stopped"]))
        first, batch, speak = rows[0]["steps"]
        self.assertEqual((first["who"], first["does"]), (["Study"], ["set color temperature: warm white", "set brightness: 20%"]))
        self.assertEqual((batch["who"], batch["does"]), (["Night scene", "something Kagaz cannot name"], ["activate"]))
        self.assertEqual((speak["home"], speak["who"], speak["does"]), (False, [], []))
        self.assertEqual((rows[1]["steps"], rows[2]["on"], len(rows[2]["steps"])), ([], False, 3))
        shown = json.dumps(rows)
        for hidden in ("SYNTHETIC", "amzn1", "private words", lamp, scene, "unknown-123"):
            self.assertNotIn(hidden, shown)


class MemoryTests(unittest.IsolatedAsyncioTestCase):
    async def test_proxy_is_unavailable_before_an_interactive_signin(self):
        adapter = helper.MemoryAdapter(Path("unused-private-profile"))
        with self.assertRaises(web.HTTPNotFound):
            await adapter.proxy_request(None)

    async def test_tokens_and_cookies_roundtrip_in_memory_without_profile_files(self):
        with tempfile.TemporaryDirectory(prefix="kagaz-alexa-test-") as root:
            adapter = helper.MemoryAdapter(Path(root))
            try:
                await adapter.begin("amazon.in", "test@example.test", "http://127.0.0.1:1/test/amazon", "http://127.0.0.1:1/test/authorized")
                login = adapter.login
                login.status = {"login_successful": True}
                login.refresh_token = "synthetic-refresh-token"
                from yarl import URL
                login.session.cookie_jar.update_cookies({"synthetic-cookie": "synthetic-cookie-value"}, response_url=URL("https://alexa.amazon.in/"))
                secret = adapter.snapshot()
                self.assertNotIn("password", secret)
                self.assertIn("synthetic-cookie-value", secret)
                await login.save_cookiefile()
                self.assertEqual(list(Path(root).iterdir()), [])
                with patch.object(helper.MemoryLogin, "test_loggedin", AsyncMock(return_value=True)):
                    await adapter.restore(secret)
                self.assertEqual(adapter.login.refresh_token, "synthetic-refresh-token")
                self.assertEqual(adapter.login.uuid, json.loads(secret)["uuid"])
                self.assertEqual(list(Path(root).iterdir()), [])
            finally:
                await adapter.close()

    async def test_bad_saved_session_errors_never_echo_the_value(self):
        adapter = helper.MemoryAdapter(Path("unused-private-profile"))
        for value in (None, "private-invalid-record", "{}", "[]"):
            with self.assertRaises(helper.ProviderError) as caught:
                await adapter.restore(value)
            self.assertNotIn("private-invalid-record", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
