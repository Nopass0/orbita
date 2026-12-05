# Портирование Rust-крейтов

Поддержка помечается **по профилю features и версии**, а не по названию
крейта. Различаем разрешение зависимостей, построенный ORBEXEC, запуск в
ring 3 и компиляцию на самой Orbita.

| Крейты | Профиль | Доказательство и ограничения |
|---|---|---|
| [Serde](https://serde.rs/no-std.html) + [Postcard](https://postcard.jamesmunns.com/) | Serde `alloc, derive`, Postcard `alloc`; у обоих выключены default features | `serde-smoke`: закодированные эталонные байты, владеющие String/Vec, UTF-8, числовые значения, обратная сериализация и отказ на обрезанном, не-UTF-8 или лишнем вводе. Кросс-сборка и проверка ring 3; не нативный Cargo. |
| [serde_json](https://github.com/serde-rs/json#no-std-support) 1.0.154 | Upstream `std`, `memchr` 2.8.3; отдельный Cargo-проект `std-demo` | В локальном QEMU проверены JSON с UTF-8, файловые байты и нормальный выход из ring 3 ([PR #114](https://github.com/Nopass0/orbita/pull/114)). Вариант `alloc` в `x86_64-unknown-none` не подтверждён; предупреждение memchr о SSE2 в прежней сборке не основание менять весь таргет. Отдельная CI-проверка [PR #101](https://github.com/Nopass0/orbita/pull/101) ещё не принята. |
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

У `x86_64-unknown-none` по-прежнему только `core` и `alloc`;
`orbita-std` служит внутренним фасадом, а не заменой `libstd`.
Отдельный [маршрут `pack-std`](rust-std.md) собирает настоящий
платформенный `std` на хосте. `std-demo` запускается в ring 3 и
проверяет файловую систему, ошибки и содержимое файла. Это не
подтверждает потоки, TLS, сеть, нативный Cargo или доступ к GPU.

Shell-скрипты по-прежнему исполняет shell; импорт `std` относится к
Rust-программам, а не к командам `sh`.
