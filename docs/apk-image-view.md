# Изображение внутри Android Activity

Пример [«Просмотр»](../crates/orbita-apk/tests/preview/Preview.apk)
показывает две возможности одного и того же системного выбора фото.
[Исходный код Activity](../crates/orbita-apk/tests/preview/PreviewActivity.java)
использует обычные функции Android.

1. Нажмите «Открыть фото», выберите картинку и подтвердите получателя.
   `ImageView.setImageURI` разместит её в виджете с сохранением пропорций.
2. Нажмите «Проверить пиксели» и выберите тот же файл.
   `BitmapFactory.decodeStream` откроет поток `ContentResolver`.
   Приложение прочитает `getWidth`, `getHeight` и `getPixel(0, 0)`,
   затем покажет картинку через `setImageBitmap`.
3. Для [Glacier](../assets/wallpapers/glacier-arc.png) ожидается
   строка **960 × 540 · R 4**. Число справа — красный канал
   верхнего левого пикселя, который читает DEX. При потере фокуса
   или блокировке система убирает изображение с экрана.

## Память и доступ

Сначала пользователь [выбирает и подтверждает](apk-content.md) файл.
Служба фото обрабатывает ту же неизменяемую копию, которая доступна
через URI. Для обработки не требуется повторно открывать файл.
На многоядерной машине работа уходит на свободное ядро. Один буфер
ARGB используется и для чтения цвета, и для вывода в окне. Во время
`getPixel` цвет переводится из формата с предумноженным альфа-каналом
в обычный ARGB. После возврата из `onActivityResult` у DEX нет доступа
к исходному потоку или пикселям. Виджет может показывать одну уже
переданную фотографию до следующего выбора или потери фокуса.

Поддерживаются PNG, JPEG и первый кадр WebP размером до 4 МиБ
и до 4 194 304 пикселей. Разрешение соответствует растру файла.
Для повреждённого, слишком большого или уже частично прочитанного
потока `decodeStream` возвращает `null`. Произвольные файловые URI,
массивы байтов, варианты с `Options`, повторное открытие URI после
доставки и редактирование растров этим профилем не поддерживаются.

## Повторить проверку

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --preview --out target/Preview.apk
cargo test --locked -p orbita-apk --features storage picker_bitmap
cargo test --locked -p orbita-ui --lib image_view
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-content.py --preview --out target/apk-image-view \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

### Изображение в гостевой системе

| `ImageView.setImageURI` | `BitmapFactory.decodeStream` и `Bitmap.getPixel` |
| --- | --- |
| [![Фото из URI](media/orbita-dec26-69-apk-preview-uri.webp)](media/orbita-dec26-69-apk-preview-uri.webp) | [![Размер и канал R](media/orbita-dec26-69-apk-preview-bitmap.webp)](media/orbita-dec26-69-apk-preview-bitmap.webp) |

26 декабря 2026 года на телефоне 69m в QEMU x86-64 через браузер
установлен `Preview.apk`. Оба пути показали `Glacier.png` на экране
480 × 1040. Для каждого кадра сценарий сравнил с оригиналом
область фото 341 × 192 пикселя. Наибольшая из средних абсолютных
ошибок трёх цветовых каналов составила 0,35 по шкале 0–255.
Второй путь вывел в Activity исходное разрешение **960 × 540**
и красный канал **R 4**. Получены `X86_64_APK_BITMAP_FACTORY_PASS`
и `X86_64_APK_GET_CONTENT_PASS`.
