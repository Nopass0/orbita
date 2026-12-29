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
[профиля Android](apk.md#границы-совместимости) передаёт `unknown` вместо
серийного номера, `Orbita 0.1.0` как имя и версию среды и `0` вместо
неподтверждённого уровня Android API. Так гостевой DEX выбирает ветвь для старых систем.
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

## Идентификация устройства

В исходном Hello World Self-Aware есть только три обращения к Build.
Строка «i'm unknown» формируется из `Build.SERIAL`. Она не говорит
о том, удалось ли определить модель устройства. Вместо серийного номера
Orbita всегда возвращает `unknown`. В `Build.VERSION.SDK_INT` остаётся
ноль. Совместимость с Android зависит от конкретных методов.

В сборке 69u [профиль устройства](../crates/orbita-apk/src/device.rs)
задаётся при открытии карточки пакета. Проверить его можно через
[Profile.apk](../crates/orbita-apk/tests/profile/Profile.apk), собранный
из [короткой Activity](../crates/orbita-apk/tests/profile/ProfileActivity.java).
Приложение читает восемь полей и выводит их в порядке таблицы.

| Поле | Телефон | Рабочий стол |
| --- | --- | --- |
| `MODEL` | Orbita Phone | Orbita Desktop |
| `MANUFACTURER` | Orbita | Orbita |
| `BRAND` | Orbita | Orbita |
| `DEVICE` | `orbita_phone` | `orbita_desktop` |
| `PRODUCT` | `orbita_os_phone` | `orbita_os_desktop` |
| `VERSION.RELEASE` | Orbita 0.1.0 | Orbita 0.1.0 |
| `VERSION.SDK_INT` | 0 | 0 |
| `SERIAL` | unknown | unknown |

Это общие имена профилей интерфейса. Модель хоста, серийный номер,
сетевые адреса и пользовательские данные не выдаются. Версия берётся
из общего номера версии рабочей области Rust.

```sh
python3 -B scripts/build-android-example.py --profile --tools /path/to/tools --out /tmp/Profile.apk
cargo test --locked -p orbita-apk --features storage -- device::tests
cargo test --locked -p orbita-ui --lib -- android_profile_reports
```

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

### Запуск скомпилированного приложения на ARM64

В прогоне 27 декабря 2026 года на двух Cortex‑A72 с 384 МиБ памяти
проверены установка готового APK и загрузка того же релиза из браузера
с `--release --home-icon`. Источником для браузера служил локальный
HTTP-сервер. Проверены ровно один запрос, сохранённый APK, согласие
на установку и отсутствие исполнения DEX до открытия. После полного
перезапуска без сетевого устройства нажатие ярлыка открыло карточку
с подтверждением. После открытия приложение обработало нажатия.

При обоих способах доставки получены [одинаковые результаты](screenshots.md#dec27-arm-release).
Три события в EL0, 49 вызовов служб и 17 вычислительных операций.
Образ кода занимает 3104 байта. Системные данные об устройстве
в этом прогоне включают версию Orbita `0.1.0`. Уровень API по-прежнему
равен нулю. Приложение не получает доступа к системному буферу обмена
без отдельного решения пользователя.

## Сверка полей Build в двух приложениях

| Выпущенный APK | Удержание надписи | Восемь полей в Profile.apk |
| --- | --- | --- |
| [![Приветствие Hello World Self-Aware](media/orbita-dec26-69-apk-profile-release.webp)](media/orbita-dec26-69-apk-profile-release.webp) | [![Локальное сообщение приложения](media/orbita-dec26-69-apk-profile-long-press.webp)](media/orbita-dec26-69-apk-profile-long-press.webp) | [![Модель и версия телефона](media/orbita-dec26-69-apk-profile-identity.webp)](media/orbita-dec26-69-apk-profile-identity.webp) |

Сборка 69u, QEMU x86-64, два виртуальных процессора и экран 480×1040.
Для каждой проверки использован отдельный временный диск.
Официальный APK размером 120 512 байт прошёл проверку Android apksig и
запустился без сетевой карты. Значение `Build.VERSION.RELEASE` видно
на третьей строке как `a version Orbita 0.1.0 android`.
Короткое нажатие сохранило исходный экран, удержание вызвало локальное
сообщение. Оно исчезло без перезапуска Activity.

Во втором прогоне браузер скачал наш `Profile.apk` с локального
HTTP-сервера. До подтверждения карточки в каталоге Android этого файла
не было. Все 8396 байт загруженного и установленного APK совпали.
Восемь строк на экране совпали со столбцом телефона в таблице выше.
Серийный номер остался скрытым. Получены `X86_64_APK_RELEASE_PASS`
и `X86_64_APK_BUILD_PROFILE_PASS`.

```sh
python3 -B scripts/qemu-apk-release.py --download --efi "$PHONE_EFI" --out target/phone-release
python3 -B scripts/qemu-apk-pin.py --profile --efi "$PHONE_EFI" --out target/phone-profile
```

## Завершение Activity после одного сообщения

[Hello World Toast 1.4.0](https://github.com/TheHelloWorldWriter/HelloWorldToast/releases/tag/v1.4.0)
распространяется по лицензии MIT. У этой программы нет постоянного экрана.
В `onCreate` она получает контекст приложения, выбирает строку
`Hello World!` из собственного ресурса, вызывает `Toast.show()` и `finish()`.
У пакета нет запрошенных разрешений. Orbita использует обычную точку входа
из манифеста и тот же код для других приложений с таким поведением.

Внешний [APK релиза](https://github.com/TheHelloWorldWriter/HelloWorldToast/releases/download/v1.4.0/HelloWorldToast-1.4.0-android.apk)
хранится вне репозитория. Размер равен 84 306 байтам, SHA-256 файла
`24612974e3b8e3a26e1bbc25760806dbd7b67462fd286e59ff202f9b62d23da2`.
У единственного подписанта SHA-256 сертификата
`d2f3fff31b2d8892f485ddbfabce0838805f9e3ece5016ea29da4ba348c80592`.
В сценарии Google apksig проверяет схемы v1 и v2, а установщик Orbita
независимо проверяет подпись v2. Имя пакета и контрольные суммы нужны
только в тестах.

```mermaid
sequenceDiagram
    participant U as Пользователь
    participant O as Orbita
    participant A as Стартовая Activity
    U->>O: Установить подписанный APK
    O->>O: Проверить пакет без исполнения DEX
    U->>O: Открыть
    O->>A: Конструктор и onCreate
    A->>O: Показать строку из ресурсов
    A->>O: Завершить Activity
    O->>O: Освободить приложение и обработчики
    O-->>U: Показать сообщение в окне приложения
    O-->>U: Вернуться в каталог после таймера или потери фокуса
```

Допускается один показ при новом запуске `MAIN` без входящих данных,
дерева элементов, запросов к камере и медиасистеме, приватного буфера
или несохранённых изменений. Дополнительные переходы при запуске
запрещены. После завершения в окне остаются только название и сообщение
под системной подписью. Таймер начинается с первого кадра в фокусе и
длится 2 или 3,5 секунды. Потеря фокуса убирает сообщение без повтора.

Для локальной проверки нужны исходный файл релиза и `apksig-8.8.2.jar`.
Первые две команды проверяют файлы и компиляцию для x86-64 и AArch64.
Код внешней программы исполняется только при отдельном запуске гостя.

```sh
python3 -B scripts/qemu-apk-toast.py --apk "$TOAST_APK" --apksig "$APKSIG" --verify-only
ORBITA_HELLO_TOAST_APK="$TOAST_APK" cargo test --locked -p orbita-apk --lib published_toast -- --ignored --nocapture
python3 -B scripts/qemu-apk-toast.py --apk "$TOAST_APK" --apksig "$APKSIG" --efi "$PHONE_EFI" --out target/phone-toast
python3 -B scripts/qemu-apk-toast.py --apk "$TOAST_APK" --apksig "$APKSIG" --arm --image "$PHONE_ARM_IMAGE" --out target/arm-toast
```

Для проверки гостя нужен свежий `gui_workflow_disk`. Сценарий сверяет
байты исходного и установленного APK, отсутствие исполнения до открытия,
две записи о нативных событиях (2 вызова на 2 шага и 8 на 10), появление
двух строк сообщения, возврат в каталог и отсутствие файла настроек.
Геометрия строк не проверяет их написание. Точное значение строки
проверяет тест компиляции через идентификатор ресурса в исходном DEX.
