# Подпись APK и обновления

Перед установкой на ПК или телефоне Orbita проверяет подпись
[APK Signature Scheme v2](https://source.android.com/docs/security/features/apksigning/v2).
Откройте карточку пакета и сверьте отпечаток **SHA-256 сертификата**
с опубликованным издателем. Первый запуск требует отдельного нажатия.
Для обновления понадобится APK того же приложения с тем же сертификатом
и большим числовым кодом версии. Кнопка **Обновить** появляется только
после проверки обоих файлов.

**Подпись не устанавливает личность автора.** Самоподписанный сертификат
может создать любой. Клиенту с корректной подписью по-прежнему доступны
только [поддерживаемые API](apk.md). Для JNI, произвольного Android SDK
и фоновой установки пакетов среды выполнения пока нет.

## Что именно проверяется

```mermaid
flowchart TD
    A[Сохранённый файл] --> B[Неизменяемый снимок из OrbitaFS]
    B --> C[Границы ZIP и блока APK]
    C --> D[Подпись, сертификат и содержимое]
    D --> E{Совместимый DEX и верная подпись v2?}
    E -->|Нет| F[Просмотр без установки и запуска]
    E -->|Да| G{Пакет уже есть в этом профиле?}
    G -->|Нет| H[Установить по запросу]
    G -->|Да| I[Проверить старый снимок и оба сертификата]
    I --> J{Тот же ID и сертификат, больше код версии?}
    J -->|Нет| F
    J -->|Да| K[Показать смену версий и запросить подтверждение]
    K -->|Назад| L[Оставить прежнюю версию]
    K -->|Обновить| M{Старый снимок и данные совпали?}
    M -->|Нет| L
    M -->|Да| N[Заменить пакет и перенести настройки]
    H --> O[Открыть по отдельному запросу]
    N --> O
```

1. [Чтение ZIP](../crates/orbita-zip/src/lib.rs) возвращает границы
   локальных записей, центрального каталога и записи EOCD. Ни один
   распаковываемый элемент не может заходить в блок подписи.
2. [Установщик](../crates/orbita-apk/src/signature.rs) принимает один
   блок v2 и одного подписанта с одним сертификатом и одной парой
   «подпись — хеш». В сборке 69e профиль включает сертификаты X.509 v3
   с ключами RSA 2048–4096 бит и SHA-256 для PKCS#1 v1.5 и PSS.
   С версии 69f поддержаны X.509 v1 и SHA-512. Для ECDSA с P-256
   и SHA-256 (`0x0201`) используется RustCrypto `p256`. Это по-прежнему
   схема **APK v2**, независимо от версии сертификата.
   WebPKI читает сертификат. Его открытый ключ должен в точности
   совпасть с объявленным в блоке. RustCrypto проверяет подпись
   и вычисляет хеши SHA-2.
3. Установщик сверяет хеши Android v2 для трёх участков APK.
   Каждый участок делится на части до 1 МиБ. В копии EOCD смещение
   центрального каталога заменяется смещением начала блока подписи.
   В самом файле не меняется ни байта.
4. Для обновления оба файла проходят проверку по отдельности.
   Сравниваются идентификатор приложения, SHA-256 сертификата в DER
   и числовой код `versionCodeMajor << 32 | versionCode`. Отображаемое
   название версии не определяет порядок. Файл с тем же или меньшим
   кодом, другим сертификатом или повреждениями не заменит установленный.
5. Перед записью [хранилище](../crates/orbita-apk/src/storage.rs)
   сверяет конкретную неизменяемую версию старого файла, единственность
   ссылки, размер каталога и привязку [настроек](apk-state.md).
   При успешной замене сохранённые значения привязываются к SHA-256
   нового APK. Старое окно не может перезаписать их. При ошибке записи
   настроек хранилище восстанавливает старый APK в памяти. Синхронизация
   с физическим томом отдельная, гарантий против отключения питания
   посреди записи эта операция не добавляет.

Проверка ограничена v2. Наличие блока v3 при подписанном заявлении
о v3 требуется, криптографической проверки v3 и истории смены ключей
пока нет. Файл только с JAR/v1, только с v3, несколькими подписантами
или неподдерживаемым алгоритмом установить нельзя. Для
[слишком больших файлов](apk-execution.md) возможен только просмотр
метаданных без проверки подписи. В браузере перед сохранением ещё
нет результата проверки установщика.

## Оформление карточки

[В шаблоне](../assets/apps/packages/v1/layout.html) `android-origin`
управляет порядком файла, смены версии и сертификата. Если этого
раздела в старой теме нет, используется стандартный порядок.
Убрать один из трёх элементов нельзя. [В стилях](../assets/apps/packages/v1/style.css)
`--android-certificate-columns` задаёт от 8 до 64 знаков отпечатка
в строке. При узком окне строка переносится чаще, весь отпечаток
остаётся доступен при прокрутке.

## Проверка на хосте

```sh
cargo test --locked -p orbita-zip --lib
cargo test --locked -p orbita-apk --features storage
cargo test --locked -p orbita-ui --lib -- apps::packages::android::
cargo run --locked -p orbita-apk --example inspect-apk -- \
  --review crates/orbita-apk/tests/jot/Jot-v2.apk
```

`inspect-apk --review` выводит результат сверки и совместимость DEX
без выполнения приложения. Для обоих подписанных образцов
[Jot v1](../crates/orbita-apk/tests/jot/Jot-v1.apk) и
[Jot v2](../crates/orbita-apk/tests/jot/Jot-v2.apk) отпечаток сертификата
совпал с результатом Android ApkVerifier.

`9172d407ec6f6b5c5f28821efce990f36ea713c1aa25217c97cbd586bbbba905`

Воспроизвести пару можно с помощью [SDK](apk.md) и одноразового ключа.
При новой сборке сертификат будет другим. Тестовые закрытые ключи
не сохраняются в репозитории.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/android-tools \
  --jot --out target/Jot-v1.apk --update target/Jot-v2.apk
```

Для проверки X.509 v1 и RSA-4096 используется
[вариант Links](../crates/orbita-apk/tests/links/Links-x509-v1.apk).
Опция `--legacy-cert` требует OpenSSL с поддержкой `req -x509v1`.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/android-tools \
  --links --legacy-cert --out target/Links-x509-v1.apk
```

[Подписанный вариант Transit](../crates/orbita-apk/tests/transit/Transit-EC.apk)
собран с одноразовым ключом P-256. Тест сверяет отпечаток сертификата
с Android ApkVerifier и отклоняет изменённый DER, другой открытый ключ
и повреждения трёх подписанных участков. После пересборки отпечаток
будет другим.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/android-tools \
  --transit --ecdsa --out target/Transit-EC.apk
python3 -B scripts/qemu-apk-web.py --ecdsa --out target/proof-ecdsa \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

Для следующих оригинальных APK статический проверяющий модуль Orbita
на хосте получил те же SHA-256 сертификатов, что Android ApkVerifier.
Это проверка подписи. Код перечисленных приложений на хосте не запускался.

| Выпуск | SHA-256 сертификата в DER |
| --- | --- |
| [Color Time Pass 1.1.0](https://github.com/Appliberated/ColorTimePass-Android/releases/tag/v1.1.0) | `32b64a530330b3e3677401e84c83c65ac03ef1f1d30e66d7cb7025ffa82bf9a0` |
| [HTML Open 1.0.0](https://github.com/Gilzone/html-open/releases/tag/v1.0.0) | `3e35d75fec880880a71eab4dcfc012b328b9d961526b1405a05f3374865bee62` |
| [App Updater 1.8](https://github.com/amirkhorasani08/app-updater/releases/tag/v1.8) | `908b37882581e821f01ae344f92847b122e12b4d17eef967cbd8e2ab18cbd75a` |
| [Tiny Music Player 1.3](https://github.com/martinmimigames/tiny-music-player/releases/tag/v1.3) | `e7de6a6e56d431b54d6e7452a3c9b69f4f0d89115685b1e46c73dfb251c38806` |
| [Little File Explorer 4.18](https://github.com/martinmimigames/little-file-explorer/releases/tag/v4.18) | `e7de6a6e56d431b54d6e7452a3c9b69f4f0d89115685b1e46c73dfb251c38806` |
| [Tiny Calc 1.1](https://github.com/chik175/tiny-calc/releases/tag/v1.1) · ECDSA P-256 | `1086a2ac3966736d02e60ec78b1f271e796cd4ffa3dbafcebe4731f743ee3408` |

## Проверка в виртуальном телефоне

[Сценарий](../scripts/qemu-apk-update.py) использует временный том
и сервер на `127.0.0.1`. Первая загрузка устанавливает Jot v1 через
браузер, набирает заметку и сохраняет её в Activity. После холодного
старта браузер получает второй APK. При успешном обновлении сравниваются
обе загрузки, установленная копия, запись настроек и текст после запуска.
Два отдельных отрицательных сценария проверяют отказ при смене сертификата
и изменении байта заголовка ZIP после подписи.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-update.py --out target/proof-upgrade \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
python3 -B scripts/qemu-apk-update.py --out target/proof-other-signer \
  --reject certificate --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
python3 -B scripts/qemu-apk-update.py --out target/proof-altered \
  --reject content --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

## Результат в Orbita Phone

26 декабря 2026 года сценарий с обновлением прошёл в сборке 69e на
QEMU x86-64 с двумя vCPU и временным томом OrbitaFS.
Оба пакета размером по 12 625 байт совпали с оригиналами побайтно.
После холодной загрузки запись настроек длиной 77 байт получила
отпечаток нового APK, а новая Activity показала «12 345».
В журнале получен `X86_64_APK_SIGNED_UPDATE_PASS`. Сетевой источник
в этом сценарии — отдельный тестовый HTTP-сервер на хосте.

| Проверка v2 | Обновление | Восстановленная заметка |
| --- | --- | --- |
| [![Установить Jot](media/orbita-dec26-69-apk-verified.webp)](media/orbita-dec26-69-apk-verified.webp) | [![Сертификат совпадает](media/orbita-dec26-69-apk-upgrade.webp)](media/orbita-dec26-69-apk-upgrade.webp) | [![Заметка 12 345](media/orbita-dec26-69-apk-restored.webp)](media/orbita-dec26-69-apk-restored.webp) |


На той же сборке прошли отдельные проверки отказа
`X86_64_APK_REJECT_CERTIFICATE_PASS` и `X86_64_APK_REJECT_CONTENT_PASS`.
В первом случае новый APK был подписан другим сертификатом, во втором
один байт изменился после подписи. Установленная версия и её сохранённые
настройки в обоих случаях остались неизменны.

### Проверка ECDSA на телефоне

| Сертификат P-256 | Выбор остановки |
| --- | --- |
| [![Проверка сертификата](media/orbita-dec26-69-apk-ec-review.webp)](media/orbita-dec26-69-apk-ec-review.webp) | [![Сохранённая остановка](media/orbita-dec26-69-apk-ec-choice.webp)](media/orbita-dec26-69-apk-ec-choice.webp) |

Сборка 69h от 26 декабря 2026 года, QEMU x86-64, 2 vCPU, 480×1040.
В прогоне `python3 scripts/qemu-apk-web.py --ecdsa` гостевой браузер
скачал `Transit-EC.apk` с локального HTTP-сервера. Обе копии по 12 557
байт совпали с подписанным оригиналом. После проверки подписи в самой
ОС и явной установки запущенная Activity сохранила выбор «Marina»
в своих настройках на диске OrbitaFS. Пройдены `X86_64_APK_WEB_PASS`
и `X86_64_APK_ECDSA_PASS`.
