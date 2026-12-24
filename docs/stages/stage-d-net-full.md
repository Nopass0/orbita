# Этап D — Сеть: полное (TCP-коннекты, DHCP, DNS, HTTP, сокеты) 🔄

## 2026-12-24 · 🔄 POST для форм и приложений

В браузере для телефона и компьютера работают GET и POST через fetch и
XMLHttpRequest. Форма отправляет данные как application/x-www-form-urlencoded.
Тело запроса хранится отдельно от адреса, истории и команды запуска.
API принимает до 12 КиБ текста UTF-8 в формате JSON, обычного текста или
закодированной формы. Заголовки Host, Origin, Content-Type и Content-Length
формирует сетевой стек. Заявка и перенаправления ограничены исходным сайтом.
При 301, 302 и 303 клиент переходит на GET. Для 307 и 308 разрешено сохранить
тело на том же сайте. Повторная загрузка страницы не отправляет форму снова.
Вкладка может отменить fetch через AbortController независимо от стилей и
ресурсов других страниц.

На хосте прошли четыре проверки POST в orbita-net и orbita-web, включая
TLS 1.3 с независимым сервером Rustls, и две проверки загрузки подресурсов.
В QEMU TCG на ПК и телефоне 58b команда `scripts/qemu-web.py --post` проверила
по 12 запросов через e1000 с одной загрузкой гостя. Сервер проверял заголовки
и точные тела двух POST. Preact 11.3.0 запросил показания, вычислил 22.5 и
после нажатия получил 64. Вторая кнопка отправила форму `sample=64`. После
ответа 303 браузер запросил `/saved` методом GET и записал адрес в закладку
OrbitaFS. На обоих образах загружались стили, ES-модули, PNG и MOV.

## 2026-12-24 · 🔄 Скрипты и сеть в браузере

Навигация и загрузка подресурсов используют независимые HTTP-заявки.
Для CSS, JavaScript, изображений, сетевого видео и запросов fetch
`orbita-web::Address::same_origin` проверяет протокол, хост и порт.
`orbita-net` проверяет их до подключения и при перенаправлении.
У локального документа нет права читать соседние файлы или сеть.
Модуль JavaScript может импортировать другие модули с того же сайта.
При запросе интерпретатор уступает процессор, состояние сохраняется
до ответа сети. Ограничены число обращений и объём данных.

Тестовая страница `scripts/fixtures/web` загружает сжатые CSS и модули ES,
в том числе неизменённый Preact 11.3.0 из npm с лицензией MIT.
Компонент создаёт кнопку после GET с JSON, обновляет состояние при нажатии
и предлагает отправить результат формой. На хосте прошёл весь путь
при ширине 390 пикселей. На ПК и телефоне в QEMU TCG `scripts/qemu-web.py`
с реальным Preact проверил 11 запросов через e1000, загрузку стилей,
модулей, изображения и MOV, чтение JSON, расчёт 22.5, обратный вызов
`requestAnimationFrame`, получение 64 по нажатию и новую кнопку компонента.
После отправки формы проверялось чтение адреса `/record?sample=64`
из закладки OrbitaFS. Оба сеанса прошли с одной загрузкой гостя.

Пока поддержан только GET. Требуются отдельная работа с CORS и cookies,
совместимость с более полным DOM и проверка реальных сайтов вне стенда.

**Даты:** начат 2026-08-29
**Статус:** в работе (порция 1: TCP state machine — готова).
**Цель этапа:** рабочие TCP-коннекты, DNS, HTTP(S), сокеты в SDK, DHCP.

## Цель из roadmap (кратко)

1. `dhcp.rs`: DISCOVER→OFFER→REQUEST→ACK, renewal, интеграция в stack.
2. `tcp.rs`: полная state machine (CLOSED/SYN_SENT/ESTABLISHED/
   FIN_WAIT/CLOSE_WAIT/TIME_WAIT…), retransmit/RTO, window,
   сегментация, `TcpListener::accept`; host-тесты «сегмент×состояние».
3. Сокет-ABI v2 (`socket/connect/send/recv/close/bind`) + SDK
   `TcpStream`/`UdpSocket`.
4. `dns.rs`: A/AAAA-резолвер, кэш, /etc/resolv.conf.
5. `http.rs` + TLS (отдельный крейт orbita-tls).
6. Wi-Fi/BT транспорты (для железа, этап J).
7. `netcfg` настройка ip/mask/gw/dns + virtio-net.

