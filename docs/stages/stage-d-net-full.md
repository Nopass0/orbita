# Этап D — Сеть: полное (TCP-коннекты, DHCP, DNS, HTTP, сокеты) 🔄

## 2026-12-26 · ✅ Разные маршруты для двух сайтов с общим IP

[Стек Orbita](../../crates/orbita-net/src/vpn/routing.rs) сопоставляет указанный в запросе домен с локальными правилами. Решение для домена относится только к конкретному соединению TCP. Глобальная маршрутизация для этого адреса, чужой вкладки или UDP сохраняется. Запрос к DNS из профиля остаётся внутри WireGuard. Запрошенный защищённый маршрут за пределами сети провайдера отклоняется без попытки открытой передачи.

Прошли 280 тестов `orbita-net`. В одном из [сценариев](../../crates/orbita-net/src/stack/tunnel/tests/rules.rs) клиент запросил адрес через настоящий сеанс WireGuard между двумя стеками в памяти. Затем открыл `http://pages.example.ru/guide` на третьем стеке по правилу `direct .ru`. Сервер получил исходное имя в `Host`, клиент получил HTTP 200 и проверил тело. Отдельно проверены второй домен на том же IP, отзыв доступа при отключении, замена порта и фрагментация. Это проверка сетевого API без внешнего сервера.

## 2026-12-26 · ✅ Управление WireGuard из терминала и сценариев

