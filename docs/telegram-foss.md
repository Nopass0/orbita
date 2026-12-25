# Telegram-FOSS для Android и первый запуск в Orbita

[Telegram-FOSS](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/releases/tag/v10.14.3)
выпускает стороннюю сборку Telegram. [Официальный Telegram и Telegram X](telegram-android.md)
разобраны отдельно. В этом отчёте проверена только бета-версия 10.14.3
от 7 июля 2024 года. Она содержит библиотеки и для x86-64, и для ARM64.
**Загрузить экран Telegram-FOSS в Orbita пока нельзя.** Проверка 24 декабря
2026 года ограничена чтением файлов и исходного кода. Установки,
запуска DEX или библиотек, сетевого входа и доступа к сообщениям не было.

## Происхождение и целостность

| Что проверено | Результат |
|---|---|
| [Ревизия выпуска](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/tree/10da5406ed92d30c6add3b25d40b2b3b6995d873) | `10da5406ed92d30c6add3b25d40b2b3b6995d873`, [условия GPL v2](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/blob/10da5406ed92d30c6add3b25d40b2b3b6995d873/LICENSE) |
| [TF-BETA-THERMATK-v10.14.3.apk](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/releases/download/v10.14.3/TF-BETA-THERMATK-v10.14.3.apk) | 125 978 938 байт, локальный SHA-256 `897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd` |
| Google apksig 8.8.2 на хосте | SHA-256 JAR `c070ed1394629d74641aa0906f60b2ffa1ee77e6366a1f93437f59717b1aeb89`. `ApkVerifier` подтвердил v1 и v2. Подписей v3 и v3.1 не обнаружено |
| Сертификат подписанта | Локальный SHA-256 `fb5b1608985fc70c1fc8ab24cf632701f770460c720bc18e3502ddff3065bd44` |
| `AndroidManifest.xml` | 48 556 байт, SHA-256 `c8c131063c93aaeecbc1a0c753ebeded8eca07457b7d8497112ec359133b8ada` |
| `resources.arsc` | 6 282 968 байт |

У файла в API релизов не было опубликованного дайджеста. Подпись связывает
содержимое с ключом, но независимой сверки этого ключа с разработчиком
не было. Соответствие APK исходникам не устанавливалось. В гостевой
системе пока нет проверки Android-подписи. Пакет, извлечённые файлы
и сертификаты в исходники и образ Orbita не входят.

## Что узнал загрузчик

В ZIP находятся 9 267 записей, 8 441 без сжатия и 826 Deflate.
Суммарный размер после распаковки составил бы 306 924 836 байт.
[Просмотр архива](../crates/orbita-apk/examples/inspect-apk.rs) останавливается
на первом ограничении в 64 МиБ до чтения файла целиком.
Для [установки](apk.md) действуют более узкие пределы в 8 МиБ и 2 048 записей.

Режим `--manifest` прочитал отдельно извлечённый бинарный манифест
с помощью того же [декодера](../crates/orbita-apk/src/manifest.rs).
Он вернул `org.telegram.messenger.beta`, код версии 49279, minSdk 19,
targetSdk 33 и Application `org.telegram.messenger.ApplicationLoaderImpl`.
Обнаружены 11 Activity, 7 псевдонимов, 18 служб, 18 получателей событий
и 4 поставщика данных. Из 62 объявлений разрешений 61 уникально.
`android.permission.REQUEST_INSTALL_PACKAGES` встречается дважды.
Разрешений приложение не получало.

В фильтре MAIN и LAUNCHER включённый псевдоним
`org.telegram.messenger.DefaultIcon` указывает на
`org.telegram.ui.LaunchActivity`. [Проверка псевдонима](apk-execution.md)
полезна и для небольших APK с таким же способом открытия. Манифест
не позволяет подтвердить наличие и работоспособность кода.

```mermaid
flowchart TD
    A[Архив 125 978 938 байт] --> B[Предел просмотра 64 МиБ]
    A -->|Извлечение одного файла вне гостя| C[AndroidManifest.xml]
    C --> D[DefaultIcon]
    D --> E[LaunchActivity]
    C --> F[ApplicationLoaderImpl]
    F --> G[ApplicationLoader.onCreate]
    G --> H[NativeLoader.initNativeLibs]
    H --> I[JNI и libtmessages.49.so]
    I --> J[Вызов ConnectionsManager.native_setJava]
    J --> K[Возможность продолжить запуск Activity]
```

