// A transport message can include an arbitrary path or server text. Only
// stable categories may enter a local log, including on synchronous failure.
/// Classify a transport failure without returning any part of its input.
pub fn category(reason: &str) -> &'static str {
    use orbita_web::network::*;
    match reason {
        CORS_MISSING => "CORS_MISSING",
        CORS_DUPLICATE => "CORS_DUPLICATE",
        CORS_MISMATCH => "CORS_MISMATCH",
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
        "Доступ к внешнему ресурсу HTTPS запрещён" => {
            "RESOURCE_DENIED"
        }
        "Загрузка ресурса с другого источника заблокирована" => {
            "ORIGIN_BLOCKED"
        }
        "Загрузка не найдена" => "TICKET_MISSING",
        "Ожидание закрытия соединений HTTP" => "HTTP_CLOSING",
        "После распаковки ответ превышает 4 МиБ" => "DECODED_SIZE",
        "Окно Brotli превышает 4 МиБ" => "BROTLI_WINDOW",
        "Недостаточно памяти для распаковки Brotli" => {
            "BROTLI_MEMORY"
        }
        "Некорректный адрес HTTP" => "INVALID_URL",
        "Недопустимое имя сервера HTTPS" => "INVALID_HOST",
        "Размер APK превышает 8 МиБ" => "APK_SIZE",
        "Изолированный тест HTTPS" => "ISOLATED_HTTPS",
        "Размер ответа превышает 2 МиБ" => "BODY_SIZE",
        "Превышен размер внешнего скрипта" => "SCRIPT_SIZE",
        "Заголовки HTTP превышают 16 КиБ" => "HEADER_SIZE",
        "Соединение HTTPS оборвалось до конца ответа" | "Обрыв ответа HTTP" => {
            "BODY_TRUNCATED"
        }
        "Неизвестный способ сжатия HTTP" | "Повреждены сжатые данные HTTP" => {
            "CONTENT_ENCODING"
        }
        "Перенаправление ресурса на другой источник заблокировано"
        | "Перенаправление с HTTPS на HTTP заблокировано" => {
            "REDIRECT_POLICY"
        }
        "Слишком много перенаправлений HTTP" => "REDIRECT_LIMIT",
        "Недостаточно памяти для ответа HTTP" => "HTTP_MEMORY",
        "Нет свободных сетевых запросов" => "HTTP_BUSY",
        "Некорректный ответ HTTP" | "Неподдерживаемая передача HTTP" => {
            "HTTP_FRAMING"
        }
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
        "CORS_MISSING" => l.text("CORS · нет разрешения", "CORS · missing grant"),
        "CORS_DUPLICATE" => l.text("CORS · повтор заголовка", "CORS · duplicate header"),
        "CORS_MISMATCH" => l.text("CORS · источник не разрешён", "CORS · origin not allowed"),
        "RESOURCE_DENIED" | "ORIGIN_BLOCKED" | "CORS" => {
            l.text("Политика доступа", "Access policy")
        }
        "TICKET_MISSING" => l.text("Запрос", "Request"),
        "ISOLATED_HTTPS" => l.text("Профиль теста", "Test profile"),
        "BROTLI_MEMORY" | "BROTLI_WINDOW" | "DECODED_SIZE" => l.text("Распаковка", "Decompression"),
        "INVALID_URL" | "INVALID_HOST" | "HTTP_CLOSING" | "APK_SIZE" => "HTTP",
        "BODY_SIZE" | "SCRIPT_SIZE" | "HEADER_SIZE" | "BODY_TRUNCATED" | "CONTENT_ENCODING"
        | "REDIRECT_POLICY" | "REDIRECT_LIMIT" | "HTTP_MEMORY" | "HTTP_BUSY" | "HTTP_FRAMING"
        | "HTTP_TIMEOUT" => "HTTP",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_transport_stage_without_server_text_or_urls() {
        for (error, code) in [
            (orbita_web::network::CORS_MISSING, "CORS_MISSING"),
            (orbita_web::network::CORS_DUPLICATE, "CORS_DUPLICATE"),
            (orbita_web::network::CORS_MISMATCH, "CORS_MISMATCH"),
            (
                "Доступ к внешнему ресурсу HTTPS запрещён",
                "RESOURCE_DENIED",
            ),
            (
                "Загрузка ресурса с другого источника заблокирована",
                "ORIGIN_BLOCKED",
            ),
            ("Загрузка не найдена", "TICKET_MISSING"),
            ("Ожидание закрытия соединений HTTP", "HTTP_CLOSING"),
            ("После распаковки ответ превышает 4 МиБ", "DECODED_SIZE"),
            ("Окно Brotli превышает 4 МиБ", "BROTLI_WINDOW"),
            ("Недостаточно памяти для распаковки Brotli", "BROTLI_MEMORY"),
            ("Некорректный адрес HTTP", "INVALID_URL"),
            ("Недопустимое имя сервера HTTPS", "INVALID_HOST"),
            ("Размер APK превышает 8 МиБ", "APK_SIZE"),
            ("Изолированный тест HTTPS", "ISOLATED_HTTPS"),
            ("Размер ответа превышает 2 МиБ", "BODY_SIZE"),
            ("Превышен размер внешнего скрипта", "SCRIPT_SIZE"),
            ("Обрыв ответа HTTP", "BODY_TRUNCATED"),
            ("Некорректный ответ HTTP", "HTTP_FRAMING"),
            ("Заголовки HTTP превышают 16 КиБ", "HEADER_SIZE"),
            ("Неизвестный способ сжатия HTTP", "CONTENT_ENCODING"),
            ("Повреждены сжатые данные HTTP", "CONTENT_ENCODING"),
            ("Слишком много перенаправлений HTTP", "REDIRECT_LIMIT"),
        ] {
            assert_eq!(category(error), code);
            assert_eq!(
                category(&alloc::format!("{error} /private/path")),
                "NETWORK"
            );
            assert!(phase(code, orbita_abi::appearance::Language::English).is_some());
        }
        assert_eq!(category("TLS https://private.test/file?q=token"), "TLS");
        assert_eq!(
            category("Прокси запретил соединение с сайтом"),
            "PROXY_CONNECT_403"
        );
        assert_eq!(
            category("Прокси запретил соединение с сайтом /secret"),
            "NETWORK"
        );
        assert_eq!(category("https://private.test/"), "NETWORK");
    }
}
