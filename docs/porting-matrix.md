# Адаптер языков и пакетов Orbita

Цель — получать воспроизводимый пакет из исходников и проверять
его запуск в госте. Портирование исходников не равно запуску
готового Windows или Linux бинарника.

| Путь | Сборка | Упаковка | Запуск в Orbita |
|---|---|---|---|
| Rust `no_std` + Orbita SDK, x86-64 | `cargo` (x86_64-unknown-none), существующие примеры | `orbita-build pack-all` → ORBEXEC/.orbpkg + FAT-образ | В QEMU проверены `hello`, `sysinfo` и [Serde + Postcard](rust-crate-ports.md), включая ring 3. |
| [C под ABI Orbita](ports-c.md), x86-64 | GCC или Clang с целью ELF на хосте, freestanding C11; часть `<string.h>`, `<ctype.h>`, `<stdlib.h>`, `<wchar.h>`, `<wctype.h>`, ядро `<math.h>` и `<complex.h>`, фиксированный `<locale.h>` и читающий/последовательно записывающий `<stdio.h>` с `scanf` | `orbita-build pack-port` (или `pack-c`) → ORBEXEC/.orbpkg | QEMU ring 3: stdout, двоичные файлы, дескрипторы файлов, копирование байтов до разделителя, узкие и широкие строки (включая разбиение на токены, ввод по формату и широкий символьный ввод-вывод) и разбор целых, именованная ASCII-классификация, возврат байта и позиционирование при чтении и создание/запись в stdio, арифметика, округление, остаток, разложение и масштабирование (`frexp`/`ldexp`), гамма-функции, `erf`/`erfc`, комплексные числа, process-local `getcwd`/`chdir`, `mkdir`/`unlink`/`rmdir`, `symlink`/`readlink`, `truncate`/`ftruncate`, `fsync`, `fstat`/`fchmod`, `open`/`openat`, `O_RDWR`, `fcntl`, `poll`/`select`/`read`/`write` для файлов, stdin и сокетов, `socket`/`bind`/`connect`/`listen`/`accept` с `sockaddr_in`, IPv6 TCP/UDP loopback через `sockaddr_in6`, link-local EUI-64 + NDP + RA/router, `inet_pton`/`inet_ntop`, `sendto`/`recvfrom`/`send`/`recv`, `setsockopt`/`getsockopt` для `SO_REUSEADDR`/`SO_ERROR`/таймаутов, `link`/`linkat`, `fchmodat`, `fchownat`/`fchown` (uid/gid в `st_uid`/`st_gid`), проверку r/w/x по uid/gid, `getuid`/`geteuid`/`getgid`/`getegid`/`seteuid`/`setegid`, доступ через `<sys/acl.h>` (`acl_get_file`/`acl_set_file`), `*at` с `AT_FDCWD`, кооперативные потоки C11, errno/EACCES и exit 23. Не полная libc и не полный POSIX. |
| [Rust `std`, x86-64](rust-std.md) | Обычный Cargo-проект с `fn main()`, настоящая `libstd` из закреплённого `rust-src` на хосте | `orbita-build pack-std` → ORBEXEC/.orbpkg; отдельный FAT-образ `pack-all --std-smoke` | [QEMU ring 3 в CI](https://github.com/Nopass0/orbita/actions/runs/47571409737/job/145835283735): UTF-8, коллекции, Postcard, JSON, чтение, `Seek` при чтении и замена целого файла. Отдельно проверены [последовательный Write](https://github.com/Nopass0/orbita/pull/155) и [добавление в существующий файл](https://github.com/Nopass0/orbita/pull/172). Листинг каталогов, метаданные с точным размером, потоки на одном CPU с вытеснением, TLS и Condvar, `SystemTime`, нативная x87-математика, TCP-клиент, `File::set_len`, `sync_all`/`sync_data`, `File::metadata`/`set_permissions` по дескриптору и `fs::read_link` с переходом по ссылке проверяются гостевым `std-demo` (QEMU TCG, `autorun3 std-demo exit=0 ring3`). Позиционирование при записи, физическая синхронизация диска, создание symlink через `std::os::unix`, listener/UDP/DNS и сборка внутри гостя не подтверждены полностью. |
| C++17 freestanding, x86-64 | C++17/ELF на хосте, C SDK и собственный STL-срез (`sdk/cxx/include`: `<new>`, `<type_traits>`, `<utility>`, `<vector>`, `<string>`, `<array>`, `<memory>`, `<optional>`, `<variant>`, `<map>`, `<unordered_map>`, `<unordered_set>`, `<tuple>`, `<functional>`, `<chrono>`, `<ratio>`, `<iostream>`, `<sstream>`, `<fstream>`, `<iomanip>`, `<locale>`, `<algorithm>`, `<complex>`); цель C++ STL — upstream libc++ (LLVM libc++); текущий freestanding-срез временный, без полной libc и механизма исключений | `pack-port` с `language=c++` → ORBEXEC/.orbpkg | QEMU ring 3 (TCG): шаблоны, файлы, строки, stdio, `vector`/`string`/`array`, `map`/`unordered_map`/`unordered_set`, `optional`/`variant`, `shared_ptr`/`weak_ptr`; маркер `cpp-sdk stl`, `autorun3 cpp-hello exit=27 ring3`. Компилятор внутри Orbita не подтверждён. |
| Zig | Целевой профиль и линковка под ABI Orbita | Общий упаковщик | Не подтверждено. |
| Go | Целевой рантайм: системные вызовы, потоки, память, таймеры и сеть | Общий упаковщик для результата | Не подтверждено. |
| Java/JVM | Отдельно порт JVM и компиляция/запуск Java-приложения | JVM и приложения учитываются раздельно | Не подтверждено. |
| Node.js | Полная сборка ещё не перенесена | `ports install node` | [Node.js 22.24.0 и V8](elf-runtime.md) выполняют JavaScript, операции с файлами и TCP. |
| Bun | Сборка из исходников не перенесена | `ports install bun` | [Bun 1.5.0](elf-runtime.md) выполнил JS с результатом 42. |
| Python | Порт интерпретатора и стандартной библиотеки | Pure Python пакеты и расширения C учитываются отдельно | Не подтверждено. |
| WebAssembly и другие | Согласованный runtime/ABI; добавлять новые backend’ы по проверяемому профилю | Общий манифест версий, ресурсов и зависимостей | Не подтверждено. |
| Готовые Linux / Windows программы | Загрузка готового выпуска | Проверка размера и SHA‑256 | [ELF x86‑64](elf-runtime.md) поддерживает часть Linux ABI. PE/Win32 пока недоступен. |

Отдельный `pack-all --exit-smoke` проверяет завершение C/C++ в ring 3:
возврат с зарегистрированными обработчиками, повторный вызов `exit` и
быстрый `_Exit` без обработчиков. Это не C++ runtime для глобальных
деструкторов и не поддержка многопоточности.

Помимо кросс-сборки Rust, C и C++ проверена нативная сборка подмножества C.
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
