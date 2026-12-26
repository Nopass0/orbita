# Камера из Android-приложения

[Открытка](../crates/orbita-apk/tests/camera/Camera.apk) — небольшой APK с
[открытым исходным кодом](../crates/orbita-apk/tests/camera/CameraActivity.java).
Для проверки нужен телефон в виртуальной машине с подключённым портом
виртуальной камеры. Поддержка физического сенсора от конкретной модели
телефона этим сценарием не подтверждается.

1. Установите APK и откройте его.
2. Нажмите **Открыть камеру**. Убедитесь, что в системном окне указан
   пакет `dev.orbita.camera`. Отказ меняет текст в самой Activity, без
   запуска камеры.
3. Выберите **Разрешить**. Появится видоискатель Orbita. Кнопка
   **Снять** останавливает передачу новых кадров.
4. Проверьте снимок и нажмите **Передать** или **Отмена**. В первом
   случае Activity покажет ту же миниатюру и её размеры. Если закрыть
   или свернуть окно, снимок перестанет отображаться.

## Данные и разрешения

Установка не выдаёт доступ к устройству. `checkSelfPermission` и
`requestPermissions` обслуживают одно объявленное в манифесте
разрешение `android.permission.CAMERA`. Поддержан запрос по нажатию
в приложении. `onRequestPermissionsResult` получает код исходного запроса,
одно имя и массив из одного значения `PERMISSION_GRANTED` или
`PERMISSION_DENIED`. Только Orbita может отправить такой ответ.

`startActivityForResult` с `android.media.action.IMAGE_CAPTURE` вызывает
системный видоискатель. При отсутствии разрешения в манифесте используется
отдельное подтверждение запуска системной камеры. Разрешение CAMERA при
этом не выдаётся. В обоих случаях передача фото требует ещё одного нажатия.
Во время съёмки доступ зависит от глобальной политики, активного окна,
идентификатора, подписи и снимка файла установленного приложения.

Декодирование JPEG вынесено в очередь фотографий. Для каждого запроса
предусмотрен новый идентификатор источника. Запоздалый ответ отменённому
запросу не переходит следующей Activity. После завершения съёмки
`onActivityResult` получает `RESULT_CANCELED` с пустыми данными либо
`RESULT_OK` с одним `Bitmap` в `extras["data"]`. Длинная сторона ограничена
256 пикселями. Разрешены `Bitmap.getWidth`, `getHeight`, `getPixel` и
`ImageView.setImageBitmap`. Приложение не получает исходный JPEG, EXIF,
файловые пути, ссылку на системный буфер или поток с сенсора.

Отзыв права очищает предоставленный объект и видоискатель. Как и с любой
уже переданной информацией, отзыв не отменяет вычисления, которые
приложение успело выполнить с пикселями. Доступ к Camera2, CameraX,
записи видео и передача полного файла через `EXTRA_OUTPUT` пока отсутствуют.

## Сборка и тесты

Для исходного APK применялись [инструменты сборки](apk.md) и
[Android SDK Platform 23](https://dl.google.com/android/repository/platform-23_r03.zip)
Google. Для `requestPermissions` нужен `android.jar` API 23 или новее.
SHA-256 использованного `android.jar` равен
`9a05177e0de0ce13d6cbdb0d32225a5a9fd575aa21651e885f7d2fa9c39f6cc4`.
Скрипт сборки создаёт новый временный тестовый сертификат.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --camera --out target/Postcard.apk
cargo test --locked -p orbita-apk --features storage camera
cargo test --locked -p orbita-ui --lib apps::packages::android::camera
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-camera.py --out target/apk-camera \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

[Гостевой сценарий](../scripts/qemu-apk-camera.py) использует локальный
HTTP-сервер, временный том и виртуальный датчик с кадрами из
[Spiral](../crates/orbita-ui/src/apps/video/spiral.avi). Для сравнения
изображения в видоискателе и в приложении нужен пакет Pillow. Доступ
к физической камере хоста отсутствует.

### Из видоискателя в Android Activity

| Запрос доступа | Проверка кадра | ImageView в APK |
| --- | --- | --- |
| [![Доступ к камере](media/orbita-dec26-69-apk-camera-permission.webp)](media/orbita-dec26-69-apk-camera-permission.webp) | [![Подтверждение одной миниатюры](media/orbita-dec26-69-apk-camera-confirm.webp)](media/orbita-dec26-69-apk-camera-confirm.webp) | [![Снимок в приложении](media/orbita-dec26-69-apk-camera-result.webp)](media/orbita-dec26-69-apk-camera-result.webp) |

26 декабря 2026 года, сборка 69j, QEMU x86-64, два vCPU, 480×1040.
В браузере гостя скачан и установлен тестовый APK размером 12 557 байт.
До выдачи согласия, в том числе [после отказа](media/orbita-dec26-69-apk-camera-denied.webp),
VirtIO-датчик не получил ни одного запроса. После разрешения и до
остановки видоискателя поступило 275 запросов. После нажатия «Снять»
новых запросов не было. Число запросов зависит от длительности просмотра.

Сценарий сравнил область фото с известным JPEG из Spiral. По каждому
цветовому каналу вычислена средняя абсолютная разница. Максимум из
трёх значений равен 0,40 при подтверждении и 0,65 в Activity по
шкале от 0 до 255. В журнале получен `X86_64_APK_CAMERA_PASS`.
