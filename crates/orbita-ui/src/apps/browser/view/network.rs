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
        _ => match super::super::transport::category(reason) {
            "PROXY_CONNECT_403" => (
                lang.text("Прокси запретил доступ", "Access denied by proxy"),
                lang.text(
                    "Запрос не дошёл до сайта",
                    "The request did not reach the site",
                ),
                Icon::IShield,
            ),
            "PROXY_CONNECT_407" => (
                lang.text("Войдите на прокси", "Proxy sign-in required"),
                lang.text("Прокси требует авторизацию", "The proxy requires sign-in"),
                Icon::ILock,
            ),
            "PROXY_CONNECT" => (
                lang.text("Ошибка прокси", "Proxy connection failed"),
                lang.text("Проверьте настройки прокси", "Check the proxy settings"),
                Icon::IWifi,
            ),
            "TEST_PROFILE" => (
                lang.text("Сайт вне профиля", "Outside the test profile"),
                lang.text(
                    "Домен не включён в эту сборку",
                    "This build excludes the domain",
                ),
                Icon::IShield,
            ),
            "HTTP_TIMEOUT" => (
                lang.text("Нет ответа вовремя", "Request timed out"),
                lang.text("Проверьте сеть и повторите", "Check the network and retry"),
                Icon::IClock,
            ),
            "TCP_CLOSED" => (
                lang.text("Соединение закрыто", "Connection closed"),
                lang.text(
                    "Сервер закрыл соединение TCP",
                    "The server closed the connection",
                ),
                Icon::IWifi,
            ),
            "TLS_RANDOM" => (
                lang.text("TLS пока недоступен", "TLS is not ready"),
                lang.text("Нужны случайные данные", "Random data is unavailable"),
                Icon::ILock,
            ),
            "TLS_CLOCK" => (
                lang.text("Для TLS нужны часы", "TLS requires a clock"),
                lang.text("Проверьте дату и время", "Check the date and time"),
                Icon::IClock,
            ),
            "TLS_CERTIFICATE" => (
                lang.text("Ошибка сертификата", "Certificate error"),
                lang.text("Проверьте адрес и дату", "Check the address and date"),
                Icon::IShield,
            ),
            "TLS" => (
                lang.text("Ошибка защиты TLS", "TLS connection failed"),
                lang.text("Нет защищённого соединения", "Secure connection failed"),
                Icon::ILock,
            ),
            _ => return None,
        },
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
            assert!(explain("untrusted response", lang).is_none());
            assert_ne!(
                title("Прокси запретил соединение с сайтом"),
                title(DNS_TIMEOUT)
            );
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
                "Прокси запретил соединение с сайтом",
                "Прокси требует входа",
                "Некорректный ответ HTTPS-прокси",
                "Сайт не входит в профиль сетевого теста",
                "Истекло время ожидания HTTP",
                "Сервер закрыл соединение TCP",
                "Для HTTPS нужен источник случайных данных",
                "Для HTTPS нужны часы с датой UTC",
                "Не удалось проверить сертификат сервера",
                "Некорректное сообщение TLS",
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