## Лог прогресса

### 2026-08-29 — порция 1: TCP state machine (чистая логика) ✅

**Сделано:**
- `orbita-net/src/tcp_state.rs` (новый модуль):
  - `TcpState` — 11 состояний RFC 793 (Closed..TimeWait) +
    `can_send_data`/`is_closed`;
  - `TcpControlBlock` — snd/rcv ISN/NXT-счётчики;
  - `on_segment(seq, ack, flags, len) -> TcpAction` — полный переходный
    матрикс: активное/пассивное открытие (SYN+ACK, simultaneous open),
    данные (in-order ack / out-of-order re-ACK), teardown (FIN→
    CloseWait/FinWait1, simultaneous close→Closing, TimeWait→timeout),
    RST из любого состояния, Drop для мусора;
  - `close()` (FIN жрёт sequence number), `timeout()` (TimeWait expiry),
    `data_sent`/`send_header` для передачи данных;
  - `TcpAction::{Send(SendPlan), Opened, Closed, Drop}` — без I/O, без
    alloc, без таймеров: сокет-слой кормит сегменты и исполняет actions.
- **21 host-тест**: матрица сегмент×состояние (active/passive open,
  simultaneous open/close, out-of-order, дубликаты, retransmitted SYN,
  half-close данные в CloseWait/FinWait2, RST, TIME_WAIT-таймаут).

**Грабли:** первый вариант close() не advancing snd_nxt на FIN —
тесты поймали мгновенно (ACK-валидация FinWait1/Closing ломалась) —
починено, ожидания обновлены.

**Тесты:** orbita-net 46 passed / 0 failed (25→46); workspace 110/0.

**Дальше (порция 2):** интеграция в `stack.rs` — TcpSocket над
TcpControlBlock: parsing→on_segment→build/send через e1000, очередь
retransmit (таймер на poll-тиках), `TcpListener::accept`; loopback-тест
в QEMU (соединение с самим собой).

---
*(шаблон порции: дата → Сделано/Тесты/Дальше; статусы: ⬜ planned,
🔄 in progress, ✅ done, ⚠️ blocked)*

### 2026-08-29 — порция 2: TCP в живой ОС (loopback-коннект) ✅

**Сделано:**
- `orbita-net/src/tcp_socket.rs`: `TcpEndpoint` (адрес-тупл + TCB + rx-буфер
  + parent-listener) + `find_endpoint` (точное совпадение → listener).
- `stack.rs`: TCP-слой — `receive_tcp` (демультиплексирование; SYN на
  listener → спавн child'а со свежим ISN), `tcp_emit` (TCP+IP+Ethernet;
  **software-loopback**: кадр на свой IP → очередь `loopback_rx`, иначе
  pending_tx+ARP), `tcp_pump` (дренаж очереди, до 64 кадров),
  публичный API: `tcp_listen/tcp_connect/tcp_state/tcp_send/tcp_take_rx/
  tcp_accept/tcp_close`.
- **FSM-фиксы, найденные интеграцией**: Listen-ветка не advancing snd_nxt
  на SYN+ACK (child-соединения жили с кривым ISN — данные шли
  out-of-order); SYN+ACK в SYN-SENT теперь валидирует ack == isn+1.
- Ядро: TCP loopback self-test при буте (connect→established, echo
  19 байт, graceful close) — маркеры `tcp loopback connect/echo ok`
  (CI).

**Тесты:** orbita-net 50/0 (+4 loopback: handshake с проверкой
rcv_nxt==snd_nxt обеих сторон, echo roundtrip, close, no-listener);
workspace **114/0**; QEMU ×3: tcp=1/1/1, kill-ok, ring3, boots=1.

**Дальше (порция 3):** SDK-сокеты (`sys::net::TcpStream` через ABI v2),
retransmit/RTO, RST на закрытые порты, сегментация >512 байт, DHCP.

### 2026-08-29 — порция 3: сокеты в приложениях (SDK TcpStream) ✅

**Сделано:**
- `orbita-abi`: номера 20–24 (SOCKET_CONNECT/SEND/RECV/CLOSE/STATE).
- Ядро `abi.rs`: NET_STACK-глобал (+install), TCP_SERVICE-хук, обработчики
  сокетов с сервисными раундами `tcp_progress` (pump + echo) внутри
  syscall — приложения делают прогресс без главного цикла.
