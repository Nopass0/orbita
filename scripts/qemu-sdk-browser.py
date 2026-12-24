#!/usr/bin/env python3
"""Exercise the real guest browser against an isolated host web server."""
import argparse
import base64
import hashlib
import http.server
from pathlib import Path
import runpy
import subprocess
import threading
import time

ui = runpy.run_path(str(Path(__file__).with_name("qemu-workspaces.py")))
ROOT = Path(__file__).resolve().parent.parent
INDEX = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Путевой журнал</title>
<link rel="stylesheet" href="/journal.css">
<a href="/hidden" class="off" style="display:block">Hidden link</a>
<a href="/private" style="visibility:hidden">Invisible link</a>
<h1>Путевой журнал</h1>
<p>АЛЬПЫ  ·  ВЫПУСК 01</p>
<img src="/alpine.png" alt="Вечер в горах">
<h2>Выше облаков</h2>
<p>К вечеру ветер стих. За последним перевалом открылось озеро, а вдоль берега
тянулась узкая тропа к нашему приюту.</p>
<a href="/route">Открыть маршрут</a>
</html>"""
ROUTE = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Маршрут</title><h1>Дорога к озеру</h1>
<p>Поход займёт четыре часа. Первая остановка у старого моста.</p>
<ul><li>Станция</li><li>Перевал</li><li>Озеро</li></ul>
<a href="/">Вернуться к журналу</a></html>"""


