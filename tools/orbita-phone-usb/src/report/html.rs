//! A fully local report, with untrusted metadata restricted to HTML text nodes.
use super::Report;

const TEMPLATE: &str = include_str!("../../assets/v1/report.html");
const STYLE: &str = include_str!("../../assets/v1/theme.css");

fn text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
}

fn pair(out: &mut String, label: &str, value: &str) {
    out.push_str("<div><dt>");
    text(out, label);
    out.push_str("</dt><dd>");
    text(out, value);
    out.push_str("</dd></div>");
}

fn notice(out: &mut String, message: &str) {
    out.push_str("<aside class=\"warn\">");
    text(out, message);
    out.push_str("</aside>");
}

impl Report<'_> {
    pub(crate) fn html(&self) -> String {
        let mut body = String::new();
        let out = &mut body;
        if self.simulation {
            notice(
                out,
                "Демонстрация на вымышленных устройствах · Реального подключения нет",
            );
        }
        for issue in &self.issues {
            notice(out, issue);
        }
        if !self.usb_hints.is_empty() {
            out.push_str("<section><h2>USB-интерфейсы</h2><aside>Список сгруппирован по VID:PID. Он не подтверждает поддержку загрузки.</aside>");
            for h in &self.usb_hints {
                out.push_str("<dl>");
                pair(out, "VID:PID", &h.vid_pid);
                pair(out, "Производитель USB", h.vendor);
                pair(out, "Интерфейсы", &h.interfaces.join(", "));
                out.push_str("</dl>");
                notice(out, h.notice);
            }
            out.push_str("</section>");
        }
        for d in &self.devices {
            out.push_str("<section><h2>");
            text(out, d.title());
            out.push_str("</h2><div class=\"chips\">");
            for label in [
                Some(d.tool.name()),
                Some(d.state.label()),
                d.architecture,
                d.family,
            ]
            .into_iter()
            .flatten()
            {
                out.push_str("<span>");
                text(out, label);
                out.push_str("</span>");
            }
            out.push_str("</div><dl>");
            for &(key, label) in d.fields() {
                if let Some(v) = d.facts.get(key) {
                    pair(out, label, v);
                }
            }
            out.push_str("</dl>");
            if d.blockers.is_empty() {
                out.push_str("<aside>Профиль совпал. Для запуска в памяти нужно отдельное подтверждение.</aside>");
            }
            for issue in &d.blockers {
                notice(out, issue);
            }
            out.push_str("</section>");
        }
        if let Some(p) = &self.profile {
            out.push_str("<section><h2>Подписанный профиль</h2><dl>");
            pair(out, "Устройство", p.product);
            pair(out, "Плата", p.board);
            pair(out, "SoC", p.soc);
            pair(out, "Версия boot.img", &p.header_version.to_string());
            pair(out, "Размер, байт", &p.image_bytes.to_string());
            out.push_str("</dl><dl class=\"digests\">");
            pair(out, "Образ · SHA-256", p.image_sha256);
            pair(out, "Ключ издателя · SHA-256", p.publisher_sha256);
            out.push_str("</dl></section>");
        }
        TEMPLATE
            .replace("{{THEME}}", STYLE)
            .replace("{{REPORT}}", out)
    }
}
