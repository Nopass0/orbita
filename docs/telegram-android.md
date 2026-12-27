# Telegram на Android и требования к Orbita

Проверка 24–27 декабря 2026 года охватывает два разных приложения.
Для основного Telegram доступны исходники официального проекта. Для
Telegram X удалось получить и проверить конкретный APK. В Orbita пока
не запускается ни одно из этих приложений. Установки на хосте, выполнения
DEX, загрузки библиотек приложения в процесс и входа в аккаунт не было.
APK и его содержимое в репозиторий и образ системы не входят.
[Отдельная проверка Telegram-FOSS](telegram-foss.md) описывает стороннюю
сборку с нативными библиотеками и для x86-64, и для ARM64.

## Telegram для Android

[Сайт Telegram](https://telegram.org/android) и
[прямая ссылка](https://telegram.org/dl/android/apk) вернули HTTP 403
через сетевой шлюз среды проверки. Публичный [канал распространения
APK](https://t.me/s/tgandroidapk) также вернул HTTP 403. В [публичных выпусках проекта на
GitHub](https://github.com/TelegramMessenger/Telegram-Android/releases)
на момент проверки APK не было. Размер, состав конкретной сборки,
подпись и фактические зависимости установленного клиента остаются
непроверенными. Сторонние зеркала не использовались.

В официальном репозитории зафиксирована ревизия
[4a0740d](https://github.com/TelegramMessenger/Telegram-Android/tree/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7).
Ниже приведены параметры сборки и компоненты из исходников.

| Источник | Что в нём задано |
|---|---|
| [gradle.properties](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/gradle.properties#L16-L18) | Базовый пакет `org.telegram.messenger`, версия `13.4.6`, исходный код версии 7421 |
| [Standalone](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj_AppStandalone/build.gradle#L27-L124) | В выпуске добавляется суффикс `.web`. Минимальный API 23, целевой API 36, сборка с API 36, включён multidex. Заданы `armeabi-v7a`, `arm64-v8a`, `x86` и `x86_64` |
| [Манифест](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj/src/main/AndroidManifest.xml#L95-L218) и [дополнения Standalone](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj/config/release/AndroidManifest_standalone.xml#L36-L115) | `ApplicationLoader`, `LaunchActivity` и дополнительные значки запуска. В [описании сервисов и поставщиков](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj/src/main/AndroidManifest.xml#L520-L660) есть `NotificationsService`, `VoIPService` и `FileProvider` |
| [Библиотеки Gradle](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj/build.gradle#L50-L118) | AndroidX, Biometric, WebKit, Media3 с ExoPlayer, Play Services, Firebase Messaging и биллинг |
| [Нативные цели CMake](https://github.com/TelegramMessenger/Telegram-Android/blob/4a0740dc2a41e53bbb563eee9dafdcf3999bb8d7/TMessagesProj/jni/CMakeLists.txt#L199-L323) | JNI, tgnet, звонки, SQLite, avformat, avcodec, libvpx, dav1d, Opus, EGL, GLESv2, OpenSL ES и системные библиотеки Android NDK |

Присутствие зависимости в проекте не доказывает, что это обязательный
компонент для первого экрана. Вариант сборки, итоговый манифест, выбранный
ABI и доступность отдельных сервисов нужно проверять у конкретного APK.

## Telegram X для Android

Взята универсальная сборка из
[официального выпуска 0.29.1.1817](https://github.com/TGX-Android/Telegram-X/releases/tag/v0.29.1.1817).
Для проверки использованы метаданные
[файла выпуска](https://github.com/TGX-Android/Telegram-X/releases/download/v0.29.1.1817/Telegram-X-0.29.1.1817.apk),
Android `ApkVerifier` из apksig 8.8.2, AAPT2, каталог ZIP, заголовки DEX
и таблицы зависимостей ELF для ARM64. Временная копия удалена.

| Свойство | Результат |
|---|---|
| Идентификатор | `org.thunderdog.challegram`, версия `0.29.1.1817-universal`, код 1817300 |
| Размер APK | 47 891 189 байт, совпал с опубликованным |
| SHA-256 файла | `28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c`, совпал с метаданными выпуска |
| Проверка подписи на хосте | Схемы v2 и v3 подтверждены. SHA-256 сертификата `eb801a303294ba02a84d030ebb1216c438ac985ad4b89208e32d7a7190dcdd33` |
| Android | Минимальный API 24, целевой API 37, сборка с API 37 |
| Состав ZIP | 1 396 уникальных имён, 432 записи Stored и 964 Deflate, суммарно 88 252 981 байт без сжатия |
| Ресурсы | `AndroidManifest.xml` занимает 49 180 байт, `resources.arsc` занимает 2 489 944 байта |
| Компоненты | `BaseApplication`, вход через `MainActivity`, 7 Activity, 19 служб, 16 приёмников и 5 поставщиков данных |
| Разрешения | 59 записей `uses-permission`, включая камеру, сеть и геолокацию. Разрешения не выдавались |

`ApkVerifier` проверял целостность подписи для этого файла. Встроенного
доверия к издателю в Orbita пока нет. Проверка на хосте не переносится в
[гостевой установщик](apk.md).

### Код и библиотеки

В архиве три файла формата DEX 037. Размеры таблиц взяты из их заголовков.

| Файл | Байт | Записей `class_defs` | Записей `method_ids` |
|---|---:|---:|---:|
| `classes.dex` | 11 385 212 | 12 690 | 65 536 |
| `classes2.dex` | 1 994 596 | 1 725 | 15 777 |
| `classes3.dex` | 160 160 | 124 | 1 143 |
| Всего | 13 539 968 | 14 539 | 82 456 |

Ссылки `method_ids` включают внешние методы. Между таблицами разных DEX
возможны повторы. Эти значения не измеряют количество реализаций методов.


Для `arm64-v8a` и `armeabi-v7a` в пакете есть по 11 библиотек.
Объём после распаковки составляет соответственно 36 260 952 и
28 294 172 байта. Библиотек x86 и x86-64 в этом APK нет.

| Группа | Внутри APK для обоих ABI |
|---|---|
| Клиент и звонки | `libtgxjni.so`, `libtdjni.so`, `libtgcallsjni.so` |
| Хранение | `libleveldbjni.so`, `libdatastore_shared_counter.so` |
| Изображения, поверхности, язык | `libimage_processing_util_jni.so`, `libsurface_util_jni.so`, `liblanguage_id_l2c_jni.so` |
| Среда выполнения | `libc++_shared.so`, `libsslx.so`, `libcryptox.so` |

У ARM64-библиотек в `DT_NEEDED` обнаружено десять внешних имён.
Для графики и звука это `libEGL.so`, `libGLESv2.so`, `libjnigraphics.so`
и `libOpenSLES.so`. Для платформы нужны `libandroid.so`, `libc.so`,
`libdl.so`, `liblog.so`, `libm.so` и `libz.so`. Это прямые зависимости
из ELF. Динамические обращения через JNI и загрузку по имени такой
список полностью не описывает.

Манифест содержит `FirebaseListenerService`, `NetworkListenerService`,
`TGCallService`, `AudioService`, службы WorkManager и поставщики
`InitializationProvider`, `FileProvider`, `MlKitInitProvider`,
`FirebaseInitProvider`. Google Maps, `org.apache.http.legacy` и
`com.sec.android.app.multiwindow` помечены как необязательные.
Проверить фактическое использование каждого сервиса можно только
при выполнении соответствующего сценария.

## Что проверяет сам загрузчик Orbita

[Просмотр метаданных](../crates/orbita-apk/src/lib.rs) теперь работает
с этим конкретным выпуском. В проверке на хосте использован тот же
`Info::preview`, что в карточке Orbita. Из официального выпуска повторно
получены 47 891 189 байт и сверен SHA-256 по таблице выше. Совпали
идентификатор, номер версии, уровни Android API, `MainActivity`, 7 Activity,
`BaseApplication`, 19 Service, 16 Receiver, 5 Provider, 59 запрошенных
разрешений, 3 DEX и 2 ARM ABI. Для локального файла проверка воспроизводится
без подключения к Telegram и без загрузки библиотек из архива.

```sh
sha256sum "$APK"
cargo run --locked -p orbita-apk --example inspect-apk -- "$APK"
```

В госте используйте `android inspect FILE.apk` либо откройте файл
в Проводнике. Если размер превышает предел установки, появится
карточка только для просмотра с путём к локальному файлу. Для
компонентов с длинными именами показано краткое имя класса. Полные
имена перечисляет команда `android inspect`. Подпись и код на этом
пути не проверяются, создать снимок для исполнения невозможно.

На телефоне и в UEFI перечень ABI строится из имён каталогов
`lib/<abi>/`. Так можно увидеть, например, что автор включил ARM‑варианты.
Содержимое файлов `.so` для этого не распаковывается. Сверка заголовков
библиотек с именами каталогов доступна в `inspect-apk` на компьютере
разработчика. Показ ABI в карточке не означает, что код поддерживается.

[Индекс ZIP](../crates/orbita-zip/src/lib.rs) читает записи без копирования
исходного APK из памяти профиля. Для этого пути допускается файл до
64 МиБ, 2048 записей и до 128 МиБ объявленных распакованных данных.
Манифест ограничен 256 КиБ, его сжатое представление ограничено 260 КиБ.
Для заголовка разрешено индексированное чтение несжатой `resources.arsc`
до 4 МиБ и одного PNG до 160 КиБ из этого же архива. При сжатии таблицы
действует прежний предел метаданных 256 КиБ. Перед разбором проверяется CRC.
В Telegram X таблица занимает 2 489 944 байта. Реальный заголовок
`Telegram X` и растровый значок 320 dpi (9 231 байт) получены из ресурсов
этого пакета. Код DEX и нативные библиотеки в госте не загружаются.
Для проверки через профиль нужен том достаточного объёма. В стандартный
тестовый том ARM64 на 32 МиБ этот файл не помещается. Сценарий
Telegram X создаёт отдельный том на 96 МиБ и на ARM64.

### Воспроизводимый тест на телефоне

В режиме `--verify-only` проверяются размер, SHA-256, обе схемы подписи
и SHA-256 единственного сертификата через Android ApkVerifier. Обычный
прогон дополнительно создаёт новый тестовый диск OrbitaFS на 96 МиБ,
копирует проверенный APK в «Загрузки» и без подключения сетевой карты
открывает карточку через «Приложения» → Android. Проверяются заголовок,
значок, отсутствие кнопки установки, возврат в список и точное совпадение
байтов на диске до и после просмотра. Сохранённой копии приложения быть
не должно. Переменная `PHONE_EFI` указывает на собранную телефонную
версию Orbita x86-64, `PKG` — на соответствующий образ программ.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 scripts/qemu-apk-telegram.py --apk "$APK" --apksig "$APKSIG" \
    --efi "$PHONE_EFI" --pkg "$PKG" --out target/telegram-x-preview
python3 scripts/qemu-apk-telegram.py --apk "$APK" --apksig "$APKSIG" \
    --arm --image "$ARM_IMAGE" --cpus 2 --ram 768 --out target/telegram-x-preview-arm
```

Вместо указания локальных файлов `--apk` и `--apksig` можно явно выбрать
`--download`. Загружаются только недостающие фиксированные выпуски
Telegram X с GitHub и apksig 8.8.2 от Google. Файлы не попадают в образ
системы или результаты проверки.

На 69icon с экраном VirtIO 2D 480×1040 получены
`TELEGRAM_X_SIGNATURE_V2_V3_PASS` и `TELEGRAM_X_VIEW_ONLY_PASS 47891189`.
Проверка подписи выполнена тестовым инструментом на хосте. Карточка
гостя по-прежнему сообщает, что код и подпись большого файла не проверены.

| Локальный файл | Карточка с настоящим значком |
| --- | --- |
| [![Вкладка Android](media/orbita-dec26-69-telegram-x-file.webp)](media/orbita-dec26-69-telegram-x-file.webp) | [![Карточка Telegram X](media/orbita-dec26-69-telegram-x-preview.webp)](media/orbita-dec26-69-telegram-x-preview.webp) |

### Проверка в ARM64 с компилятором DEX

На двух Cortex‑A72 QEMU virt с 768 МиБ памяти 27 декабря 2026 года
получены `TELEGRAM_X_SIGNATURE_V2_V3_PASS` на хосте и
`ARM64_TELEGRAM_X_VIEW_ONLY_PASS 47891189` в стенде.
[Карточка ARM64](screenshots.md#dec27-arm-release) показывает
три DEX и необходимость JNI. Все 47 891 189 байтов файла совпали
до и после просмотра. В журнале есть проверка защиты памяти при старте
и нет событий исполнения APK. Нажатие на место кнопки установки
вернуло список. Приложение не установлено и не запускалось.

## Первые вызовы в Telegram X

Для исходного APK выпуска 0.29.1.1817 команда `inspect-apk --lifecycle`
нашла методы классов, указанных в манифесте. Смещения относятся к `classes.dex`.
Это статическая проверка, без исполнения и предположений о ветвях программы.

| Код метода | Начало | Что поддерживается |
|---|---|---|
| `BaseApplication.<init>`, `0x79ae78` | `android.app.Application.<init>()V` и возврат | Прямой вызов базового конструктора теперь распознаётся |
| `BaseApplication.onCreate`, `0x79ae90` | `android.app.Application.onCreate()V`, затем на смещении `+3` создание объекта `Lmv0;` | Базовый метод распознаётся, произвольное создание объектов недоступно |
| `MainActivity.<init>`, `0x79de70` | Вызов конструктора `Ljo;` | Требуется поддержка наследования Activity приложения |
| `MainActivity.onCreate`, `0x79e980` | Вызов `Ljo;->onCreate(Landroid/os/Bundle;)V` | Переход в реализацию родительского класса не поддержан |

Работоспособность ограниченного жизненного цикла `Application` проверена
отдельно на [подписанном примере](../crates/orbita-apk/tests/application/JournalApplication.java).
Для Telegram X сопоставление идентификаторов в трёх DEX после этого изменения
даёт 198 из 4627 сигнатур Android и 93 из 2078 сигнатур Java. Счётчик
включает обращения за пределами пути запуска. Он не измеряет долю
работающих функций и не заменяет запуск на устройстве.

## Что мешает запуску

У уже сохранённого локального файла
[загрузчик APK](../crates/orbita-apk/src/storage.rs) откажет в установке
по размеру файла. Предел составляет 8 МиБ. Для распакованных данных
допустимо 24 МиБ, для таблицы ресурсов 256 КиБ. Даже при большем объёме
памяти потребовались бы следующие возможности.

```mermaid
flowchart TD
  P[Проверка подписи и потоковая установка] --> R[Многовариантные ресурсы и Android Framework]
  R --> D[Полная среда выполнения Android]
  D --> A[Application, поставщики и Activity]
  D --> N[JNI, Android NDK и совместимый ABI]
  A --> F[Первый интерактивный экран]
  N --> F
  F --> L[Раздельное хранилище, сеть и вход]
  L --> M[Диалоги, уведомления, медиа и звонки]
```

1. **Установка.** Нужна потоковая обработка больших пакетов с сохранением
   существующих проверок подписи, обновлений и данных профиля.
   Простое увеличение текущих лимитов увеличило бы риск нехватки памяти.
2. **Первый экран.** Требуются Android Framework, полноценная семантика
   DEX и жизненный цикл Application, поставщиков, Activity и пользовательских
   View. [Орбита связывает небольшие программы из нескольких DEX](apk-multidex.md)
   с лимитом в 4 МиБ, 32 класса и 512 ссылок на методы на все файлы вместе.
   У Telegram X первый DEX занимает 11 385 212 байт и содержит 12 690 классов.
   Прямое исполнение всех трёх DEX в текущем профиле невозможно.
3. **Нативные библиотеки.** Для Telegram X нужен ARM-совместимый процесс
   с Android ABI, Bionic, JNI, предварительным импортом библиотек в формат
   Orbita и реализациями системных
   библиотек. В госте x86-64 потребуются совместимые сборки библиотек
   или изолированная среда ARM. [Консольный интерпретатор](compat.md)
   выполняет ограниченный набор программ x86-64 и не предоставляет JNI.
4. **Вход и сообщения.** Нужны процессы с отдельными полномочиями,
   системные службы Android, IPC, приватное хранилище и разрешённая сеть.
   Уже доступны выбранные через интерфейс медиа, `DownloadManager`
   с подтверждением и чтение состояния маршрута с `ACCESS_NETWORK_STATE`.
   Для собственного TDLib, транспорта и хранилища Telegram X этого недостаточно.
5. **Полная работа.** После проверки входа и диалогов отдельно проверяются
   фоновая синхронизация, уведомления, аудио, медиа, звонки и отзыв
   каждого разрешения. Камера, микрофон, контакты и местоположение должны
   предоставляться только по решению пользователя.

## Как перепроверить пакет без запуска

Команды рассчитаны на уже полученный файл из указанного выпуска Telegram X,
Android SDK Build Tools, Info-ZIP и GNU binutils. Они читают метаданные
и не устанавливают приложение.

```sh
apk=Telegram-X-0.29.1.1817.apk
cargo run -p orbita-apk --example inspect-apk -- --lifecycle "$apk"
cargo run -p orbita-apk --example inspect-apk -- --android-api "$apk"
cargo run -p orbita-apk --example inspect-apk -- --java-api "$apk"
sha256sum "$apk"
apksigner verify --verbose --print-certs "$apk"
aapt2 dump badging "$apk"
aapt2 dump xmltree "$apk" --file AndroidManifest.xml
unzip -l "$apk" 'classes*.dex' 'lib/*/*.so' AndroidManifest.xml resources.arsc
```

Для проверки одной из библиотек сначала сверьте контрольную сумму APK.
Временный файл удаляется при выходе из подоболочки.

```sh
(
    set -eu
    lib=$(mktemp)
    trap 'rm -f -- "$lib"' EXIT
    unzip -p "$apk" lib/arm64-v8a/libtgxjni.so > "$lib"
    readelf --dynamic "$lib" | grep NEEDED
)
```
