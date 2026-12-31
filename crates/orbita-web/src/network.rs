//! Shared messages for the existing string-based transport interface.
//! The shell can print the raw reason and the browser can supply a short,
//! localized explanation. No translations or parsing run in the packet loop.

/// A final response to a cross-origin request did not grant access.
pub const CORS_MISSING: &str = "В ответе нет заголовка Access-Control-Allow-Origin";
/// A second grant is ambiguous even if it repeats the original value.
pub const CORS_DUPLICATE: &str = "Заголовок Access-Control-Allow-Origin указан повторно";
/// The grant did not match the requesting origin or the anonymous wildcard.
pub const CORS_MISMATCH: &str = "Заголовок Access-Control-Allow-Origin не разрешает этот источник";

/// The guest did not discover a network adapter.
pub const NO_ADAPTER: &str = "Нет сетевого адаптера. Подключите сеть и повторите попытку";
/// A network adapter is installed but has no carrier.
pub const LINK_DOWN: &str = "Сетевое подключение отключено";
/// The active profile has no usable recursive resolver.
pub const NO_DNS: &str = "Нет DNS-сервера. Проверьте подключение к сети";
/// All eligible resolvers were silent.
pub const NO_REPLY: &str = "DNS-сервер не отвечает. Проверьте подключение к сети";
/// A DNS query could not be queued.
pub const NO_REQUEST: &str = "Ошибка отправки запроса DNS";
/// Failed DNS exchange with no usable fallback server.
pub const BAD_ANSWER: &str = "Не удалось получить адрес от DNS-сервера";
/// No local UDP port could be reserved for this lookup.
pub const DNS_BUSY: &str = "Нет свободного порта DNS";
/// Overall DNS deadline, including fallback transports and aliases.
pub const DNS_TIMEOUT: &str = "Истекло время ожидания DNS";
/// Malformed or incomplete length-prefixed DNS message.
pub const BAD_STREAM: &str = "Не удалось прочитать ответ DNS по TCP";
/// TCP DNS deadline.
pub const STREAM_TIMEOUT: &str = "Истекло время ожидания DNS по TCP";
/// No host with this name.
pub const NAME_MISSING: &str = "Имя сайта не найдено (DNS NXDOMAIN)";
/// The name exists but has no A or AAAA address.
pub const NO_ADDRESS: &str = "У сайта нет адресов IPv4 или IPv6";
/// Hop limit for DNS aliases.
pub const ALIAS_LIMIT: &str = "Слишком длинная цепочка CNAME в DNS";
/// This host needs IPv6 routing.
pub const NO_V6: &str = "Устройство не подключено к сети IPv6";
/// No route is available for the server or resolver.
pub const NO_ROUTE: &str = "Нет маршрута к серверу";

/// A complete, framed HTTP download measured by the network driver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransferSample {
    /// Final response payload before decompression, excluding HTTP framing.
    pub bytes: usize,
    /// From request submission through the last body framing byte in ms.
    pub elapsed_ms: u64,
    /// Delay until the first nonempty fragment of the final payload in ms.
    pub first_body_ms: u64,
}

impl TransferSample {
    /// End-to-end throughput, rounded to the closest decimal kbit/s.
    /// No rate is available if the clock did not advance or no data came in.
    pub fn mean_kbps(self) -> Option<u128> {
        if self.bytes == 0 || self.elapsed_ms == 0 || self.first_body_ms > self.elapsed_ms {
            return None;
        }
        let ms = u128::from(self.elapsed_ms);
        Some((self.bytes as u128 * 8 + ms / 2) / ms)
    }
}

/// A network speed measurement never exposes a URL or downloaded data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasureProgress {
    /// Transfer in progress, potentially still resolving the destination.
    Receiving {
        /// Payload bytes read for the current hop.
        received: usize,
        /// Declared response size for the current hop if known.
        total: Option<usize>,
        /// Monotonic time since submission, including earlier redirects.
        elapsed_ms: u64,
    },
    /// A complete response with valid HTTP framing and status 200.
    Complete(TransferSample),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_throughput_uses_whole_request_and_has_no_unmeasurable_samples() {
        let sample = |bytes, elapsed_ms, first_body_ms| {
            TransferSample {
                bytes,
                elapsed_ms,
                first_body_ms,
            }
            .mean_kbps()
        };
        assert_eq!(sample(1_000_000, 250, 90), Some(32_000));
        assert_eq!(sample(1, 3, 3), Some(3));
        assert_eq!(sample(usize::MAX, 1, 0), Some(usize::MAX as u128 * 8));
        assert_eq!(sample(1, 0, 0), None);
        assert_eq!(sample(0, 10, 5), None);
        assert_eq!(sample(9, 10, 11), None);
    }
}
