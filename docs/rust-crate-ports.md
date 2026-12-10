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
| [Rayon](https://github.com/rayon-rs/rayon/blob/main/rayon-core/src/registry.rs) | Штатный пул Rayon, не последовательная заглушка | Не портирован. Нужны пользовательские потоки и проверенные park/unpark, join, TLS и синхронизация. Приёмочный тест: результат матрицы совпадает с последовательным, работа действительно распределена между идентифицируемыми потоками. |
| [wgpu](https://github.com/gfx-rs/wgpu/blob/trunk/wgpu/Cargo.toml) | Уровни по отдельности: типы → offscreen backend → оконная поверхность | Не портирован. Сам факт компиляции типов не означает поддержку GPU. Нужны backend и интерфейс окна/буферов. Приёмка: создать устройство, отрисовать вне окна и проверить пиксели readback, затем отдельно проверить present. |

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
Потоки/TLS/ожидание, сеть, нативная сборка rustc/Cargo в госте и
полный набор std API ещё не доказаны.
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
но не меняет знаменатель пяти приоритетных крейтов и не засчитывает Rayon/wgpu.

Для обеих зависимостей используем вариант MIT: [LICENSE-MIT](../tests/ports/rust-std/licenses/unicode-LICENSE-MIT)
и [COPYRIGHT](../tests/ports/rust-std/licenses/unicode-COPYRIGHT).

Для `smallvec` выбран вариант MIT: [текст лицензии](../tests/ports/rust-std/licenses/smallvec-LICENSE-MIT).
