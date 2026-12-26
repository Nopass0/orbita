# App Updater и Galleries на Orbita Phone

26 декабря 2026 года на телефоне 69l в QEMU x86-64 проверены
два оригинальных APK с официальных страниц релизов. Оба удалось
скачать в браузере Orbita. **Ни одно приложение не установлено
и не запущено.** После показа требований к DEX система оставила
в «Загрузках» исходный файл. Диалоги и разрешения этих приложений
не открывались.

| [App Updater](https://github.com/amirkhorasani08/app-updater/releases/tag/v1.8) | [Galleries](https://github.com/arjncx-lang/Galleries/releases/tag/v1.0.0) |
| --- | --- |
| [![Проверка App Updater](media/orbita-dec26-69-apk-updater-limit.webp)](media/orbita-dec26-69-apk-updater-limit.webp) | [![Проверка Galleries](media/orbita-dec26-69-apk-gallery-limit.webp)](media/orbita-dec26-69-apk-gallery-limit.webp) |
| `ir.morteza.apkup`, 74 718 байт | `com.simple.gallery`, 1 078 828 байт |
| DEX 037, 46 классов, 500 методов | DEX 039, 779 классов, 6 624 метода |

В релизе App Updater 1.8 для Android опубликован тот же пакет версии
1.6, что подтверждает манифест. Доступный на момент проверки профиль
DEX поддерживает до 32 классов и 512 методов. App Updater выходит за
лимит классов. Galleries также превышает лимиты строк, типов, сигнатур
и полей. Ограничения сохраняются при скачивании из браузера и открытии
из «Загрузок».

Даже загрузка всех 46 классов не обеспечит работу App Updater.
В его таблицах DEX есть вызовы `PackageManager.getInstalledPackages`,
`PackageInstaller.Session.openWrite`, `Handler.post`, `BroadcastReceiver`,
`AlertDialog` и собственный адаптер списка. Наличие ссылки само по себе
не указывает, на каком экране потребуется этот метод. Установка без
проверки подписи и выбора пользователя не разрешается.

## Что проверялось

У каждого файла сверены размер и опубликованная сумма SHA-256.
[Android ApkVerifier](../scripts/fixtures/VerifyStoreApk.java)
проверил подпись v2 и отпечаток сертификата каждого выпуска.
Внутри гостя Orbita независимо показала тот же отпечаток издателя.
Это проверка подписанных файлов. Она не подтверждает безопасность
всех действий их авторов.

Скрипт скачивает оригиналы по HTTPS только при `--download`.
В каждом телефоне браузер получает свою копию с сервера теста на
loopback. Передача от сервера в гостя проверяется побайтово.
Этот сценарий не проверяет доступ к GitHub из гостя. Данные телефона
находятся на временном диске. Пакеты не входят в репозиторий.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-stores.py --store media --download \
  --out target/apk-updater-gallery --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

Для проверки без сети замените `--download` путями `--updater FILE`,
`--gallery FILE` и `--apksig JAR` к тем же версиям. Флаг `--verify-only`
проверяет контрольные суммы и подписи вне виртуальной машины.

Получены `STORE_SIGNATURE_V2_PASS` и `STORE_DOWNLOADED_INSTALL_BLOCKED_PASS`
для каждого пакета. Сценарий нужно перевести на проверку реальных действий
после расширения исполняемого профиля.
