# Проверка готового APK на телефоне Orbita

Для теста выбран **Hello World Self-Aware 1.1.0** от Appliberated.
[Исходный код](https://github.com/Appliberated/HelloWorldSelfAware/tree/952657662dfa96c635f42e7adadb6ccdbef22a8e)
разрешено использовать на условиях [MIT](fixtures/HelloWorldSelfAware.LICENSE).
[Страница выпуска](https://github.com/Appliberated/HelloWorldSelfAware/releases/tag/v1.1.0)
содержит собранный разработчиком APK. Сценарий использует этот файл
целиком без пересборки. В репозиторий и загрузочный образ он не входит.

## Что проверяет сценарий

У приложения одна Activity, 12 классов в одном `classes.dex` формата 035
размером 5740 байт, `minSdkVersion=9` и `targetSdkVersion=35`. В пакете
нет библиотек JNI и запросов разрешений. Поля идентификатора, версии и
уровня API в приветствии удобны для проверки границы между DEX и гостем.

Программа через `AndroidInfo` запрашивает Android Build. Профиль
[интерпретатора](apk.md#границы-совместимости) передаёт `unknown` вместо
серийного номера, `Orbita` как имя среды и `0` как признак отсутствия
реального Android API. Так гостевой DEX выбирает ветвь для старых систем.
Эти значения не содержат данных устройства или учётной записи владельца.
Поддержка конкретных методов проверяется отдельно по разрешённым
[сигнатурам](../crates/orbita-apk/src/dex/mod.rs). Значение `targetSdkVersion`
само по себе не свидетельствует о поддержке Android 15.

Текст собирается в `MainActivity.onCreate` через `getString` и аргументы
`%1$s`, `%2$s`, `%3$d`. Разметка `res/v9.xml` ссылается на цвет,
использует крупный системный размер и удвоенный интервал. Обычное нажатие
сохраняет экран. При удержании надписи `onLongClick` вызывает
`Utils.copyText` и показывает Android Toast. Запись попадает только
в память одной Activity. Гостевая оболочка помечает сообщение как локальное,
не создаёт системного уведомления и оставляет буфер Orbita без изменений.
После закрытия приложения данные этого экземпляра недоступны следующему.

```mermaid
flowchart TD
  Source[Файл выпуска и Android apksig] --> Pin[Проверить длину и SHA-256 обоих файлов]
  Pin --> Verify[Android ApkVerifier на хосте, схемы v1 и v2, сертификат]
  Verify --> Disk[Новый временный том OrbitaFS]
  Disk --> Review[Офлайн QEMU, проверка карточки Android]
  Review -->|Установить| Copy[Сверить сохранённый файл с выпуском]
  Copy -->|Открыть| Activity[MainActivity и методы AndroidInfo в DEX]
  Activity -->|Удержание| Message[Локальная копия и сообщение в приложении]
  Message --> Done[Проверить восстановление кадра и байты APK]
```

## Происхождение и подпись

| Объект | SHA-256 |
|---|---|
| [Официальный APK](https://github.com/Appliberated/HelloWorldSelfAware/releases/download/v1.1.0/HelloWorldSelfAware-1.1.0-android.apk), 120 512 байт | `009b467109c4d48d4b00610b06f37f3a77eed75178fbaae344a111acc848cc41` |
| Сертификат единственного подписанта APK | `fa0b27bf49cd316a0f59d7177c92e35acf43f4f80745072f4c1af6f8cc82f486` |
| [Google Android apksig 8.8.2](https://dl.google.com/dl/android/maven2/com/android/tools/build/apksig/8.8.2/apksig-8.8.2.jar), 506 969 байт | `c070ed1394629d74641aa0906f60b2ffa1ee77e6366a1f93437f59717b1aeb89` |

Указанный SHA-256 совпал с опубликованным в метаданных выпуска. Идентификатор
ревизии взят из `META-INF/version-control-info.textproto` этого APK.
[VerifyApk.java](../scripts/fixtures/VerifyApk.java) вызывает публичный
Android ApkVerifier. В путь классов Java передаётся только проверенная
библиотека apksig, файл APK читается как данные. Подтверждены схемы
v1 и v2, один подписант и совпадение отпечатка. И при локальных входных
файлах, и с `--download` получен `APK_RELEASE_SIGNATURE_V1_V2_PASS`.

Эта проверка относится к тесту на хосте. Начиная со сборки 69e
[гостевой установщик](apk-signatures.md) самостоятельно проверяет v2
и показывает тот же отпечаток сертификата. Даже известная подпись
файла не делает произвольный DEX доверенным.

## Что показали телефоны

24 декабря 2026 года в QEMU с временным томом OrbitaFS на 32 МиБ приложение
вывело одинаковые четыре строки на обоих процессорах.

```text
hello world
i'm unknown
a version Orbita android
with api level 0
```

| [Телефон x86-64](media/orbita-dec24-x86-hello.webp) | [Телефон ARM64](media/orbita-dec24-arm64-hello-message.webp) |
|---|---|
| ![Приветствие в UEFI x86-64](media/orbita-dec24-x86-hello.webp) | ![Удержание на ARM64 и сообщение из ресурса приложения](media/orbita-dec24-arm64-hello-message.webp) |

При коротком касании содержимое не меняется. При удержании на 500 мс
приложение вызывает `onLongClick`. Видно `copied to clipboard` от APK
и дополнительную системную подпись «Только в приложении». Системный
буфер обмена не передаётся. После исчезновения сообщения снова видна
исходная карточка. Разрешение виртуальных экранов 480×1040,
масштаб 1, программная отрисовка и VirtIO GPU.

| Виртуальный телефон | Итог |
|---|---|
| x86-64, Q35, два процессора, 768 МиБ, UEFI | `X86_64_APK_RELEASE_PASS` |
| ARM64, Virt, Cortex-A72, 384 МиБ | `ARM64_APK_RELEASE_PASS` |

## Повторение

Нужны JDK с компилятором, Python 3, [QEMU x86-64](vm.md) и подготовленные
образы либо [телефон ARM64](arm-phone.md). Для прогона без сети сохраните
два входных файла из таблицы отдельно и задайте пути `APK` и `APKSIG`.
Сценарий использует только новый временный диск без подключения сети.

```sh
cargo build --release --locked -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-release.py --apk "$APK" --apksig "$APKSIG" \
  --efi "$PHONE_EFI" --out target/release-apk-x86
python3 -B scripts/qemu-apk-release.py --apk "$APK" --apksig "$APKSIG" \
  --arm --image "$ARM_IMAGE" --out target/release-apk-arm
```

Вместо путей можно явно указать `--download`. Тогда
[сценарий](../scripts/qemu-apk-release.py) скачает недостающие входные
файлы во временную папку на хосте. `--verify-only` останавливает тест
после проверки подписи, без загрузки виртуальной машины.

```sh
python3 -B scripts/qemu-apk-release.py --download --verify-only \
  --out target/release-apk-check
```

Установка и открытие выполняются отдельными нажатиями. Сценарий проверяет
отсутствие пакета до подтверждения, совпадение байтов до и после запуска,
четыре раздельные строки на экране, короткое нажатие и появление и закрытие
локального сообщения при удержании. Текст считывается вручную с кадров
`release.ppm` и `long-press.ppm`. Проверка одного приложения не измеряет
совместимость с остальными Android-приложениями. Ограничения Telegram
разобраны [отдельно](telegram-android.md).

## Загрузка готового приложения из браузера

Дополнительный [тест](../scripts/qemu-apk-web.py) поднимает локальный
HTTP-сервер на `127.0.0.1` и раздаёт только заранее проверенный файл.
Скачивание на хосте по умолчанию отключено. На первой загрузке
браузер открывает `http://10.0.2.2:<port>/hello.apk`, а пользователь
подтверждает сохранение и установку в новый временный профиль.
Нажатия «Открыть» на этом этапе нет. Второй запуск использует тот же
том без сетевого устройства. Перед открытием приложения тест проверяет
исходные и установленные байты повторно.

```sh
python3 -B scripts/qemu-apk-web.py --release --apk "$APK" --apksig "$SDK/apksig.jar" \
  --arm --cpus 2 --image "$ARM_IMAGE" --out target/hello-web-arm
python3 -B scripts/qemu-apk-web.py --release --apk "$APK" --apksig "$SDK/apksig.jar" \
  --efi "$PHONE_EFI" --out target/hello-web-phone
```

На ARM64, два Cortex-A72 и 384 МиБ ОЗУ, получены
`APK_RELEASE_SIGNATURE_V1_V2_PASS` и `ARM64_APK_WEB_RELEASE_PASS`.
Сверены 120 512 байт, четыре строки после `onCreate`, отсутствие реакции
на короткое нажатие, появление и исчезновение сообщения после удержания.
На телефоне UEFI x86-64 с двумя виртуальными процессорами на сборке 63a
те же проверки дали `X86_64_APK_WEB_RELEASE_PASS`. Обе архитектуры
проверены на одном опубликованном APK версии 1.1.0. Хостовый ApkVerifier не добавляет в гостевую
систему доверенного издателя. Параметр `--home-icon` после `--release`
включает [проверку значка в меню](apk-controls.md) после того же
холодного запуска без сети.

![Hello World Self-Aware после холодного запуска без сети](media/orbita-dec24-63-apk-web-release.webp)
