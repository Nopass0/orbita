#!/usr/bin/env python3
"""Compare the Rust URI value parser against public java.net.URI operations.

Runs offline. Inputs are arbitrary text, never destinations for requests.
Requires rustc (edition 2024) and a JDK 17+ java source launcher.
"""
from itertools import product
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]
PARSER = ROOT / "crates/orbita-apk/src/activity/java_uri/parser.rs"

JAVA = r"""
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.util.HexFormat;

public class Compare {
    private static String show(URI u) {
        int server = 1;
        try { u.parseServerAuthority(); }
        catch (URISyntaxException e) { server = 0; }
        StringBuilder out = new StringBuilder();
        out.append(u.isAbsolute() ? 1 : 0).append(u.isOpaque() ? 1 : 0)
           .append(server).append(':').append(u.getPort());
        for (String part : new String[] { u.toString(), u.getScheme(), u.getHost(),
            u.getRawAuthority(), u.getAuthority(), u.getRawUserInfo(), u.getUserInfo(),
            u.getRawPath(), u.getPath(), u.getRawQuery(), u.getQuery(), u.getRawFragment(),
            u.getFragment(), u.getRawSchemeSpecificPart(), u.getSchemeSpecificPart() }) {
            out.append(':').append(part == null ? "-" :
                    HexFormat.of().formatHex(part.getBytes(StandardCharsets.UTF_8)));
        }
        return out.append(':').append(u.hashCode()).toString();
    }

    private static String selected(URI base, URI other, URI result) {
        return (result == base ? "base " : result == other ? "other " : "new ") + show(result);
    }

    private static URI parse(String text) throws URISyntaxException {
        return new URI(new String(HexFormat.of().parseHex(text), StandardCharsets.UTF_8));
    }

    public static void main(String[] args) throws Exception {
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
        for (String line; (line = in.readLine()) != null;) {
            String[] pair = line.split("\t", -1);
            try {
                URI base = parse(pair[0]);
                if (pair.length == 1) {
                    System.out.println(show(base));
                } else {
                    URI other = parse(pair[1]);
                    System.out.println(selected(base, other, base.normalize()) + "|" +
                        selected(base, other, base.resolve(other)) + "|" +
                        selected(base, other, base.relativize(other)) + "|" +
                        base.compareTo(other) + ":" + (base.equals(other) ? 1 : 0));
                }
            }
            catch (URISyntaxException e) { System.out.println("!"); }
        }
    }
}
"""

RUST = r"""
extern crate alloc;
use std::io::BufRead;
#[derive(Clone, Copy)]
enum Component { Full, Scheme, Host, Authority, UserInfo, Path, Query, Fragment, SchemeSpecific }
mod parser;
mod paths;
mod ordering;
use paths::Selection;
use parser::*;
use Component::*;

fn show(u: &Uri) {
    print!("{}{}{}:{}", u8::from(u.absolute()), u8::from(u.opaque()),
           u8::from(u.server()), u.port());
    for part in [Full, Scheme, Host, Authority, UserInfo, Path, Query, Fragment, SchemeSpecific] {
        let raw = u.raw(part);
        for decoded in [false, true] {
            if decoded && matches!(part, Full | Scheme | Host) { continue; }
            print!(":");
            if let Some(s) = raw {
                let value = if decoded { decode(s, part) } else { s.into() };
                for byte in value.bytes() { print!("{byte:02x}"); }
            } else { print!("-"); }
        }
    }
    print!(":{}", u.java_hash());
}

fn parse(hex: &str) -> Result<Uri, Syntax> {
    let input = String::from_utf8((0..hex.len()).step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i+2], 16).unwrap()).collect()).unwrap();
    Uri::parse(&input)
}

fn selected(base: &Uri, other: &Uri, result: Option<Selection>) {
    match result.unwrap() {
        Selection::Base => { print!("base "); show(base); }
        Selection::Other => { print!("other "); show(other); }
        Selection::New(value) => { print!("new "); show(&value); }
    }
}

fn main() {
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut pair = line.split('\t');
        let Ok(base) = parse(pair.next().unwrap()) else { println!("!"); continue };
        if let Some(hex) = pair.next() {
            let Ok(other) = parse(hex) else { println!("!"); continue };
            selected(&base, &other, base.normalize());
            print!("|");
            selected(&base, &other, base.resolve(&other));
            print!("|");
            selected(&base, &other, base.relativize(&other));
            let comparison = base.compare(&other);
            print!("|{}:{}", comparison, u8::from(comparison == 0));
        } else {
            show(&base);
        }
        println!();
    }
}
"""


