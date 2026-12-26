// A transport message can include an arbitrary path or server text. Only
// stable categories may enter a local log, including on synchronous failure.
pub(super) fn category(reason: &str) -> &'static str {
    use orbita_web::network::*;
    match reason {
        NO_ADAPTER => "NO_ADAPTER",
        NO_ROUTE | LINK_DOWN => "OFFLINE",
        NO_V6 => "IPv6",
        NO_DNS => "NO_DNS",
        NO_REPLY | DNS_TIMEOUT | STREAM_TIMEOUT => "DNS_TIMEOUT",
        NAME_MISSING => "DNS_NXDOMAIN",
        NO_ADDRESS | BAD_ANSWER | DNS_BUSY | BAD_STREAM | NO_REQUEST | ALIAS_LIMIT => "DNS",
        // These labels are generated inside the CONNECT tunnel, before
        // target TLS. A target HTTP 403 never enters this function.
        "Прокси запретил соединение с сайтом" => "PROXY_CONNECT_403",
        "Прокси требует входа" => "PROXY_CONNECT_407",
        "Сайт не входит в профиль сетевого теста" => {
            "TEST_PROFILE"
        }
        "Прокси не открыл соединение с сайтом"
        | "Прокси закрыл соединение"
        | "Некорректный ответ HTTPS-прокси" => "PROXY_CONNECT",
        "Истекло время ожидания HTTP" => "HTTP_TIMEOUT",
        "Сервер закрыл соединение TCP" => "TCP_CLOSED",
        "Для HTTPS нужен источник случайных данных" => "TLS_RANDOM",
        "Для HTTPS нужны часы с датой UTC" => "TLS_CLOCK",
        s if s.contains("сертификат") => "TLS_CERTIFICATE",
        s if s.contains("TLS") => "TLS",
        s if s.contains("CORS") => "CORS",
        _ => "NETWORK",
    }
}

/// Short display names are defined only for failures whose stage is known.
pub(super) fn phase(code: &str, l: orbita_abi::appearance::Language) -> Option<&'static str> {
    Some(match code {
        "TEST_PROFILE" => l.text("Профиль теста", "Test profile"),
        "PROXY_CONNECT_403" | "PROXY_CONNECT_407" | "PROXY_CONNECT" => {
            l.text("Прокси HTTPS", "HTTPS proxy")
        }
        "DNS" | "NO_DNS" | "DNS_TIMEOUT" | "DNS_NXDOMAIN" => "DNS",
        "TLS" | "TLS_CERTIFICATE" | "TLS_RANDOM" | "TLS_CLOCK" => "TLS",
        "TCP_CLOSED" => "TCP",
        _ => return None,
    })
}