- Ядро `main.rs`: echo-сервис на 127.0.0.1:9090 (listener + conn,
  CloseWait-рециклинг — закрытая стороной клиента сессия завершается и
  принимается новая).
- SDK `sys::net::TcpStream`: connect("ip:port")/write/read/close +
  BadAddress/ConnectFailed; парсинг dotted-quad.
- `sysinfo`: живой TCP-раундтрип через сокеты (`[app] net tcp echo ok:
  orbita-net`, CI-маркер).

**Грабли (важно, в логах выше):**
- **Контракт регистров syscall-шлюза**: kernel-диспетчер (Win64) калечит
  ВСЕ volatile-регистры (rax rcx rdx r8-r11), а SDK-asm объявлял только
  rcx/r11 — LLVM держал значение в rdx живым через syscall → мусорный
  req-указатель/нули (поймано дизассемблом приложения: `mov %rdx,%rdi`
  без перезагрузки rdx). Фикс: полный clobber-набор в SDK `raw()`.
- Два живых `&mut` на NetworkStack через AtomicPtr (UB) — явная передача
  `&mut` в tcp_progress.
- Echo-сервис не принимал новое соединение, пока держал полузакрытое
  (CloseWait) — рециклинг.

**Тесты:** host 138/0; QEMU ×2: `net tcp echo ok` ×2 (ring0 + ring3),
boots=1, все прежние маркеры; SDK unknown-none чист.

**Дальше (порция 4):** RST на закрытые порты, сегментация >512 байт,
retransmit/RTO, UDP-сокеты; DHCP (D.1).

### 2026-08-29 — порция 4: DHCP-клиент (машина готова, live-пруф 🔄) 🔄

**Сделано:**
- `orbita-net/src/dhcp.rs`: кодек (BOOTP+магия+опции 53/50/54/51/1/3/55,
  DISCOVER/OFFER/REQUEST/ACK/NAK) + клиентская машина
  Init→Selecting→Requesting→Bound (NAK → рестарт обмена), broadcast-флаг,
  xid-фильтрация; **5 host-тестов** (полный обмен, чужой xid, NAK,
  мусор/BOOTREQUEST-отлів).
- `stack.rs`: `dhcp_start()` (DISCOVER broadcast через Ethernet-интерфейс,
  IP-source 0.0.0.0 по RFC 2131), UDP-крюк 67→68 → `dhcp_input`,
  Bound → конфигурация интерфейса (адрес/маска→prefix/роутер),
  `udp_broadcast_frame` (ETH+IP+UDP сборка).
- Ядро: главный цикл запускает DHCP один раз, маркер
  `dhcp discover sent` (получен в QEMU), `dhcp bound ok (...)` при лизе.

**Честно (live-пруф не закрыт):** в QEMU SLIRP DISCOVER отправляется
(маркер в serial), OFFER не наблюдается — ни одного входящего UDP.
Подозреваемые: e1000 TX-путь широковещательного кадра 303 байта /
ожидания SLIRP (опции/чексуммы). Диагностика — первая задача порции 5.

**Тесты:** host net 55 (50→55), workspace **143/0**; build 0 warnings.

**Дебаг-апдейт (filter-dump):** PCAP доказывает — DISCOVER УХОДИТ,
OFFER ОТ SLIRP ПРИХОДИТ на NIC (оба в дампе), ни одного drop-ивента:
кадр не всплывает из `e1000 poll_rx()` вовсе. Точная цель следующей
порции — RX-дескрипторы/кольцо e1000 (TX подтверждён).

### 2026-08-29 — порция 5: DHCP live — лиз от SLIRP ✅ (RCTL-фикс e1000)

**Корневой баг RX:** `RCTL` программировался только с EN — без **BAM**
(broadcast) и **MPE** (multicast). Юникаст-ARP поэтому всегда работал,
а broadcast-DHCP-OFFER и multicast-IPv6-шум отбрасывались железом
молча (RDH=0 вечно — доказано зондом `rx_head_debug`; filter-dump PCAP
показывал кадры на NIC). Фикс: `EN|BAM|MPE|SECRC`.

**Результат (каждый бут, CI-маркер):**
```
dhcp discover sent (txid=0xb170001)
dhcp bound ok (eth-e1000 10.0.2.15/24 gw=10.0.2.2 up)
```
Полный обмен DISCOVER→OFFER→REQUEST→ACK живьём против QEMU SLIRP,
интерфейс конфигурируется лизом (адрес/маска→prefix/роутер).

