#!/usr/bin/env python3
"""Compare the APK regex engine and OpenJDK locally on a fixed input corpus.

Runs only the Rust matcher and public Java regex API. No APK is executed,
installed or downloaded. Rust 2024 and JDK 17+ are required.
"""
from itertools import product
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[1]
ENGINE = ROOT / "crates/orbita-apk/src/activity/regex/engine.rs"
ACTIVITY = ENGINE.parents[1]

JAVA = r"""
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.HexFormat;
import java.util.regex.*;

public class Compare {
    static String text(String hex) {
        return new String(HexFormat.of().parseHex(hex), StandardCharsets.UTF_8);
    }

    public static void main(String[] args) throws Exception {
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
        for (String line; (line = in.readLine()) != null;) {
            String[] all = line.split("\t", -1);
            String input = text(all[1]);
            Matcher m = Pattern.compile(text(all[0])).matcher(input);
            if (all.length == 3 && all[2].equals("startup")) {
                System.out.println(m.groupCount() + ":" + (m.lookingAt() ? m.end() : -1));
                continue;
            }
            StringBuilder s = new StringBuilder();
            s.append(m.matches() ? "1" : "0");
            s.append(m.reset().lookingAt() ? "1" : "0");
            m.reset();
            while (m.find()) {
                s.append(" ").append(m.start()).append(":").append(m.end()).append(":")
                    .append(HexFormat.of().formatHex(m.group().getBytes(StandardCharsets.UTF_8)));
            }
            m.reset("A@" + input + "x9");
            int end = 2 + input.length();
            s.append("|").append(m.region(2, end).matches() ? "1" : "0");
            s.append(m.region(2, end).lookingAt() ? "1" : "0");
            m.region(2, end);
            while (m.find()) {
                s.append(" ").append(m.start()).append(":").append(m.end());
            }
            s.append(m.find(end) ? " Y" : " N").append(m.regionStart()).append(":").append(m.regionEnd());
            System.out.println(s);
        }
    }
}
"""

RUST = r"""
extern crate alloc;
use std::io::BufRead;
#[derive(Clone, Copy, Debug)]
enum Error { Budget, Framework }
type Result<T> = core::result::Result<T, Error>;
mod engine;
use engine::*;
mod decimal;
mod activity {
    pub mod chars {
        pub(crate) use crate::decimal::is_digit;
    }
}
mod tokenizer;

fn text(raw: &str) -> String {
    let bytes = raw.as_bytes().chunks_exact(2).map(|v| {
        u8::from_str_radix(std::str::from_utf8(v).unwrap(), 16).unwrap()
    });
    String::from_utf8(bytes.collect()).unwrap()
}

fn main() {
    let mut scratch = Scratch::default();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let (expr, raw) = line.split_once('\t').unwrap();
        if let Some(raw) = raw.strip_suffix("\tstartup") {
            let p = tokenizer::Program::compile(&text(expr)).unwrap();
            let input = text(raw).encode_utf16().collect::<Vec<_>>();
            let end = p.looking_at(&input).map_or(-1, |v| v as i32);
            println!("{}:{}", p.groups, end);
            continue;
        }
        let mut work = WORK;
        let p = Program::compile(&text(expr), &mut work).unwrap();
        let input = text(raw);
        let mut m = Matcher::new(&input).unwrap();
        let full = m.run(&p, Mode::Matches, &mut scratch, &mut work).unwrap();
        m.reset(0).unwrap();
        let prefix = m.run(&p, Mode::LookingAt, &mut scratch, &mut work).unwrap();
        m.reset(0).unwrap();
        print!("{}{}", u8::from(full), u8::from(prefix));
        while m.run(&p, Mode::Find, &mut scratch, &mut work).unwrap() {
            let found = m.span().unwrap();
            print!(" {}:{}:", found.start, found.end);
            for b in m.text(found).unwrap().bytes() { print!("{b:02x}"); }
        }
        let end = m.len() + 2;
        let mut m = Matcher::new(&format!("A@{input}x9")).unwrap();
        print!("|");
        for mode in [Mode::Matches, Mode::LookingAt] {
            m.set_region(2, end).unwrap();
            print!("{}", u8::from(m.run(&p, mode, &mut scratch, &mut work).unwrap()));
        }
        m.set_region(2, end).unwrap();
        while m.run(&p, Mode::Find, &mut scratch, &mut work).unwrap() {
            let found = m.span().unwrap();
            print!(" {}:{}", found.start, found.end);
        }
        m.reset(end).unwrap();
        let found = m.run(&p, Mode::Find, &mut scratch, &mut work).unwrap();
        print!(" {}{}:{}", if found { "Y" } else { "N" }, m.region().start, m.region().end);
        println!();
    }
}
"""


