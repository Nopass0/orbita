# Портирование Rust-крейтов

Поддержка помечается **по профилю features и версии**, а не по названию
крейта. Различаем разрешение зависимостей, построенный ORBEXEC, запуск в
ring 3 и компиляцию на самой Orbita.

| Крейты | Профиль | Доказательство и ограничения |
|---|---|---|
| [Serde](https://serde.rs/no-std.html) + [Postcard](https://postcard.jamesmunns.com/) | Serde `alloc, derive`, Postcard `alloc`; у обоих выключены default features | `serde-smoke`: закодированные эталонные байты, владеющие String/Vec, UTF-8, числовые значения, обратная сериализация и отказ на обрезанном, не-UTF-8 или лишнем вводе. Кросс-сборка и проверка ring 3; не нативный Cargo. |
| [Serde](https://serde.rs/) 1.0.229, [Postcard](https://postcard.jamesmunns.com/) 1.2.0 | Upstream Rust `std`, Serde `std, derive` и Postcard `alloc` | `std-demo`: принадлежащие приложению строки и векторы внутри `HashMap`, точный 20-байтовый эталон с кириллицей и отказ на усечённых данных. Явно заданный хешер не требует энтропии ОС. |
| [serde_json](https://github.com/serde-rs/json) 1.0.157, memchr 2.8.3 | Проверен на цели `x86_64-unknown-orbita` с upstream `std` | `std-demo` записывает JSON с UTF-8 в VFS, читает поток, проверяет перемещение и декодирует ответ. Отдельный JSON-профиль `no_std` на `x86_64-unknown-none` по-прежнему не подтверждён. |
| [smallvec](https://crates.io/crates/smallvec/1.16.0) 1.16.0 | Upstream Rust `std`, только `write`, default features отключены | `std-demo`: `std::io::Write::write_all` сохраняет UTF-8 при переходе в кучу; отказ при переполнении не меняет данные; после усечения буфер снова встроенный. Профиль не меняет базовый образ и шкалу приоритетных крейтов. |
| [bytes](https://docs.rs/crate/bytes/1.11.1) 1.11.1 | Upstream Rust `std`, стандартная фича `std`, MIT | `std-demo`: бинарный кадр c разным порядком байтов, совместное владение срезом после удаления исходного буфера, отказ на усечённом поле и адаптер `std::io::Read` до EOF. Сетевой runtime и потокобезопасность между гостевыми потоками не проверяются. |
| [Rayon](https://github.com/rayon-rs/rayon/blob/main/rayon-core/src/registry.rs) | Штатный пул Rayon, не последовательная заглушка | Rayon 1.12.0 собран в `std-libraries`. На Windows и на [main d4cb10b, ring 3](https://github.com/Nopass0/orbita/actions/runs/51666252501/artifacts/17802716503) проверены два разных worker ID, broadcast, par_iter, сумма 358438400 и порядок. [Main 1032999, QEMU ring 3](https://github.com/Nopass0/orbita/actions/runs/51793567004/job/160124368870): два идентифицируемых потока с разными ID вычисляют по четыре строки матрицы 8×8, без пропусков/дубликатов; результат совпадает с последовательным. Приёмочный сценарий выполнен, без утверждения об исполнении на разных физических ядрах. |
| [wgpu](https://github.com/gfx-rs/wgpu/blob/trunk/wgpu/Cargo.toml) | Уровни по отдельности: типы → offscreen backend → оконная поверхность | На Windows с wgpu 30.0.1 проверена композиция слоёв через Vulkan и чтение результата на RTX 3070. В госте wgpu пока не работает. Нужны backend и интерфейс окна/буферов. Приёмка: создать устройство, отрисовать вне окна и проверить пиксели readback, затем отдельно проверить present. |

## Проверка первого профиля

```sh
cargo tree --locked --target x86_64-unknown-none \
  --manifest-path apps/examples/serde-smoke/Cargo.toml -e features
cargo run --release --locked -p orbita-build -- pack-all
```

`serde-smoke.orbpkg` попадает в образ доставки. Тест QEMU ждёт успешный
маркер и строку `autorun3 serde-smoke exit=0 ring3`. Из shell
установленный пример можно повторить как `run serde-smoke`; ему не
нужны файлы и сеть. Версии и контрольные суммы фиксирует lockfile
приложения. `serde_derive` запускается при сборке на хосте и не требует
`proc_macro` внутри гостя.

## Настоящий `std`, а не подмена имени

Для штатной `std` используйте [целевой sysroot Orbita](rust-std.md):
хостовой `orbita-build pack-std` упаковывает обычный Cargo-бинарник с
`fn main()`; [гостевой тест](rust-std.md#воспроизведение) отделён от
`no_std`-примеров. `x86_64-unknown-none` предоставляет `core` и `alloc`,
а внутренний `orbita-std` остаётся фасадом ядра, не заменой libstd.
На точном main d4cb10b гостевой smoke подтвердил отдельные контракты потоков, TLS (thread-local storage), ожидания и сети. Нативная сборка rustc/Cargo в госте, криптографический TLS и полный набор std API ещё не доказаны.
Shell-скрипты по-прежнему исполняет shell; импорт `std` относится к
Rust-программам, а не к командам `sh`.


### Проверка при разных сборках приложения

Сквозной тест проверяет обычные операции Rust `std` в ring 3, включая
`File::open`, `seek` и чтение файла. Обработчик системных вызовов сохраняет
SSE-регистры приложения на пути через Win64-диспетчер. Это сохраняет
семантику независимо от того, как компилятор распределил аргументы.
Поддержка AVX и сохранение контекста между потоками этим тестом не проверяются.

### Графемы и ширина терминального текста

Дополнительный тест `--std-smoke` собирает обычное Rust-приложение с
[unicode-segmentation 1.13.3](https://docs.rs/unicode-segmentation/1.13.3/)
и [unicode-width 0.2.2](https://docs.rs/unicode-width/0.2.2/) (обе
MIT или Apache-2.0, версии и суммы зафиксированы). В ring 3 проверяются
точные UTF-8 смещения, ширина и обрезание по целым графемам:
кириллица, составная буква, иероглиф, эмодзи с ZWJ и флаг.
Эти библиотеки пока не подключены к редактору или терминалу Orbita.
Проверка не включает ANSI-экранирование, переносы, шейпинг или CJK-режим
для символов неоднозначной ширины. Тест расширяет матрицу примеров,
но не меняет знаменатель пяти приоритетных крейтов и не является тестом Rayon/wgpu.

Для обеих зависимостей используем вариант MIT: [LICENSE-MIT](../tests/ports/rust-std/licenses/unicode-LICENSE-MIT)
и [COPYRIGHT](../tests/ports/rust-std/licenses/unicode-COPYRIGHT).

Для `smallvec` выбран вариант MIT: [текст лицензии](../tests/ports/rust-std/licenses/smallvec-LICENSE-MIT).

## Нагрузка std-libraries

`cargo test --locked --manifest-path tests/ports/rust-std/Cargo.toml --bin std-libraries`
запускает тот же расчёт на хосте. Для Orbita сборка входит в `--std-smoke`.
Файл `/home/stdlib-report.json` используется только на гостевом тестовом диске.

| Версия | Что проверяется |
|---|---|
| Clap 4.6.10 | Разбор аргумента и отказ на обеих границах диапазона |
| Chrono 0.4.46 | Часы UTC, переход с 29 февраля на 1 марта при смещении UTC+5 |
| Rayon 1.12.0, Itertools 0.15.0 | Два разных работника, полная матрица 8×8 с точным результатом, сумма квадратов и порядок |
| Tokio 1.54.1 | Многопоточный runtime, таймер, канал, задача и асинхронные операции с файлом |
| Serde 1.0.229 и serde_json 1.0.157 | Запись и обратное чтение отчёта с меткой времени |

Нативная проверка на Windows, кросс-сборка и гостевой запуск прошли.
На `main@d4cb10b` [CI 11/11](https://github.com/Nopass0/orbita/actions/runs/51666252501),
в подлинном [smoke-log](https://github.com/Nopass0/orbita/actions/runs/51666252501/artifacts/17802716503)
появились все три маркера `libraries:` и `autorun3 std-libraries exit=0 ring3`.
Охват не включает
Tokio net, Reqwest, системную базу часовых поясов и исполнение потоков
на разных ядрах гостя.
