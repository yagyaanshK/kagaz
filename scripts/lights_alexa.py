"""Shared AlexaPy adapter for the optional probe and desktop helper."""
from pathlib import Path
import contextlib
import json
import re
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


def words(name):
    """setColorTemperature, WARM_WHITE: as a person reads it."""
    text = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", str(name).rsplit(".", 1)[-1]).replace("_", " ")
    return " ".join(text.split()).lower()[:80]


# Who owns what, and where: nobody reads that, and it is not to be shown.
PRIVATE = re.compile(r"(?i)(customer|account|owner|serial|token|locale|devicetype|skill|url)")
# Lower case letters alone are words, however long.
NUMBERS = re.compile(r"(?i)^(amzn|urn:|https?:)|^(?=.*\d)[\w:#.-]{16,}$")
WHO = ("target", "targets", "smarthomeentityid", "entityid", "endpointid", "applianceid", "sceneid")


def endpoint_names(endpoints):
    names = {}
    for e in endpoints:
        if not isinstance(e, dict):
            continue
        legacy = e.get("legacyAppliance") if isinstance(e.get("legacyAppliance"), dict) else {}
        name = e.get("friendlyName") or legacy.get("friendlyName")
        if isinstance(name, dict):
            name = (name.get("value") or {}).get("text") if isinstance(name.get("value"), dict) else None
        if isinstance(name, str) and name:
            for key in (e.get("id"), e.get("endpointId"), legacy.get("entityId"), legacy.get("applianceId")):
                if isinstance(key, str) and key:
                    names[key] = name[:80]
    return names


def routine_rows(automations, endpoints):
    """What each routine waits for and does in the home. No id leaves here."""
    names = endpoint_names(endpoints)

    def read_payload(value, who, does, key=""):
        if isinstance(value, list):
            for v in value:
                read_payload(v, who, does, key)
        elif isinstance(value, dict):
            plain, kind = [], value.get("type")
            kind = words(kind) if isinstance(kind, str) else ""
            for k, v in value.items():
                if k.startswith("@") or PRIVATE.search(k):
                    continue
                if k.lower() in WHO or isinstance(v, (dict, list)):
                    read_payload(v, who, does, k)
                elif k == "type" or v is None or isinstance(v, str) and (not v or NUMBERS.search(v)):
                    continue
                else:
                    what = words(k).removesuffix(" name")
                    v = str(v)[:60].replace("_", " ")
                    plain.append(v if kind and what in kind else f"{what} {v}")
            if kind or plain:
                does.append(": ".join(x for x in (kind, ", ".join(plain)) if x))
        elif key.lower() in WHO and isinstance(value, str):
            name = names.get(value, "something Kagaz cannot name")
            if name not in who:
                who.append(name)

    def steps(node, found):
        if isinstance(node, list):
            for n in node:
                steps(n, found)
        elif isinstance(node, dict):
            payload, kind = node.get("operationPayload"), node.get("type")
            if isinstance(payload, dict) and isinstance(kind, str):
                home = "smarthome" in kind.lower() or any(k.lower() in WHO for k in payload) or isinstance(payload.get("operations"), list)
                who, does = [], []
                # What it says or plays elsewhere is nothing to do with lights.
                if home:
                    read_payload(payload, who, does)
                found.append({"what": words(kind), "home": home, "who": who, "does": does})
            else:
                for v in node.values():
                    if isinstance(v, (dict, list)):
                        steps(v, found)
        return found

    rows = []
    for a in automations[:500]:
        if not isinstance(a, dict):
            continue
        says, starts = [], []
        for t in a.get("triggers") if isinstance(a.get("triggers"), list) else []:
            if not isinstance(t, dict):
                continue
            payload = t.get("payload") if isinstance(t.get("payload"), dict) else {}
            said = [payload.get("utterance")] + (payload["utterances"] if isinstance(payload.get("utterances"), list) else [])
            said = [s[:80] for s in said if isinstance(s, str) and s]
            says.extend(s for s in said if s not in says)
            if not said and isinstance(t.get("type"), str):
                starts.append(words(t["type"]))
        sequence = a.get("sequence")
        if isinstance(sequence, str):
            try:
                sequence = json.loads(sequence)
            except ValueError:
                sequence = None
        name = a.get("name")
        rows.append({"name": name[:80] if isinstance(name, str) else "", "on": a.get("status", "ENABLED") == "ENABLED",
                     "says": says, "starts": starts, "steps": steps(sequence, [])})
    return rows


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

    async def routines(self):
        """Only asks; nothing is run or changed."""
        from alexapy import AlexaAPI
        found = await AlexaAPI.get_automations(self.login)
        if not isinstance(found, list):
            raise ProviderError("Alexa did not return your routines.")
        return routine_rows(found, self.endpoints)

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
