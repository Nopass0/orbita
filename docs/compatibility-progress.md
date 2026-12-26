# Как читать шкалы совместимости Orbita

Срез по проверенной основной ветке: `7b29140` (x86-64;
[Linux и QEMU](https://github.com/Nopass0/orbita/actions/runs/47571409737)).
[Последняя проверка Windows для изменений C SDK](https://github.com/Nopass0/orbita/actions/runs/47571409736)
собирает пакеты на Windows, но не запускает там Orbita. Шкала показывает долю **выполненных критериев в
конкретной очереди**, а не покрытие всего стандарта, сложность или срок.
Процент равен числу зачтённых пунктов, делённому на размер очереди,
с округлением до целого; десять блоков округлены до ближайшего сегмента.
Проценты разных строк не складываются.

## Нативная C libc (целевой профиль C11)

1. **Готово: основы памяти и строк.** Реализованы 14 функций
   `<string.h>` в [C SDK](ports-c.md). Проверены сравнения с libc хоста
   и нативные C/C++ приложения в QEMU (ring 3). Это базовое покрытие,
   а не все функции заголовка.
2. **Готово: `<ctype.h>` в локали C.** 14 функций классификации и
   смены регистра. C и C++ проверены в QEMU; [PR #45](https://github.com/Nopass0/orbita/pull/45)
   вошёл в основную ветку.
3. **Частично: `<stdlib.h>`.** В [PR #95](https://github.com/Nopass0/orbita/pull/95)
   в `main` вошли `strtol`, `strtoul`, `strtoll` и `strtoull`. Для C
   и C++ в QEMU ring 3 проверены пределы типов, `endptr` и `errno`.
   [PR #103](https://github.com/Nopass0/orbita/pull/103) добавил `qsort`
   и `bsearch`: проверены дубли, разные размеры элементов и поиск
   отсутствующего ключа. [PR #106](https://github.com/Nopass0/orbita/pull/106)
   добавил `abs`/`labs`/`llabs` и `div`/`ldiv`/`lldiv`: в гостевых
   C/C++ пакетах проверены модуль числа, частное, остаток и неизменный
   `errno` на допустимых входах. В C++ `<cstdlib>`/`<cmath>` добавлены
   `std::abs` для `unsigned int`/`unsigned long`/`unsigned long long`
   (возвращают аргумент); `long`/`long long` перенесены в `<cstdlib>`, оба
   заголовка включаются совместно. Теперь есть `strtod`/`strtof`/`strtold`/
   `atof` с корректным однократным округлением и hex-формой, но пункт
   по-прежнему не зачтён: полный `<stdlib.h>` включает и другие функции.
4. **Частично: память и жизненный цикл.** Порт Rust `std` использует
   [ограниченную C-кучу](rust-std.md#что-работает) и завершение через ABI.
   Это не полный контракт C11.
5. **Частично: ввод-вывод `<stdio.h>`.** [PR #111](https://github.com/Nopass0/orbita/pull/111)
   добавил `fopen` (`r`/`rb`), `fclose`, `fread`, `fgetc`, `feof`,
   `ferror`, `clearerr`. [PR #121](https://github.com/Nopass0/orbita/pull/121)
   добавил `fgets` и `ungetc`: строки с CRLF, короткие буферы, двоичные
   байты, возврат одного байта, EOF и ошибки проверены в C11 и C++17
   на QEMU. [PR #125](https://github.com/Nopass0/orbita/pull/125)
   добавил буфер опережающего чтения до 512 байт на поток.
   [PR #129](https://github.com/Nopass0/orbita/pull/129) добавил `fseek`
   и `ftell`: позиция учитывает непрочитанный буфер и возвращённый байт,
   а отказ оставляет позицию и состояние потока без изменений.
   [Гостевой CI для #129](https://github.com/Nopass0/orbita/actions/runs/47571409737/job/145835283735)
   проверил первые 11 функций. Текущий сценарий C и C++ отдельно
   проверяет `fgetpos`, `fsetpos` и `rewind` при чтении. Добавлены
   `fopen("w"/"wb")`, `fwrite`, `fputc` и `fputs`: всего 17 функций
   ограниченного stdio с общим лимитом 16 потоков. Добавлены
   `snprintf`/`vsnprintf` в буфер, `printf`-семейство через
   `stdout`/`stderr`, `puts`, `putchar`, `getchar`, `perror` и `fflush`;
   `stdin` возвращает EOF, записи с позиционированием нет. Дробные
   `%f/%e/%g` поддержаны в `printf` и `scanf` с точным округлением. Добавлены
   `scanf`/`sscanf`/`fscanf` с целыми, строками, наборами и `%n`, а также
   широкий символьный ввод-вывод `fgetwc`/`fputwc`/`fgetws`/`fputws` и
   форматированный `swprintf`/`wprintf`/`fwprintf`.
6. Форматирование и разбор `printf`/ `scanf`, включая пограничные форматы.
7. **Частично: `<math.h>`.** Реализованы точное округление, остаток,
   аппаратный квадратный корень и классификация IEEE-754 с
   float-вариантами; хостовая проверка побитно сравнивает 282 300
   результатов с системной libc. Добавлены `frexp`/`ldexp`/`modf`/
   `scalbn`/`logb`/`ilogb`/`nextafter`/`rint`/`remainder`/`remquo`/
   `fdim`/`fma`/`nan`, гамма-функции (`tgamma`, `lgamma`, `signgam`) и
   `erf`/`erfc` с float- и `long double`-вариантами; отдельный
   дифференциальный тест выполняет свыше 360 000 сравнений с libc хоста.
   Добавлено трансцендентное ядро
   (`exp`, `log`, `pow`, тригонометрия, гиперболические) на нативных
   x87-инструкциях процессора с проверкой не более 4 ulp. `long double`-
   варианты добавлены на 80-битном x87-стеке; добавлено ядро
   `<complex.h>` (`creal`, `cimag`, `conj`, `cabs`, `carg`, арифметика,

   `cexp`, `clog`, `csqrt`, `cpow`, тригонометрические и гиперболические
   функции с обратными, `cproj`) для `double`, `float` и `long double`.
   `<fenv.h>` предоставляет 11 функций операций с режимом округления,
   исключениями и сохранением окружения; общий C/C++ гостевой probe
   проверяет установленный режим x87/SSE, маскированные исключения и
   восстановление состояния. [PR #457](https://github.com/Nopass0/orbita/pull/457)
   отдельно подтвердил `ERANGE` при выходе масштабирования за границы float.
   Эти проверки не означают полного покрытия fenv, всех режимов округления
   или всех комплексных граничных значений. Пункт остаётся частичным.
8. **Частично: время и локаль, широкие и многобайтовые символы.**
   Календарные преобразования и `strftime` работают на переданных
   данных, в фиксированной локали C и UTC. В
   [PR #385](https://github.com/Nopass0/orbita/pull/385) нативные пакеты
   C и C++ проверили продвижение `clock_gettime(CLOCK_MONOTONIC)` в QEMU
   ring 3; вызов использует существующий миллисекундный счётчик.
   Последовательные показания могут совпадать, отдельного статуса
   доступности счётчика нет. [PR #393](https://github.com/Nopass0/orbita/pull/393)
   и [#397](https://github.com/Nopass0/orbita/pull/397) подтвердили чтение
   секунд UTC из RTC через `time()`, `timespec_get(TIME_UTC)` и
   `clock_gettime(CLOCK_REALTIME)` в нативных пакетах C/C++ в QEMU.
   [PR #400](https://github.com/Nopass0/orbita/pull/400) проверил
   `clock_getres` в C и C++ в QEMU: шаг **1 мс** у монотонного
   источника, **1 с** у календарного. [PR #405](https://github.com/Nopass0/orbita/pull/405)
   добавил C23 `timespec_getres(TIME_UTC)` для того же секундного
   источника. Это объявленная дискретность, а не замер точности или
   проверка исправности RTC.
   Часовые пояса и полный профиль времени по-прежнему не подтверждены.
   См. [контракт календарных часов C SDK](ports-c.md#локальное-время-и-ctime).

9. **Частично: ошибки, переходы и потоки.** `errno`, `strerror`,
   `setjmp`/`longjmp`, ограниченная таблица `signal`/`raise`,
   кооперативные потоки C11 (`thrd_*`, `mtx_*`, `cnd_*`, `call_once`,
   `tss_*`) и `<stdatomic.h>` на встроенных операциях компилятора
   реализованы; асинхронной доставки сигналов, масок, вытеснения и SMP
   нет.
10. Сверка остальных обязательных интерфейсов и правил [ISO C11](https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf)
    на целевой платформе, с явной документацией опциональных возможностей.

Частичный прогресс, не повышающий оценку сверх **2/10**: `errno` без TLS,
`strerror`, чтение/запись целого файла через собственный SDK, process-local
`getcwd`/`chdir`, `mkdir`/`unlink`/`rmdir`, `symlink`/`readlink`,
`truncate`/`ftruncate`, `fsync`/`fdatasync`, `fstat`/`fchmod`,
`lstat`/`fstatat(AT_SYMLINK_NOFOLLOW)`/`faccessat` (ABI 169),
`open`/`openat` (`O_RDONLY`/`O_WRONLY`/`O_RDWR`, create/truncate/append),
`fcntl` (`F_GETFD`/`F_SETFD`/`F_GETFL`/`F_SETFL`, `F_DUPFD`/
`F_DUPFD_CLOEXEC` с общим открытым описанием файла) и `poll` для
файлов/stdin/сокетов, `link`/`linkat`, `fchmodat`, `chown`/`fchown`/
`lchown` и `fchownat` (включая `AT_SYMLINK_NOFOLLOW`: владелец меняется у
самой символьной ссылки, промежуточные ссылки разрешаются, для висячей
ссылки меняется её inode; ABI 168) с сохранением uid/gid и отражением в
`st_uid`/`st_gid`, а также `*at` с `AT_FDCWD`, `fstatat`/`fchmodat` с
`AT_EMPTY_PATH` по дескриптору и проверка прав в `access`/`faccessat`
(owner/group/other mode, ACL, real/effective id с `AT_EACCESS`, root и
`CAP_DAC_OVERRIDE`). Host-проверки `check-c-sdk-unistd.sh`,
`check-c-sdk-cwd.sh` и `check-c-adapters.py` зелёные; гостевой прогон
`pack-all --mixed-smoke` в QEMU WHPX подтвердил новые проверки
`posix_fs_probe` для C и C++ (`autorun3 c-hello exit=23 ring3`,
`autorun3 cpp-hello exit=27 ring3`). В C++ `<cstdlib>`/`<cmath>`
дают `std::abs` для `unsigned int`/`unsigned long`/`unsigned long long`
(возвращает аргумент) и совместно совместимы. Сокеты получают отдельный fd-диапазон, поэтому `poll`,
`select`, `close`, `read` и `write` работают с ними как с
POSIX-дескрипторами (TCP — короткие чтения/записи до 512 байт, UDP —
до 1472 байт и `EAGAIN` при пустой очереди в неблокирующем режиме). Есть POSIX-фасад
`socket`/`bind`/`connect`/`listen`/`accept` с `sockaddr_in`,
`inet_addr` и `sendto`/`recvfrom`/`send`/`recv` (UDP-адреса
конвертируются туда и обратно, `MSG_PEEK` поддержан); он привязывает
kernel endpoint к логическому fd. `AF_INET6` + `sockaddr_in6` проходят TCP и UDP loopback `::1`:
TCP `bind`/`connect`/`listen`/`accept`/`read`/`write`/`poll`/`select`,
UDP `bind`/`connect`/`sendto`/`recvfrom`/`poll`/`select`.
IPv6 sockopt (`SO_REUSEADDR`, `SO_DOMAIN`/`SO_TYPE`/`SO_PROTOCOL`,
`SO_ACCEPTCONN`, буферы и таймауты) и `inet_pton`/`inet_ntop` для
`AF_INET6` поддержаны. Ethernet-интерфейс получает link-local
`fe80::/64` из MAC; исходящие link-local/on-link пакеты проходят NDP
(NS/NA, кеш соседей, очередь до разрешения). Router solicitation и
router advertisement обрабатываются: RA prefix information даёт
global-адрес, lifetime — default router, non-link-local трафик идёт
через router. `orb_ipv6_link_local`/`orb_ipv6_global`/
`orb_ipv6_router_solicit` отдают состояние в ABI; RA RDNSS (option 25)
наполняет `ipv6_dns`.
IPv6 multicast join/leave поддержан через `IPV6_JOIN_GROUP`/
`IPV6_LEAVE_GROUP` с MLD report/done и локальным loopback. Входящие
пакеты разбирают цепочку extension headers (Hop-by-Hop, Routing,
Fragment, AH, Destination Options; лимит 8 заголовков) и собирают
фрагменты (до 8 слотов, payload до 16384 байт), отбрасывая усечённые
заголовки, дублирующий Hop-by-Hop и hop limit 0. DHCPv6-клиент
(DUID-LLT, Solicit/Advertise/Request/Reply, IA_NA/IAADDR, option 23 DNS,
link-local multicast `ff02::1:2`, строгая проверка ClientID/ServerID/IAID)
запускается при загрузке рядом с DHCPv4 и задаёт `ipv6_global` (/128) и
`ipv6_dns`; Solicit/Request ретранслируются с backoff 1–8 с, после
NoAddrsAvail начинается новый Solicit. Ограничения: нет router preference,
IA_PD/prefix delegation, Relay/Reconfigure, Confirm/Release/Decline и
отдельных таймеров T1/T2/SOL_MAX_RT DHCPv6 (один IA_NA); собираются
только фрагменты до лимитов стека.
По умолчанию `accept` ждёт соединения.
Есть `O_NONBLOCK`, `MSG_DONTWAIT`, TCP `MSG_OOB`, `SO_OOBINLINE`,
`POLLPRI`, `MSG_WAITALL` с `MSG_PEEK`, таймауты, повторные передачи,
keepalive и [другие параметры сокетов](ports-c.md). `SO_REUSEADDR`
хранится в логическом слоте. Ядро игнорирует `backlog`. Ожидание C на Q35
использует RX IRQ и LAPIC. Включены Nagle, TCP_NODELAY, SO_LINGER,
SO_RCVBUF и управление окном IPv4 TCP. VFS хранит uid/gid и проверяет
r/w/x-биты вдоль пути для open/read/write/execute, создания, удаления и
переименования; `chmod` разрешён owner/root, `chown` — только root,
нарушение даёт `EACCES`. `getuid`/`getgid` возвращают real id,
`geteuid`/`getegid` — effective; `getresuid`/`getresgid` и
`setresuid`/`setresgid` поддерживают real/effective/saved набор,
`setuid`/`setgid` следуют правилам root/real/saved, root обходит
проверки. Символические
ссылки хранятся как спец-inode и разрешаются при пути; `unlink`/`rmdir`
не следуют за висячей ссылкой. Компоненты цели symlink проходят
повторную проверку прав: абсолютная цель — от корня, относительная — от
каталога ссылки, вложенные ссылки рекурсивны. Access-ACL
(`<sys/acl.h>`, `acl_get_file`/`acl_set_file`) хранится в inode и при
наличии заменяет mode-биты для owner, named user, group class с mask и
других; изменение ACL разрешено owner/root. Default ACL каталога
наследуется новыми файлами и подкаталогами. Файловые capabilities
(`<sys/capability.h>`, `cap_get_file`/`cap_set_file`) хранят permitted,
inheritable и file-effective бит: чтение owner/root, запись root или
`CAP_SETFCAP`. При exec permitted вычисляется как
`(process.inheritable & file.inheritable) | file.permitted`, effective
включается только при file-effective бите, inheritable сохраняется;
привилегированный процесс может менять все три набора. `CAP_DAC_OVERRIDE`
обходит DAC/ACL, `CAP_FOWNER` — проверку владельца. Bounding set
уменьшается через `prctl(PR_CAPBSET_DROP)`/`cap_drop_bound`, ambient
набор поддерживается (`cap_set_ambient`, `prctl(PR_CAP_AMBIENT, ...)`,
`cap_reset_ambient`) и сохраняется через непривилегированный exec;
`capget`/`capset` работают с версией v3. Это не Linux-таблица
дескрипторов и не полный POSIX: `lstat` и
`fstatat(AT_SYMLINK_NOFOLLOW)` добавлены в SDK (ABI 169 `FS_LSTAT`,
`FileStat.kind` 0/1/2, `S_IFLNK`/`S_ISLNK`, размер ссылки — длина цели;
`lstat` не следует по конечной ссылке, `stat` следует), `faccessat`
принимает `AT_EACCESS`/`AT_SYMLINK_NOFOLLOW`; `access` использует real
uid/gid, `AT_EACCESS` — effective; проверяются owner/group/other биты,
ACL через `orb_acl_get`, root и `CAP_DAC_OVERRIDE`; с `NOFOLLOW`
используется `lstat` (висячая ссылка успешна для `F_OK`, без флага —
`ENOENT`). `fstatat` и `fchmodat` поддерживают `AT_EMPTY_PATH` с пустым
путём через `fstat`/`fchmod` по дескриптору. Остаются ограничения:
дополнительные группы не перебираются (один gid); остальные `*at`-флаги
не реализованы; `fchmodat(AT_SYMLINK_NOFOLLOW)` по-прежнему `ENOTSUP`;
ACL — это Orbita VFS, не Linux ABI; проверка владельца самой ссылки
доступна и гостевому `lstat`.
В [проверке main после PR #57](https://github.com/Nopass0/orbita/actions/runs/47364007746)
C и C++ проверили точные байты, короткий буфер и отсутствующий файл.
[PR #69](https://github.com/Nopass0/orbita/pull/69) отдельно подтвердил
дескрипторы только для чтения: порции, EOF и очистку после выхода.
Низкоуровневый SDK для целого файла и дескрипторы не равны POSIX
`open` или Linux ABI. Адаптеры `<unistd.h>` и `<dirent.h>` описаны в
[истории портов](stages/stage-i-packages.md): `access` проверяет mode/ACL
и real/effective id, а поток каталога читает снимок списка без `.` и `..`.
Адаптер `sleep` возвращает округлённый вверх остаток, если счётчик
остановился, и полный запрос при регрессии; прерывание сигналами не реализовано.
Частичный C `stdio` описан отдельно в пункте 5.
POSIX, совместимость с glibc/musl и готовые Linux-бинарники не входят
в счёт этой шкалы.

## Настоящий Rust std (1 из 8)

1. **Готово: экспериментальная цель и sysroot.** Настоящий `libstd` из закреплённого `rust-src`, обычный `fn main()` проверен в ring 3.
2. Выделение памяти и завершение, включая поддерживаемый режим паники.
3. **Частично: консоль, параметры процесса и окружение.** argv/env читаются
   из PROCESS_START, `set_var`/`remove_var` работают с процесс-локальной
   таблицей, а `stdin` читает PS/2-ввод через `STDIN_READ` (блокирующий
   опрос ASCII в PAL, не полноценный TTY).
4. **Частично: `std::fs`.** В госте проверены `File::open`, `Read`,
   `Seek` при чтении, замена целого файла через `fs::write`, проверка
   существования пути, EOF и NotFound. [PR #155](https://github.com/Nopass0/orbita/pull/155)
   подтвердил создание и последовательный `Write`; [PR #172](https://github.com/Nopass0/orbita/pull/172)
   проверил дописывание в существующий файл двумя открытыми дескрипторами.

   Создание через append, сочетание `read+append` и позиционирование при
   записи остаются ограниченными. В [Live USB](live-usb.md) дескрипторы
   записывают в RAM, а профиль сохраняется отдельно через `usb sync`. `File::set_len` использует `FS_FD_TRUNCATE`,
   `sync_all`/`sync_data` — `FS_FD_FSYNC` (сброс RAM-тома, не физический
   flush диска), `File::metadata`/`set_permissions` — `FS_FD_STAT`/
   `FS_FD_CHMOD` по дескриптору. Листинг каталога, тип и точный размер записи через
   `FS_STAT`, копирование, удаление файла/каталога и `canonicalize`
   проверены в гостевом `std-demo` через ABI; создание каталогов,
   переименование, `read_link` и переход по ссылке при чтении/записи
   также проверены. Время файла и владение не объявлены. Права (`mode`)
   читаются через `FS_STAT`, а `set_permissions` меняет их через
   `FS_CHMOD` в пределах сессии.


   `append(true).create(true)` создаёт отсутствующий файл и сохраняет
   данные существующего. Сочетание `read+append`, произвольное позиционирование
   при записи и `sync_all` не поддерживаются этим маршрутом. Листинг каталога, тип и точный размер
   записи через `FS_STAT`, копирование, удаление файла/каталога, создание
   каталогов и переименование проверены в госте. [PR #395](https://github.com/Nopass0/orbita/pull/395)
   подтвердил, что `canonicalize` возвращает абсолютный путь и выдаёт
   `NotFound` для пустого и отсутствующего пути. Временные метки файлов
   и символьные ссылки не объявлены. Права (`mode`) читаются через `FS_STAT`, а
   `set_permissions` меняет их через `FS_CHMOD` в пределах сессии.

   Advisory-блокировки (`FS_LOCK`) работают для открытых файлов, включая
   общие; они освобождаются при завершении приложения.
   Проверка `BufWriter<File>` отдельно отслеживает, когда буфер становится виден
   другому дескриптору; очистка буфера не заменяет сброс накопителя.
   Отдельный гостевой тест `std::io::copy` сверяет ограниченный диапазон,
   остаток файла, точные двоичные байты и повторное чтение после EOF.
5. **Частично: время.** `Instant` использует загрузочный таймер,
   `SystemTime` получает секунды UTC из RTC. В QEMU прошли арифметика
   времени и короткий `thread::sleep` с нижней границей задержки.
   Это не проверка точности физических часов или долгих ожиданий.
6. **Частично: синхронизация.** В госте проверены `spawn` и `join` внутри
   процесса, переключение без добровольного `yield`, раздельные
   `thread_local!` и их деструкторы, `Mutex`, `Condvar` с ожиданием и
   `RwLock`. Это не доказательство SMP, произвольных сценариев
   синхронизации или полной совместимости.
   [Сценарий upstream std в QEMU](https://github.com/Nopass0/orbita/actions/runs/48993017955/job/150692302925).
7. **Частично: сеть.** TCP-клиент `TcpStream`, `TcpListener`, `UdpSocket`,
   IPv4/IPv6 и DNS-клиент работают поверх ABI сокетов, включая nonblocking
   и таймауты чтения. Серверы DNS берутся из `/etc/resolv.conf`
   (`nameserver` IPv4/IPv6, `::1`, `[addr]:port`), затем из выученных
   DHCPv6/RDNSS IPv6 DNS, иначе — шлюз:53; гостевая проба проверяет
   явный сервер, конфигурацию, EDNS0 DO+COOKIE, структурный DNSSEC и
   отрицательный кэш. Проверены half-close TCP, фильтрация UDP,
   локальный multicast IPv4/IPv6, разбор IPv6 extension headers,
   сборка фрагментов, RA RDNSS и DHCPv6 в host-тестах. DNSSEC
   проверяется только структурно (без криптографической валидации),
   DHCPv6 покрывает ограниченный профиль без IA_PD/Relay; ретрансмиссия
   Solicit/Request с backoff 1–8 с и перезапуск после NoAddrsAvail есть,
   отдельных таймеров T1/T2/SOL_MAX_RT нет; гостевой DNS-стенд использует
   IPv4 nameserver, IPv6 nameserver покрыт host-тестами resolver/стека;
   полноценные таймеры TCP, IGMP и полный набор правил RFC 6724
   остаются открытыми. AAAA, IPv6 PTR, `search`/`ndots`, TCP fallback
   (IPv4 и IPv6), отрицательный кэш и EDNS-опции подключены в резолвере
   и `lookup_host`.

8. **Частично: тесты `std`.** Гостевое подмножество покрывает fs, сети,
   потоки, каналы, синхронизацию, форматирование, коллекции и path/ffi;
   полный upstream-набор не прогонялся. Нативная сборка внутри Orbita
   учитывается отдельно.

[PR #114](https://github.com/Nopass0/orbita/pull/114) добавил маршрут
[`pack-std`](rust-std.md) с настоящим upstream `std` из закреплённого
`rust-src`. В госте отдельно проверены `std-demo` и нативный калькулятор.
[PR #101](https://github.com/Nopass0/orbita/pull/101) добавил upstream-профиль
Serde, Postcard и JSON. [Гостевой CI](https://github.com/Nopass0/orbita/actions/runs/47571409737/job/145835283735) проверяет
UTF-8, точные двоичные данные Postcard, чтение и перемещение и запись JSON,
но не заявляет полный набор тестов upstream `std`.
[CI основной ветки после PR #114](https://github.com/Nopass0/orbita/actions/runs/47524215274)
подтвердил в том числе калькулятор в Live USB. Пункты 2 и 3 частичны:
исторически начальная куча составляла 256 КиБ; в более новом профиле
ring 3 доступно расширение через приватные страницы. Окружение локально для процесса, а ввод
ограничен ASCII через PS/2. Новая гостевая проба покрывает, среди прочего,
`mpsc`, `OnceLock`, `Barrier`, коллекции и форматирование. Частичные
потоки, сеть и проба `std` не закрывают этапы целиком; сборка в госте
не зачтена.
Rust `Seek` и читающий C `fseek` проверяются отдельными гостевыми сценариями.
На [срезе от 24 декабря `e744e89`](https://github.com/Nopass0/orbita/actions/runs/51660121223/job/159691945276)
шаг upstream `std`/libraries в ring 3 прошёл, включая проверку IPv4/IPv6,
файлов, потоков и stdin; следующий тест C/C++ завершился ошибкой. Эти
результаты дополняют исторические проверки, но не закрывают этапы целиком.
В [последующем тесте `637845a`](https://github.com/Nopass0/orbita/actions/runs/51661652910/job/159696214420)
оба шага — upstream `std` и C/C++ в ring 3 — прошли, включая EOF,
append и восстановление лимита дескрипторов; обычный и быстрый выход
проверены в двух отдельных гостях. Гостевой тест энтропии зафиксировал
отсутствие источника. Общий CI упал на отдельном сценарии Tab; это не
доказательство полной реализации C, libm или Rust std.

На [зелёном `main@d4cb10b`](https://github.com/Nopass0/orbita/actions/runs/51666252501)
все 11 проверок завершились успешно. Журнал upstream std подтверждает
успешные syscall RNG и `getrandom` с защитными буферами; неправильные
запросы оставляют память неизменной. Прошли файлы, IPC, потоки, часы,
IPv4/IPv6 и DNS в границах сценариев. Никакой из этих результатов не
засчитывает весь POSIX, sysroot Cargo в госте или криптопротокол TLS.

## Стандартная библиотека C++ (0 из 8)

> Цель — портировать upstream **libc++ (LLVM libc++)** поверх Orbita C SDK /
> POSIX-слоя, а не развивать собственный freestanding STL. Существующие
> заголовки `sdk/cxx/include` — временный слой и в шкалу не входят.

1. Выбранная целевая реализация STL собирается и линкуется.
2. Инициализация, завершение и аллокации C++.
3. Контейнеры, строки, итераторы и алгоритмы в госте.
4. Исключения и RTTI в задокументированном ABI.
5. Потоки ввода-вывода, форматирование и файловая система.
6. `chrono`, потоки и синхронизация.
7. Локаль и расширенные интерфейсы выбранного стандарта C++.
8. Системная проверка стандартной библиотеки и независимой программы.

Freestanding C++17, шаблоны и вызовы C SDK не засчитываются как
поддержка стандартной библиотеки C++. **Целевая реализация STL изменена:
нужно портировать настоящую libc++ (LLVM libc++), а не развивать
собственный freestanding-набор.** Уже существующий срез в
`sdk/cxx/include` остаётся временным и в шкалу не входит.

Первый временный freestanding-срез STL в `sdk/cxx/include`
(`<new>`, `<type_traits>`, `<utility>`, `<initializer_list>`, `<vector>`,
`<string>`, `<array>`, `<memory>`, `<optional>`, `<variant>`, `<map>`,
`<unordered_map>`, `<unordered_set>`, `<tuple>`, `<functional>`,
`<chrono>`, `<iostream>`, `<sstream>`, `<fstream>`, `<iomanip>`,
`<locale>`, `<algorithm>`, `<complex>`, `<random>`, `<set>`, `<deque>`,
`<list>`, `<queue>`, `<stack>`, `<bitset>`, `<numeric>`, `<iterator>`,
`<limits>`, `<exception>`, `<stdexcept>`) компилируется и проходит
хостовый probe и живой QEMU-прогон `cpp-hello` в ring 3
(`autorun3 cpp-hello exit=27 ring3`), но это не выбранная libstdc++/libc++.
Дальнейшие срезы C++ STL должны брать upstream libc++ и адаптировать его
к Orbita C SDK/POSIX-слою; шкала остаётся **0/8**, пока не выполнены
критерии ниже. Подробности и ограничения: [C++17 STL-подмножество](cxx-stl.md).

## Языки, модули и программы

- **Кросс-сборка (4/9)**. Проверены Rust, C, C++ и
  [ограниченный профиль Java](java.md). Для Java на хосте OpenJDK 21
  собирает `Sum.class` и исполняемый `orbit.jar`. В госте QEMU x86-64
  встроенный `orbita-jvm` выполняет оба примера. Тест
  [qemu-java.py](../scripts/qemu-java.py) проверяет запуск на фоновом ядре,
  точное содержимое файлов вывода и маркер `JAVA_CLASS_AND_JAR_PASS`.
  Пример `order.jar` с тремя классами из двух пакетов дополнительно
  проверен в OpenJDK и хостовых тестах `orbita-jvm`.
  Поддержка JDK, библиотек Java SE и компилятора в госте не заявляется.
  Кросс-сборка Zig, Go, Node.js, Bun и Python остаётся в очереди. Для зачёта требуются
  воспроизводимая сборка на хосте, упаковка и гостевой запуск с проверяемым
  результатом. Для языков со средой исполнения проверяются и среда, и программа.
- **Нативная сборка (3/9)**. Встроенный `cc` собрал подмножество C,
  создал ORBEXEC, приложение вывело `Orbita native compiler OK` и вернуло
  0 в ring 3. [Проверка компилятора](../scripts/qemu-live-compiler.py)
  повторяет запуск после холодной загрузки. В [отчёте SDK native
  от 24 декабря](native-compiler.md) отдельно описан сценарий `sdk-native`
  на WHPX: компиляция C, C++17 и Rust `no_std` в госте через ELF-среду,
  упаковка ORBEXEC и запуск каждого примера с кодом 42. Эта оценка совпадает
  со шкалой README и не означает поддержку всего стандарта, upstream Rust
  std/Cargo внутри гостя либо полную проверку `--full`. Для других языков
  нужен аналогичный воспроизводимый сценарий.
- **Rust-модули (4/5)**: Serde 1.0.229 и Postcard 1.2.0 в профилях
  `no_std + alloc` и upstream `std`, `serde_json` 1.0.157 в upstream `std`.
  Rayon 1.12.0 зачтён по [QEMU ring 3 на main 1032999](https://github.com/Nopass0/orbita/actions/runs/51793567004/job/160124368870):
  два разных worker ID рассчитали непересекающиеся строки матрицы 8×8,
  все строки покрыты, результат совпал с последовательным. Это четыре
  крейта, а не число профилей; физическая параллельность на ядрах не доказана.
  wgpu в госте пока не подтверждён. Каждый балл относится только к указанным
  версиям и профилям, а не ко всем возможностям крейта.
  Подробности и критерии по каждому: [Rust-крейты](rust-crate-ports.md).
- **Готовые бинарники CLI (2/2)**. В эту очередь входят две выбранные
  консольные утилиты x86-64. Счётчик учитывает только воспроизводимые
  [сценарии](../scripts/qemu-compat-upstream.py) с контрольными суммами,
  двумя вызовами каждой программы, проверкой вывода и кодов завершения.
  Он не измеряет охват Linux ABI, Win32, игр и графических приложений.
  - **Windows PE32+**. Готовый [make2compdb.exe](compat.md#w64devkit-x64-2121)
    из W64DevKit x64 2.12.1 вывел версию и преобразовал строку сборки в
    проверенный JSON с четырьмя аргументами. В госте QEMU оба вызова
    завершились с кодом 0. Получен `W64DEVKIT_MAKE2COMPDB_PASS`.
  - **Linux ELF64**. Для [gunzip](compat.md#debian-trixie-klibc-utils-2014-1)
    из Debian klibc-utils 2.0.14-1 проверены версия и распаковка gzip
    через стандартный ввод. Поток DEFLATE размером 39 байт восстановлен
    в точности до 64 байт UTF-8. Оба вызова завершились с кодом 0.
    В QEMU получен `DEBIAN_GUNZIP_PASS`.
  - В отдельных тестах выполнены собственные `hello.elf` и `hello.exe`,
    а также две локальные сборки `sbase echo` из неизменённых исходников.
    Для последних получен `SBASE_LINUX_AND_WINDOWS_PASS`. Все четыре
    примера учитываются отдельно от готовых дистрибутивов.
  - Отдельный [загрузчик ELF](elf-runtime.md) запускает оригинальные
    QuickJS, Node.js и Bun. Для этих проверок использованы готовые
    программы Linux x86-64. Их запуск учитывается отдельно от переноса
    компиляторов и сборки рантаймов из исходников.

[Матрица языков](porting-matrix.md) отдельно отмечает исходники, пакеты
и рантаймы. Следующее обновление шкалы должно вместе с числителем
обновить перечень критериев и ссылку на доказательство; не повышать
процент только потому, что появился PR.