Команда [`vpn`](../vpn.md#терминал-и-сценарии) даёт администратору список локальных профилей, проверку файла, запуск, проверку готовности, счётчики и отключение. Служба общая с системными настройками. Оболочка проверяет роль сеанса и форму имени, не выводит ключи. Прошли 64 теста `orbita-shell`.

В [проверке](../../scripts/qemu-vpn.py) с `--shell` гостевая система x86-64 прочитала профиль с пробелом в имени. Тест сверил отсутствие трафика до запроса на подключение, ответ независимого узла BoringTun на ICMP, по 56 байт в каждую сторону, имя, защищённый маршрут и возврат в состояние `off`. [Терминал](../screenshots.md#dec26-vpn-shell).

## 2026-12-26 · ✅ Системный туннель WireGuard для IPv4

[Профиль WireGuard](../vpn.md) выбирает до 32 IPv4-маршрутов и DNS внутри туннеля. Переключение политики сбрасывает устаревшие подключения. Служебные пакеты обрабатываются отдельно от приложений. При пропадании линии стек не выпускает защищённые пакеты через сеть по умолчанию. Индикатор ждёт подтверждения связи от узла. Пустой опрос состояния не копирует строки настроек.

В `orbita-net` прошли 264 теста, в том числе обмен между двумя стеками Orbita, проверка совместимости с BoringTun на Linux, обрыв и восстановление канала с очередью UDP. [Движок](../../crates/orbita-net/src/stack/tunnel/engine.rs) использует стандартный протокол через `wireguard-sans-io`. Ключи профиля не входят в статус и диагностическую сводку. Этот этап проверяет стек в памяти.

## 2026-12-26 · ✅ Отправка TLS с учётом окна TCP

[Нативная передача HTTPS](../tcp-receive.md#подача-данных-tls-в-tcp)
за один опрос отправляет до четырёх сегментов. Перед каждым сегментом
проверяется свободное место. При остановке продолжается передача с первого
неотправленного байта.

В [локальной проверке](../../crates/orbita-net/src/stack/fetch/secure.rs)
с POST 12 288 байт через TLS 1.3 на порту 8443 число опросов снизилось
с 32 до 14. Передано 13 137 байт шифротекста в обоих случаях. Целостность
запроса проверена также при лимитах TCP 177 и 1 065 байт.
Все 253 теста `orbita-net` в режиме release прошли.

## 2026-12-26 · ✅ Один поиск DNS для параллельных ресурсов страницы

[Совместный поиск](../browser-dns.md#одновременные-запросы-одной-страницы)
сохраняет отдельные сроки и права на запросы. Ожидающий файл может
продолжить поиск после отмены другого, в том числе при переходе DNS
на TCP. Разные документы, источники, профили DNS и параметры клиента
не объединяются.

Для восьми ресурсов одного документа до первого ответа количество
запросов по loopback и сокетов DNS снизилось с восьми до одного. Медиана
времени постановки серии снизилась с 26,03 до 19,60 мкс (−24,7 %).
Проведено по восемь замеров каждого варианта по 8 000 серий на одном
логическом CPU. Это локальная работа сетевого стека до ответа DNS.

[Нативная загрузка HTTPS](../../crates/orbita-net/src/stack/fetch/secure.rs)
проверена на порту 8443 через TCP, TLS 1.3 и HTTP с одноразовым сервером
внутри теста. Проверены SNI, Host, код ответа и тело. Правила проверки
сертификата, изоляция источников и политика расширений остались прежними.
Выполнена 251 проверка `orbita-net` в режиме release и столько же
с дополнительной диагностикой `web-timing`.

## 2026-12-26 · ✅ Передача архивов приложений Android до 8 МиБ

Браузер может принять APK до 8 МиБ. Дополнительный бюджет получает
только навигация GET с полным ответом HTTP 200 без сжатия содержимого,
с известной длиной или завершённой передачей chunked. Выбор зависит от
MIME и при необходимости от пути без параметров. Передача остаётся
ограниченной 2 МиБ для обычного документа, ресурса, интервала или POST.
На границе проверяются первые байты ZIP, после загрузки проверяется
полный каталог. Вкладка не передаёт увеличенный ответ рендереру HTML.

Прошли 238 тестов `orbita-net`. Проверены порядок и повтор заголовков,
103 Early Hints, обход через строку запроса, 404, упаковка HTTP, короткое
тело, отсутствующий конец chunked и переполнение суммарного счётчика.

## 2026-12-24 · ✅ Системный генератор для JavaScript обоих браузеров

[Web Crypto](../browser.md#случайные-данные-для-страниц) заполняет девять
видов целочисленных представлений через `crypto.getRandomValues`. Страницы
HTTPS и локальных серверов могут создавать `crypto.randomUUID()` версии 4.
Обычный HTTP за пределами локального компьютера получает только первый метод.
При отказе системного генератора массив остаётся прежним. На один запрос
доступно 65 536 байт, на одно вычисление 1 МиБ. Поддержки `crypto.subtle`
пока нет.

В браузере SDK установка DOM получила отдельный предел в 2400 мс.
На QEMU TCG запуск страницы со встроенными сценариями занимал 650 мс,
поэтому прежние общие 500 мс могли истечь ещё до исполнения кода страницы.
Лимит самого сайта прежний. Число проверок QuickJS и заданий Promise
ограничено на оба этапа вместе.

Проверены все 22 теста `orbita-js` и 171 тест браузера SDK, включая
производственную сборку React 18 и [общий сценарий](../../tests/ports/web-random.js).
В диагностическом пакете SDK на QEMU x86-64 с отключёнными RDRAND и RDSEED
обработаны два локально сформированных ответа с адресами HTTPS и HTTP.
С источником UEFI RNG сценарии обоих документов вывели `ok`. Без источника
оба сохранили исходный текст и объяснили отказ в консоли. В обоих запусках
`browser`, `hello` и `sysinfo` вернули `exit=0 ring3`.

## 2026-12-24 · ✅ Локальные имена браузера без внешнего DNS

Оба браузера закрепляют `localhost` и домены с окончанием
`.localhost` за петлевым интерфейсом. Имя документа, `Host` и
проверка сертификата остаются привязаны к исходному URL.
[Правило](../browser-dns.md#как-выбирается-сервер) не применяется к
`notlocalhost` и `localhost.example`.

В `orbita-net` прошло 235 тестов. Клиент достиг собственного HTTP-сервера
без внешнего адаптера, сохранив имя `page.tools.localhost`.
В SDK тест `localhost_names_reach_only_loopback_and_retain_the_document_authority`
установил соединение с локальным слушателем. Запрос того же хоста через
пул внешних ресурсов получил `PermissionDenied`.

## 2026-12-24 · ✅ HTTPS и QuickJS в процессе браузера SDK

В QEMU TCG на `qemu64,-rdrand,-rdseed` проверена отдельная
диагностическая копия `apps/browser` с временным центром сертификации
и фиксированным локальным адресом. В обычную сборку приложения
проверочный корень и сценарий автозапуска не входят.

На новом ядре с RNG от UEFI процесс ring 3 запустил QuickJS, затем
отклонил сертификат для `10.0.2.102` при обращении к `10.0.2.101`.
При правильном адресе установлено TLS 1.3. Сервер получил
`GET /check HTTP/1.1`, `User-Agent: OrbitaBrowser/1.0` и
`Accept-Language: ru,en;q=0.8`. Гость сверил статус HTTP 200
и тело ответа. Повторный запуск без источника подтвердил отказ
запуска сценария и защищённого соединения. Обе проверки завершились
`autorun3 browser exit=0 ring3`. Выход во внешнюю сеть был запрещён.

## 2026-12-24 · ✅ Размер TCP-сегментов и обновления приёмного окна

[Стек TCP](../tcp-receive.md) передаёт MSS в SYN и SYN+ACK с учётом
MTU по DHCPv4 и объявлениям маршрутизатора IPv6. При чтении обычного
потока с большим приёмным окном повторный ACK пропускается. Малое
и нулевое окна обновляются сразу. Пройдено 234 теста `orbita-net` и
10 сетевых тестов `orbita-vm` с `window,software,net-test`.

В 12 запусках каждого варианта на гостевом драйвере и адаптере VM
три локальных ответа по 65 539 байт проверены побайтно. Медианы
входящих сегментов с данными уменьшились с 372 до 138,5, отдельных
ACK с 521 до 141,5. Пропускная способность Интернета не измерялась.

## 2026-12-24 · ✅ HTTP и TLS 1.3 в загруженной Orbita VM

[Встроенный шлюз](../../tools/orbita-vm/src/machine/net/mod.rs) связывает
виртуальный Ethernet и сокеты хоста через ограниченные очереди. Есть
DHCP, DNS и исходящие TCP/UDP для IPv4. Входящих перенаправлений нет.
Доступ к loopback хоста требует отдельного флага.
[Сценарии](../vm.md#сеть-и-https-при-прямом-запуске) проверили два
независимых старта ядра, чтение последнего сектора, Vulkan, разрешение
имени и HTTP 200. Для проверки HTTPS использованы ограниченная тестовая
EFI и временный локальный центр сертификации. Гость отклонил чужое имя
до отправки HTTP, установил TLS 1.3 с правильным именем и согласовал
`http/1.1`. В обоих случаях проверены Host, чтение обратно случайного
ответа из 51 байта в OrbitaFS и штатное выключение. Публичные сайты
и декодирование видео эта проверка не покрывает.

## 2026-12-24 · ✅ Передача от гостевого драйвера до HTTP через адаптер VM

`cargo test --locked --offline -p orbita-vm --features window,software,net-test --bin orbita-vm machine::net:: -- --nocapture`
прошёл 10 проверок. Через [драйвер и стек гостя](../../tools/orbita-vm/src/machine/net/guest.rs)
получены `10.0.2.15/24`, шлюз `10.0.2.2` и DNS `10.0.2.3`. Навигация по
`host.orbita.test` и два ресурса вернули HTTP 200. Проверены три тела
по 65 539 байт и имя в Host. Два запроса DNS обслужили три разных
TCP-соединения. Тест подменяет на хосте только ввод и вывод через порты,
не запускает гостевой процессор и ограничен локальным сервером.

## 2026-12-24 · ✅ HTTPS через virtio-rng без RNG процессора и прошивки

В [серверной проверке](../server.md) QEMU TCG загрузил один и тот же
диагностический образ с `server,virtio-rng-probe,orbita-net/https-probe`
на `qemu64,-rdrand,-rdseed`. В двух запусках с устройствами `1af4:1005`
и `1af4:1044` журнал COM1 подтвердил `TLS entropy from virtio-rng PCI`.
Оба гостя отклонили сертификат с неверным IP, затем установили соединение
TLS 1.3 с ALPN `http/1.1` по корректному сертификату, получили HTTP 200,
сохранили и прочитали 54 байта. Третий запуск без устройства вернул
`Для HTTPS нужен источник случайных данных`, обычный HTTP остался доступен.

Во всех запусках проверены DHCP, локальный HTTP, переадресация,
103 Early Hints, gzip и неизменность входных образов. Тестовый корень
действует только в диагностической сборке. Внешние сайты не проверялись.

## 2026-12-24 · ✅ Срок жизни адресов и границы сетевых профилей

[Кэш DNS страницы](../browser-dns.md#кэш-адресов-страницы) вмещает
16 записей. Срок жизни ограничивают ранний срок истечения в цепочке
CNAME и 5 минут. Для отрицательных ответов нужен SOA подходящей зоны,
предел составляет 30 секунд. Переходы, POST, JavaScript, запросы
диапазонов и сторонние ресурсы обходят кэш. Повторная загрузка
статического ресурса проверяет документ, источник, настройки клиента
и фактический порядок DNS, включая адреса, выданные сетью.
Смена подключения завершает ожидающие ответа внешние запросы и
сохраняет принадлежность сокетов IPv6 локальным службам.

`cargo test --locked -p orbita-net -p orbita-web --lib` прошёл
229 и 9 тестов. Проверены истечение срока ровно на границе,
CNAME из нескольких пакетов, NODATA по двум семействам, отсутствие
и несовпадение зоны SOA, перемена адресов DNS, явная настройка
поверх DHCP, раздельные TCP-соединения и отключение кабеля.
Выигрыш в числе обращений подтверждён для повторного запроса
ресурса внутри документа. Измерений скорости Интернета нет.

## 2026-12-24 · ✅ DNS для браузера и команды `fetch`

[Поиск адреса](../../crates/orbita-net/src/stack/fetch/resolve.rs)
уступает управление при ожидании DHCP, ответа UDP и чтении DNS по TCP.
Потеря первого пакета и отказ EDNS приводят к повтору без EDNS. Гость
принимает вопрос с другим регистром, проверяет цепочку CNAME и при
отсутствии A запрашивает AAAA. Смена адреса назначения сохраняет
исходное имя сайта в HTTP и TLS, а также правила доступа к сторонним ресурсам.

До трёх записей `nameserver` из `/etc/resolv.conf` образуют отдельный
профиль. Имена не уходят в DNS, полученные от DHCP, пока действует
ручной профиль. Смена профиля разделяет кэш тела ресурсов и пул простаивающих
соединений. Число сокетов ограничено, при отмене освобождается и занятый
сокет ответа DNS по TCP. [Команды и схема проверки](../browser-dns.md).

`cargo test --locked -p orbita-net --lib` прошёл 217 тестов. В том числе
проверены частичные ответы TCP, подмена владельца записи, цикл CNAME,
отмена, смена профиля и запрос AAAA через IPv6 до HTTP. В QEMU x86-64
с локальными DNS и HTTP команда `fetch` получила шесть ответов HTTP 200
для обычного A, изменения регистра, потери пакета, отказа EDNS, CNAME
и перехода на TCP. Для отсутствующего имени получен NXDOMAIN. Для
имени только с AAAA в IPv4-сети гость сообщил об отсутствии маршрута IPv6.
Внешний DNS через выданный DHCP адрес `10.0.2.3` не ответил. Доступность
сайтов вне стенда и работа на физическом оборудовании не подтверждены.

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

## Сеть, прикладной браузер SDK и Servo

История проверок ниже относится к [браузеру SDK](../sdk-browser.md),
его транспортам и [Servo](../browser-servo.md). У [встроенного браузера](../browser.md)
другие сетевые бюджеты, обработчики и сценарии проверки.

## 2026-12-21 — DHCPv4 DNS и графический клиент HTTP/HTTPS

- ✅ `crates/orbita-net/src/{dhcp,stack}.rs` запрашивает и разбирает
  опцию 6, сохраняет порядок до трёх разных DNS-серверов и обновляет
  `NetworkInterface::ipv4_dns` только при ACK новой аренды. Проверка
  длины выходного буфера учитывает опции запрошенного IP и сервера.
- ✅ Отдельный пакет [Браузер](../sdk-browser.md) на SDK и гостевом Rust std.
  В процессе находятся HTTP/1.1, rustls с проверкой имени и цепочки,
  HTML, формы GET, история и декодирование картинок. Окно принимает
  ограниченные снимки текста и RGB24 по протоколу SDK.
- ✅ Host: 130 тестов orbita-net, включая список DNS и повторную аренду,
  6 тестов браузера с серверами HTTP/TLS на loopback, 5 workspace-тестов
  SDK и 7 UI-проверок браузера, регистрации и монтирования ресурсов.
  Гостевой ELF с поддержкой изображений — 1 819 128 байт.
- ✅ QEMU: HTTP по адресу хоста, PNG, Tab и Enter, возврат, закладки,
  нормальное завершение процесса. 🔄 Проверить отдельно разрешение имён
  через DHCP и HTTPS во внешней сети. Поддержка JavaScript описана
  в [этапе F](stage-f-ui.md). Формы POST пока не поддерживаются.

## 2026-12-22 · 🔄 Внешний HTTPS и сборка библиотек в госте

Гостевой браузер через DHCP и e1000 загрузил главную страницу Google с
изображениями. На YouTube видны только служебные ссылки. В `net.rs`
тайм-аут одного опроса сокета отделён от общего срока запроса.
В `ports.rs` временный обрыв разрешает один повтор GET. Первая фоновая
попытка `ports get all` прервалась на Chromium. Итоговый прогон со
свежим образом получил десять файлов для пяти проектов, код завершения 0.
Версии относятся к ветке разработки. Сборок полных движков пока нет.

В `apps/browser/src/ports/node.rs` и `node.js` добавлена сборка двух
модулей JS и их внутренней зависимости из исходников Node.js. Сценарий
`scripts/qemu-web-ports.py --catalog` проверил получение исходников,
сборку и тест в фоне на AP, повторный тест с диска и вывод 42 для
`querystring`. Пройдены 34 теста browser, 40 тестов shell и 130 тестов
сетевого стека. Обвязка модулей проверена в Node VM и QuickJS.
Далее нужны загрузка больших исходников частями, хранение на диске и
нативный компилятор. [Схема и критерии готовности](../web-ports.md).

## 2026-12-22 · 🔄 События и внешние ресурсы

В `apps/browser/src/{engine,dom,scripts,css}` контекст QuickJS живёт
в течение просмотра страницы. Добавлены обработчики событий, ограниченный
GET через fetch и загрузка внешних стилей с кэшированием.
На хосте прошли 39 тестов браузера и семь проверок DOM, включая ReactDOM.
В QEMU сервер получил один запрос CSS при навигации туда и обратно.
Отмена перехода, GET /counter, обновление состояния и переход на /mounted-42
проверены с ReactDOM 18. Полные CSS, Web API и потоковое видео ещё требуют
работы. [Границы реализации](../sdk-browser.md).

## 2026-12-22 · 🔄 Наборы исходников, офлайн-сборка и интерактивные формы

- ✅ `apps/browser/src/ports/source.rs`, `ports.rs` и `orbita-shell/src/runtime.rs`.
  Команды `ports source` и `ports verify` сохраняют выбранные файлы
  с относительными путями и сверяют их с манифестом. Для штатных ревизий
  SHA-256 манифеста закреплён в [каталоге](../ports-catalog.md). На хосте
  `browser --ports source all` загрузил по HTTPS 20 файлов из Node.js,
  Bun, Servo, V8 и Chromium, всего 304 413 байт. Проверка с диска прошла.
- ✅ `apps/browser/src/ports/node.{rs,js}`. Установлена сборка `path`,
  `punycode` и `querystring` из фактических исходников Node.js. На хосте
  проверены обычная и автономная сборки из каталога, `ports test node-libs`
  и результат `/home/file` при вызове `require("node:path").join`.
- ✅ `apps/browser/src/{scripts,html,main}.rs`, `dom.js`, `web.js`,
  `assets/ui/browser`. Добавлены флажки, группы переключателей,
  одиночный выбор, обработка отмены и подтверждение ввода клавишей Enter.
  Превью учитывают прозрачность при уменьшении. Обновлены типографика и
  иконки истории и перезагрузки.
- ✅ На хосте прошли 44 теста браузера с `--include-ignored`, включая
  ReactDOM 18 в QuickJS и GET на локальный сервер. Прошли 8 тестов
  `apps::browser` в `orbita-ui`, 7 тестов DOM в Node и проверка передачи
  аргументов shell.
- ✅ В QEMU/WHPX [проверка исходников](../../scripts/qemu-web-ports.py)
  с `--sources` загрузила по HTTPS 20 файлов пяти проектов, всего 304 413 байт.
  `ports verify all` сверил все пять наборов. В госте успешно прошли
  `ports build node-libs --offline` и `ports test node-libs` для `path`,
  `querystring` и `punycode`. Разбор `ok=42` через `js --node-libs` вернул
  `42`. [Кадры и условия проверки](../screenshots.md#проверка-исходников-и-сборка-в-quickjs).
- ✅ В [проверке формы](../../scripts/qemu-browser-forms.py) сервер получил
  `/plan?stops=yes&train=night&date=tomorrow&show=yes`. В отдельном
  [прогоне браузера](../../scripts/qemu-sdk-browser.py) обработчик ReactDOM 18
  отменил исходный переход, получил JSON от `/counter` и обновил ссылку.
  Сервер подтвердил переход на `/mounted-42`.
- 🔄 Дальше остаются нативные движки, бинарные библиотеки Node.js и полная
  поддержка API форм. [Границы сборки](../web-ports.md).

### 2026-12-23 · ✅ Выделение памяти для приложений

- ✅ `sdk/c/heap.c` теперь ищет свободные блоки по классам размера,
  объединяет физических соседей и возвращает неиспользованный хвост
  `realloc`. В `tests/ports/heap-host.c` добавлены 12 000 смешанных
  операций, проверка уменьшения блока и повторный рост за разрывом.
  Оба режима проверки прошли с clang C11 на хосте. Объект для
  x86_64-unknown-none-elf с ORBITA_STD_HEAP собран отдельно.

## 2026-12-23 · 🔄 HTML5 и стили веб-страниц

- ✅ В `apps/browser/src/html.rs` ответы сервера и DOM после выполнения
  сценариев разбираются через html5ever. Индекс селекторов Servo,
  наследование, `!important`, `var()`, экранные `@media`, `@import`,
  типографика, отступы и параметры колонок реализованы в `css.rs` и
  `css/values.rs`. Загрузки по-прежнему проверяются по источнику и MIME.
- ✅ `orbita-sdk/src/view/workspace/document{.rs,/presentation.rs}` сохраняет
  формат OD1 для обычного текста. OD2 передаёт числовые стили и проверяет
  диапазоны, размеры и вложенность блоков до отображения. Вёрстка и CSS
  сайта не исполняются интерфейсом рабочего стола.
- ✅ На хосте прошли 4 теста транспорта документа, 43 прежних обычных теста
  браузера и все 11 CSS-тестов, включая 5 новых. ReactDOM проверяется
  отдельно с UMD-файлами.
- 🔄 Следом идут отрисовка OD2 в представлении документа, измерения на
  машине с Orbita, работа с ресурсами и событиями JavaScript.

### 2026-12-23 — DHCPv4 при потере пакетов, смене сети и окончании аренды

- ✅ В `orbita-net/src/dhcp.rs` и `stack/dhcp4.rs` реализованы повторы
  DISCOVER и REQUEST с увеличением интервала, unicast-продление в T1,
  broadcast в T2, сброс аренды после NAK или истечения срока. Таймеры
  используют общие часы стека и участвуют в `network_deadline`.
  Пакеты проверяются по xid, MAC, выбранному серверу, адресу и маске.
- ✅ Смена состояния кабеля очищает устаревшие маршруты, ARP и DNS,
  возобновляет DHCPv4/v6. Статическая пара виртуальных машин сохраняет
  адреса. Поиск MAC для внешнего `ping` учитывает шлюз.
  Очередь пакетов IPv4/v6 теперь извлекает первый кадр за O(1).
- ✅ `cargo test -p orbita-net -p orbita-hw --locked` прошёл 137 + 63
  unit-теста и 9 doctests. Новые тесты проверяют потери, переподключение,
  пропущенные и некорректные T1/T2, NAK, смену сервера, обрезанные пакеты
  и сохранение IP назначения за маршрутизатором.
- 🔄 Дальше проверить DHCP и HTTP в гостевых системах с разными картами.

### 2026-12-23 · 🔄 Геометрия веб-страницы и скорость выделения памяти

- ✅ В `crates/orbita-ui/src/apps/browser/flow` добавлен проход по вложенным
  блокам без рекурсивных вызовов. Рамки, поля, отступы, заливки, шрифт,
  выравнивание и равные колонки применяются к диапазонам документа.
  F9 и кнопка в `assets/ui/browser` переключают режим чтения без перезагрузки.
- ✅ 10 тестов поверхности браузера, включая два новых, прошли на хосте.
  Проверены узкое окно, длинная колонка, повторная раскладка после изменения
  одного только стиля и возврат к оформлению страницы.
  В `scripts/qemu-sdk-browser.py` добавлена проверка `--styles`.
- 🔄 При проверке в госте нужны реальные кадры и тайминги.

### 2026-12-23 · 🔄 Модули, таймеры и консоль QuickJS

- ✅ `apps/browser/src/engine.{rs,c}`, `scripts.rs`. QuickJS исполняет
  классические скрипты, модульные графы с относительными импортами,
  динамический импорт и `await` на верхнем уровне. Через загрузчик
  доступны только проверенные исходники JavaScript с источника документа.
  Команда `js` по-прежнему изолирована от сетевого загрузчика.
- ✅ `dom.js`, `web.js`, `html.rs`, `devtools.rs` и окно в `orbita-ui`.
  Таймеры активного окна получают монотонное время. При неизменном
  документе передаётся только срок следующего вызова. Отложенный клик
  выполняется лишь при сохранении ссылки. Открыть журнал можно через
  Ctrl+Shift+J или `run browser --devtools console URL`.
- ✅ На хосте прошли 12 интерактивных тестов, включая ReactDOM 18,
  7 проверок DOM в Node и 14 тестов окна, регистрации и загрузки ресурсов.
  Сборка `scripts/build-std-app.py` создала ELF браузера 3 170 808 байт.
  Отдельно собран release kernel для `x86_64-unknown-uefi`.
- 🔄 Гостевой сценарий `scripts/qemu-sdk-browser.py --modules` проверяет
  загрузку модулей по HTTP, событие таймера и обновление ссылки.

### 2026-12-23 · Гостевая проверка вёрстки и ES-модулей ✅

- `scripts/qemu-sdk-browser.py --styles --modules --video --react target/react-check/node_modules`
  на WHPX, e1000, Software/GOP 1920×1080, 4 vCPU, 768 МиБ. Проверено
  20 HTTP-запросов за одну загрузку. F9 восстановил колонки без повторного
  запроса CSS, после исключения выполнились модуль, таймер и переход на
  `/measure-42`. ReactDOM обработал клик и обновил ссылку после ответа JSON.
  Плеер принял MP4. Оба процесса завершились с кодом 0.
- [Кадры гостя и условия](../screenshots.md). Следующий шаг — повторное
  использование TCP/TLS и проверка декомпрессии на реальных ответах.

### 2026-12-23 · HTTP, масштаб страницы и события браузера 🔄

- ✅ `apps/browser/src/net/pool.rs` и `net.rs`. HTTP/1.1 повторно использует
  полностью прочитанные соединения одного источника. При ошибке до ответа
  на повторный запрос клиент один раз подключается заново. Есть распаковка
  Brotli с лимитом объёма. Прошли 6 сетевых тестов с TCP и TLS.
- ✅ `document/presentation.rs`, `orbita-ui/src/apps/sdk_browser/mod.rs`,
  `apps/browser/src/html.rs` и `css.rs`. Событие `viewport` обновляет
  вычисление `@media` и размеров при смене масштаба, размера окна,
  предпочтения темы и анимаций. Пройдено 5 тестов формата и 13 тестов окна.
- ✅ `engine.c`, `platform.js`, `encoding.js`, `web.js` и `dom.js`.
  QuickJS получает URL и проверку медиаусловий из Rust. Поддержаны
  MutationObserver, события изменения окна, отмена ожидающего GET,
  заголовки ответов, клонирование и двоичные данные. Прошло 63 теста
  браузера, включая обработку событий ReactDOM 18.
- ✅ Гостевой сценарий `--styles --modules --video --react` на WHPX
  выполнил 21 запрос. HTML, CSS и Brotli-ответ для `@import` использовали
  одно TCP-соединение. F12 уменьшил высоту, сработали CSS и `matchMedia`,
  ответ на `/compact?mode=narrow` обновил страницу. После закрытия
  панели восстановились цвета. Проверены также ReactDOM, консоль и плеер.

### 2026-12-23 · Статические ресурсы, изображения и клавиши масштаба 🔄

- ✅ `apps/browser/src/pictures.rs`, `html.rs` и `main.rs` подключили
  декодеры приложения «Картинки». Браузер умеет выбрать ресурс из
  `img srcset`, показать ICO, статический SVG и встроенные данные
  изображений. В окне видны лишь пиксели и непрозрачные идентификаторы.
- ✅ `integrity.rs`, `net/cdn.rs`, `devtools/cache.rs` и обработчики CSS/JS.
  Проверка SRI до декодирования и до кэширования. Для HTTPS-страниц
  разрешена загрузка публичных CSS и скриптов с проверяемой целостностью.
  Сторонний сервер должен дать явное разрешение CORS. Сокеты CDN
  отделены от соединений самого документа.
- ✅ Прошёл 71 тест браузера, включая штатный ReactDOM 18, разбор
  SVG, изоляцию сетевых путей и проверку хэшей CSS и скрипта на HTTP.
  В Node отдельно прошли 7 тестов DOM, в том числе React 18 и 19.
- 🔄 На госте с работающей вёрсткой Ctrl+= не менял размер статьи.
  В `orbita-kernel/src/gui.rs` фильтр событий выкидывал знаки «=» и «−».
  Добавлена передача нажатий с Ctrl и проверка размеров в
  `scripts/qemu-sdk-browser.py --zoom`. Дальше — сборка и проверка сочетаний
  в госте с новой версией ядра.

### 2026-12-23 · Ввод, события и XMLHttpRequest 🔄

- ✅ `apps/browser/src/xhr.js`, `web.js`, `dom.js` и `scripts.rs`.
  XMLHttpRequest использует сетевую очередь документа. Проверены порядок
  событий, отмена запроса до отправки, доступ к заголовкам и чтение JSON.
  Во время набора текста обрабатываются focus, beforeinput и input.
  При подтверждении отправляются change и события клавиши Enter.
- ✅ В `css.rs` расширены условия media для диапазонов размеров, пропорций
  и плотности пикселей. Те же проверки используются в `matchMedia`.
- ✅ Хост через `scripts/build_budget.py` с одним заданием Cargo.
  Прошло 74 теста браузера, пик выделенной памяти сборки составил
  453 МиБ. Отдельно прошли 7 тестов DOM в Node.
- 🔄 Окно браузера объединяет соседние правки. Ответ на старый ввод не
  заменяет более свежий. Добавлены гостевые сценарии живого ввода, SVG,
  SRI, горячих клавиш и дополнительная ручная проверка публичного HTTPS
  в `scripts/qemu-browser-web.py`.

### 2026-12-23 · Холодный DNS и отрисовка внешних страниц 🔄

- ✅ В госте WHPX удалось повторить ошибку разрешения имён. При обычном
  QEMU user networking и DNS `10.0.2.3` вызов `www.google.com` завершался
  на 38 мс, а ответ с 8 A-записями приходил через 347 мс. Запрос
  `example.org` с ответом через 16 мс прошёл в том же госте.
- ✅ `orbita-net/src/resolver.rs::QueryTimer` и
  `orbita-kernel/src/abi.rs::dns_query_one` используют монотонное время.
  Запрос UDP повторяется один раз через секунду. На сервер и транспорт
  выделено 2,5 секунды. Общий обработчик TCP для IPv4 и IPv6 читает
  ответ частями до фактического размера из заголовка. Ответ другого
  сервера не завершает запрос. Пройдено 139 тестов сети, пик 263 МиБ.
- ✅ `orbita-ui/src/apps/browser/{flow,tests}.rs` и окно браузера.
  В оформленном документе значок идёт в строке с текстом в собственном
  размере, узкое окно уменьшает изображение с сохранением пропорций.
  Режим чтения по F9 сохраняет оформление из ресурсов. Поля ввода
  учитывают яркость фона страницы, тема рабочего стола сохраняется.
  Прошло 17 тестов окна, пик выделенной памяти 484 МиБ.
- ✅ Гостевое приложение браузера с обновлённым Rust std собрано с
  двумя заданиями Cargo, пиковая память 1338 МиБ. ELF занял
  4 014 584 байта до последующих правок поддержки HTML.
- 🔄 Впереди повторная проверка HTTPS с новым ядром и форм с новым UI.

### 2026-12-23 · Клавиатура, вёрстка и события в госте ✅

- ✅ WHPX, q35, четыре процессора, 1024 МиБ, e1000, GOP 1920×1080,
  масштаб 100%. Пройден `qemu-sdk-browser.py --styles --modules --assets
  --zoom --video --react`. Сервер принял 27 запросов, сохранено 25
  кадров. Ctrl+= увеличил ширину статьи, Ctrl+− вернул прежнюю геометрию.
  Сработали SRI для скриптов и CSS, выбор PNG из `srcset`, SVG,
  обновление ReactDOM, импорт модуля из таймера и запуск плеера.
  Плеер и браузер завершились с кодом 0.
- ✅ Отдельная загрузка гостя с `qemu-browser-forms.py` подтвердила
  переключатели, выбор даты, кнопку и набор текста. Сначала пришёл
  `/hint/42`, после Enter — `/search?q=42&station=lake`. Значение
  скрытого поля попало в запрос из ответа XMLHttpRequest.
- ✅ `html.rs`, `dom.js`, `scripts.rs` и `web.js` научились работать
  с однострочным поиском в textarea и подписями из aria-label.
  Для пустого документа с метаданными браузер прямо указывает, что
  показывает заголовок и описание из HTML. Многострочный редактор
  в браузер пока не встроен. Прошло 79 тестов приложения с ReactDOM,
  пиковая память 450 МиБ, и 7 тестов DOM в Node.

### 2026-12-23 · HTTPS из гостя и диагностика JavaScript 🔄

- ✅ В одной ВМ WHPX с 1024 МиБ прошёл сценарий
  `qemu-browser-web.py --site example --site google --site youtube --capture`.
  Стандартный DNS QEMU `10.0.2.3`, e1000, обычная сеть user.
  В гостевой консоли зафиксированы HTTPS 200 для трёх документов.
  В этом прогоне example.org вернул 577 байт за 1618 мс, Google —
  92 013 байт за 1994 мс, YouTube — 920 666 байт за 2738 мс.
  Сохранённые значения отражают отдельные запросы документов, без
  претензии на скорость до отображения или воспроизведение видео.
- ✅ При повторном открытии example.org и Google показали содержимое.
  Логотип и значок клавиатуры не увеличивались. Расположение блоков
  и подписей на Google требует дальнейшей работы.
- 🔄 На YouTube документ пришёл, но за 36 секунд в области страницы
  не появилось содержимого. В CLI самого приложения подтверждены два
  ограничения — исходный предел 640 КиБ на HTML для запуска JS и
  отключение скриптов и внешних стилей при политике документа.
  Ведётся работа с загрузкой больших документов и диагностикой политики.

### 2026-12-23 · Большие документы и разрешённые скрипты 🔄

- ✅ `apps/browser/src/{engine.c,engine.rs,scripts.rs}` передают до 1536 КиБ
  HTML как данные. Список тегов допускает до 64 сценариев. Загрузка
  добавленного из DOM скрипта проверяет адрес, целостность, MIME и общий
  бюджет документа. Очередь из более восьми запросов продолжается
  в следующих тактах. Консоль различает исчерпание времени, памяти,
  заданий Promise и места для ответа.
- ✅ `policy.rs`, `trusted.js`, `net.rs`, `dom.js` применяют поддержанное
  подмножество заголовков CSP и Trusted Types. Добавлен
  `document.currentScript`. Проверки покрывают повторные заголовки,
  разрешённый и ошибочный nonce, объявление политики в HTML,
  преобразование TrustedHTML и запрет прямой подстановки строки.
  У неподдержанных политик остаётся статический режим.
- ✅ На хосте прошли 88 тестов браузера, включая ReactDOM. Пик памяти
  выполнения `cargo test` с одним заданием составил 495 МиБ.
- 🔄 CLI браузера на хосте зарегистрировал загрузку девяти сценариев
  с HTTP 200 при открытии главной страницы YouTube. Среди них скрипт
  размером 1 258 673 байта. Запуск остановился по ограничению времени
  или числа инструкций. Один внешний CSS превысил лимит 1536 КиБ.
  Следующая проверка касается разделения загрузки на такты.
  Запуск самого проигрывателя таким тестом не подтверждается.

### 2026-12-23 · Повторная проверка окна и передачи видео ✅

- ✅ WHPX, q35, четыре процессора, 1024 МиБ, e1000, GOP 1920×1080,
  масштаб 100%. Образ с 18 пакетами, ELF браузера 4 350 456 байт.
  В `qemu-sdk-browser.py` повторно пройдены `--styles --zoom --modules
  --assets --react --video`. 27 GET, 25 снимков, одна загрузка ядра,
  0 panic, `desktop job video exit=0`, `desktop job browser exit=0`.
- ✅ В этом прогоне новый плеер открыл тестовый MP4 320×180, 342 803
  байта. Его передали через `--video-file`. Новый штатный ролик
  640×360 весит 1 865 921 байт. Он превышает лимит сетевого тела
  версии браузера из этого образа. Для него подготовлены отдельное
  ограничение при прямой навигации и повторная проверка передачи.

### 2026-12-23 · Отрисовка до исполнения внешних сценариев 🔄

- ✅ Браузер показывает текст до окончания загрузки большого набора
  сценариев. `scripts.rs::Pending` обрабатывает по одному внешнему файлу
  или группе встроенных сценариев. Общие ограничения действуют до конца
  документа. Внутренние тесты проверяют порядок `defer`, однократный
  `DOMContentLoaded` и отмену не начатых запросов при уходе со страницы.
- ✅ В `dom.js` появились пользовательские элементы, отдельное
  содержимое `template`, импорт фрагментов и сохранение ссылок на узлы
  при определении класса. В `devtools.rs` и CLI появился `--devtools
  summary`. В одном запуске видны переданные ресурсы и консоль.
- ✅ Полученные по сети CSS и JS допускают до 4 МиБ на соответствующую
  группу файлов. При превышении предела распаковки полностью принятый
  ответ не мешает следующему запросу на том же соединении.
  Прямое открытие MP4 допускает 8 МиБ. В `main.rs` сохранение видео
  использует `File::create_new` и пишет по 64 КиБ.
- ✅ 97 тестов приложения с ReactDOM и 7 проверок DOM из Node прошли
  без пропусков, пиковая память 495 МиБ. На хосте `--dump` получил
  `/forecast-station-sky-wind-view` от элемента из сценария
  `qemu-sdk-browser.py --components` и действие сохранения свежего штатного
  MP4. Загрузка неразрешённого скрипта не выполнялась.
- 🔄 В той же сборке `--devtools summary https://www.youtube.com/`
  получил 923 940 байт HTML и 9 сценариев, показал исключения
  об отсутствии `Image` и `performance.timing`, затем остановился по
  ограничению JavaScript. Начата реализация соответствующих API.

### 2026-12-23 · Изображения из JavaScript и время ответа 🔄

- ✅ В `main.rs`, `pictures.rs`, `devtools/cache.rs`, `scripts.rs`,
  `web.js` и `dom.js` добавлены `Image`, `HTMLImageElement.decode()`,
  размеры и события загрузки. Используются проверка источника,
  декодер и кэш браузера. Есть ограничения 12 операций на документ,
  8 МиБ на раскодированное растровое изображение, 128 КиБ на SVG.
- ✅ В `net.rs` и `net/pool.rs` клиент измеряет отправку запроса и
  поступление первого байта. В `dom.js` появились `performance.timing`,
  запись навигации, метки и интервалы. `html.rs` восстанавливает
  последнюю отрисованную страницу и стили при остановке позднего
  скрипта. `engine.rs` различает исчерпание времени и инструкций.
- ✅ На хосте `--devtools summary` получил для Google 91 959 байт HTML,
  два ответа CSS, обработано 11 сценариев. Для YouTube получено
  923 443 байта HTML, девять файлов JavaScript, четыре таблицы стилей
  вплоть до 3 859 993 байт и ответ 204 на запрос изображения.
  Очередь дошла до конца без остановки по времени.
- 🔄 Из 43 обработанных сценариев YouTube два полифилла, Web Animations
  и Web Components, вызвали `TypeError`. В основном сценарии отсутствует
  `MessageChannel`. Исправление этих API и проверка воспроизведения
  остаются открыты. Успешная передача собственного MP4 отдельному
  плееру не подтверждает работу потокового плеера сайта.

### 2026-12-23 · Повторная проверка в госте и на хосте 🔄

- ✅ В QEMU q35 с WHPX, четырьмя vCPU, 1024 МиБ, e1000 и GOP
  1920×1080 при масштабе 100% браузер открыл локальную страницу.
  В образе 17 пакетов. Из гостя пришло 34 запроса. Сценарий
  `scripts/qemu-sdk-browser.py` проверил стили и масштаб, SVG, SRI, CSP,
  Trusted Types и пользовательский элемент. Загружены четыре
  разрешённых сценария, ссылка с порядком их исполнения привела на
  `/forecast-station-sky-wind-view`. Отработали импорты, таймер,
  консоль, настоящий ReactDOM 18 с запросом JSON и переходом
  на `/mounted-42` после изменения состояния.
- 🔄 На первом запуске передача MP4 плееру не состоялась.
  `File::create_new` запрашивает одновременно чтение и запись,
  гостевой ABI поддерживает эксклюзивное создание для записи.
  В `apps/browser/src/main.rs` функция `write_movie` теперь
  запрашивает только запись через `OpenOptions` с `create_new(true)`.
  Сохранена проверка запрета перезаписи имеющегося файла.
- ✅ В госте на этом же стенде `qemu-browser-web.py` запустил
  `bg browser --devtools summary` для Google и YouTube. Первый документ
  вернул 200, 91 917 байт за 1705 мс, два запроса CSS, обработано
  11 сценариев. На снимке видны форма поиска и логотип. Остались
  ошибки отступов и отсутствующие глифы.
- 🔄 Второй документ вернул 200, 919 838 байт за 2971 мс. Из гостя
  получены девять сценариев и четыре файла CSS, до 3 859 993 байт.
  В консоли после обработки 43 сценариев (2 412 758 байт) видны
  два `TypeError` и отсутствие `MessageChannel`, как и на хосте.
  При повторном открытии в окне виден лишь значок меню. Данные
  относятся к одному запуску проверки в виртуальной машине.
- ✅ В первом полном прогоне `apps/browser` прошли 100 из 101 теста.
  Штатный планировщик ReactDOM перенёс отрисовку на следующий тик.
  В `interactive_tests.rs` тест дожидается назначенного приложением
  обновления и проверяет начальное значение и оба клика.
  Повторный `cargo test --locked --manifest-path apps/browser/Cargo.toml
  -- --include-ignored` с ReactDOM 18 дал 101 из 101 за 8,84 с, пик
  в обёртке сборки 474 МиБ. Из Node прошли 7 из 7 проверок DOM
  с ReactDOM 18 и 19.
- ✅ После исправления `OpenOptions` сборка `orbita-build pack apps/browser`
  заняла 1 мин 28 с, пик 668 МиБ. Размер ELF 4 370 936 байт.
  В повторном прогоне WHPX с теми же параметрами на отдельном образе
  из 17 пакетов прошёл весь `scripts/qemu-sdk-browser.py` с `--styles`,
  `--modules`, `--components`, `--assets`, `--zoom`, `--video` и `--react`.
  Из гостя пришло 34 запроса, сохранено 27 кадров. Браузер передал
  в отдельный процесс ролик H.264 + AAC, 640×360, 1 865 921 байт.
  Плеер показал кадр на второй секунде. Оба процесса завершились
  с кодом 0, одна загрузка системы, без паники.
- 🔄 Завершение QEMU сразу после закрытия окон произошло до очередной
  синхронизации файлов на диск. В этом образе скачанный MP4 отсутствовал.
  Интервал фоновой записи в `kernel/src/gui.rs` составляет пять секунд.
- ✅ На штатном релизе `dist/orbita-x86_64-uefi.efi` и полном
  `target/orbita-pkg.img` с 17 пакетами повторён `--video`.
  В отдельной копии сценария перед закрытием окон дождались
  `vfs sync wrote 1 file(s) to disk` после подтверждения сохранения.
  Сервер получил шесть запросов, QMP сохранил восемь кадров. Оба
  процесса вернули 0, одна загрузка, без паники. После закрытия ВМ
  из 3703 блоков файла `Movie-*.mp4` на томе ORBFS1 прочитано
  1 865 921 байт. Побайтовое сравнение с `apps/video/assets/orbit.mp4`
  подтвердило полное совпадение. Проверена запись на виртуальный
  диск QEMU. Физическая флешка в этом испытании не участвовала.

### 2026-12-23 · ✅ Первая сеть после старта и загрузка исполняемых пакетов

- В `orbita-net/src/stack/dhcp4.rs` начальный обмен DHCP совмещён
  с загрузкой системы. В `kernel/src/abi.rs` первое обращение к DNS
  дожидается конфигурации до 750 мс. В WHPX с e1000 шлюзом стал
  10.0.2.2, сервером имён — 10.0.2.3. Запрос по адресу больше не
  заменяет проверку по имени в тестах установки.
- В `apps/elf/src/download.rs` адрес зеркала проверяется до соединения.
  Для загрузок с GitHub допустим один переход на сервер релизов.
  Повторное использование HTTPS сохраняется до закрытия соединения.
  Полученные данные сначала идут во временный файл, затем длина и
  SHA-256 сверяются до публикации.
- На отдельных чистых дисках с четырьмя vCPU прошли `node-online`
  (27,33 с), `bun-online` (50,48 с) и `bootstrap` (23,24 с). Полный
  прогон рабочей области содержит 1168 успешных тестов и примеров,
  13 пропущенных. Следующая проверка — медленные и прерываемые каналы.

### 2026-12-23 · ✅ Содержимое noscript и декодирование поисковой страницы

- В `apps/browser/src/html.rs` режим HTML5-парсера согласован с наличием
  JavaScript. Без активной сессии инспектор и дерево разбирают резервную
  разметку с общими ограничениями. Файл `css.rs` учитывает резервные стили.
  В `dom.js` содержимое активного `noscript` остаётся одним текстовым узлом.
- Оба добавленных теста воспроизвели ошибку до правки. В одном печатались
  `<style>`, `<meta>` и коды вида `&#1053;`. В другом `document.currentScript`
  указывал на чужой узел. После правки прошли 103 из 103 тестов браузера
  с ReactDOM 18. Релизный пакет собран за 69 с при пике commit 664 МиБ.
- В WHPX q35, 4 vCPU, 1024 МиБ, e1000, GOP 1920×1080 и масштабе 100%
  прошли `qemu-sdk-browser.py --fallback --components`. В госте доставлены
  17 пакетов. Нажатие Enter на [резервной ссылке](../media/orbita-browser-fallback.png)
  вызвало GET на `/next?a=1&b=2`, следующая ссылка открыла `/script-ok`.
  Проверены CSP, Trusted Types, порядок defer и пользовательский элемент.
  Одна загрузка, код завершения браузера 0, паник нет.
- 🔄 В отдельном запуске оба поисковых сайта вернули 200.
  [Google](../media/orbita-browser-google-search.png) показал читаемую
  ссылку продолжения. В DuckDuckGo видны результаты, но селектор регионов
  отображает все пункты. [Условия](../sdk-browser.md). Дальше — корректное
  отображение полей выбора и API обмена сообщениями между сценариями.

### 2026-12-23 · ✅ Кодировка запроса и межзадачный порядок в браузере

- В `apps/browser/src/html.rs`, `web.js`, `dom.js` GET-формы передают
  UTF-8 даже при Windows-1251 в ответе. Совпадающий с кодировкой страницы
  скрытый параметр `ie` исправляется в формах поиска с `q`. Статические
  `select` выводят выбранные подписи вместо всего справочника вариантов.
- В `engine.c`, `engine.rs`, `scripts.rs`, `dom.js` QuickJS опустошает
  очередь реакций после каждой задачи документа и таймера. В `messaging.js`
  добавлены `MessageChannel`, `MessagePort`, `window.postMessage`,
  `structuredClone`, циклические графы и передача бинарных буферов и
  портов. [Ограничения и схема](../sdk-browser.md).
- Прошли 109 из 109 host-тестов браузера с ReactDOM 18 и 8 из 8
  проверок `node --test scripts/check-browser-dom.mjs` с ReactDOM 18 и 19.
  Релизный пакет весит 4 383 328 байт. Сборка заняла 109 с, пик commit
  составил 668 МиБ.
- В WHPX q35, 4 vCPU, 1024 МиБ, e1000, GOP 1920×1080 при 100%
  прошёл сценарий `qemu-sdk-browser.py --fallback --components --modules
  --react target/react-check/node_modules`. Гость получил 17 пакетов.
  Переход на `/script-ok` потребовал двух сообщений порта, двух Promise
  и одного сообщения окна. Поисковая форма отправила
  `/search?ie=UTF-8&_charset_=UTF-8&q=%D0%BE%D1%81%D1%8C+%26+1`.
  ES-модули и ReactDOM прошли до `/measure-42` и `/mounted-42`.
  Одна загрузка, все маркеры smoke, выход браузера 0, паник нет.
- 🔄 Живой HTTPS в отдельном запуске `qemu-browser-web.py --summary
  --capture --site search --site google-search --site youtube` получил
  три HTTP 200. [У DuckDuckGo видны результаты поиска](../media/orbita-browser-search-results.png),
  33 391 байт за 2426 мс. Google вернул 93 945 байт за 6800 мс.
  В консольной проверке Google достигнут лимит времени JS, при повторном
  открытии в окне видна ссылка для продолжения. Документ YouTube занял
  923 381 байт и 7934 мс. Получены десять ответов для сценариев и четыре
  для таблиц стилей. Выполнена обработка 43 сценариев, 2 525 673 байта.
  Ошибка отсутствующего `MessageChannel` исчезла. Остались три сообщения
  `TypeError: not a function` из библиотек анимаций и Web Components.
  Следующий этап — исправление этих ошибок, работа с адресом из сценариев
  и проверка отдельного движка Servo. Воспроизведение роликов не подтверждено.
  Во втором независимом запросе для снимка окна YouTube загрузка
  оборвалась с `unexpected end of file`. В этой ВМ шесть запусков
  браузера завершились кодом 0, одна загрузка системы и ноль паник.

### 2026-12-23 · ✅ Первый кадр Servo в штатном браузере

- `apps/browser/src/servo.rs` и `main.rs` выбирают профиль
  `elf::graphics::Servo` только для адресов `servo:http[s]://…`.
  Проверенные PNG 1280×720 передаются через `media::present`.
  В `crates/orbita-ui/src/apps/sdk_browser/mod.rs` кадр публикуется вместе с
  ответом своего документа. Если проверка или передача не удалась,
  старые пиксели не остаются под адресом новой страницы. Индикатор TLS
  не устанавливается по одному лишь получению кадра.
- Прошли 112 из 112 host-тестов браузера с ReactDOM 18, включая три
  новых теста URL, размерных ограничений, ошибок и полного кадра.
  В UI отдельно проверена привязка кадра к ответу и смена адреса.
  Итоговая сборка пакета с исправлением уведомлений `epoll` заняла
  109 с при пике commit 711 МиБ. Размер пакета 4 715 104 байта.
- Сценарий `scripts/qemu-browser-servo.py --servo-fixture` прошёл в WHPX
  q35 с 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080 и масштабом 100%.
  Из 18 файлов поставки один — тестовый архив профиля. Servo 0.9.0
  получил HTML, CSS и JS через три HTTP 200, записал в serial
  `[app] Orbita Servo JS 42`. На [кадре гостя](../media/orbita-browser-servo.png)
  виден результат вычисления. Все маркеры smoke присутствуют,
  один boot, ноль паник, код выхода 0. [Методика и границы](../browser-servo.md).
- 🔄 Режим снимка завершает движок после формирования кадра.
  Следующая цель — живая сессия с вводом, навигацией и прокруткой.

## 2026-12-23 — повтор GET до ответа и параллельная загрузка скриптов

- ✅ В `apps/browser/src/net/{pool,tests}.rs` проверены ранний разрыв
  нового соединения и завершение в середине ответа. До первого байта
  допускается один повтор GET с общим сроком ожидания. При нескольких
  адресах клиент может выбрать следующий. Параметры TLS и проверки
  источника сохраняются. В сетевой вкладке появился признак повтора.
- ✅ В `scripts.rs`, `policy.rs` и `devtools/cache.rs` два соседних
  скрипта `async` или `defer` со страницы того же источника могут
  одновременно получать данные через отдельные соединения.
  Загруженный код выполняется в порядке очереди в общем контексте
  QuickJS. Проверки CSP, типа и бюджета ответа остаются обязательными.
  Условия и границы описаны в [руководстве](../sdk-browser.md).
- ✅ В браузере прошли 114 из 114 host-тестов, включая ReactDOM
  и тест с барьером на двух соединениях. Сборка пакета заняла 162 с,
  пик выделенной памяти сборки 727 МиБ, размер пакета 4 739 680 байт.
- ✅ В WHPX, 4 vCPU, 1536 МиБ, e1000, GOP 1920×1080 и масштабе
  100% сценарий `scripts/qemu-sdk-browser.py --parallel` получил ровно
  два запроса к `/retry`. Первый запрос сервер закрыл без единого
  байта ответа. Затем сервер дождался двух одновременных соединений
  к `/left.js` и `/right.js`, отдал ответы в обратном порядке.
  Скрипты открыли `/parallel-ok` после проверки порядка исполнения.
  Совмещённый прогон с `--fallback` под нагрузкой остановился раньше
  этого шага. На снимке в момент нажатия Tab форма `/legacy` ещё
  загружалась. Отдельный прогон `--parallel` завершился успешно.
- ✅ В том же окружении `scripts/qemu-browser-web.py --summary
  --site example --site example-http` получил GET 200 на обоих
  адресах. В отчёте гостя документ HTTPS занял 3216 мс, HTTP —
  6002 мс, сценарии — 336 и 315 мс. Это один запуск под нагрузкой.
  Оба успешных прогона прошли все проверки smoke, 18 файлов доставки,
  по одной загрузке гостя, без паник, все процессы браузера вышли с 0.
- 🔄 Продолжить проверку скорости внешних запросов и реализовать
  навигацию приложений внутри документа.

## 2026-12-23 — готовность страницы при медленной отрисовке

- ✅ `scripts/qemu-sdk-browser.py` ждёт отправки полного ответа HTTP
  и исчезновения индикатора загрузки перед клавишами Tab и Enter.
  Старый кадр шага `legacy` подтвердил, что на нём ещё видна
  предыдущая страница. Успех действия по-прежнему определяется
  фактически полученными запросами.
- ✅ Повторный прогон `--fallback --parallel --components --react
  target/react-check/node_modules` прошёл целиком в WHPX за 82 с.
  Гость дошёл до UTF-8 запроса поиска, `/parallel-ok`,
  `/forecast-station-sky-wind-view` и `/mounted-42`. На 4 vCPU,
  1536 МиБ, e1000 и GOP 1920×1080 при 100% прошли все маркеры smoke,
  18 файлов доставки, один запуск, ноль паник, выход браузера с кодом 0.
  Следующий шаг — навигация внутри живого JS-документа.

## 2026-12-23 · 🔄 Очередь передачи e1000 и проверка HTTP-документов

- ✅ В `orbita-hw/src/{e1000,network}.rs` драйвер публикует до 16
  дескрипторов одним обновлением TDT. В `orbita-kernel/src/{abi,gui,hosts,main}.rs`
  системные вызовы, рабочий стол и консоль передают кадры в одном порядке.
  При заполнении кольца и FIFO сохраняется непринятый хвост.
  В `orbita-net/src/stack.rs` и `stack/v6.rs` ограничена очередь
  исходящих Ethernet-кадров. Границы подтверждений TCP сохранены.
- ✅ Прошли 83 теста и 9 doctest оборудования, 141 тест стека и две
  проверки `scripts/qemu-http-stream.py`. Кольцо проверено при полном
  заполнении, переходе через конец и задержке статуса DD.
  Сборка UEFI без предупреждений.
- ✅ Четыре чистых гостя WHPX, по 17 пакетов, все маркеры, в каждом одна
  загрузка без паник. Браузер получил 12 из 12 документов длиннее 1 МиБ
  и выполнил завершающий скрипт каждого. В порядке A–B–B–A медианы
  составили 207, 182, 175 и 225 мс.
- 🔄 Далее проверить внешние TLS-ответы, потерю связи во время передачи
  и повтор после исчерпания всех очередей. [Стенд и границы](../drivers/e1000.md#проверка-целого-документа-через-браузер).

## 2026-12-23 — адреса внешних сайтов и живой сеанс Servo

- ✅ В `apps/browser/src/servo/driver.rs` добавлен клиент WebDriver
  с ограничениями на команды, размер JSON, идентификатор сеанса и
  кадры. В `crates/orbita-ui/src/apps/browser/surface.rs` координаты
  вычисляются по реальной области изображения. Смежные события текста
  и колеса объединяются, очередь очищается при смене адреса.
  Неподвижное окно запрашивает один дополнительный кадр после действия.
- ✅ Из 118 host-тестов браузера прошли 118, в том числе проверка
  перенаправления во время снимка и некорректных сообщений. Из 21
  UI-теста браузера прошёл 21, включая ввод во время ожидания кадра
  и отмену очереди при смене адреса.
- 🔄 В WHPX с 4 vCPU, 2560 МиБ, GOP 1920×1080, масштабом 100%
  и e1000 статический режим Servo повторно показал локальную страницу
  после трёх HTTP 200 и выполнения JavaScript, один запуск, все маркеры
  smoke, без паник. После исправления DNS в окружении ELF публичный
  `https://example.org/` с действующей проверкой TLS показан в окне
  Orbita спустя 8,1 с после ввода URL. У Google и YouTube через 121,7
  и 132,5 с появилась ошибка `ELF execution deadline exceeded`. Время
  измерено до видимой смены изображения. Звук и видео не подтверждены.
- ✅ В отдельном сценарии `--servo-fixture --input-only` с теми же
  ресурсами проверены фокус мышью, ввод `orbita`, обработчик Enter
  и прокрутка колёсиком в одной странице. Для каждой операции пришли
  запрос из JS и изменение цвета в видимом окне. Развёртывание
  профиля и WebDriver пока требуют секунд даже на простых действиях.
- 🔄 В тесте `--form-first` браузер отправил форму на сервер и получил
  HTTP 200 для `/result?q=orbita`. Кадр второго документа не появился
  за 80 с. Так же не завершился второй переход по адресной строке
  с `--interactive`. Далее нужна асинхронная навигация без ожидания
  полной загрузки в вызове WebDriver и передача размера рабочей области.

## 2026-12-23 — переходы внутри JS-документа

- В `apps/browser/src/navigation.js` добавлены `Location`, `History`,
  `HashChangeEvent`, `PopStateEvent`, копирование состояния и история
  из 64 записей. Относительные ссылки опираются на обновлённый адрес
  страницы. Нативный браузер сверяет адрес каждой записи с исходным
  источником, запрещает учётные данные и служебные схемы URL.
- В `web.js`, `scripts.rs`, `html.rs`, `main.rs` команды окна
  «Назад» и «Вперёд» сначала обрабатывает активный документ. При
  изменении фрагмента повторная загрузка не требуется.

- ✅ В приложении прошли 122 из 122 host-тестов, в том числе
  возврат к сохранённому состоянию и отказ чужому origin.
  В WHPX с 4 vCPU, 1536 МиБ, e1000, GOP 1920×1080 при 100%
  сценарий `scripts/qemu-sdk-browser.py --history --parallel --fallback
  --react target/react-check/node_modules` прошёл за 73 с. Получен
  единственный GET `/history`, затем `/history-ok` после переходов
  назад и вперёд без GET `/chapter`. Также проверены два параллельных
  GET, порядок выполнения, кодировка формы, React и закрытие браузера.
  Все маркеры smoke, одна загрузка без паники и выход с кодом 0.

## 2026-12-23 — область браузера до Full HD

- ✅ В `orbita-abi`, `orbita-sdk/src/view/media.rs` и обработчиках
  `orbita-kernel/src/abi/background{.rs,/service.rs}` добавлена
  отдельная проверка длины кадра браузера на BSP и AP. Буфер RGB24
  не превышает 6 220 800 байт. `BitmapWallpaper::from_browser_rgb24`
  заполняет один буфер BGRA. Обычные медиаповерхности, канал документов
  и права на звук сохранили прежние ограничения.
- ✅ В `orbita-ui/src/apps/browser{.rs,/surface.rs}` окно отвечает
  на запрос размеров с учётом DPI, зума и области инспектора. При
  смене размера переносятся координаты ожидающих событий. Прошли
  23 теста ABI, 63 SDK, 432 UI и 101 doctest. Повторный запуск
  25 тестов браузера в UI проверил размеры при 100% и 150%,
  совместное владение пикселями и одно событие по завершении изменения
  размеров окна. Пиковое потребление памяти первой сборки 878 МиБ.
- 🔄 Дальше проверка согласования размеров в QEMU с новым приложением
  и управления живым окном через WebDriver.

## 2026-12-23 — живой DOM, инспектор и размеры окна Servo

- ✅ В `apps/browser/src/servo{.rs,/driver.rs}` согласованы области
  WebDriver, ограничено ожидание загрузки, проверяются адрес страницы
  при получении кадра и готовность нового документа. У неизменного
  кадра повторно не декодируется PNG и не передаются пиксели.
  Прозрачный канал RGBA удаляется в том же буфере.
  Инспектор получает текущую разметку через `GET /source`.
- ✅ В штатном движке добавлены `TreeWalker`, `NodeFilter`,
  `document.createEvent` и инициализация событий, обработка колеса,
  модификаторов и `window.onerror`. Прошли 137 тестов приложения
  с `--include-ignored` и 11 тестов `scripts/check-browser-dom.mjs`,
  в том числе с React 18 и 19. Пик сборки тестов 526 МиБ.
- ✅ QEMU q35, WHPX, 4 vCPU, 2560 МиБ, GOP 1920×1080 при 100%.
  `scripts/qemu-browser-servo.py --servo-fixture --resize` подтвердил
  точное совпадение замеров JS и границ страницы при F11 и F12.
  Области 1160×714, 1920×996 и 1920×732. В обратном направлении
  размеры восстановлены без повторного GET страницы. Все маркеры
  smoke, одна загрузка, 18 объектов доставки, паник нет, выход 0.
  Снимки и замеры в [проверке Servo](../browser-servo.md).
- 🔄 Первое разворачивание до полного подтверждения на экране заняло
  39,1 с. Далее проверить масштаб 150%, несколько последовательных
  документов в том же окне и задержку реального ввода.

## 2026-12-23 · ✅ Окно TCP и передача коротких кадров до e1000

В `orbita-net` обновлены `tcp_flow`, `tcp_socket`, `stack` и `stack/v6`.
Приёмное окно по умолчанию 65 535 байт. Память резервируется по мере
приёма перед подтверждением данных. Метод `dispatch_tx` передаёт
очередь драйверу и принимает короткие буферы обратно после копирования.
В `orbita-hw/src/network.rs` и в ядре сохранён порядок при занятом DMA.
Ограничения очередей и явно заданные размеры окон сохранены.

Прошли 144 теста сети, 83 теста оборудования и 9 doctest. В числе
проверок 32 соединения с обоими лимитами и повторное использование
128 буферов подтверждений. Ядро UEFI собрано без предупреждений.
Четыре WHPX с 17 пакетами, в каждом одна загрузка, все 18 маркеров и
нет паник. Для HTTP 1 МиБ медиана шести загрузок на версию составила
172,5 мс до изменения и 94 мс после. Далее проверить внешние HTTPS
и поведение при длительном чтении из нескольких соединений.
[Пиковая память и методика измерения](../drivers/e1000.md#объявленное-окно-и-повторное-использование-коротких-кадров).

## 2026-12-23 — повторные переходы Servo и диагностика команд

- ✅ В `apps/browser/src/servo.rs` и `main.rs` добавлены замеры этапов
  передачи кадра для проверочного профиля. `scripts/qemu-browser-servo.py`
  ждёт подтверждения передачи до снятия кадра вместо ложного успеха
  по смене содержимого при открытии окна. 142 теста приложения прошли.
- ✅ QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080, 100%.
  В одной сессии проверены внешние CSS и JS, ввод текста, переход
  на второй документ, отправка формы и прокрутка страницы результата.
  Затем в том же окне открылись example.org и диалог Google.
  Все маркеры smoke, одна загрузка, 18 объектов, паник нет, выход 0.
  [Снимок и длительности](../browser-servo.md).
- 🔄 YouTube не успел завершить навигацию за 61,3 с. Проверка видео
  и звука не пройдена. В дополнительном прогоне 3440×1440 при 150%
  окно 1740×1071 отрисовано верно, при F11 рабочий процесс передал
  кадр 1920×733, но физическая область шире лимита композитора 2048.
  Дальше исправить оба ограничения отображения и повторить тест.

## 2026-12-23 — загрузка CSS и Canvas 2D штатного движка

- ✅ В `apps/browser/src/css.rs`, `html.rs`, `devtools/cache.rs` и
  `scripts.rs` загрузка соседних таблиц одного источника использует
  два соединения с раздельными проверками MIME и общим бюджетом.
  Каскад применяет ответы и импорты в порядке документа. Прошёл
  141 тест приложения, включая сервер с барьером между двумя GET.
- ✅ `dom.js` поддерживает `CharacterData`, `Comment`, `Text.splitText`
  и `normalize`. В `canvas.js` реализован ограниченный буфер Canvas 2D
  с `ImageData`. `engine.c`, `css/values.rs` и `pictures.rs` проверяют
  входные данные, разбирают цвета и передают PNG в обработчик
  встроенных картинок. 145 тестов приложения, 12 тестов Node с React
  18 и 19, пиковая память сборки приложения 753 МиБ.
- ✅ WHPX с 1536 МиБ и тем же дисплеем. `scripts/qemu-sdk-browser.py`
  с флагами `--parallel --canvas --history --fallback --react`
  проверил два параллельных GET CSS, два GET JS, порядок применения,
  цвета Canvas на экране, резервную разметку, UTF-8 формы, историю
  и ReactDOM. Все маркеры smoke, одна загрузка, 18 объектов, паник
  нет, выход 0. [Кадр](../media/orbita-browser-canvas.png).
- 🔄 При повторной проверке на хосте QuickJS обработал 43 скрипта
  YouTube. Ошибки отсутствующих `CharacterData` и `getContext` исчезли.
  Следующая необходимая функция — `document.implementation.createHTMLDocument`.

## 2026-12-24 — выбор движка, загрузка Servo и документы QuickJS

- ✅ В `assets/ui/browser/` и `crates/orbita-ui/src/apps/sdk_browser/mod.rs`
  появился отдельный список движков на русском и английском языках.
  Выбор в заголовке окна и `run browser --engine` используют одно
  поле `.browser-engine` в профиле. Доступны `native`, `servo` и
  `servo-media`. Дизайн не передаёт команду оболочки. Для сохранения
  и чтения выбора в `apps/browser/src/preference.rs` оставлены
  только три значения. Проверены 449 тестов UI, 65 SDK, 24 ABI и
  101 тест из документации. Одна отдельная проверка UI помечена
  `ignored`.
- ✅ В `servo/driver.rs` и `servo.rs` обработка медленной навигации
  отдаёт управление окну после таймаута или трёх опросов. URL,
  клик и форма не отправляются повторно. Для статической страницы
  пропускается добавочный снимок. В `browser/surface.rs` соседние
  символы собираются за 75 мс от первой клавиши. В профиле
  `servo-media` проверяется активность аудио и видео перед очередным
  обновлением видимой страницы.
- ✅ `dom.js`, `web.js`, `platform.js` поддерживают отдельные
  документы HTML и XML, типы узлов, перенос поддеревьев и `Window`.
  `html.rs` сохраняет пояснение при пустом корневом элементе
  с таймерами. В `scripts.rs` несколько тактов разбора используют
  общий лимит 8 МиБ с 4 МиБ на группу. Обычный документ остался
  в пределах 4 МиБ. Для отдельно добавляемого сценария `net.rs`
  допускает до 6080 КиБ с учётом остатка. 161 тест приложения,
  13 тестов Node с React 18 и 19, три теста HTTP, кадра и звука
  в `scripts/test_qemu_browser_servo.py`. Пиковое потребление памяти
  сборки host-тестов браузера по `build_budget.py` составило 505 МиБ.
- ✅ В госте с WHPX, q35, 4 vCPU, 1536 МиБ и GOP 1920×1080
  `scripts/qemu-sdk-browser.py --parallel --canvas --history --fallback
  --react target/react-check/node_modules` прошёл сценарии HTML,
  сущностей, кодировки формы, параллельной загрузки, порядка JS,
  Canvas, отдельного документа, истории и ReactDOM. Проверены
  загрузка, открытие ссылок, закладки и штатное закрытие.
- 🔄 При 2560 МиБ `scripts/qemu-browser-servo.py --servo-fixture
  --menu --interactive --site youtube --site google --site example`
  выбрал Servo из меню, проверил клик, ввод, отправку формы,
  прокрутку и переходы по HTTPS. У YouTube отрисованы шапка и кнопки
  за 58,0 с, часть текста диалога отсутствует. Google показал
  диалог за 22,8 с, example.org открылся за 5,7 с. Во всех этих
  проверках одна загрузка, ноль паник, browser exit=0 и все
  обязательные маркеры. Кадры и методика в `docs/browser-servo.md`.
- 🔄 В `scripts/qemu-browser-servo.py --servo-fixture --media --audio`
  получены HTTP 206, кадр WebM 160×90, продвижение `currentTime`
  до 2027 мс и пять частот ролика в записи AC97. Гость загрузился
  один раз, драйверов 4 из 4, паник нет, браузер вышел с кодом 0.
  Выдача PNG заняла 21,9 с. Первый снимок показал кнопку, второй
  показал декодированный кадр. Теперь отдельный параметр `--motion`
  исключает заставку из сравнения и требует два кадра видео.
  При повторе хост приостановился на 169 с, истёк таймаут первой
  страницы. Предстоит проверить смену кадров и задержку WebDriver.

### 24 декабря 2026 · ✅ Первый кадр до окончания отложенного скрипта

В `apps/browser/src/scripts.rs` оконный режим передаёт статью после
загрузки таблиц стилей, до завершения небольшой группы внешних скриптов
`defer`, `async` и модулей. Порядок исполнения, `currentScript`,
`DOMContentLoaded`, скрытые элементы и переход по обновлённой ссылке
проверены отдельно. Блокирующие скрипты остаются синхронными.

Прошли 164 теста браузера с одним пропуском в общем рабочем дереве,
включая два новых сценария. Две проверки Python отличают текст на
панели от пустого фона. WHPX с 4 vCPU, 1536 МиБ и GOP 1920×1080 при
100% в двух загрузках прошёл три перехода на версию, один запуск ядра
и выход браузера 0 в каждой ВМ. Для статьи с задержкой JS 1,5 с медиана
первого отображения от GET изменилась с 1675,1 до 120,5 мс. 🔄 Запрос
самого скрипта начинается позже. Далее перекрыть его с первой отрисовкой.
[Все прогоны](../sdk-browser.md#первое-отображение-статьи).

## 2026-12-24 — первый кадр, набор текста и видео в Servo

- ✅ В `apps/elf/src/ports/servo.rs` для профилей Servo и Servo с
  мультимедиа обработка архивов разделена между вызывающим и одним
  рабочим потоком. Перед распаковкой каждого архива сверяются размер
  и SHA-256. Если новый поток недоступен, все файлы обрабатываются
  последовательно. Второй поток передаёт только буферы и таблицы по
  владению. Объекты `Rc` создаются и уничтожаются в своём потоке.
  В `apps/browser/Cargo.toml` включена оптимизация циклов LZMA, deflate
  и SHA-256. На хосте прошли 152 теста приложения ELF. Три новых
  сценария проверяют порядок обработки, порчу каждого из двух архивов,
  переход к одному потоку и замену ссылок файлами без копии данных.
- ✅ В `apps/browser/src/servo/driver.rs` пары событий печатных клавиш
  передаются за один такт WebDriver в порядке ввода. В `servo.rs` появились локализованная
  подсказка при отсутствии профиля и отметка о недоступном звуке.
  В приложении прошли 166 тестов в экспериментальной конфигурации, в HTTP-сценарии с проверками
  кадра и звука — три. Для замеров добавлены флаги
  `--benchmark-input`, `--steps` и `--missing-profile`.
- 🔄 В `--servo-fixture --benchmark-input 3` на WHPX, q35, 4 vCPU,
  2560 МиБ, e1000 и GOP 1920×1080 первый содержательный кадр
  ускорился с 29 615 до 27 782 мс, подготовка профиля с 19 558
  до 17 316 мс. Медиана от последней клавиши до видимого слова
  сократилась с 17 386 до 7678 мс. Все три повтора в обоих вариантах
  подтвердили порядок доверенных событий, отправку формы и прокрутку.
  Щелчок до отображения фокуса занял 4712 мс вместо 4518 мс.
  Работа распаковки на разных ядрах не подтверждена. У обоих гостей
  одна загрузка, ноль паник, все маркеры и выход браузера с кодом 0.
  Подробные измерения и ограничения в `docs/browser-servo.md`.
- 🔄 В повторном тесте `--media --motion --audio` наблюдались
  декодированный кадр, продвижение до 2048 мс и затем ожидание
  перемотки. За 125 с второй отличный от первого кадр не получен.
  Проверка движения не прошла. Сценарии `--steps` и
  `--missing-profile` и запуск мультимедиа без AC97 не проводились.
  Из PCM после остановки QEMU прочитаны все пять частот фрагмента
  при пике 4779. Размеры в заголовке WAV не финализированы.
- В итоговой версии исключён экспериментальный таймаут 45 мс. После
  этого прошли 164 host-теста браузера, один пропущен, и 5 тестов
  Python для сценариев браузера. Повторить строгую проверку видео.

## 2026-12-25 — 🔄 Сброс метаданных промежуточных HTTP-ответов

- ✅ `crates/orbita-net/src/stack/fetch/decode.rs` очищает `Location`,
  `Content-Range`, тип содержимого и кодировку после ответа `1xx`. Это
  исключает ошибочный редирект итогового `200` из заголовка `103 Early
  Hints`.
- ✅ Добавлен host-тест
  `interim_location_cannot_redirect_the_final_response`.
- ✅ `CARGO_TARGET_DIR=target-net-audit cargo test -p orbita-net --lib`
  завершился успешно: 218 тестов. В том же прогоне исправлена
  Windows-зависимость проверки Brotli fixture через нормализацию CRLF→LF.
- 🔄 QEMU-проверка внешнего браузера для этой правки отдельно не запускалась.

## 2026-12-25 — ✅ Канонические байты веб-фикстур на Windows

В `.gitattributes` для `scripts/fixtures/web/**` закреплён `eol=lf`.
Фикстуры, встраиваемые через `include_bytes!`, теперь сохраняют байты,
для которых рассчитаны SRI-хэши HTML. Это устраняет ложные ошибки двух
подресурсов при `core.autocrlf=true` и предотвращает каскад `PoisonError`
в параллельных host-тестах браузера.

Проверка `evening_ferry_click_resumes_css_keyframes_and_observers_follow_native_scroll`
прошла отдельно после нормализации файлов. Затем полный `dm alias test`
завершился успешно.