def corpus():
    cases = [
        "", ":", "/", "//", "///", "///?", "//#", "?a#b", "?", "#", "a:b", "a:#f",
        "a://", "a://?", "//:?/", "a:b:c?x#frag", "http://?", "a:?q", "a:/", "a:///b",
        "file:///x%20y", "mailto:me@example.com?subject=%41+%42#x", "urn:uuid:a%3ab",
        "https://www.youtube.com/watch?v=KkFjW7lU6YM&t=1m", "https://youtu.be/abc?a=%2F%3D",
        "https://user:pass%20word@M.YouTube.com:443/@example%3F?q=%F0%9F%98%80#lo%23",
        "http://www.youtube.com@other.example/abc", "//youtube.com%40example.com/a",
        "https://домен.рф/тест:путь?поиск=видео#кадр", "https://[2001:db8::1]:8001/a",
        "not\nvalid", "abc?qs=foo:90", "a/b:3", "first:second//text",
    ]
    parts = ["", "abc", ".A", "7", "a+", "a+b-c.D", "a%20", "1.2", "a_b", "задача"]
    cases.extend(f"{a}:{b}" for a, b in product(parts, ["a", "", "#", "/", "/?x", "//x", "//x/"]))
    hosts = ["a", "example.com", "localhost", ".foo", "foo..bar", "-host", "host-",
             "u_v", "example.123", "123", "123.", "1.2", "x.1abc", "x.a1", "0.0.0.0",
             "001.02.003.0", "127.0.0.256", "255.255.255.255.", "1.2.3.4.5",
             "youtube.com@other.example", "x%41", "x%4", "a+b", "", "[::1]", "[]", "[a]",
             "[::ffff:10.000.1.2]", "[::%1]", "[::1%25eth0]", "[::1%eth-1]", "[1:2:3:::4]",
             "[::ffff:192.168.128.1]", "[::1%eth_0]", "[fe80::3%]", "name[::1]", "домен.рф"]
    ports = ["", ":", ":0", ":443", ":65536", ":-1", ":x", ":2147483647", ":2147483648"]
    for user, host, port, suffix in product(["", "@", "a:%40@", "u@@", "x%2@"],
                                            hosts, ports, ["", "/a?x=y#"]):
        cases.append(f"https://{user}{host}{port}{suffix}")
    chars = [chr(i) for i in range(256)] + [
        "\u2000", "\u200b", "\u2028", "\u3000", "\ufeff", "😀", "а", "%", "%4", "%g0", "%0g",
        "%20", "%2f", "%23", "%3F", "%00", "%F0%9f%98%80", "%ED%A0%80", "%c0%80", "%FF",
        "%f4%90%80", "%C2%41", "%E2%82%A0", "%25%20%25", "[%41]", "[%af]%42", "x%20a+%2B",
    ]
    for char in chars:
        cases.extend(f"a{char}b" if not prefix else f"{prefix}a{char}b"
                     for prefix in ["", "a:", "?", "#", "mailto:", "https://u@a/", "https://"])
        cases.append(f"http://a{char}b@host")
    return list(dict.fromkeys(cases))


