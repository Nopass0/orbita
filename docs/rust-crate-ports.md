# Портирование Rust-крейтов

Поддержка помечается **по профилю features и версии**, а не по названию
крейта. Различаем разрешение зависимостей, построенный ORBEXEC, запуск в
ring 3 и компиляцию на самой Orbita.

| Крейты | Профиль | Доказательство и ограничения |
|---|---|---|
| [Serde](https://serde.rs/no-std.html) + [Postcard](https://postcard.jamesmunns.com/) | Serde `alloc, derive`, Postcard `alloc`; у обоих выключены default features | `serde-smoke`: закодированные эталонные байты, владеющие String/Vec, UTF-8, числовые значения, обратная сериализация и отказ на обрезанном, не-UTF-8 или лишнем вводе. Кросс-сборка и проверка ring 3; не нативный Cargo. |
| [Serde](https://serde.rs/) 1.0.229, [Postcard](https://postcard.jamesmunns.com/) 1.2.0 | Upstream Rust `std`, Serde `std, derive` и Postcard `alloc` | `std-demo`: принадлежащие приложению строки и векторы внутри `HashMap`, точный 20-байтовый эталон с кириллицей и отказ на усечённых данных. Явно заданный хешер не требует энтропии ОС. |
| [serde_json](https://github.com/serde-rs/json) 1.0.154, memchr 2.8.3 | Проверен на цели `x86_64-unknown-orbita` с upstream `std` | `std-demo` записывает JSON с UTF-8 в VFS, читает поток, проверяет перемещение и декодирует ответ. Отдельный JSON-профиль `no_std` на `x86_64-unknown-none` по-прежнему не подтверждён. |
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
