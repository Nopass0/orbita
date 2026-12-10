# Проверка чтения метаданных PNG в Orbita (#221)

Консольная фикстура с обычным Rust `fn main` и `std::fs`, не программа в
графическом меню и не полноценный просмотрщик. Проверяет только [IHDR PNG](https://www.w3.org/TR/png-3/#11IHDR):
33 байта, CRC, допустимые поля и лимит площади перед выделением памяти для
картинки. Следующие чанки не читаются, пиксели не декодируются. Запускать
только в одноразовом госте: фикстура создаёт `/home/orbita-media-info-fixture.png`.

Хост: `cargo test --locked --manifest-path tests/apps/image-info-probe/Cargo.toml`.
Для нативного пакета: `cargo run --release --locked -p orbita-build -- pack-std tests/apps/image-info-probe image-info-probe`.
JPEG/WebP, видео и оконный SDK здесь не реализованы.

Локальная проверка на базе `58334aab`: три хостовых теста, затем два
встроенных условия размера и точные байты файла в QEMU q35/TCG.
`image-info-probe` завершился в ring 3 с кодом 0, исходные EFI/OVMF и
образ пакетов не изменились. Это отдельный тестовый образ, штатную
автозагрузку пакет не меняет.


### Отдельная проверка в госте

```sh
cargo run --release --locked -p orbita-build -- pack-all --image-info-smoke
ORBITA_STD_SMOKE_CASE=image-info bash scripts/qemu-upstream-std-smoke.sh \
  target/x86_64-orbita-uefi/release/orbita-kernel.efi \
  target/orbita-image-info-smoke-pkg.img OVMF_CODE OVMF_VARS NEW_OUTPUT
```

В отдельном FAT-образе один тестовый пакет. Обычный `pack-all` его не
добавляет. Сценарий принимает ровно один отчёт после старта ring 3,
выход 0, затем программный кадр и проверяет SHA-256 входных файлов.
