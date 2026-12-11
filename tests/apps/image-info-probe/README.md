# Проверка чтения PNG в Orbita (#221)

Консольная фикстура с обычным Rust `fn main` и `std::fs`, не программа в
графическом меню и не полноценный просмотрщик. Сначала читает 33 байта
[IHDR PNG](https://www.w3.org/TR/png-3/#11IHDR), сверяет CRC, допустимые поля
и лимит площади. Затем декодирует тестовый статический PNG RGB8 без
чересстрочной развёртки и сверяет все 18 байт RGB. Во втором тесте проверяются 16 байт RGBA, включая полностью прозрачный цвет без умножения каналов на альфу. Запускать только
в одноразовом госте: фикстура создаёт `/home/orbita-media-info-fixture.png`.

Хост: `cargo test --locked --manifest-path tests/apps/image-info-probe/Cargo.toml`.
Для нативного пакета: `cargo run --release --locked -p orbita-build -- pack-std tests/apps/image-info-probe image-info-probe`.
JPEG/WebP, видео и оконный SDK здесь не реализованы.

Предыдущая проверка только метаданных на базе `58334aab`: три хостовых теста, затем два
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

Лимиты пилота: 1 МиБ входных данных (плюс один байт, чтобы заметить
превышение), до 1 048 576 пикселей, 4 МиБ как ориентир для внутренних
буферов декодера. В гостевой проверке разрешено шесть пикселей RGB и четыре RGBA.
Это не измерение общего расхода памяти процесса. Цветовые профили и
текстовые поля не применяются. Пилот не рисует изображение на экране.


`src/preview.rs` is a separate, window-free presentation model. It fits
decoded pixels in an explicit box (at most 256×256, no upscaling), samples
at pixel centers, and blends straight alpha over an opaque background.
The guest verifies a 1×1 preview with exact RGB bytes. The model is
nearest-neighbor in encoded byte space, not color-managed rendering.
This does not draw a window or replace the decoder.


`src/jpeg.rs` adapts the pinned [zune-jpeg 0.5.15](https://docs.rs/zune-jpeg/0.5.15/zune_jpeg/)
decoder (MIT / Apache-2.0 / Zlib) with architecture acceleration disabled.
The adapter accepts baseline grayscale, RGB and YCbCr within a 1 MiB input
cap, 2048-pixel edge cap and 1,048,576-pixel area cap. Only the included
8×8 neutral grayscale-to-RGB fixture is verified here, against 192 exact
bytes. The original fixture is programmatically generated and contains
no image from a user or external source. No EXIF orientation, ICC color
management, progressive JPEG, WebP, video or window claim.

The color regression uses synthetic 32×32 RGB quadrants encoded twice:
baseline and progressive, both with 4:2:0 chroma subsampling. Encode with
Pillow RGB JPEG, quality 95, subsampling 2 and no optimization. The
baseline must preserve all three channels at four interior samples
(within 3 of the source); the progressive file must fail at the encoding
gate. This tests only a codec adapter, not an image viewer window.

A shared dispatcher checks the PNG/JPEG signature in already bounded
bytes. It does not use file extensions. The guest's neutral JPEG is
saved as a temporary `.bin` fixture and decoded through the same entry
point as PNG. Unsupported signatures and recognized incomplete input
fail without trying another decoder. This is not a window or file
association.
