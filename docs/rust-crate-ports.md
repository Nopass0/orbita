# Порты Rust-крейтов в Orbita

## Serde и serde_json

`ports/examples/serde-config` использует опубликованные Serde и serde_json.
Serde собран с `alloc` и `derive`, serde_json с `alloc`. Derive-макросы
выполняются на машине сборки. Десериализация, сериализация и работа
с выделенной памятью выполняются в нативном приложении Orbita.

```bash
cargo test --locked --manifest-path ports/examples/serde-config/Cargo.toml --lib
cargo check --locked --manifest-path ports/examples/serde-config/Cargo.toml --target x86_64-unknown-none
cargo run --release --locked -p orbita-build -- \
  pack ports/examples/serde-config --image target/serde-config.img
```

`pack --image` создаёт FAT-образ с одним пакетом. Чтобы проверить пример
в QEMU, подключите `target/serde-config.img` как диск доставки на AHCI 1
вместо `target/orbita-pkg.img`. Обычный `pack-all` по-прежнему упаковывает
каталог `apps/`.

В оболочке гостя выполните:

```sh
pkg install serde-config
run serde-config
```

Программа берёт встроенный профиль, если файла
`/home/user/serde-config.json` ещё нет. Для своего профиля задайте поля
`name` (строка), `enabled` (логическое значение), `refresh_ms` (число
`u32`) и `labels` (массив строк). Приложение кодирует профиль в
`/run/serde-config-roundtrip.json`, читает этот файл обратно через SDK
и сравнивает поля. Исходник импортирует `std` из Orbita SDK и
использует привычный путь `std::fs` для файловых операций. Нужна
текущая сборка ядра с ABI чтения, различающим длину файла и код ошибки.
При успехе программа выводит `serde-config: roundtrip ok`.
Некорректный профиль возвращает код 1.

Профиль bare-metal позволяет использовать Serde и serde_json через
`core`, `alloc` и SDK. Режим serde_json `std` и адаптеры
`std::io::Read` и `std::io::Write` требуют стандартной библиотеки
для таргета Orbita. Транзитивная зависимость `memchr` выдаёт
предупреждение нового nightly для SSE в `x86_64-unknown-none`.
[Обсуждение предупреждения](https://github.com/rust-lang/rust/issues/117938)
