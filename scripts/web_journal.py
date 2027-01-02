"""Validate only the known loopback requests without publishing guest strings."""
import re


def require_worker(article):
    """Never accept a V8 recording that skipped the local worker round trip."""
    marker = b"const workerRequired = false;"
    if article.count(marker) != 1 or article.count(b"workerRequired ? stationWorker(report)") != 1:
        raise ValueError("missing dedicated worker test in the journal")
    return article.replace(marker, b"const workerRequired = true;")


def _row(line, base, path, status, mime):
    error = " ERROR" if status >= 400 else ""
    prefix = re.escape(f"GET Fetch {base}/{path} HTTP {status} ")
    pattern = prefix + rf"(\d+) B{error} Content-Type={re.escape(mime)}"
    result = re.fullmatch(pattern + r"(?: Content-Length=(\d+))?(?: \d+ ms)?", line, re.ASCII)
    # The three controlled responses are not compressed, and the paths are
    # known. No query parameters or arbitrary headers belong in these lines.
    if not result or (result[2] is not None and result[2] != result[1]):
        raise RuntimeError(f"unexpected diagnostic record for {path}")
    return int(result[1])


def verify_warnings(log):
    """Two synthetic failures, one from the server and one before dispatch."""
    expected = {
        "Tide forecast 404",
        "Fetch/XHR blocked before send - unrecognized header, restricted field",
    }
    for row in log.splitlines(keepends=True):
        match = re.fullmatch(r"[0-9]+ ms \[warn\] (.+)\n", row)
        if not match or match[1] not in expected:
            raise RuntimeError("unexpected console export")
        expected.remove(match[1])
    if expected:
        raise RuntimeError("incomplete console export")


def verify_errors(log, base):
    """The 4xx group includes exactly one sanitized error on this page."""
    if not log.endswith("\n") or log.count("\n") != 1:
        raise RuntimeError("expected a single HTTP error")
    _row(log[:-1], base, "tide", 404, "text/html")


def verify_fetch_order(log, base):
    """Validate the exported byte ordering against the uncompressed fixture."""
    if not log.endswith("\n") or log.count("\n") != 3:
        raise RuntimeError("expected three completed Fetch requests")
    first, second, third = log[:-1].split("\n")
    large = _row(first, base, "tide", 404, "text/html")
    report = _row(second, base, "report", 200, "application/json")
    ready = _row(third, base, "ready", 200, "text/plain")
    if not (large > report > ready and report == len(b'{"wind":13}') and ready == len(b"ok")):
        raise RuntimeError("wrong decoded byte order")
