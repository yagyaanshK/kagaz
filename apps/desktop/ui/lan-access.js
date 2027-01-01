// Android 17 lets an app reach devices on the network it is on only once the
// person allows it. Until then nothing at home answers Kagaz, so a card at
// the top of every page says so and asks; Android's own question follows the
// tap. Elsewhere, and once allowed, there is nothing here (KagazLan.kt).

(() => {
  if (document.documentElement.dataset.os !== "android") return;
  const main = document.getElementById("main");
  const words = {
    ask: ["Kagaz cannot reach devices on your Wi-Fi yet", "Printers, lights, cameras and TVs at home need Android\u2019s \u201cNearby devices\u201d permission.", "Allow"],
    blocked: ["Kagaz cannot reach devices on your Wi-Fi", "Turn on \u201cNearby devices\u201d under Permissions in Android\u2019s settings for Kagaz.", "Open settings"],
  };
  const el = (tag, cls, text) => Object.assign(document.createElement(tag), cls ? { className: cls } : {}, text ? { textContent: text } : {});
  const card = el("div", "rings-off");
  const title = el("strong"), why = el("span"), text = el("div", "rings-off-text"), go = el("button");
  const pic = el("span", "ic");
  pic.innerHTML = KagazIcons.svg("wifi");
  card.setAttribute("role", "status");
  go.type = "button";
  text.append(title, why);
  card.append(pic, text, go);

  let now = "";
  function say(next) {
    now = next;
    if (!words[next]) { card.remove(); return; }
    [title.textContent, why.textContent, go.textContent] = words[next];
    if (!card.parentElement) main.prepend(card);
  }
  // Every page looked around in vain before: all of them start again.
  const allowed = () => { card.remove(); location.reload(); };

  go.addEventListener("click", async () => {
    if (now === "blocked") { invoke("lan_settings").catch(() => {}); return; }
    go.disabled = true;
    const got = await invoke("lan_ask").catch(() => "no");
    go.disabled = false;
    if (got === "ok") allowed();
    else say(got === "blocked" ? "blocked" : "ask");
  });
  async function look() {
    const ok = await invoke("lan_allowed").catch(() => true);
    if (!ok) { if (!now) say("ask"); } else if (now) allowed();
  }
  // Back from Android's settings, where it may have been turned on.
  document.addEventListener("visibilitychange", () => { if (!document.hidden && now) look(); });
  look();
})();
