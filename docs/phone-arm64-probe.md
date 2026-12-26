# Сведения о плате OnePlus 6 в Orbita Phone USB

`inspect-dtb` читает локальный Device Tree Blob версии 17. Отдельный
тест запускает тот же Rust-код на эмулируемом процессоре AArch64.
Тест проверяет передачу указателя на дерево через регистр x0,
идентификаторы продукта, список областей памяти и адреса кадрового
буфера. Подключённый смартфон не требуется.

**Не загружайте тестовую программу на телефон.** Программа использует
фиксированную карту памяти теста. Она не содержит ОС, не управляет
контроллерами питания, USB, накопителем, дисплеем или тачскрином и
не создаёт подписанный профиль для команды `boot`. Для OnePlus 6 пока
доступен разбор сведений о плате. Физическое устройство не испытывалось.
Обычный профиль Orbita Phone для QEMU `virt` остался отдельным.

## Источник данных

В тесте 26 декабря 2026 г. использованы файлы из Debian 13 для ARM64.
Индекс пакетов сверялся с подписанным `InRelease`. Проверялись
контрольная сумма пакета и данные двух DTB. Установка Linux не нужна.
Имя пакета содержит `unsigned`, проверка происхождения выполнена
по подписи каталога Debian и SHA-256. Исходные описания платы и SoC
доступны в [Linux 6.12](https://github.com/torvalds/linux/tree/v6.12/arch/arm64/boot/dts/qcom).
Файлы DTB в Orbita не включены.

| Файл | SHA-256 |
| --- | --- |
| `linux-image-6.12.117+deb13-arm64-unsigned_6.12.117-1_arm64.deb` | `cc5be026b4113d670d4355f719b7a0103297a36e59717e45a89d0fbd985af041` |
| `sdm845-oneplus-enchilada.dtb` | `6314c79fb8418d7fadcab153a597f391c0e6a4d10604da58f39bac843e21861e` |
| `sdm845-oneplus-fajita.dtb` | `f9a1e6d873b6d487c75754017e2e1c1ac0cb8d34d6cca401f981580f2ec09877` |

В примере `QCOM_DTB` указывает на каталог
`usr/lib/linux-image-6.12.117+deb13-arm64/qcom` из упомянутого пакета.

```sh
cargo run --locked -p orbita-phone-usb -- inspect-dtb \
  --dtb "$QCOM_DTB/sdm845-oneplus-enchilada.dtb" --json board.json
```

В исходном дереве для `oneplus,enchilada` есть 24 фиксированных
резерва на 310 743 040 байт и две заявки на 16 793 600 байт до выравнивания.
Нулевой шаблон `memory@80000000` не подтверждает ни объём, ни доступность
оперативной памяти. Отсутствует описание `simple-framebuffer`.
У модели 6T другой идентификатор продукта. Совпадения одного SoC недостаточно.

## Повторить на AArch64

Потребуются QEMU system AArch64, Python 3, `fdtput` из пакета
`device-tree-compiler` и Rust nightly с компонентом `rust-src`.
Команды выполняются из корня репозитория. Используйте только собранный
здесь проверочный файл и доверенные локальные DTB.

```sh
cargo test --locked -p orbita-handset -p orbita-phone-usb
export CARGO_TARGET_DIR="$PWD/target/board-probe"
cargo build --release --locked --manifest-path tools/orbita-phone-usb/probe/Cargo.toml \
  --target aarch64-unknown-none-softfloat -Z build-std=core,compiler_builtins \
  -Z build-std-features=compiler-builtins-mem
python3 scripts/qemu-phone-board.py \
  --probe "$CARGO_TARGET_DIR/aarch64-unknown-none-softfloat/release/orbita-board-probe" \
  --dtb "$QCOM_DTB/sdm845-oneplus-enchilada.dtb" \
  --other "$QCOM_DTB/sdm845-oneplus-fajita.dtb" --fdtput fdtput
```

Испытание выполняется на одном виртуальном CPU без диска и сети.
Сценарий записывает в память виртуальной машины копию файла и получает
96 байт результата через QMP. Для теста с имитацией загрузчика `fdtput`
меняет только временную копию дерева. Адреса дисплея и устройств из DTB
используются только как числа для проверки интервалов.

| Сценарий | Ожидаемый статус |
| --- | --- |
| Эталонное дерево OnePlus 6 | 0, нет данных об ОЗУ и дисплее |
| Эталонное дерево OnePlus 6T | 2, другая плата |
| Временная копия с данными загрузчика | 0, один банк на 2 ГиБ, 1080 × 2280, 4320 байт на строку |
| Конфликт кадрового буфера с SMEM | 5, диапазон отклонён |
| Конфликт кадрового буфера с памятью модема | 5, диапазон отклонён |

При совпадении результатов выводится `ARM64_BOARD_READER_PASS`.
Объём ОЗУ и экран в третьем сценарии заданы искусственно.
