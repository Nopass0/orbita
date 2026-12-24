//! Cosmetic grouping only. In particular, a local trunk '8' is never
//! rewritten as '+7', and a national prefix is never inferred for dialing.
use super::*;

pub(crate) fn display_number(raw: &str) -> String {
    if raw.is_empty() || raw == "+" {
        return raw.into();
    }
    let Some(canonical) = Number::parse(raw) else {
        return raw.into();
    };
    let n = canonical.as_str();
    // Local emergency and service numbers remain easy to recognize.
    if !n.starts_with('+') && n.len() <= 5 {
        return n.into();
    }
    let (prefix, groups, parens) = if n.starts_with("+7") {
        (2, &[3, 3, 2, 2][..], true)
    } else if n.starts_with('8') && n.len() <= 11 {
        (1, &[3, 3, 2, 2][..], true)
    } else if n.starts_with("+1") {
        (2, &[3, 3, 4][..], true)
    } else if n.starts_with("+44") {
        (3, &[4, 3, 3][..], false)
    } else if n.starts_with("+33") {
        (3, &[1, 2, 2, 2, 2][..], false)
    } else if n.starts_with("+49") || n.starts_with("+90") {
        (3, &[3, 3, 2, 2][..], false)
    } else if n.starts_with("+380") || n.starts_with("+375") {
        (4, &[2, 3, 2, 2][..], true)
    } else if n.starts_with('+') {
        (0, &[4, 3, 3, 3, 3][..], false)
    } else if n.len() <= 7 {
        (0, &[3, 2, 2][..], false)
    } else {
        (0, &[3, 3, 4][..], false)
    };
    let (head, mut tail) = n.split_at(prefix);
    let mut out = String::with_capacity(n.len() + 9);
    out.push_str(head);
    let mut index = 0;
    while !tail.is_empty() {
        let width = groups.get(index).copied().unwrap_or(3);
        let (part, remaining) = tail.split_at(width.min(tail.len()));
        if !out.is_empty() {
            out.push(if parens && index > 1 { '-' } else { ' ' });
        }
        if parens && index == 0 {
            out.push('(');
        }
        out.push_str(part);
        if parens && index == 0 && part.len() == width {
            out.push(')');
        }
        tail = remaining;
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouping_preserves_every_typed_prefix_and_does_not_infer_a_country() {
        for n in [
            "+79991234567",
            "89991234567",
            "+12025550123",
            "+442012345678",
            "+33601234567",
            "+493012345678",
            "+905501234567",
            "+380501234567",
            "+375291234567",
            "112",
            "911",
            "0100",
            "10000000000000000000",
            "+10000000000000000000",
            "+999800012345",
        ] {
            for end in 0..=n.len() {
                let part = &n[..end];
                assert_eq!(Number::parse(&display_number(part)), Number::parse(part));
            }
        }
        assert_eq!(display_number("112"), "112");
        assert_eq!(display_number("+"), "+");
        assert_eq!(display_number("+79991234567"), "+7 (999) 123-45-67");
        assert_eq!(display_number("89991234567"), "8 (999) 123-45-67");
        assert_eq!(display_number("+12025550123"), "+1 (202) 555-0123");
        assert_eq!(display_number("+33 6 01 23 45 67"), "+33 6 01 23 45 67");
    }
}
