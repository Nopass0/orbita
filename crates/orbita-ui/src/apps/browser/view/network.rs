//! The title and one-line action fit a compact phone. Keep the address in
//! the address bar and do not repeat a URL's private query in the message.
use super::Icon;
use orbita_abi::appearance::Language;
use orbita_web::network::*;

#[derive(Clone, Copy)]
pub(super) struct Details {
    pub title: &'static str,
    pub hint: &'static str,
    pub icon: Icon,
}

pub(super) fn explain(reason: &str, lang: Language) -> Option<Details> {
    let (title, hint, icon) = match reason {
        NO_ADAPTER => (
            lang.text("Нет сетевого адаптера", "No network adapter"),
            lang.text("Подключите адаптер к системе", "Attach a network device"),
            Icon::IWifi,
        ),
        LINK_DOWN | NO_ROUTE => (
            lang.text("Нет подключения", "No connection"),
            lang.text(
                "Проверьте соединение с сетью",
                "Check your network connection",
            ),
            Icon::IWifi,
        ),
        NO_DNS => (
            lang.text("DNS не настроен", "No DNS server"),
            lang.text("Проверьте настройки DNS", "Check your DNS settings"),
            Icon::IGlobe,
        ),
        NAME_MISSING => (
            lang.text("Сайт не найден", "Site not found"),
            lang.text("Проверьте адрес сайта", "Check the address for typos"),
            Icon::ISearch,
        ),
        NO_ADDRESS => (
            lang.text("Нет адреса сайта", "No site address"),
            lang.text("У сайта нет IPv4 или IPv6", "No IPv4 or IPv6 address found"),
            Icon::IGlobe,
        ),
        NO_V6 => (
            lang.text("Нужен IPv6", "IPv6 required"),
            lang.text("Выберите сеть с IPv6", "Connect to a network with IPv6"),
            Icon::IGlobe,
        ),
        NO_REPLY | DNS_TIMEOUT | STREAM_TIMEOUT => (
            lang.text("DNS не отвечает", "No DNS response"),
            lang.text("Проверьте сеть и повторите", "Check the network and retry"),
            Icon::IClock,
        ),
        BAD_ANSWER | DNS_BUSY | BAD_STREAM | NO_REQUEST | ALIAS_LIMIT => (
            lang.text("Ошибка DNS", "DNS error"),
            lang.text(
                "Смените DNS или повторите",
                "Try another DNS server or retry",
            ),
            Icon::IGlobe,
        ),
        _ => return None,
    };
    Some(Details { title, hint, icon })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gfx::Painter, tokens::text};

    #[test]
    fn short_localized_reasons_distinguish_offline_dns_timeout_and_missing_site() {
        let painter = Painter::new();
        for lang in [Language::Russian, Language::English] {
            let title = |issue| explain(issue, lang).unwrap().title;
            assert_ne!(title(NO_ADAPTER), title(NO_DNS));
            assert_ne!(title(NO_REPLY), title(NAME_MISSING));
            assert_ne!(title(NO_V6), title(NO_ADDRESS));
            assert!(explain("TLS", lang).is_none());
            for issue in [
                NO_ADAPTER,
                LINK_DOWN,
                NO_DNS,
                NO_ROUTE,
                NAME_MISSING,
                NO_ADDRESS,
                NO_V6,
                NO_REPLY,
                DNS_TIMEOUT,
                STREAM_TIMEOUT,
                BAD_ANSWER,
                DNS_BUSY,
                BAD_STREAM,
                NO_REQUEST,
                ALIAS_LIMIT,
            ] {
                let info = explain(issue, lang).unwrap();
                assert!(
                    painter.measure(&text::TITLE_MD, info.title) <= 260.0,
                    "{}",
                    info.title
                );
                assert!(
                    painter.measure(&text::BODY_SM, info.hint) <= 260.0,
                    "{}",
                    info.hint
                );
                assert_eq!(info.title.is_ascii(), lang == Language::English);
            }
        }
    }
}