def cases():
    patterns = [
        "", "x", "a+", "a+?", "a*?", "a{1,2}", "a{0,2}?", "a{1,}", "^.$", "^$", "^a", "a$", ".$",
        r"\Aa\z", r"a\Z", r"\d+", "[^a]*", "[^a]*?", "[^0-9]+", "(?i)[^a-z]+",
        "a|aa", "aa|a", "a+|b+", "ab|ac", "x?.*?b", "x?.*b", "a?b", "(ab)*", "(?i)(?:a|b)*",
        r"(?<![\w.@-])a+", "(?<=[A-Z])[a-z]+", "a?a", "a*?a", "a*a", "a+?a", "(a+)+$",
        "(a?)+", "(a?)*", "(?:|a)*", "(?:a|)*", "[a-z]+", "🙌+", ".",
        r"\s*", r"\W+", r"[a-d\s]+", r"(?:x|y)?[^\s]+",
        r"(?i)(?<![\w.@-])(?:(?:https?)://)?(?:(?:www|m|music)\.)?"
        r"(?:youtube\.com|youtu\.be|youtube-nocookie\.com)(?::\d+)?(?:/[^\s]*)?",
        "[A-Za-z0-9_-]{11}", "[A-Za-z0-9_-]{2,100}", "[A-Za-z0-9_-]{10,80}",
        "@[A-Za-z0-9._-]{2,60}", "[0-9A-Za-z]{1,12}",
    ]
    patterns.extend(
        f"(?:{body}){repeat}{suffix}"
        for body in ("|a", "a?|b", "a|", "a?", "a*", "(?:a?|b)*", "a||b", "a|ab", "ab|a")
        for repeat in ("*", "+", "*?", "+?", "{0,2}", "{1,}", "{2,3}")
        for suffix in ("", "b")
    )
    inputs = ["".join(chars) for n in range(5) for chars in product("abA_", repeat=n)]
    inputs.extend([
        ".a", "@a", "Yac", "1", "13", "😁", "🙌🙌a", "а б", "Д\n", "Xy", "x\r\na", "a\r\n",
        "a\r", "\r\n", "\r", "\n", "abc\n123", "?https://youtube.com/watch?v=hello",
        "abc@youtube.com/1", "x - https://M.YOUTUBE.COM/y 🥰 youtu.be/2", "abc.youtube.com/1",
        "youtu.be/3", "☺music.YouTube.com/abc", "KkFjW7lU6YM", "@example_123", "1m5s",
    ])
    return list(product(patterns, inputs))


def startup_cases():
    # The streaming startup engine accepts prefixes. Test group counts
    # and UTF-16 end offsets separately from the Activity matcher above.
    decimal = r"(\p{Nd}++)"
    patterns = [
        r"\p{Nd}++", r"\p{Nd}{2}+", r"(\p{Nd}{2}+)(\p{Nd}++)",
        r"\Qab\E++", r"\Q.\E", r"\Q|\E\\E\Q.\E",
        r"(\p{Nd}{2}+)\Q.|+[]()\E(\p{Nd}++)",
        r"(a++)b", r"a++a|b", r"[^a]++", r"[A-C]{2}+",
        r"\Q_\E".join([decimal] * 6) + r"\Q.\E" + decimal,
        r"D+|E+|F+|G+|H+|K+|M+|L+|S+|W+|Z+|a+|d+|h+|k+|m+|s+|w+|y+|z+|''|'[^']++(''[^']*+)*+'|[^'A-Za-z]++",
    ]
    texts = ["".join(chars) for n in range(4) for chars in product("01a_٠𝟙", repeat=n)]
    texts.extend(["12.|+[]()7", "٠𝟙.|+[]()2４x", "²", "abbbab", "AB", "AAA", r"|\E.",
                  "31_12_2026_13_30_42.001", "31_12_2026_13_30_42x001", "''", "'a'", "dd_MM_yyyy"])
    return list(product(patterns, texts))


def main():
    ordinary, startup = cases(), startup_cases()
    examples = ordinary + startup
    lines = "".join(f"{p.encode().hex()}\t{s.encode().hex()}{suffix}\n"
                    for batch, suffix in ((ordinary, ""), (startup, "\tstartup"))
                    for p, s in batch)

    def run(*args):
        result = subprocess.run(args, input=lines, text=True, check=True, timeout=120, stdout=subprocess.PIPE)
        return result.stdout.splitlines()

    with TemporaryDirectory(prefix="orbita-regex-") as directory:
        work = Path(directory)
        shutil.copyfile(ENGINE, work / "engine.rs")
        (work / "engine").mkdir()
        shutil.copyfile(ENGINE.with_suffix("") / "parser.rs", work / "engine/parser.rs")
        shutil.copyfile(ACTIVITY / "prologue/opening_date_regex.rs", work / "tokenizer.rs")
        shutil.copyfile(ACTIVITY / "chars/decimal.rs", work / "decimal.rs")
        (work / "Compare.java").write_text(JAVA, encoding="utf-8")
        (work / "compare.rs").write_text(RUST, encoding="utf-8")
        executable = work / "compare"
        subprocess.run(["rustc", "--edition=2024", "-Adead_code", work / "compare.rs", "-o", executable],
                       check=True, timeout=60, cwd=ROOT)
        actual = run(executable)
        expected = run("java", work / "Compare.java")
    for pair, got, want in zip(examples, actual, expected, strict=True):
        if got != want:
            raise SystemExit(f"Mismatch {pair!r} Orbita={got!r}, OpenJDK={want!r}")
    print(f"APK_REGEX_UTF16_PASS cases={len(ordinary)}")
    print(f"APK_STARTUP_REGEX_UTF16_PASS cases={len(startup)}")


if __name__ == "__main__":
    main()