**Тесты:** QEMU ×2: dhcp=1, tcp=2 (ring0+ring3), ring3, kill, script,
boots=1; host 143/0. `rx_head_debug` оставлен в драйвере как
диагностический API.


### Частичные чтения TCP

Буфер приложения короче ответа больше не отбрасывает остаток очереди:
за один вызов возвращается не более 512 байт. `sysinfo` собирает ответ
локального гостевого эхо-сервиса в нескольких чтениях с буфером до
трёх байт. Это не проверка обмена двух гостей или внешнего интернета.

## 2026-12-12 — просмотр очереди UDP 🔄

- `NetworkStack::udp_peek`, ABI `SOCKET_UDP_PEEK` (70), C-адаптер и
  `UdpSocket::peek_from/peek` используют общую с чтением проверку буферов.
- ✅ Новый host-тест проверяет пустую очередь, нулевой и короткий буферы,
  адрес, порядок двух пакетов и закрытие. В QEMU проверено повторное
  чтение целого сообщения и `WouldBlock` после извлечения.
- Далее остаются фильтрация по подключённому UDP-партнёру, IPv6, IGMP,
  таймеры TCP и раздельное закрытие направлений.

## 2026-12-12 — раздельное закрытие TCP и подключённый UDP 🔄

- В `tcp_state.rs` и `stack.rs` приём продолжается в FIN-WAIT-1/2,
  включая данные с последним FIN. EOF наступает после чтения очереди.
  Закрытие слушателя сохраняет принятые соединения. Новый UDP-фильтр
  проверяет адрес и порт отправителя для очереди и входящих пакетов.
- В `orbita-sdk/src/sys/net.rs` реализованы UDP, TCP shutdown, try_read,
  peek и local_addr. Непустой буфер различает EOF и WouldBlock.
- ✅ 6 новых тестов сетевого стека и 2 теста SDK. Общий тест TCP
  прошёл на Windows. В workspace прошли 673 теста, 13 пропущены.
- 🔄 Запуск через WHPX завершился до UEFI с `No accelerator found`.
  В госте требуется проверить FIN, EOF и взаимодействие SDK со std.
  Далее нужны RTO, управление окном, IGMP и IPv6.

## 2026-12-12 — ожидание POSIX-сокетов 🔄

- В `sdk/c/socket_wait.h`, `socket.c` и `unistd.c` операции TCP и UDP
  используют опрос готовности ядра и передают управление через
  `thrd_yield`. Поддержаны `O_NONBLOCK`, `MSG_DONTWAIT`, TCP
  `MSG_WAITALL` и состояния незавершённого `connect`.
- ✅ WHPX, смешанный образ, один вход в UEFI. В ring 3 C и C++ проверили
  ожидание другого потока, EAGAIN, короткий результат при EOF и повторное
  использование fd. Коды выхода 23 и 27 в обоих режимах.
- ✅ В WHPX также проверены прежние сценарии std с half-close TCP,
  клонами, фильтрацией UDP, обменом между SDK и std.
- 🔄 Остались таймеры TCP, ожидание без опроса, IPv6, MSG_OOB
  и сочетание MSG_WAITALL с MSG_PEEK на TCP.

## 2026-12-12 — срочные данные, RTO и keepalive 🔄

- `orbita-net/src/tcp.rs`, `tcp_socket.rs`, `stack.rs` передают URG,
  учитывают срочную отметку в очереди и поддерживают просмотр без
  потребления на границе срочных данных и EOF. Для принятых соединений
  наследуются TTL, SO_SNDBUF, SO_OOBINLINE и параметры keepalive.
- `tcp_timers.rs` хранит неподтверждённые сегменты, обрабатывает
  частичные ACK и переход через ноль, ограничивает очередь, повторяет
  SYN, SYN+ACK, данные и FIN. Добавлены истечение TIME_WAIT и пробы
  keepalive. `abi.rs` и `gui.rs` передают время TSC при обслуживании сети.
- ✅ 90 тестов orbita-net. Потерю пакетов, интервалы повторов, исчерпание
  попыток и восстановление готовности после ACK проверили на хосте.
  В WHPX проверили обычный обмен, паузу с keepalive, короткую запись,
  таймауты чтения, срочные данные и просмотр очереди из C/C++.
