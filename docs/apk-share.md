# Отправка текста в Android-приложение

В сборке 69f Orbita Phone проверено подлинное приложение
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Оно не объявляет экран для запуска из меню. После установки в карточке
доступна кнопка **Поделиться…**. Введите строку, нажмите **Отправить**.
Только тогда срабатывает Android `ACTION_SEND`. Результат можно отклонить
или перенести в системный буфер отдельной кнопкой **Скопировать**.

| Подпись и фильтр | Результат DEX | Проверка вставки |
| --- | --- | --- |
| [![CopyText в установщике](media/orbita-dec26-69-apk-copy-review.webp)](media/orbita-dec26-69-apk-copy-review.webp) | [![Ответ CopyText](media/orbita-dec26-69-apk-copy-reply.webp)](media/orbita-dec26-69-apk-copy-reply.webp) | [![Проверка через Ctrl+V](media/orbita-dec26-69-apk-copy-paste.webp)](media/orbita-dec26-69-apk-copy-paste.webp) |

## Из редактора

1. Установите CopyText или [Echo](../crates/orbita-apk/tests/echo/).
2. Выделите слово или фрагмент одной строки. В меню правки нажмите
   **Поделиться текстом…** или используйте **Ctrl+E**.
3. Выберите получателя. Проверьте строку в открывшемся окне. Можно
   изменить её или нажать «Закрыть», чтобы отменить отправку.
4. Нажмите **Отправить**. Если приложение вернуло текст, сначала
   проверьте его и затем нажмите **Скопировать** по желанию.

Допустима одна непустая строка до 256 единиц UTF-16 и 512 байт UTF-8.
Выбирается только выделенный фрагмент. Исходный файл, путь, остальные
вкладки и буфер обмена получателю недоступны. Список строится по
манифестам установленных пакетов без запуска кода. Система проверяет
снимок пакета при выборе, в фоновом задании и перед выдачей строки.
Замена получателя требует повторного выбора. Блокировка сбрасывает
диалог с переданным фрагментом.

## Как работает мост

Приёмник обязан быть включён, явно экспортирован, не требовать разрешений
и объявлять SEND, DEFAULT и `text/plain` либо `text/*` в одном фильтре.
Сейчас поддержан одиночный приёмник без отдельной стартовой Activity.
Он получает одну строку длиной до 256 единиц UTF-16. Проверяются символы
управления, подмена пакета и бюджет интерпретатора.

`Intent.getAction`, `getType`, `getStringExtra` и `getData` возвращают данные
текущей отправки. Поддерживаются `ClipData.newPlainText`, `setPrimaryClip`,
`android.text.ClipboardManager.setText` и `Toast.makeText`. Сообщение
«Copied to clipboard» относится к частному буферу Activity. Чтения
системного буфера из DEX нет. Произвольные MIME-типы, вложения и фоновые
службы в этот сценарий не входят.

## Повторная проверка

В репозитории есть [Echo](../crates/orbita-apk/tests/echo/EchoActivity.java)
и [его пакет](../crates/orbita-apk/tests/echo/Echo.apk), собранный D8.
Сторонний APK в репозиторий не включён. Тест умеет скачивать известную
версию с проверкой SHA-256. Для работы без внешней сети замените
`--download` параметрами `--apk /путь/CopyText.v1.0.apk` и
`--apksig /путь/apksig-8.8.2.jar`.

```sh
cargo test --locked -p orbita-apk --features storage text_share
cargo test --locked -p orbita-ui android_text_share
cargo test --locked -p orbita-ui share_text
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-share.py --download --out target/proof-copytext \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
python3 -B scripts/qemu-apk-share.py --download --editor --out target/proof-editor \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

В прогоне 26 декабря 2026 года независимый Android ApkVerifier сверил
сертификат X.509 v1 и подпись APK v2. Браузер в QEMU загрузил все 10 128
байт с временного HTTP-сервера на хосте. Содержимое загрузки и установленной
копии совпало с оригиналом побайтно. После отправки «orbita 69» и отдельного
копирования тест снова открыл редактор, вставил текст через Ctrl+V и
сопоставил изображение поля с исходным вводом. Получены
`COPYTEXT_V2_X509_V1_PASS` и `X86_64_APK_COPYTEXT_SEND_PASS`.

### Из редактора Orbita в CopyText

| Выбор в редакторе | Ответ приложения | Проверка вставки |
| --- | --- | --- |
| [![Выделенная строка и получатель](media/orbita-dec26-69-apk-editor-picker.webp)](media/orbita-dec26-69-apk-editor-picker.webp) | [![Приватный ответ CopyText](media/orbita-dec26-69-apk-editor-reply.webp)](media/orbita-dec26-69-apk-editor-reply.webp) | [![Вставка в пустое поле](media/orbita-dec26-69-apk-editor-paste.webp)](media/orbita-dec26-69-apk-editor-paste.webp) |

Сборка 69i, QEMU x86-64, 2 vCPU, 480×1040. Браузер скачал CopyText
с локального сервера. Сценарий `qemu-apk-share.py --editor` установил
исходный APK размером 10 128 байт, вернулся на домашний экран и открыл
редактор. После Ctrl+A и Ctrl+E, выбора приложения и подтверждения
DEX получил строку `orbita 69`. После отдельной команды копирования
Ctrl+V вернул ту же строку. В журнале отмечены `X86_64_APK_EDITOR_SEND_PASS`
и `X86_64_APK_COPYTEXT_SEND_PASS`.