## Почему недостаточно выбрать правильный процессор

Сначала требуется Android Application. В проверенной ревизии
[ApplicationLoaderImpl](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/blob/10da5406ed92d30c6add3b25d40b2b3b6995d873/TMessagesProj_App/src/main/java/org/telegram/messenger/ApplicationLoaderImpl.java#L5)
наследует [ApplicationLoader](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/blob/10da5406ed92d30c6add3b25d40b2b3b6995d873/TMessagesProj/src/main/java/org/telegram/messenger/ApplicationLoader.java#L236-L265).
В `onCreate` до первого экрана вызывается
[NativeLoader.initNativeLibs](https://github.com/Telegram-FOSS-Team/Telegram-FOSS/blob/10da5406ed92d30c6add3b25d40b2b3b6995d873/TMessagesProj/src/main/java/org/telegram/messenger/NativeLoader.java#L113-L122).
Без нативной библиотеки и `ConnectionsManager.native_setJava(false)`
этот путь запуска прерывается. У текущего [исполнителя Orbita](apk.md)
нет цикла Application, JNI и загрузчика Android NDK.

| Вариант `libtmessages.49.so` | Формат, машина | Байт |
|---|---|---:|
| `arm64-v8a` | ELF64, AArch64 | 54 768 576 |
| `x86_64` | ELF64, x86-64 | 58 660 184 |
| `armeabi-v7a` | ELF32, ARM | 43 218 748 |
| `x86` | ELF32, i386 | 60 278 540 |

В `DT_NEEDED` у всех четырёх файлов обнаружены `libjnigraphics.so`,
`liblog.so`, `libz.so`, `libGLESv2.so`, `libEGL.so`, `libandroid.so`,
`libOpenSLES.so`, `libdl.so`, `libm.so` и `libc.so`. Для их загрузки
нужны Bionic и реализация соответствующих системных API.

| DEX 035 | Байт | Записей `method_ids` | Определений классов |
|---|---:|---:|---:|
| `classes.dex` | 3 249 420 | 14 189 | 1 073 |
| `classes2.dex` | 1 087 884 | 10 119 | 1 125 |
| `classes3.dex` | 10 008 184 | 65 449 | 7 448 |
| `classes4.dex` | 9 955 096 | 43 508 | 7 956 |
| `classes5.dex` | 10 630 444 | 59 094 | 7 605 |
| `classes6.dex` | 9 656 152 | 59 019 | 7 503 |
| Всего | 44 587 180 | 251 378 | 32 710 |

Ссылки на методы могут повторяться между файлами. [Профиль Orbita](apk-multidex.md)
ограничен четырьмя DEX, 4 МиБ суммарно, 512 ссылками на методы и
32 классами. Поддержка нескольких DEX проверена на меньших приложениях.
Клиенту также нужны изоляция процесса, отдельное хранилище, системные
разрешения, отрисовка экранов и сетевой стек Android.

## Проверка локального файла без запуска

Команды принимают уже полученный APK в переменной `APK`.
Для извлечения достаточно временного каталога и одного файла.

```sh
sha256sum "$APK"
aapt2 dump badging "$APK"
aapt2 dump xmltree "$APK" --file AndroidManifest.xml
unzip -l "$APK" 'classes*.dex' 'lib/*/*.so' AndroidManifest.xml resources.arsc
tmp=$(mktemp -d)
unzip -p "$APK" AndroidManifest.xml > "$tmp/AndroidManifest.xml"
sha256sum "$tmp/AndroidManifest.xml"
cargo run --locked -p orbita-apk --example inspect-apk -- --manifest "$tmp/AndroidManifest.xml"
```

Для сверки зависимостей отдельного ELF можно направить байты из `unzip -p`
во временный файл и прочитать его через `readelf -dW`. Этот способ не
загружает библиотеку в процесс и не требует учётной записи Telegram.