- 🔄 Нужны IRQ сетевого устройства и парковка потоков, IPv6, управление
  окном и перегрузкой, адаптивный RTO, linger, Nagle и остальные опции.
  Потерю кадров на пути через NIC в госте отдельно не проверяли.

## 2026-12-12 — RX IRQ e1000 и TCP 🔄

- В `tcp_flow.rs`, `tcp_timers.rs` и `stack.rs` добавлены окно приёма,
  учёт окна партнёра, slow start, аддитивный рост, снижение окна после
  RTO, пробы при нулевом окне, Nagle и аварийное закрытие через RST.
- ✅ 94 теста orbita-net, включая потерю обновления окна, освобождение
  буфера после ACK и задержку второго короткого сегмента.
- 🔄 Остаются IPv6, SACK, fast recovery, адаптивный RTO и более полная
  поддержка socket options.

## 2026-12-12 — IPv6 loopback plumbing

- Добавлен `stack/v6.rs`: разбор/сборка фиксированного IPv6-заголовка,
  checksum с IPv6 pseudo-header для TCP/UDP, UDP6 endpoints и
  TCP6-демультиплексирование.
- `TcpEndpoint` получил `Option<(Ipv6Addr, Ipv6Addr)>`; IPv4-демультиплекс
  исключает IPv6-эндпоинты. `emit_endpoint` выбирает `emit_tcp6`.
- Работает IPv6 **loopback**: `udp6_bind/udp6_send_to/udp6_recv` и
  `tcp6_listen_at/tcp6_connect` с рукопожатием и передачей данных.
- ✅ 98 тестов orbita-net, включая IPv6 UDP и TCP loopback, а также
  проверку checksum и доставки кадра.
- 🔄 Ограничения: нет IPv6-адресации интерфейсов, NDP/соседского
  разрешения, extension headers, ABI-обёрток `AF_INET6` и non-loopback
  отправки. IPv6 пока не входит в C/Rust std API.

## 2026-12-12 — IPv6 TCP в C ABI

- ABI: `SOCKET6_TCP_CONNECT` (103), `SOCKET6_TCP_LISTEN` (104),
  `SOCKET6_LOCAL` (105), `SOCKET6_PEER` (106). Адрес — 18 байт
  (16 байт IPv6 + big-endian порт).
- `orbita-net`: `tcp6_local`/`tcp6_peer`; C SDK `socket6.c` —
  `socket(AF_INET6, SOCK_STREAM)` и `bind`/`listen`/`connect`/`accept`/
  `getsockname`/`getpeername`/`shutdown`/`send`/`recv` над loopback.
- `poll`/`select`/`read`/`write`/`close` распознают IPv6 fd через
  `orb_socket6_*`.
- ✅ Host: `check-c-sdk-socket.sh` проверяет IPv6 TCP bind/listen/
  connect/accept/getsockname/getpeername/send/recv, а
  `check-c-adapters.py` — тот же срез; `cargo test --workspace` — 0 failed.
- ✅ Гость C/C++ QEMU TCG: `AF_INET6` TCP loopback `::1:48004`
  bind→listen→connect→poll→accept→write→read→shutdown→close;
  `c-hello exit=23`, `cpp-hello exit=27`, `boots=1`.
- ✅ Rust std QEMU TCG: IPv4 `std-demo exit=0`, `std-libraries exit=0`.
- 🔄 UDP6, `sockaddr_in6` options/`inet_pton`, non-loopback IPv6 и
  Rust std `AF_INET6` пока не реализованы.

## 2026-12-12 — IPv6 UDP в C ABI

- ABI: `SOCKET6_UDP_BIND` (107), `SOCKET6_UDP_CONNECT` (108),
  `SOCKET6_SENDTO` (109), `SOCKET6_RECV` (110), `SOCKET6_PEEK` (111).
  UDP6 id — `UDP6 | index` с `UDP6 = 1 << 30`, чтобы id оставался
  положительным в C-статусах; `SOCKET_UDP_POLL`/`CLOSE` уже
  диспетчеризуют по этому биту.
- `socket6.c`: `socket(AF_INET6, SOCK_DGRAM)`, `bind`/`connect`,
  `sendto`/`recvfrom`, `send`/`recv`, `read`/`write`, `poll`/`select`;
  `sockaddr_in6` ↔ 18-байтовый endpoint.