# Deliberately exercise actual style inheritance and independent resource fetches.
STYLES = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Атлас выходного дня</title>
<link rel="stylesheet" href="/style/cards.css">
<main>
<div class="edition">ПУТЕВОЙ ЖУРНАЛ   /   02  —  ЗИМА</div>
<h1>Два дня на севере</h1>
<p class="intro">На электричке из города к озёрам и хвойным лесам.</p>
<div class="cards">
<section><div class="day">ДЕНЬ  01</div><h2>Озеро</h2>
<div>Вдоль берега до старого маяка. На закате лёд становится синим.</div></section>
<section><div class="day">ДЕНЬ  02</div><h2>Перевал</h2>
<div>Тропой через перевал к тихой станции у подножия горы.</div></section>
</div>
<nav><a data-status="private" href="/wrong">Hidden by stylesheet</a>
<a href="/style-ok">Посмотреть весь маршрут   →</a></nav>
</main><script>
const compact=matchMedia("(max-height: 500px)");
compact.addEventListener("change", async event => {
  if (!event.matches) return;
  const next=new URL("/compact", document.baseURI);
  next.searchParams.set("mode","narrow");
  const answer=await fetch(new Request(next));
  if ((await answer.clone().json()).matches)
    document.querySelector(".edition").textContent="МОБИЛЬНАЯ ВЕРСИЯ";
});
</script></html>"""
CARDS = """@import url('../tokens.css') screen;
body { background: var(--paper); color: #132e39; }
main { max-width: 854px; margin: 0 auto; padding: 32px 24px; }
.edition { color: #27655b; font-weight: 700; font-size: 13px; }
h1 { font-size: 44px; line-height: 1.2; font-weight: 700; }
.intro { color: #436068; font-size: 18px; }
.cards { display: grid; grid-template-columns: repeat(2, 1fr); gap: 20px; margin: 12px 0 26px; }
.cards > section { border-radius: 22px; padding: 24px; color: white;
                   background: var(--lagoon); font-size: 16px; line-height: 1.5; }
.cards > section:nth-child(even) { background-color: var(--ridge); }
.cards h2 { font-size: 28px; line-height: 1.2; }
.day { font-size: 12px; font-weight: 600; color: #e2ecff; }
@media screen and (max-height: 500px) {
  .cards > section:first-child { background-color:#824451; }
}
@media screen and (min-width: 20em) {
  nav > a[data-status="private"] { display: none !important; }
  nav a { color: #115a51; font-weight: 600; text-decoration: underline; }
}"""
TOKENS = ":root { --paper:#f5f7f4; --lagoon:#126561; --ridge:#31517e }"

MODULES = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Модули Орбиты</title>
<h1>Наблюдения на маршруте</h1>
<p id="status">Собираем данные</p>
<script>throw new Error('Демонстрация исключения')</script>
<script type="module" src="/scripts/observations.js"></script>
</html>"""
OBSERVATIONS = """
import {distance} from "./metrics.js";
const label = await Promise.resolve(distance(6, 7));
console.info("Расстояние", label);
console.warn("Дождитесь загрузки прогноза");
setTimeout(async () => {
  const {message} = await import("./weather.js");
  const status = document.querySelector("#status");
  status.textContent = label + " км · " + message;
  const link = document.createElement("a");
  link.href = "/measure-" + label;
  link.textContent = "Открыть сводку";
  document.body.append(link);
}, 420);
"""

COMPONENTS = """<!doctype html><html lang=ru><head><meta charset=utf-8>
<title>Прогноз</title><link rel=stylesheet href="/forecast.css"></head><body>
<h1>Прогноз на завтра</h1><orb-weather city="Самара">Получаем прогноз</orb-weather>
<script src="/not-approved.js"></script>
<script nonce="Ym91bmRlZA==" src="/station.js" id="station"></script>
<script nonce="Ym91bmRlZA==" src="/view.js" id="view" defer></script>
<script nonce="Ym91bmRlZA==" src="/sky.js" id="sky"></script>
<script nonce="Ym91bmRlZA==" src="/wind.js" id="wind"></script>
</body></html>"""
PARTS = {
    "/station.js": "const sequence=[document.currentScript.id]",
    "/sky.js": "sequence.push(document.currentScript.id)",
    "/wind.js": "sequence.push(document.currentScript.id)",
    "/view.js": """
      sequence.push(document.currentScript.id);
      const safe=trustedTypes.createPolicy("forecast",{createHTML:v=>v});
      customElements.define("orb-weather",class extends HTMLElement{
        connectedCallback(){
          this.innerHTML=safe.createHTML("<p>Ясно, ветер 4 м/с</p>");
          const link=document.createElement("a");
          link.textContent="Открыть карту · "+this.getAttribute("city");
          link.href="/forecast-"+sequence.join("-");
          this.append(link);
        }
      });
    """,
}

REACT = """<!doctype html><html><head><title>React</title></head>
<body><div id="root"></div>
<script src="/react.js"></script><script src="/react-dom.js"></script>
<script>
const e = React.createElement;
function Journal() {
  const [n, setN] = React.useState(6);
  async function load(event) {
    event.preventDefault();
    const response = await fetch('/counter');
    const data = await response.json();
    setN(value => value * data.factor);
  }
  return e('main', null, e('h1', null, 'React · ' + React.version),
    e('p', null, 'Журнал Орбиты'),
    n === 6 ? e('a', {href: '/cancelled', onClick:load}, 'Загрузить выпуск')
            : e('a', {href: '/mounted-' + n}, 'Открыть выпуск ' + n));
}
const root = ReactDOM.createRoot(document.getElementById('root'));
root.render(e(Journal));
</script></body></html>"""
LEGACY_SEARCH = """<!doctype html><html lang=ru>
<title>Поиск</title><body><form action="/search">
<input type="hidden" name="ie" value="windows-1251">
<input type="hidden" name="_charset_" value="old">
<input type="search" name="q" value="ось &amp; 1">
<button>Найти</button></form><script>
document.forms[0].onsubmit=()=>document.characterSet==="windows-1251";
</script></body></html>"""
PARALLEL = """<!doctype html><meta charset=utf-8><title>Parallel resources</title>
<link rel="stylesheet" href="/left.css"><link rel="stylesheet" href="/right.css">
<a id="bad" href="/css-wrong">Out of order</a>
<a id="keep" href="/wrong">Continue</a>
<script>const order = [];</script>
<script defer id="left" src="/left.js"></script>
<script defer id="right" src="/right.js"></script>
<script>document.addEventListener("DOMContentLoaded",()=>{
    if(order.join("/") === "left/right") document.querySelector("#keep").href="/parallel-ok";
});</script>"""
CANVAS = """<!doctype html><html lang="ru"><meta charset=utf-8>
<title>Наблюдения за звёздами</title>
<style>
body { background:#0f1d35; color:#d5e4ff; }
main { max-width:790px; margin:0 auto; padding:40px 24px; }
.label { color:#82b5fc; font-size:14px; font-weight:bold; }
h1 { color:white; font-size:40px; }
section { background:#162844; padding:22px; border-radius:18px; }
.note { color:#9ab8e1; }
a { color:#91d8eb; }
</style>
<main><div class="label">ОБСЕРВАТОРИЯ   /   01</div><h1>Пульс звезды</h1>
<p>Пример графика яркости. Наблюдение разбито на равные промежутки времени.</p>
<section><canvas width="336" height="128">No canvas</canvas>
<p class="note">Продолжительность наблюдения</p></section>
<p><a href="/wrong">Продолжить</a></p></main>
<script>
const ctx=document.querySelector("canvas").getContext("2d");
ctx.fillStyle="#162844";ctx.fillRect(0,0,336,128);
for(let i=0;i<32;i++) {
  const h=12+Math.round(87*Math.pow(Math.sin(i*.25),6));
  ctx.fillStyle=i<16 ? "#4cdeba" : "#99baf7";
  ctx.fillRect(10*i+8,114-h,6,h);
}
const note=document.querySelector(".note").firstChild;
note.appendData(" — 32 минуты");
const detached=document.implementation.createHTMLDocument("Offscreen");
detached.body.innerHTML="<span>Отчёт</span>";
const imported=document.importNode(detached.body.firstChild,true);
if(window instanceof Window && document.defaultView===window &&
   !detached.defaultView && detached.body.firstChild.ownerDocument===detached &&
   imported.ownerDocument===document && imported.textContent==="Отчёт" &&
   note instanceof CharacterData && ctx.getImageData(9,112,1,1).data[0]===76)
  document.querySelector("a").href="/canvas-ok";
</script></html>"""
HISTORY = """<!doctype html><meta charset=utf-8><title>Local route</title>
<button>Open a section</button><p id=label>Start</p>
<script>
history.replaceState({step:1}, "", "/history#start");
const label=document.querySelector("#label");
document.querySelector("button").onclick=()=>{
    history.pushState({step:2}, "", "/chapter#end");
    label.textContent=location.href;
};
let previous=false;
addEventListener("popstate",event=>{
    if(event.state.step===1 && location.hash==="#start") previous=true;
    if(previous && event.state.step===2 && location.pathname==="/chapter"){
        document.body.innerHTML="<a href='/history-ok'>Route restored</a>";
    }
});
</script>"""

ASSET_CSS = b".invisible { display: none }"
ASSET_JS = b"document.querySelector('#details').href='/asset-ok'"
FALLBACK = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Страница без сценариев</title><body>
<noscript><style>div,span,p{display:none}</style>
<meta content="30;url=/next?a=1&amp;b=2" http-equiv="refresh">
<div style="display:block">&#1053;&#1072;&#1078;&#1084;&#1080;&#1090;&#1077;
<a href="/next?a=1&amp;b=2">&#1079;&#1076;&#1077;&#1089;&#1100;</a>,
чтобы продолжить.</div></noscript><p><a href="/wrong">Неверная ссылка</a></p>
</body></html>"""
LIVE = """<!doctype html><html lang=ru><meta charset=utf-8>
<title>Живая страница</title><body>
<noscript><meta http-equiv="refresh" content="0;url=/wrong">
<a href="/wrong">Неактивно</a><script>window.inert=true</script></noscript>
<a href="/wrong">Продолжить</a><script id="run">
if(!window.inert && document.currentScript.id==="run" &&
    document.querySelector("noscript").children.length===0){
  const {port1,port2}=new MessageChannel(), stamp=[];
  port1.onmessage=e=>{
    stamp.push(e.data);
    Promise.resolve().then(()=>stamp.push("+"));
  };
  window.onmessage=e=>{
    if(e.source===self && e.origin===location.origin && e.data==="done" &&
        stamp.join("")==="1+2+") document.querySelector("a").href="/script-ok";
  };
  port2.postMessage(1);
  port2.postMessage(2);
  setTimeout(()=>postMessage("done",location.origin),0);
}
</script></body></html>"""


def integrity(data):
    return "sha384-" + base64.b64encode(hashlib.sha384(data).digest()).decode("ascii")


ASSETS = f"""<!doctype html><html lang=ru><meta charset=utf-8>
<title>Маршрутный знак</title>
<link rel=stylesheet href="/sign.css" integrity="{integrity(ASSET_CSS)}">
<h1>Маршрутный знак</h1>
<svg width="320" height="82" viewBox="0 0 320 82">
  <rect fill="#bc4d2c" width="320" height="82" rx="16"/>
  <path d="M 12 70 L 62 16 L 100 70 Z" fill="#eff3ef"/>
</svg>
<img src="/unused-small.png" srcset="/unused-small.png 160w, /chosen.png 440w">
<a class="invisible" href="/wrong">Hidden by verified CSS</a>
<a id="details" href="/wrong">Подробнее</a>
<script src="/sign.js" integrity="{integrity(ASSET_JS)}"></script>
<script src="/altered.js" integrity="{integrity(ASSET_JS)}"></script></html>"""


class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        self.server.connections[self.path] = self.client_address
        self.server.paths.append(self.path)
        path = self.path
        if path == "/movie.mp4":
            body = self.server.video_file.read_bytes()
            mime = "video/mp4"
        elif path == "/fallback":
            body, mime = FALLBACK.encode(), "text/html; charset=utf-8"
        elif path == "/next?a=1&b=2":
            body, mime = LIVE.encode(), "text/html; charset=utf-8"
        elif path == "/script-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/legacy":
            body, mime = LEGACY_SEARCH.encode("cp1251"), "text/html; charset=windows-1251"
        elif path.startswith("/search?"):
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/retry":
            if self.server.paths.count(path) == 1:
                # Close after the first fresh GET with no HTTP reply bytes.
                self.close_connection = True
                return
            body, mime = PARALLEL.encode(), "text/html; charset=utf-8"
        elif path in ("/left.js", "/right.js"):
            # Neither script can finish before the other connection arrives.
            # Deliberately deliver the second script first.
            try:
                self.server.pair.wait(timeout=7)
                if path == "/left.js":
                    time.sleep(.2)
                body = b"order.push(document.currentScript.id)"
            except threading.BrokenBarrierError:
                body = b"order.push('serial')"
            mime = "text/javascript"
        elif path in ("/left.css", "/right.css"):
            # The first response arrives last but the second rule must win.
            try:
                self.server.style_pair.wait(timeout=7)
                if path == "/left.css":
                    time.sleep(.2)
                    body = b"#keep {display:none} #bad {display:block}"
                else:
                    body = b"#keep {display:block} #bad {display:none}"
            except threading.BrokenBarrierError:
                body = b"#keep {display:none}"
            mime = "text/css"
        elif path == "/parallel-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/canvas":
            body, mime = CANVAS.encode(), "text/html; charset=utf-8"
        elif path == "/canvas-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/history":
            body, mime = HISTORY.encode(), "text/html; charset=utf-8"
        elif path == "/history-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/styles":
            body, mime = STYLES.encode(), "text/html; charset=utf-8"
        elif path == "/assets":
            body, mime = ASSETS.encode(), "text/html; charset=utf-8"
        elif path == "/sign.css":
            body, mime = ASSET_CSS, "text/css"
        elif path in ("/sign.js", "/altered.js"):
            body = ASSET_JS if path == "/sign.js" else ASSET_JS.replace(b"/asset-ok", b"/wrong")
            mime = "application/javascript"
        elif path == "/asset-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/style/cards.css":
            body, mime = CARDS.encode(), "text/css"
        elif path == "/tokens.css":
            # Brotli with one literal metablock, precomputed by node:zlib.
            assert "br" in self.headers.get("Accept-Encoding", "")
            assert len(TOKENS) == 60
            body, mime = b"\x8b\x1d\x80" + TOKENS.encode() + b"\x03", "text/css"
        elif path == "/compact?mode=narrow":
            body, mime = b'{"matches":true}', "application/json"
        elif path == "/style-ok":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/modules":
            body, mime = MODULES.encode(), "text/html; charset=utf-8"
        elif path == "/components":
            body, mime = COMPONENTS.encode(), "text/html; charset=utf-8"
        elif path in PARTS:
            body, mime = PARTS[path].encode(), "text/javascript"
        elif path == "/forecast.css":
            body, mime = b"body { color: #124754 }", "text/css"
        elif path == "/scripts/observations.js":
            body, mime = OBSERVATIONS.encode(), "text/javascript"
        elif path == "/scripts/metrics.js":
            body, mime = b"export function distance(k,m) { return k*m }", "text/javascript"
        elif path == "/scripts/weather.js":
            body, mime = 'export const message="Погода ясная";'.encode(), "application/javascript"
        elif path == "/measure-42":
            body, mime = ROUTE.encode(), "text/html; charset=utf-8"
        elif path == "/react":
            body, mime = REACT.encode(), "text/html"
        elif path == "/journal.css":
            body, mime = b".off, #gone { display: none !important }", "text/css"
        elif path == "/counter":
            body, mime = b'{"factor":7}', "application/json"
        elif path in ("/react.js", "/react-dom.js") and self.server.react:
            library = path[1:-3]
            body = (self.server.react / library / "umd" / f"{library}.production.min.js").read_bytes()
            mime = "application/javascript"
        elif path in ("/alpine.png", "/chosen.png"):
            body = (ROOT / "assets/wallpapers/previews/alpine.png").read_bytes()
            mime = "image/png"
        else:
            body = (ROUTE if path == "/route" else INDEX).encode()
            mime = "text/html; charset=utf-8"
        self.send_response(200)
        if path == "/components":
            self.send_header("Content-Security-Policy",
                             "script-src 'nonce-Ym91bmRlZA==' 'strict-dynamic'; "
                             "require-trusted-types-for 'script'; object-src 'none'")
        if path == "/tokens.css":
            self.send_header("Content-Encoding", "br")
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        if path in ("/journal.css", "/alpine.png"):
            self.send_header("Cache-Control", "public, max-age=120")
        self.end_headers()
        self.wfile.write(body)
        self.server.completed.add(path)


def navigation_busy(w, rgb):
    """Detect the Orbit-blue loading stripe of the stock 100% test window."""
    row = rgb[(194*w+356)*3:(194*w+1505)*3]
    return 3 <= row.count(bytes.fromhex("2f5fe8")) <= 375


def exercise(qmp, server, serial, out):
    def keys(*codes):
        qmp.call("send-key", keys=[{"type": "qcode", "data": c} for c in codes],
                 **{"hold-time": 35})
        time.sleep(.135)

    def enter(text):
        for c in text:
            keys(*ui["KEYS"].get(c, ("shift", "semicolon") if c == ":" else (c,)))
        keys("ret")

    def wait(marker):
        return ui["wait_for"](serial, 35, lambda log: marker in log, marker)

    def shot(name):
        time.sleep(.95)
        path = (out / (name + ".ppm")).resolve()
        until = time.monotonic() + 20
        while True:
            qmp.call("screendump", filename=str(path))
            w, h, rgb = ui["read_ppm"](path)
            assert (w, h) == (1920, 1080)
            # A request can reach the server before the new page is painted.
            # Never send Tab/Enter to the old document during a slow render.
            if not navigation_busy(w, rgb):
                break
            ui["media"]["parallel"]["helpers"]["check_panic"](ui["read_serial"](serial))
            assert time.monotonic() < until, ("navigation still pending", name)
            time.sleep(.3)
        return b"".join(rgb[(row*w+440)*3:(row*w+1440)*3] for row in range(205, 790))

    def received(path, name):
        until = time.monotonic() + 20
        while path not in server.completed and time.monotonic() < until:
            ui["media"]["parallel"]["helpers"]["check_panic"](ui["read_serial"](serial))
            time.sleep(.2)
        frame = shot(name)
        assert path in server.completed, (path, server.paths, server.completed)
        return frame

    wait("gui timings backend=gop")
    keys("ctrl", "alt", "t")
    wait("desktop: builtin terminal opened window=")
    time.sleep(.7)
    enter(f"bg browser http://10.0.2.2:{server.server_port}/")
    wait("desktop: workspace browser pid=")
    first = received("/alpine.png", "reader")
    assert "/journal.css" in server.paths, "linked CSS did not load"
    keys("f12")
    panel = shot("inspector")
    assert ui["changed"](first, panel) > 3000, "F12 did not open the inspector"
    keys("f12")
    time.sleep(.6)
    keys("tab")
    keys("ret")
    second = received("/route", "route")
    assert not set(server.paths).intersection(("/hidden", "/private")), "CSS-hidden links received focus"
    assert ui["changed"](first, second) > 3000, "link did not change document"
    keys("alt", "left")
    third = shot("back")
    assert ui["changed"](third, second) > 3000, "Back did not change document"
    assert server.paths.count("/journal.css") == 1, "fresh stylesheet was reloaded"
    keys("ctrl", "d")
    time.sleep(.5)
    keys("ctrl", "b")
    fourth = shot("bookmarks")
    assert ui["changed"](third, fourth) > 3000, "bookmarks did not open"
    if server.fallback:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/fallback")
        received("/fallback", "fallback")
        keys("tab")
        keys("ret")
        received("/next?a=1&b=2", "fallback-active")
        keys("tab")
        keys("ret")
        received("/script-ok", "fallback-done")
        assert "/wrong" not in server.paths, "a noscript subtree leaked into the active DOM"
        print("Fallback, HTML entities, active noscript, currentScript and message ordering passed")
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/legacy")
        received("/legacy", "legacy")
        keys("tab")
        keys("ret")
        received("/search?ie=UTF-8&_charset_=UTF-8&q=%D0%BE%D1%81%D1%8C+%26+1", "search-ok")
        print("Legacy document, UTF-8 form data and input encoding passed")
    if server.parallel:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/retry")
        received("/left.js", "parallel-js")
        received("/left.css", "parallel")
        assert "/right.js" in server.completed
        assert "/right.css" in server.completed
        assert server.paths.count("/retry") == 2, server.paths
        for kind, barrier in [("css", server.style_pair), ("js", server.pair)]:
            left, right = f"/left.{kind}", f"/right.{kind}"
            assert not barrier.broken
            assert server.paths.count(left) == server.paths.count(right) == 1, server.paths
            assert server.connections[left] != server.connections[right]
        keys("tab")
        keys("ret")
        received("/parallel-ok", "parallel-ok")
        assert "/wrong" not in server.paths and "/css-wrong" not in server.paths
        print("Retry before first byte, concurrent GET, CSS cascade and deferred script order passed")
    if server.canvas:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/canvas")
        frame = received("/canvas", "canvas")
        for color in ("4cdeba", "99baf7"):
            assert frame.count(bytes.fromhex(color)) > 40, ("canvas paint missing", color)
        keys("tab")
        keys("ret")
        received("/canvas-ok", "canvas-ok")
        assert "/wrong" not in server.paths
        print("Canvas 2D pixel reads, typed character data and actual GOP output passed")
    if server.history:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/history")
        received("/history", "history")
        keys("tab")
        keys("ret")
        shot("history-pushed")
        keys("alt", "left")
        shot("history-back")
        keys("alt", "right")
        shot("history-forward")
        keys("tab")
        keys("ret")
        received("/history-ok", "history-ok")
        assert "/chapter" not in server.paths
        assert server.paths.count("/history") == 1
        print("History, location and back/forward navigation passed without reloading")
    if server.styles:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/styles")
        styled = received("/tokens.css", "styles")
        # Require both independently selected backgrounds on the same row.
        # Search solid interior spans so font rasterization is irrelevant.
        def interior(frame, color):
            mark = bytes.fromhex(color) * 20
            return [(i, row.find(mark) // 3) for i in range(585)
                    if mark in (row := frame[i*3000:(i+1)*3000])]
        left = dict(interior(styled, "126561"))
        right = dict(interior(styled, "31517e"))
        shared = [y for y in left.keys() & right.keys() if left[y] + 120 < right[y]]
        assert len(shared) >= 50, ("style columns missing", len(left), len(right), len(shared))
        keys("f9")
        plain = shot("styles-reader")
        assert len(interior(plain, "126561")) < 5, "F9 did not disable web paint"
        keys("f9")
        restored = shot("styles-restored")
        assert len(interior(restored, "31517e")) >= 50, "F9 did not restore styles"
        keys("f12")
        compact = received("/compact?mode=narrow", "styles-compact")
        assert len(interior(compact, "824451")) >= 50, "CSS did not switch on inspector resize"
        keys("f12")
        expanded = shot("styles-wide")
        assert len(interior(expanded, "126561")) >= 50, "CSS did not restore after inspector resize"
        if server.zoom:
            # Measure a card edge rather than the transient zoom badge.
            # The centered 854 CSS px article grows to 939 px at 110%.
            normal_x = min(x for _, x in interior(expanded, "126561"))
            keys("ctrl", "equal")
            zoomed = shot("styles-zoom")
            zoom_x = min(x for _, x in interior(zoomed, "126561"))
            assert zoom_x < normal_x - 24, ("Ctrl+= did not enlarge the page", normal_x, zoom_x)
            keys("ctrl", "minus")
            smaller = shot("styles-reset")
            restored_x = min(x for _, x in interior(smaller, "126561"))
            assert abs(restored_x - normal_x) <= 2, ("Ctrl+- did not reduce the page", restored_x)
            print("Physical Ctrl+= and Ctrl+- restored article geometry")
        assert server.paths.count("/compact?mode=narrow") == 1
        assert server.paths.count("/style/cards.css") == server.paths.count("/tokens.css") == 1
        peers = {server.connections[path] for path in ("/styles", "/style/cards.css", "/tokens.css")}
        assert len(peers) == 1, ("HTTP/1.1 reuse failed", peers)
        keys("tab")
        keys("ret")
        received("/style-ok", "styles-link")
        assert "/wrong" not in server.paths
        print("HTTP/1.1 reuse, Brotli CSS @import, grid, responsive viewport, reader toggle and keyboard focus passed")
    if server.assets:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/assets")
        assets = received("/chosen.png", "assets")
        assert "/unused-small.png" not in server.paths
        assert bytes.fromhex("bc4d2c") * 30 in assets, "inline SVG was not rasterized"
        assert all(path in server.paths for path in ["/sign.js", "/altered.js", "/sign.css"])
        keys("tab")
        keys("ret")
        received("/asset-ok", "asset-link")
        assert "/wrong" not in server.paths
        print("Inline SVG, srcset and integrity checks for CSS, JS and altered JS passed")
    if server.components:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/components")
        received("/forecast.css", "component")
        assert "/not-approved.js" not in server.paths
        assert [p for p in server.paths if p in PARTS] == [
            "/station.js", "/sky.js", "/wind.js", "/view.js"
        ]
        keys("tab")
        keys("ret")
        received("/forecast-station-sky-wind-view", "component-link")
        print("CSP, Trusted Types, custom elements, currentScript and defer passed")
    if server.modules:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/modules")
        active = received("/scripts/weather.js", "modules")
        assert server.paths.count("/scripts/metrics.js") == 1
        keys("ctrl", "shift", "j")
        console = shot("console")
        assert ui["changed"](active, console) > 3000, "console shortcut did not open tools"
        keys("f12")
        time.sleep(.6)
        keys("tab")
        keys("ret")
        received("/measure-42", "modules-link")
        print("QuickJS static and dynamic imports, timer, console and DOM navigation passed")
    if server.react:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/react")
        received("/react-dom.js", "react-initial")
        initial = shot("react")
        keys("tab")
        keys("ret")
        counter = received("/counter", "react-state")
        assert "/cancelled" not in server.paths, "preventDefault did not stop navigation"
        assert ui["changed"](initial, counter) > 300, "setState did not redraw the link"
        keys("tab")
        keys("ret")
        received("/mounted-42", "mounted")
        print("ReactDOM click, preventDefault, fetch, JSON, setState and updated navigation passed")
    if server.video:
        keys("ctrl", "l")
        enter(f"http://10.0.2.2:{server.server_port}/movie.mp4")
        received("/movie.mp4", "movie")
        time.sleep(2)
        shot("download")
        keys("tab")
        keys("ret")
        time.sleep(2)
        shot("movie-window")
        wait("desktop: native window opened video pid=")
        keys("ctrl", "w")
        wait("desktop job video exit=0")
        time.sleep(.7)
    keys("ctrl", "w")
    log = wait("desktop job browser exit=0")
    assert log.count("UEFI entry reached") == 1 and "exit=139" not in log
    print("browser HTTP, PNG, link, Back, bookmarks and close passed", server.paths)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--serial", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--react", type=Path, help="node_modules containing React and ReactDOM 18")
    parser.add_argument("--modules", action="store_true", help="verify modules, timer and console")
    parser.add_argument("--components", action="store_true", help="exercise custom elements and CSP")
    parser.add_argument("--fallback", action="store_true", help="verify noscript and fallback links")
    parser.add_argument("--parallel", action="store_true", help="verify early retry and overlapping CSS and JS GETs")
    parser.add_argument("--history", action="store_true", help="verify same-document navigation")
    parser.add_argument("--canvas", action="store_true", help="verify rasterized Canvas 2D pixels and text mutations")
    parser.add_argument("--assets", action="store_true", help="verify SVG, responsive images and SRI")
    parser.add_argument("--styles", action="store_true", help="verify CSS layout and reader toggle")
    parser.add_argument("--zoom", action="store_true", help="also check Ctrl+= and Ctrl+- in the page")
    parser.add_argument("--video", action="store_true", help="exercise MP4 handoff to the player")
    parser.add_argument("--video-file", type=Path, default=ROOT / "apps/video/assets/orbit.mp4",
                        help="MP4 to serve when --video is specified")
    parser.add_argument("--qemu", nargs=argparse.REMAINDER, required=True)
    args = parser.parse_args()
    args.output.mkdir(exist_ok=True, parents=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        server.paths = []
        server.connections = {}
        server.react = args.react
        server.video = args.video
        server.video_file = args.video_file
        server.styles = args.styles or args.zoom
        server.zoom = args.zoom
        server.modules = args.modules
        server.components = args.components
        server.fallback = args.fallback
        server.parallel = args.parallel
        server.history = args.history
        server.canvas = args.canvas
        server.completed = set()
        server.pair = threading.Barrier(2)
        server.style_pair = threading.Barrier(2)
        server.assets = args.assets
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen([*args.qemu, "-qmp", "stdio"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
                try:
                    exercise(ui["Qmp"](proc.stdout, proc.stdin), server, args.serial, args.output)
                finally:
                    proc.terminate()
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
