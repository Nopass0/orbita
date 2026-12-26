# Адаптер языков и пакетов Orbita

Цель — получать воспроизводимый пакет из исходников и проверять
его запуск в госте. Портирование исходников не равно запуску
готового Windows или Linux бинарника.

| Путь | Сборка | Упаковка | Запуск в Orbita |
|---|---|---|---|
| Rust `no_std` + Orbita SDK, x86-64 | `cargo` (x86_64-unknown-none), существующие примеры | `orbita-build pack-all` → ORBEXEC/.orbpkg + FAT-образ | В QEMU проверены `hello`, `sysinfo` и [Serde + Postcard](rust-crate-ports.md), включая ring 3. |
| [C под ABI Orbita](ports-c.md), x86-64 | GCC или Clang с целью ELF на хосте, freestanding C11; часть `<string.h>`, `<ctype.h>`, `<stdlib.h>`, `<wchar.h>`, `<wctype.h>`, ядро `<math.h>` и `<complex.h>`, фиксированный `<locale.h>` и читающий/последовательно записывающий `<stdio.h>` с `scanf` | `orbita-build pack-port` (или `pack-c`) → ORBEXEC/.orbpkg | QEMU ring 3: stdout, двоичные файлы, дескрипторы файлов, копирование байтов до разделителя, узкие и широкие строки (включая разбиение на токены, ввод по формату и широкий символьный ввод-вывод) и разбор целых, именованная ASCII-классификация, возврат байта и позиционирование при чтении и создание/запись в stdio, арифметика, округление, остаток, разложение и масштабирование (`frexp`/`ldexp`), гамма-функции, `erf`/`erfc`, комплексные числа, process-local `getcwd`/`chdir`, `mkdir`/`unlink`/`rmdir`, `symlink`/`readlink`, `truncate`/`ftruncate`, `fsync`, `fstat`/`fchmod`, `open`/`openat`, `O_RDWR`, `fcntl`, `poll`/`select`/`read`/`write` для файлов, stdin и сокетов, `socket`/`bind`/`connect`/`listen`/`accept` с `sockaddr_in`, IPv6 TCP/UDP loopback через `sockaddr_in6`, link-local EUI-64 + NDP + RA/router, `inet_pton`/`inet_ntop`, `sendto`/`recvfrom`/`send`/`recv`, `setsockopt`/`getsockopt` для `SO_REUSEADDR`/`SO_ERROR`/таймаутов, `link`/`linkat`, `fchmodat`, `fchownat`/`fchown` (uid/gid в `st_uid`/`st_gid`), проверку r/w/x по uid/gid, `getuid`/`geteuid`/`getgid`/`getegid`/`seteuid`/`setegid`, доступ через `<sys/acl.h>` (`acl_get_file`/`acl_set_file`), `*at` с `AT_FDCWD`, кооперативные потоки C11, errno/EACCES и exit 23. Не полная libc и не полный POSIX. |
| [Rust `std`, x86-64](rust-std.md) | Обычный Cargo-проект с `fn main()`, настоящая `libstd` из закреплённого `rust-src` на хосте | `orbita-build pack-std` → ORBEXEC/.orbpkg; отдельный FAT-образ `pack-all --std-smoke` | [QEMU ring 3, точный main `d4cb10b`](https://github.com/Nopass0/orbita/actions/runs/51666252501/job/159712475976): `std-demo` и `std-libraries` завершились с кодом 0; `std-abort` — 134, `std-exit` — 37. Подтверждены UTF-8, коллекции, Serde/Postcard, Bytes/SmallVec, чтение и запись через File, BufReader/BufWriter, append, позиция, `set_len`, `io::copy` и vectored I/O, каталоги, метаданные, advisory locks, чтение и переход по symlink, дочерние процессы с argv/cwd/env, потоки, thread-local storage, Condvar/Mutex/Once/RwLock, RTC/Instant/x87, SHA-256 и заполнение защищённых буферов через kernel RNG/getrandom. TCP-клиент и listener, UDP, IPv4/IPv6, multicast, link-local и DNS (`resolv.conf`, AAAA, search/ndots, TCP fallback) проверены гостевыми сценариями. `std-libraries`: Rayon/Itertools и Tokio (таймер, канал, файловый ввод-вывод и Serde); [main 1032999](https://github.com/Nopass0/orbita/actions/runs/51793567004/job/160124368870) также подтвердил расчёт непересекающихся строк матрицы двумя разными Rayon worker в ring 3, не физическое SMP. Не доказаны физическая долговечность записи, криптографическое качество RNG, произвольный seek при записи, создание symlink через Rust, полноценный внешний TLS/сеть, wgpu или Cargo внутри гостя. |
| C++17 freestanding, x86-64 | C++17/ELF на хосте, C SDK и собственный STL-срез (`sdk/cxx/include`: `<new>`, `<type_traits>`, `<utility>`, `<vector>`, `<string>`, `<array>`, `<memory>`, `<optional>`, `<variant>`, `<map>`, `<unordered_map>`, `<unordered_set>`, `<tuple>`, `<functional>`, `<chrono>`, `<ratio>`, `<iostream>`, `<sstream>`, `<fstream>`, `<iomanip>`, `<locale>`, `<algorithm>`, `<complex>`); цель C++ STL — upstream libc++ (LLVM libc++); текущий freestanding-срез временный, без полной libc и механизма исключений | `pack-port` с `language=c++` → ORBEXEC/.orbpkg | QEMU ring 3 (TCG): шаблоны, файлы, строки, stdio, `vector`/`string`/`array`, `map`/`unordered_map`/`unordered_set`, `optional`/`variant`, `shared_ptr`/`weak_ptr`; маркер `cpp-sdk stl`, `autorun3 cpp-hello exit=27 ring3`. Компилятор внутри Orbita не подтверждён. |
| Zig | Целевой профиль и линковка под ABI Orbita | Общий упаковщик | Не подтверждено. |
| Go | Целевой рантайм: системные вызовы, потоки, память, таймеры и сеть | Общий упаковщик для результата | Не подтверждено. |
| [Java, профиль JVM](java.md) | OpenJDK 21 на хосте, классы с целями Java 8 и 17 | Отдельный `.class` или JAR с Main-Class. Встроенный `orbita-jvm` связывает до 16 классов одного архива | В QEMU на ПК и телефоне x86-64 проверены `Sum.class` и `orbit.jar`, вывод и перенаправление в файлы. `order.jar` из трёх классов выдал `Items 3 = 447` в обеих гостевых системах. Тесты на хосте проверяют отмену и лимиты. JDK и компиляция исходников внутри Orbita пока недоступны. |
| [Готовый APK](apk-release.md) | Выпуск разработчика Appliberated 1.1.0 | Один исходный файл выпуска без пересборки. На хосте проверены SHA-256, подпись v1 и v2 и сертификат | В этом сценарии испытан один опубликованный APK. Он запустился на обеих архитектурах. На x86-64 и ARM64 в QEMU установлено Hello World Self-Aware, показаны четыре строки из DEX, удержание вызывает локальное сообщение. Образцы собственной сборки и статический анализ [Telegram X](telegram-android.md) считаются отдельно. |
| [Android, профиль DEX](apk.md) | javac, Android AAPT2 и D8 на хосте | От одного до четырёх DEX на пакет, до восьми локальных Activity. [Проверка подписи v2 и обновления](apk-signatures.md) в установщике. Один подписант RSA, совпадение сертификата и строго более новая версия для обновления | В QEMU на ПК и телефоне проверены установка с подтверждением, запуск и нажатия с результатами 20, 27 и 24. Проверены удаление и повторное открытие после перезагрузки телефона. Для Integer на ПК и телефоне в QEMU подтверждены 6 × 7 = 42, деление на ноль и сброс. Words принимает текст с клавиатуры, подсчитывает слова и символы, обрабатывает CheckBox и Switch. Basket показывает вложенные группы и обрабатывает удержание. Для [ListViewDemo](apk-list.md) из исходников CommonsWare проверены выбор строки и прокрутка на ARM64. [Transit](apk-state.md) загружается из браузера и восстанавливает остановку после перезапуска. [Jot](apk-multidex.md) открывает второй экран из другого DEX через Intent. На ARM64 проверены установка из браузера, сохранение заметки и восстановление через ярлык после холодной загрузки без сети. Поддерживаются переводы строк из таблицы APK и выбор по активному языковому пакету. Работают [элементы выбора](apk-controls.md) и [обработчики XML](apk-execution.md). Для JNI, пользовательского Application и сервисов Android среды выполнения пока нет. [Telegram, Telegram X](telegram-android.md) и [неофициальный Telegram-FOSS](telegram-foss.md) пока не запускаются. |
| Node.js | Полная сборка ещё не перенесена | `ports install node` | [Node.js 22.24.0 и V8](elf-runtime.md) выполняют JavaScript, операции с файлами и TCP. |
| Bun | Сборка из исходников не перенесена | `ports install bun` | [Bun 1.5.0](elf-runtime.md) выполнил JS с результатом 42. |
| Python | Порт интерпретатора и стандартной библиотеки | Pure Python пакеты и расширения C учитываются отдельно | Не подтверждено. |
| WebAssembly | [Движок браузера](browser.md) использует Wasmi и встроенный реактор QuickJS-NG | Проверена загрузка закреплённого модуля внутри браузера | Самостоятельная установка и запуск произвольных приложений Wasm не подтверждены. |
| [Linux ELF64](compat.md) | GNU as, gcc и ld, для `sbase echo` статическая klibc | Файл x86-64 ET_EXEC, виртуальные стандартные потоки и ограниченный Linux ABI | В QEMU проверены `hello.elf` на ПК и телефоне и сторонняя утилита `sbase echo` из исходников на ПК. Готовый `gunzip` из Debian klibc-utils 2.0.14-1 в QEMU вывел версию и распаковал 39 байт gzip в 64 байта UTF-8 с кодом 0. Ограничение ET_EXEC относится к профилю CLI. Отдельный [загрузчик ELF](elf-runtime.md) обслуживает и [графические приложения](elf-graphics.md). |
| [Windows PE32+](compat.md) | rustc и rust-lld, для `sbase echo` Clang, MinGW-w64 и lld-link | Консольный x86-64 EXE, ограниченные функции KERNEL32, SHELL32 и MSVCRT | В QEMU проверены `hello.exe` на ПК и телефоне и сторонняя утилита `sbase echo` из исходников на ПК. Готовый `make2compdb.exe` из W64DevKit x64 2.12.1 в QEMU вывел версию и JSON для `gcc -o main main.c` с кодом 0. GUI, .NET и MSI не поддерживаются. |

Отдельный `pack-all --exit-smoke` проверяет завершение C/C++ в ring 3:
возврат с зарегистрированными обработчиками, повторный вызов `exit` и
быстрый `_Exit` без обработчиков. Это не C++ runtime для глобальных
деструкторов и не поддержка многопоточности.

Помимо кросс-сборки Rust, C, C++ и профиля Java проверена нативная сборка подмножества C.
В [тесте Live](../scripts/qemu-live-compiler.py) команда `cc --demo`
создаёт исходный текст и ORBEXEC в чистом госте. Команда `run demo.orbexec`
выводит `Orbita native compiler OK` и возвращает 0. Полный C11, C++
и стандартные библиотеки требуют отдельных проверок.
Чтобы отметить нативную сборку другого языка, в чистом госте собрать исходники своим
SDK и тулчейном без хостовой компиляции, упаковать результат, запустить
его и проверить код возврата и вывод. Стандартные библиотеки и нативные
расширения получают свои проверки, а статус всегда привязан к архитектуре.

Первый общий интерфейс: входы `source/lang/version/license/target`,
разрешения и зафиксированные зависимости → backend → диагностируемый
результат сборки → общий упаковщик → необязательный, но обязательный
перед присвоением статуса «запускается» QEMU test-runner. Храним команды
и версии тулчейнов. Проверяем запуск, stdout, exit-код и сохранение файлов
по отдельности. Порты не устанавливаются в стенд автоматически до явного
теста; внешние сборочные сценарии и разрешения не наследуются вслепую.

Текущий рабочий цикл:
```bash
cargo run --release --locked -p orbita-build -- pack-all
```
В результате ожидается `target/orbita-pkg.img`. Образ подключается в
[QEMU smoke](../.github/workflows/ci.yml), после чего проверяются
автозапуски, коды возврата и чтение файла, записанного приложением.
Текущие детали: [ABI и приложения](abi-and-apps.md).


### Пакеты в FAT-образе

Каталог `/pkg` в образе доставки может занимать несколько кластеров.
Длинные имена читаются целиком и тогда, когда запись пересекает границу
сектора или кластера. Проверка на хосте открывает 24 пакета по имени и
сверяет все байты. Для гостевой проверки есть отдельный образ с
четырьмя обычными Rust-пакетами и доверенными C/C++-фикстурами.
Сценарий проверяет распознавание шести имён, выход всех программ из
ring 3, точные байты C/C++ и первый программный кадр.

```bash
cargo +nightly kernel --locked
cargo +nightly run --release --locked -p orbita-build -- pack-all --mixed-smoke
ORBITA_FD_WITH_RUST=1 bash scripts/qemu-fd-smoke.sh \
  target/x86_64-orbita-uefi/release/orbita-kernel.efi \
  target/orbita-mixed-smoke-pkg.img \
  /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd target/mixed-guest
```

Обычный `pack-all` не включает тестовые порты. Этот прогон проверяет
FAT-образ в QEMU, а не физический накопитель или сборку внутри Orbita.