- ✅ Host: socket-host проверяет UDP6 bind/connect/sendto/recvfrom,
  source `sockaddr_in6`, `send`/`recv`, close; все C-скрипты и
  `check-c-adapters.py` — 0; `cargo test --workspace` — 0 failed.
- ✅ Гость C/C++ QEMU TCG: UDP6 `::1:48005`
  bind→sendto→poll→recvfrom→connect→send→poll→recv→close;
  `c-hello exit=23`, `cpp-hello exit=27`, `boots=1`.
- ✅ Rust std QEMU TCG: IPv4 `std-demo exit=0`, `std-libraries exit=0`.
- 🔄 Остаётся: non-loopback IPv6, NDP, `inet_pton`/`inet_ntop` для
  IPv6, IPv6 sockopt и Rust std `AF_INET6`.

## 2026-12-12 — IPv6 sockopt и inet_pton/inet_ntop

- `socket.c`: `inet_pton`/`inet_ntop` для `AF_INET` и `AF_INET6`
  (`::`-сжатие, полная и компрессированная форма, `ENOSPC`/`EAFNOSUPPORT`).
- `socket6.c`: `orb_socket6_setsockopt`/`getsockopt` —
  `SO_REUSEADDR`, `SO_ERROR`, `SO_TYPE`, `SO_PROTOCOL`, `SO_DOMAIN`,
  `SO_ACCEPTCONN`, `SO_SNDBUF`/`SO_RCVBUF`, `SO_RCVTIMEO`/`SO_SNDTIMEO`;
  таймауты применяются в `accept`/`read`/`recvfrom`/`write`.
- `SOCK_DGRAM`-сокеты принимают `IPPROTO_UDP`; `accept` ждёт соединения
  вместо мгновенного `EAGAIN`.
- ✅ Host: `socket-host` проверяет inet_pton/ntop (IPv4 и IPv6, сжатие,
  ошибки) и sockopt для TCP/UDP; все C-скрипты и
  `check-c-adapters.py` — 0; `cargo test --workspace` — 0 failed.
- ✅ Гость C/C++ QEMU TCG: `inet_pton`/`inet_ntop` `::1`, sockopt
  `SO_DOMAIN`/`SO_TYPE`/`SO_PROTOCOL`/`SO_REUSEADDR`/`SO_RCVTIMEO`;
  `c-hello exit=23`, `cpp-hello exit=27`, `boots=1`.
- 🔄 Остаётся: non-loopback IPv6, NDP, IPv4-mapped `::ffff:a.b.c.d`
  в `inet_pton`, IPv6 multicast sockopt и Rust std `AF_INET6`.

## 2026-12-13 — link-local IPv6 и NDP

- `NetworkInterface` получил `link_local: Option<Ipv6Addr>`; адрес
  строится из MAC по modified EUI-64 (`fe80::/64`), loopback остаётся
  без link-local.
- `v6.rs`: NDP-соседи (`Neighbor`), очередь `Pending6`, ICMPv6
  NS (135) и NA (136) с checksum, solicited-node
  multicast, source/target link-layer options. `emit_ipv6` выбирает
  Ethernet-интерфейс, разрешает MAC через NDP, при промахе отправляет
  NS и держит пакет до NA. UDP6 и TCP6 используют этот путь вместо
  loopback-only.
- ABI 114 `NET_IPV6_LINK_LOCAL` возвращает 16 байт адреса; C SDK —
  `orb_ipv6_link_local`.
- ✅ Host: `cargo test -p orbita-net` — 100 (EUI-64, NS build/checksum,
  NA learning/flush, NS→NA); `cargo test --workspace` — 55 ok;
  `check-c-adapters.py` — 0; `check-c-sdk-acl.sh` — 0.
- ✅ Гость C/C++ QEMU TCG: probe получает link-local, bind UDP6 на него
  и отправляет на соседний link-local адрес (пакет уходит в NDP-очередь);
  `c-hello exit=23`, `cpp-hello exit=27`, `boots=1`.
- 🔄 Остаётся: реальный NDP-обмен с QEMU-соседом/роутером, router
  discovery, non-link-local routing, IPv6 multicast и extension headers.

## 2026-12-13 — IPv6 router discovery и non-link-local routing

- `NetworkInterface` хранит `ipv6_global`, `ipv6_router` и
  `ipv6_router_lifetime`.
