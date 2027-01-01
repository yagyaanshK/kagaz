"""Shared AlexaPy adapter for the optional probe and desktop helper."""
from pathlib import Path
import contextlib
from aiohttp import web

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

    def make_login(self, marketplace, email, **options):
        from alexapy import AlexaLogin
        return AlexaLogin(marketplace, email, "", lambda name: str(self.profile / Path(name).name), debug=False, **options)

    async def begin(self, marketplace, email, base, callback):
        from alexapy import AlexaProxy
        await self.close()
        self.login = self.make_login(marketplace, email)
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
