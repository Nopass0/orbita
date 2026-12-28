#!/usr/bin/env python3
"""Verify compact document updates through the real, local V8 transport."""

import argparse
import json
from pathlib import Path

from check_v8_inspector import require
from check_v8_timing import FLUSH, LOOKUP, REPLY, URL, done, request, run


def mount_page():
    """Build a tree whose naive flat reply would exceed the 512 KiB mailbox."""
    rows, index = [], {}

    def add(parent, tag, attrs=(), text=""):
        key = len(rows) + 1
        rows.append([parent, [tag, attrs, 0], text, key])
        if tag != "#text":
            index.setdefault(":" + tag, []).append(key)
            for name, value in attrs:
                index.setdefault("[" + name, []).append(key)
                if name == "id":
                    index.setdefault("#" + value, []).append(key)
                if name == "class":
                    index.setdefault("." + value, []).append(key)
        while parent:
            rows[parent - 1][3] = key
            parent = rows[parent - 1][0]
        return key

    html = add(0, "html")
    head = add(html, "head")
    add(head, "style", text="i {color:green}")
    body = add(html, "body")
    main = add(body, "main")
    for _ in range(5400):
        add(main, "i", (("class", "repeated"), ("data-info", "same payload repeated on this very large page")))
        add(main, "#text", text="\n")
    host = add(add(body, "section"), "div", (("id", "target"),))
    add(add(host, "span", (("id", "light"),)), "#text", text="old")
    add(add(body, "p", (("id", "end"),)), "#text", text="tail")

    def message(parts):
        return (4, json.dumps(parts, separators=(",", ":")))

    steps = [(3, ""), message([0, None, URL, [390, 810, False, True, False, "en"], [], 0, True])]
    for start in range(0, len(rows), 1024):
        shapes, strings, data = [], [], []
        for parent, shape, text, last in rows[start:start + 1024]:
            if shape not in shapes:
                shapes.append(shape)
            if text not in strings:
                strings.append(text)
            data.extend([parent, shapes.index(shape), strings.index(text), last])
        steps.append(message([9, start + 1, shapes, strings, data]))
    steps.extend([message([10, len(rows), head, body, index]), (5, URL)])
    return steps, [main, body]


def check(worker):
    steps, siblings = mount_page()

    def render(script):
        wire = request(1, FLUSH, steps + [(0, script), (4, "[2]")]) + REPLY
        output = run(worker, wire)
        data = output[len(LOOKUP) + len(done(1)):]
        require(data and output == LOOKUP + done(1, data=data), "failed or oversized packed DOM reply")
        require(len(data) < 1024, "unexpected full DOM serialization")
        changed = json.loads(data)[0]["splice"]
        require(siblings in changed, "lost the untouched main subtree")
        return changed, len(data)

    styles, css_size = render("""
        document.head.firstChild.sheet.insertRule("p {color:blue}");
        const theme = new CSSStyleSheet({media:"screen"});
        theme.replaceSync("a {color:red}");
        document.adoptedStyleSheets = [theme];
    """)
    require([s[4] for s in styles if len(s) >= 5 and s[2] == "style"] ==
            ["p {color:blue}\ni {color:green}", "a {color:red}"], "missing edited or adopted rules")
    shadow, shadow_size = render("""
        const root = document.querySelector("#target").attachShadow({mode:"open"});
        root.innerHTML = "<em>icon</em><slot></slot>";
    """)
    slot = next(s[0] for s in shadow if len(s) >= 5 and s[2] == "slot")
    require(any(len(s) == 6 and s[1] == slot and s[2] == "span" and s[5] == 2 for s in shadow),
            "assigned node was not projected into its slot")
    require([s[4] for s in shadow if len(s) >= 5 and s[2] == "#text"] == ["icon", "old"],
            "shadow content missing or reordered")
    print(f"V8_PACKED_PASS nodes=10811 css_bytes={css_size} shadow_bytes={shadow_size}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    check(parser.parse_args().worker.resolve())
