//! Inert foreground spans, never URL spans, handlers or executable objects.
use super::*;

pub(super) const TEXT_CLASS: &str = "Landroid/text/SpannableString;";
pub(super) const COLOR_CLASS: &str = "Landroid/text/style/ForegroundColorSpan;";
const SPANNABLE: &str = "Landroid/text/Spannable;";
const SPANNED: &str = "Landroid/text/Spanned;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpanOp {
    Text,
    Color,
    Foreground,
    Set,
    Remove,
    Start,
    End,
    Flags,
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use SpanOp::*;
    let call = match (owner, name, p.descriptor.as_str()) {
        (TEXT_CLASS, "<init>", "(Ljava/lang/CharSequence;)V") => Call::Span(Text),
        (COLOR_CLASS, "<init>", "(I)V") => Call::Span(Color),
        (COLOR_CLASS, "getForegroundColor", "()I") => Call::Span(Foreground),
        (TEXT_CLASS | SPANNABLE, "setSpan", "(Ljava/lang/Object;III)V") => Call::Span(Set),
        (TEXT_CLASS | SPANNABLE, "removeSpan", "(Ljava/lang/Object;)V") => Call::Span(Remove),
        (TEXT_CLASS | SPANNABLE | SPANNED, method, "(Ljava/lang/Object;)I") => {
            Call::Span(match method {
                "getSpanStart" => Start,
                "getSpanEnd" => End,
                "getSpanFlags" => Flags,
                _ => return None,
            })
        }
        (TEXT_CLASS | SPANNABLE | SPANNED, "toString", "()Ljava/lang/String;") => Call::Snapshot,
        (TEXT_CLASS | SPANNABLE | SPANNED, "charAt", "(I)C") => Call::CharAt,
        (TEXT_CLASS | SPANNABLE | SPANNED, "length", "()I") => Call::Length,
        _ => return None,
    };
    Some(Target {
        call,
        argc: p.count + 1,
        is_static: false,
        returns: !p.descriptor.ends_with(")V"),
    })
}
