#!/usr/bin/env python3
"""Exercise native static layout on a fixture or opt-in public pages.

Public mode requests only the named entry page and up to four stylesheet
links. No redirects, cookies, logins, artwork, JS, player, video or sound.
Files are temporary and are never executable. HTTP failures are errors,
not a reason to substitute a fixture or a different proxy.
"""
import argparse
import json
import os
from html.parser import HTMLParser
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from urllib import error, parse, request

ROOT = Path(__file__).resolve().parents[1]
LOCAL = ROOT / "scripts/fixtures/web"
TARGETS = {
    "youtube": ("www.youtube.com", "m.youtube.com", "www.ytimg.com"),
    "twitch": ("www.twitch.tv", "m.twitch.tv", "static.twitchcdn.net"),
    "github": ("github.com", "github.com", "github.githubassets.com"),
    "pypi": ("pypi.org", "pypi.org"),
    "sponsors": ("pypi.org", "pypi.org"),
    "crates": ("crates.io", "crates.io"),
}
ENTRY = {"github": "/rust-lang/rust", "pypi": "/project/requests/", "sponsors": "/sponsors/"}
# Retain the original media pair. An unavailable host never gets a fallback.
PAIRS = {"both": ("youtube", "twitch"), "developer": ("github", "pypi", "crates")}
TEST = "apps::browser::integration::compat::static_replay"
CAP = 2 * 1024 * 1024
VIEWS = ((1100, 700), (390, 810), (930, 390))


class NoRedirect(request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.hrefs = []

    def handle_starttag(self, tag, attrs):
        if tag != "link" or len(self.hrefs) >= 4:
            return
        fields = dict(attrs)
        if (not fields.get("href") or "disabled" in fields
                or (fields.get("type") or "text/css").lower() != "text/css"
                or "stylesheet" not in (fields.get("rel") or "").lower().split()
                or (fields.get("crossorigin") or "").lower() == "use-credentials"):
            return
        self.hrefs.append(fields["href"])


def style_url(base, href, hosts):
    if len(href) > 2048 or "\\" in href or any(ord(c) < 32 for c in href):
        return None
    try:
        url = parse.urljoin(base, href)
        parts = parse.urlsplit(url)
    except ValueError:
        return None
    if (parts.scheme != "https" or parts.netloc not in hosts or parts.query
            or parts.fragment or not parts.path.endswith(".css")
            or not parts.path.isascii() or "%" in parts.path):
        return None
    return url


def get(url, mobile, mime, origin=None, *, language="ru", timings=None):
    device = "Mobile" if mobile else "Desktop"
    headers = {
        "User-Agent": f"Mozilla/5.0 (Orbita OS; {device}) OrbitaWeb/1.0 Orbita/1.0",
        "Accept": mime,
        "Accept-Language": language,
        "Accept-Encoding": "identity",
        "Sec-CH-UA": '"Orbita";v="1"',
        "Sec-CH-UA-Mobile": "?1" if mobile else "?0",
        "Sec-CH-UA-Platform": '"Orbita"',
    }
    if origin is not None:
        headers["Origin"] = origin
    req = request.Request(url, headers=headers)
    opener = request.build_opener(NoRedirect)
    started = time.perf_counter_ns()
    with opener.open(req, timeout=15) as reply:
        headers_ready = time.perf_counter_ns()
        if reply.status != 200 or reply.headers.get_content_type() != mime:
            raise ValueError(f"expected HTTP 200 and {mime}")
        if reply.headers.get("Content-Encoding", "identity").lower() != "identity":
            raise ValueError("unexpected content encoding")
        if origin and reply.headers.get_all("Access-Control-Allow-Origin") not in ([origin], ["*"]):
            raise ValueError("stylesheet has no valid CORS grant")
        limit = CAP if mime == "text/html" else CAP // 8
        read_started = time.perf_counter_ns()
        data = reply.read(limit + 1)
        finished = time.perf_counter_ns()
        if not 0 < len(data) <= limit:
            raise ValueError(f"{mime} exceeds native limit or is empty")
        if timings is not None:
            timings.append((mime, len(data), headers_ready - started, finished - read_started))
        return data


def page(name, mobile, language="ru", timings=None):
    if name == "grid":
        site = "https://grid.example/"
        yield site, (LOCAL / "grid.html").read_bytes()
        yield site + "grid.css", (LOCAL / "grid.css").read_bytes()
        return
    if name == "fixture":
        site = "https://source.example/"
        yield site, (LOCAL / "index.html").read_bytes()
        yield site + "garden.css", (LOCAL / "garden.css").read_bytes()
        return
    hosts = TARGETS[name]
    origin = "https://" + hosts[int(mobile)]
    base = origin + ENTRY.get(name, "/")
    options = {"language": language}
    if timings is not None:
        options["timings"] = timings
    html = get(base, mobile, "text/html", **options)
    yield base, html
    links = Links()
    links.feed(html.decode("utf-8", errors="replace"))
    attempted = set()
    loaded = 0
    for href in links.hrefs:
        url = style_url(base, href, hosts)
        if url and url not in attempted:
            attempted.add(url)
            try:
                cors = None if url.startswith(origin + "/") else origin
                body = get(url, mobile, "text/css", cors, **options)
                loaded += 1
                yield url, body
            except (ValueError, OSError) as exc:
                print(f"  stylesheet unavailable: {exception_text(exc)}")
    if attempted and not loaded:
        raise ValueError("all selected stylesheets were unavailable")


def pypi_sources(phone):
    """Keep original HTML and CSS bytes. Only same-origin relative links may map to the guest."""
    files = list(page("pypi", phone))
    url, html = files[0]
    if url != "https://pypi.org/project/requests/" or b"<base" in html.lower():
        raise RuntimeError("expected Requests without a base URL override")
    links = Links()
    links.feed(html.decode("utf-8"))
    # Avoid quietly painting an unstyled document if the upstream site or
    # policy changes. Neither the HTML nor the sheets are written to disk.
    if len(files) != 5 or len(links.hrefs) != 4:
        raise RuntimeError("expected four public stylesheets from pypi.org")
    sources = {"/project/requests/": ("text/html; charset=utf-8", html)}
    for link, (address, css) in zip(links.hrefs, files[1:]):
        if (not link.startswith("/static/css/") or address != "https://pypi.org" + link
                or b"@import" in css.lower()):
            raise RuntimeError("stylesheet is not a self-contained relative PyPI asset")
        sources[link] = ("text/css", css)
    print(f"Collected {len(html)} HTML bytes and {sum(len(item[1]) for item in files[1:])} CSS bytes")
    return sources


def exception_text(exc):
    if isinstance(exc, error.HTTPError):
        return f"HTTP {exc.code}"
    if isinstance(exc, error.URLError):
        return str(exc.reason)[:160]
    return str(exc)[:160]


def save_views(source, output, name, mobile):
    """Keep only the three native raster outputs, never the fetched source."""
    profile = "mobile" if mobile else "desktop"
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output, prefix=".web-paint-") as stage:
        prepared = []
        for width, height in VIEWS:
            raster = source / f"page-{width}x{height}.ppm"
            header = f"P6\n{width} {height}\n255\n".encode("ascii")
            if raster.stat().st_size != len(header) + 3 * width * height:
                raise ValueError(f"unexpected image size in {raster.name}")
            data = raster.read_bytes()
            if not data.startswith(header):
                raise ValueError(f"unexpected image header in {raster.name}")
            path = Path(stage) / f"{name}-{profile}-{width}x{height}.ppm"
            path.write_bytes(data)
            prepared.append(path)
        for path in prepared:
            path.replace(output / path.name)
            print(f"Saved {output / path.name}")