- ICMPv6 RS (133) отправляется `router_solicit` на `ff02::2`; RA (134)
  разбирает source link-layer и prefix information, строит global-адрес
  из prefix + EUI-64 IID, запоминает router lifetime/MAC.
- `emit_ipv6` выбирает global source (или link-local fallback), для
  non-link-local destination берёт router как next hop, иначе on-link
  destination; NDP-очередь теперь хранит next hop отдельно от IPv6
  destination.
- ABI: `NET_IPV6_GLOBAL` (121), `NET_IPV6_ROUTER_SOLICIT` (122);
  C SDK `orb_ipv6_global`/`orb_ipv6_router_solicit`.
- ✅ Host: `cargo test -p orbita-net` — 101 (RS build/checksum, RA
  prefix/router learning, routed frame через router MAC);
  `cargo test --workspace` — 55 ok; `check-c-adapters.py` — 0.
- ✅ Гость C/C++ QEMU TCG: probe получает link-local, шлёт RS, читает
  optional global, отправляет UDP6 на non-link-local `2001:db8::42`
  (пакет уходит через NDP/router path); `c-hello exit=23`,
  `cpp-hello exit=27`, `boots=1`.
- 🔄 Остаётся: проверка реального RA от QEMU/роутера, router
  preference, DHCPv6, multicast и extension headers.

## 2026-12-13 — IPv6 multicast join/leave и MLD

- UDP6 endpoint хранит `multicast`-группы и `multicast_loop`;
  `udp6_join_multicast`/`udp6_leave_multicast` отправляют MLD
  membership report (131) / done (132), input6_udp доставляет по
  группе, а send локально зацикливает multicast при loop=true.
- ABI `SOCKET6_JOIN_MULTICAST`/`LEAVE_MULTICAST` (127/128); C SDK
  `IPPROTO_IPV6` + `IPV6_JOIN_GROUP`/`IPV6_LEAVE_GROUP` и
  `struct ipv6_mreq`.
- ✅ Host: `cargo test -p orbita-net` — 102 (MLD report/checksum,
  join/send/loop/leave); `cargo test --workspace` — 55 ok;
  `check-c-sdk-socket.sh` — 0; `check-c-adapters.py` — 0.
- ✅ Гость C/C++ QEMU TCG: join `ff02::1234`, send/poll/recv, leave;
  `c-hello exit=23`, `cpp-hello exit=27`, `boots=1`.
- 🔄 Остаётся: MLDv2 source filters, IPv6 multicast routing и
  extension headers.

## 2026-12-23 — встроенный HTTP и серверная консоль 🔄

- `orbita-proto::BootInfo` допускает отсутствие framebuffer. В
  `orbita-kernel` добавлены `--features server` и параметр UEFI
  `profile=server`, обслуживание сети и локальный COM1 без GOP.
  Серверная загрузка пропускает автозапуск ELF.
- `orbita-net/src/stack/http.rs` обрабатывает GET и HEAD по мере
  готовности TCP. Ограничены очереди, время и размер документа.
  `server start/publish/status/stop` доступны через обычный shell.
- ✅ Пять новых тестов сети проверяют разбиение заголовка, половинное
  закрытие, запросы в параллель, замену документа, ограничения и
  повторное использование слотов. Три новых теста shell проверяют
  синтаксис, UTF-8, CRLF, отмену и потерю байтов UART.
- ✅ [QEMU Q35/TCG, 512 МиБ, OVMF, e1000](../server.md) без VGA
  проверил ввод команд COM1, DHCP, шесть HTTP-запросов с хоста,
  публикацию, остановку, повторный запуск и неизменность исходных
  образов. В этой проверке использовали сборку с `--features server`.
- ⬜ Проверить передачу аргумента через отдельный загрузчик UEFI и
  обмен двух приложений в разных Orbita VM. Не проверены физические
  платы, производительность при высокой нагрузке и публичное развёртывание.

## 2026-12-23 — клиент HTTP для браузера и shell 🔄

- `orbita-net/src/stack/fetch.rs` и `fetch/decode.rs` выполняют
  ограниченные шаги DNS, TCP, GET и декодирования. Поддержаны ответы
  фиксированной длины, chunked и EOF. DHCPv4 учитывает option 6.
  Графический `KernelPort` и команды `fetch start/poll/save/cancel`
  разделяют транспорт с отдельными идентификаторами запросов.