def references():
    bases = [
        "", ".", "/", "./a:b", "a/..", "../x", "../../", "dir", "file:///a/../z",
        "/a/b/c", "/a/b/c/", "/a//b/./c?orig#f", "https://a", "//a", "//a:0042",
        "https://a/", "https://a/a/b", "https://a/a/b/", "https://a/a/b?q#f",
        "https://A/a/b", "HTTPS://a/a/b", "https://a/a/.././b", "https://a:080/a/./b",
        "https://u%2f@a:0042", "mailto:user@example.org", "a:x/y?b", "x:/./a/../b/c",
        "https://[fe80::1%25eth0]/a/../b", "https://xn--d1acufc.xn--p1ai/путь/имя",
    ]
    refs = [
        "", ".", "..", "/", "/.", "/..", "../..", "a/..", "a/.", "a/../..", "x:y",
        "../x/..", "x/../a:b", "x//y/../../z:b/.", "%2E/%2e%2E", "a//b", "a///b/",
        "?q", "?x#f", "#f", "#", "#F", "#%66", "#zz", "??", "//?", "///", "file:///a",
        "/a/b/c", "/a/b/c/./", "/a/b/c///", "/a/b/c:x", "/a/b/c/d", "/a/../b/c",
        "https://a/a/b", "https://a/a/b/", "https://a/a/b/c?x#f", "https://a/a/b/c:d",
        "https://u%2F@a:0042/x", "http://a:080/./b", "//a:0042/b", "//b/x/../y",
        "http://x:/./b", "../видео?страница=2", "https://a/a/b/c/../d", "https:opaque",
    ]
    yield from product(bases, refs)
    order = [
        "a", "A", "a?", "a#", "a/", "x:/a", "X:/a", "x:a", "x:b", "X:a", "X:a#f",
        "https://HOST", "https://host", "https://host:", "https://host:0", "https://host:0042",
        "https://host:42", "https://host:2147483647", "https://a@host", "https://B@host",
        "//u%2f@host", "//u%2F@HOST", "//bad_Name", "//bad_name", "😁", "😀", "漢字",
        "%2f", "%2F", "%2a", "%29", "%2fA", "%2Fa", "%41", "%fe", "%c9", "%25",
        "?%2a", "?%2A", "#%2a", "#%2A", "//[FE80::1%25ETH0]", "//[fe80::1%25eth0]",
    ]
    yield from product(order, repeat=2)
    for parts in product(["a", "b", "..", ".", "", "%2e", "x:y"], repeat=3):
        yield ("/".join(parts), "child")
        yield ("https://a/" + "/".join(parts), "../child")
        yield ("dir/name", "/".join(parts))


def main():
    cases = [(s,) for s in corpus()] + list(references())
    lines = "".join("\t".join(text.encode().hex() for text in pair) + "\n" for pair in cases)

    def run(*args):
        result = subprocess.run(args, input=lines, text=True, check=True,
                                timeout=120, stdout=subprocess.PIPE)
        return result.stdout.splitlines()

    with TemporaryDirectory(prefix="orbita-uri-") as directory:
        work = Path(directory)
        shutil.copyfile(PARSER, work / "parser.rs")
        shutil.copyfile(PARSER.with_name("paths.rs"), work / "paths.rs")
        shutil.copyfile(PARSER.with_name("ordering.rs"), work / "ordering.rs")
        (work / "Compare.java").write_text(JAVA, encoding="utf-8")
        (work / "compare.rs").write_text(RUST, encoding="utf-8")
        executable = work / "compare"
        subprocess.run(["rustc", "--edition=2024", "-Adead_code", work / "compare.rs", "-o", executable],
                       check=True, timeout=60, cwd=ROOT)
        actual = run(executable)
        expected = run("java", work / "Compare.java")
    errors = [(value, got, want) for value, got, want in zip(cases, actual, expected, strict=True)
              if got != want]
    if errors:
        for problem in errors[:10]:
            print(repr(problem))
        raise SystemExit(f"URI mismatches: {len(errors)}/{len(cases)}")
    print(f"APK_URI_PASS cases={len(cases)}")


if __name__ == "__main__":
    main()