def replay(name, mobile, binary, paint=None, language="ru", samples=0):
    args = ([str(binary.resolve())] if binary else
            ["cargo", "test", "--locked", "-p", "orbita-ui", "--lib", "--"])
    with tempfile.TemporaryDirectory(prefix="orbita-web-") as root:
        target = Path(root)
        urls = []
        timings = [] if samples else None
        for i, (url, body) in enumerate(page(name, mobile, language, timings)):
            (target / str(i)).write_bytes(body)
            urls.append(url)
        for i, (mime, size, headers, read) in enumerate(timings or (), 1):
            print(f"Host HTTPS {i} {mime} {size} bytes, open to headers {headers} ns, body read {read} ns")
        (target / "urls.json").write_text(json.dumps(urls))
        env = dict(os.environ, ORBITA_STATIC_SITE=str(target), ORBITA_STATIC_SAMPLES=str(samples))
        if paint is not None:
            env["ORBITA_STATIC_PAINT"] = "1"
        env.setdefault("CARGO_BUILD_JOBS", "1")
        env.setdefault("CARGO_INCREMENTAL", "0")
        result = subprocess.run(args + ["--exact", TEST, "--ignored", "--nocapture"],
                                cwd=ROOT, env=env, check=False, stdout=subprocess.PIPE,
                                text=True, errors="replace")
        print(result.stdout, end="")
        if result.returncode == 0 and "test result: ok. 1 passed;" not in result.stdout:
            print("No static replay test in this build", file=sys.stderr)
            return False
        expected = {
            "decode document bytes": 1,
            "parse HTML into DOM": 1,
            "compile complete CSS": 1,
            "apply CSS and build boxes": len(VIEWS),
            "measure text and reflow": len(VIEWS),
            "forced CSS/layout": len(VIEWS),
        }
        if result.returncode == 0 and samples and any(
                result.stdout.count(f"{phase}, {samples} samples,") != count
                for phase, count in expected.items()):
            print("Rebuild orbita-ui host tests to enable --samples", file=sys.stderr)
            return False
        if result.returncode == 0 and paint is not None:
            save_views(target, paint, name if language == "ru" else f"{name}-{language}", mobile)
        return result.returncode == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--public", choices=(*TARGETS, *PAIRS),
                        help="opt in to public HTTPS using the configured network")
    source.add_argument("--fixture", choices=("garden", "grid"), default="garden",
                        help="offline page to render (default: garden)")
    parser.add_argument("--samples", type=int, default=0, metavar="N",
                        help="profile HTTPS once and repeat parsing and each layout N times (1-31)")
    parser.add_argument("--binary", type=Path, help="existing orbita-ui test executable")
    parser.add_argument("--paint", type=Path, metavar="DIR",
                        help="save native PPM renders at three viewport sizes for each profile")
    parser.add_argument("--language", choices=("ru", "en"), default="ru",
                        help="send this Accept-Language on the page and its stylesheets")
    args = parser.parse_args()
    if not 0 <= args.samples <= 31:
        parser.error("--samples must be between 0 and 31")
    fixture = "fixture" if args.fixture == "garden" else args.fixture
    targets = PAIRS.get(args.public, (args.public or fixture,))
    passed = True
    for name in targets:
        for mobile in ((False, True) if args.public else (False,)):
            profile = "mobile" if mobile else "desktop"
            print(f"Static layout only, {name} ({profile}, {args.language})", flush=True)
            try:
                passed &= replay(name, mobile, args.binary, args.paint, args.language, args.samples)
            except (ValueError, OSError) as exc:
                print(f"  unavailable: {exception_text(exc)}", flush=True)
                passed = False
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
