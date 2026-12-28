//! Strict text transcripts for the reviewed console. Parse styling only
//! after output has been collected, because writes may split UTF-8 and CSI.
use super::{Error, Output, Result, String, Vec};

fn valid_sgr(parameters: &str) -> bool {
    // ECMA-48 SGR only. Reject cursor movement, hidden text and private modes.
    parameters.is_empty()
        || parameters.split(';').all(|field| {
            (1..=3).contains(&field.len())
                && field.bytes().all(|b| b.is_ascii_digit())
                && matches!(
                    field.parse::<u8>(),
                    Ok(0..=4 | 9 | 22..=24 | 29..=37 | 39..=47 | 49 | 90..=97 | 100..=107)
                )
        })
}

fn convert(bytes: Vec<u8>) -> Result<(String, Option<String>)> {
    let text = String::from_utf8(bytes).map_err(|_| Error::Output)?;
    if text.bytes().filter(|&ch| ch == b'\n').count() > 256
        || text.chars().any(|ch| {
            ch.is_control() && !matches!(ch, '\n' | '\r' | '\t' | '\x1b')
                || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(Error::Output);
    }
    if !text.contains('\x1b') {
        return Ok((text, None));
    }
    let mut display = String::new();
    display
        .try_reserve_exact(text.len())
        .map_err(|_| Error::Limit)?;
    let mut rest = text.as_str();
    while let Some((part, after)) = rest.split_once('\x1b') {
        display.push_str(part);
        let (parameters, tail) = after
            .strip_prefix('[')
            .and_then(|s| s.split_once('m'))
            .ok_or(Error::Output)?;
        if !valid_sgr(parameters) {
            return Err(Error::Output);
        }
        rest = tail;
    }
    display.push_str(rest);
    Ok((display, Some(text)))
}

pub(super) fn finish(
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    code: u32,
    instructions: u32,
) -> Result<Output> {
    let (out, raw_out) = convert(stdout)?;
    let (err, raw_err) = convert(stderr)?;
    let mut result = Output::plain(out, err, code, instructions);
    if raw_out.is_some() || raw_err.is_some() {
        // Keep the shell's existing single-pipe ordering, including its newline
        // between distinct, nonempty streams. Only a file sink takes this copy.
        let mut file = Output::plain(
            raw_out.unwrap_or_else(|| result.stdout.clone()),
            raw_err.unwrap_or_else(|| result.stderr.clone()),
            code,
            instructions,
        );
        result.formatted = Some(file.take_transcript());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Console;

    #[test]
    fn style_sequences_straddle_writes_and_only_survive_file_redirection() {
        let mut console = Console::default();
        let styled = "\x1b[1;34mЗаголовок\x1b[22m \x1b[4m🪐\x1b[24m\x1b[m";
        for b in styled.bytes() {
            console.write(1, &[b]).unwrap();
        }
        console.write(2, b"note\n").unwrap();
        let mut output = console.finish(17, 0).unwrap();
        assert_eq!(output.stdout, "Заголовок 🪐");
        assert_eq!(output.stderr, "note\n");
        assert_eq!(output.code, 17);
        let mut file = output.clone();
        assert_eq!(
            file.take_file_transcript(),
            alloc::format!("{styled}\nnote\n")
        );
        assert!(file.take_transcript().is_empty());
        assert_eq!(output.take_transcript(), "Заголовок 🪐\nnote\n");
        assert!(output.take_file_transcript().is_empty());
    }

    #[test]
    fn rejects_non_text_and_other_control_sequences_even_on_redirect() {
        for data in [
            "\x1b",
            "\x1b[",
            "\x1b[2J",
            "\x1b[3;4H",
            "\x1b]8;;bad\x07",
            "\x1b[?1m",
            "\x1b[8m",
            "\x1b[1;;22m",
            "\x1b[777m",
            "\x1b[-1m",
            "\x1b[1m\u{202e}",
            "\x1b[0m\x00",
            "\x1b[1\x1b[0m",
            "\u{009b}4m",
        ] {
            for stream in [1, 2] {
                let mut console = Console::default();
                console.write(stream, data.as_bytes()).unwrap();
                assert_eq!(console.finish(0, 0), Err(Error::Output), "{data:?}");
            }
        }
        assert_eq!(convert(alloc::vec![0xff]), Err(Error::Output));
        assert_eq!(convert(alloc::vec![b'\n'; 257]), Err(Error::Output));
    }

    #[test]
    fn retains_diagnostic_styling_and_keeps_the_plain_path_allocation() {
        let bytes = b"report\n".to_vec();
        let address = bytes.as_ptr();
        let mut output = finish(bytes, b"\x1b[31merror\x1b[0m".to_vec(), 1, 2).unwrap();
        assert_eq!(output.stdout.as_ptr(), address);
        assert_eq!(output.stderr, "error");
        assert_eq!(
            output.take_file_transcript(),
            "report\n\x1b[31merror\x1b[0m"
        );
        assert!(output.take_file_transcript().is_empty());
    }
}