- ✅ `cargo test -p orbita-net -p orbita-shell` дал 141 тест сети,
  40 тестов shell и 2 doctest. В числе новых проверок есть 100
  повторных обменов с переиспользованием приватных слотов, сообщение
  64 КиБ, тест DNS на loopback, отмена, срок ожидания, разрыв ответа,
  ошибки размера и раздельное владение загрузками.
- ✅ [QEMU с серверным профилем](../server.md) проверил получение и
  сохранение 19 байт локальной страницы. Через отдельный guestfwd хост
  принял запрос e1000 и отдал две части chunked-ответа. В госте наблюдали
  прогресс 5 байт, итоговые 11 байт и точное содержимое `hello-world`.
- ⬜ Остаются TLS, сжатие, редиректы, повтор DNS по TCP и проверка
  на внешнем DNS-сервере. Этот сценарий не проверяет рендеринг сайта.

## 2026-12-24 · 🔄 Данные Ethernet в настройках

- `KernelPort::ethernet` и `apps/settings/details.rs` передают адреса
  активного проводного интерфейса в карточку настроек и общий буфер.
  При отсутствии адресов поля остаются пустыми или недоступными.
- Модульный тест строк интерфейса прошёл. В QEMU e1000 прошли DHCP,
  TCP loopback и echo. Адреса из карточки проверены через вставку в
  Редактор. [Кадры проверки](../screenshots.md#dec24-region).
- Далее добавить выбор при нескольких сетевых устройствах и управление
  беспроводными адаптерами при наличии драйвера.

## 2026-12-24 — 🔄 Клиент TLS 1.3

- `orbita-net/src/stack/fetch/secure.rs` добавляет Rustls в кооперативный
  клиент HTTP. `orbita-kernel/src/entropy.rs` запускает генератор из UEFI
  RNG, RDSEED или RDRAND. При ошибке проверки сертификата, недоступных
  часах или отсутствии источника случайности загрузка прерывается.
  Повторить неудачный запрос можно прямо из `fetch start`.
- `orbita-vm` поддерживает `--network` в двух профилях. Для сетевого
  доступа используются NAT и e1000. По умолчанию адаптер отключён.
  Рабочий стол и телефон прошли `--network --smoke`. Серверный образ
  для дистрибутива переведён на штатную цель с SSE2.
- ✅ 145 тестов сети, 1058 тестов workspace, 13 пропущены. Rustdoc 26
  пакетов, 29 проверок VM, 35 Python. `scripts/qemu-https.py` на отдельном
  тестовом образе проверил отказ при несовпадении IP, повторный запрос,
  ALPN, промежуточные 6 байт и сохранение всех 54 байт. В обычном образе
  проверен отказ без источника случайности и при неизвестном издателе.
  `scripts/qemu-server.py` подтвердил HTTP и COM1 на обычной сборке.
- ⬜ Провайдер экспериментальный. Не подтверждены публичные сайты
  (внешнее имя не разрешилось и на хосте), аппаратная сеть, TLS сервера
  и HTTP/2. Далее добавить перенаправления и распаковку ответов.
  [Ограничения и воспроизведение](../server.md#https).

## 2026-12-24 — 🔄 Адреса, распаковка и доставка между кадрами

- Новый `orbita-web` разделяет обработку URL между браузером и стеком.
  Поддержаны Unicode, IDNA, 301/302/303/307/308 с конечным адресом,
  ограниченные промежуточные ответы и проверка смены схемы.
  `stack/fetch/encoding.rs` проверяет gzip и deflate порциями до 16 КиБ.
- `NetworkStack::service_downloads` и `gui::service_network` продвигают
  загрузки между кадрами. Готовые результаты хранятся до получения,
  отмены либо истечения срока. На loopback с 50 тактами сети на кадр
  64 КиБ доставлены за 131 такт вместо 900.
- ✅ 1067 тестов workspace, 13 пропущены. 152 сетевых, 2 для URL.
  Rustdoc 27 пакетов, обе цели UEFI, SDK. В QEMU `qemu-server.py`
  прошёл перенаправление, 103 и сохранение 55 000 байт после gzip.
  `qemu-https.py` повторил эти проверки и обмен TLS 1.3.
- ⬜ Далее проверить сеть вне QEMU и потоковую запись больших файлов.
