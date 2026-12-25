//! Shared messages for the existing string-based transport interface.
//! The shell can print the raw reason and the browser can supply a short,
//! localized explanation. No translations or parsing run in the packet loop.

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
