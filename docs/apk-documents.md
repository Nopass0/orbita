# Открытие Проводника из APK

Ярлык Android может запросить домашнюю папку текущего профиля.
После выполнения `onCreate` и `finish` Orbita показывает системное
окно с ID пакета. Кнопка **Открыть** передаёт команду Проводнику.
**Отмена**, Escape, потеря фокуса, смена пользователя и подмена файла
закрывают запрос. Приложение уже завершено. Оно не получает список
файлов, дескриптор, путь, URI, содержимое папки или разрешение на запись.

## Поддерживаемые вызовы

| Вызов | Действие |
| --- | --- |
| `DocumentsContract.buildRootUri` | Первичный том `primary` у `com.android.externalstorage.documents` |
| `DocumentsContract.buildDocumentUri` | Только корневая папка `primary:` того же тома |
| `Intent.setDataAndType` | Проверяет тип `vnd.android.document/root` или `vnd.android.document/directory` |
| `Intent.ACTION_VIEW`, `android.provider.action.BROWSE` | Просмотр папки или тома. BROWSE разрешён только для тома |
| `Intent(Intent)` и `setPackage` | Создают независимую копию запроса и выбирают системный обработчик |
| `resolveActivity`, `getLaunchIntentForPackage` | Системная роль `com.android.documentsui` соответствует Проводнику. Для неизвестных обработчиков возвращается `null` |
| `startActivity`, `finish` | Завершают ярлык и передают запрос в доверенное окно Orbita |

Указание произвольной строки `content://`, другого провайдера,
подпапки или флага записи отклоняется. Опции `SHOW_ADVANCED` и
`FLAG_GRANT_READ_URI_PERMISSION` не дают приложению новых прав.
Чтобы получить отдельный файл, приложению нужен
[системный выбор вложения](apk-content.md).

Интерпретатор поддерживает обработчик `ActivityNotFoundException`
для одного вызова `startActivity`. Поддерживается общий обработчик
с `SecurityException`, который возвращает `false`. Решение пользователя
о запуске Проводника принимается после завершения кода и обратно в DEX
не отправляется.

## Два варианта проверки

Собственный пример [Folders](../crates/orbita-apk/tests/folders/FoldersActivity.java)
создаёт запрос просмотра папки. Копия намеренно адресована отсутствующему
обработчику. Приложение сверяет оба результата `resolveActivity` и отправляет
исходный запрос. На хосте используются только приложения из репозитория.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --folders --out target/Folders.apk
cargo test --locked -p orbita-apk --features storage documents
cargo test --locked -p orbita-ui --lib documents_require_a_fresh_explicit_tap
```

[DocumentsUI Shortcut 1.0.8](https://github.com/surf5726/documentsui-shortcut/releases/tag/v1.0.8)
проверяется на исходном APK из выпуска. Файл не включён в репозиторий
или образ ОС. В нём один `classes.dex` формата 038 с 7 классами и 34
записями методов.

| Поле | Ожидаемое значение |
| --- | --- |
| Пакет | `com.documentsui.shortcut` |
| Размер | 152 813 байт |
| SHA-256 APK | `c919f9287477b0fb5af601ff0b5c296a51d0cde5f443100a66a7ba71ddd127bd` |
| SHA-256 сертификата | `df26e3cf4c9cf7bc996d28fd46cd724a484860ce052d4d475539ac65afb56597` |

[Сценарий](../scripts/qemu-apk-documents.py) проверяет размеры и хеши APK
и Google `apksig` 8.8.2, обе подписи v2 и v3 и сертификат издателя.
В гостевой системе применяется [проверка v2](apk-signatures.md).
Параметр `--download` загружает только отсутствующие входные файлы.
Для автономной проверки вместо него передайте `--apk FILE --apksig JAR`.
С `--verify-only` виртуальная машина не запускается.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-documents.py --download --out target/apk-documents \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

На первом старте браузер телефона загружает исходный APK с локального
HTTP-сервера. Установка требует отдельного нажатия. Сценарий открывает
Проводник из дока для контрольного кадра. На втором старте с тем же
диском и без сетевого адаптера он открывает проверенный ярлык. После
явного подтверждения сравниваются панель и содержимое папки с контрольным
кадром, а также исходные и установленные байты APK.

### DocumentsUI Shortcut 1.0.8 открывает Проводник

| Установленный APK | Подтверждение пользователя | Домашняя папка |
| --- | --- | --- |
| [![Проверенная подпись](media/orbita-dec26-69-apk-documents-review.webp)](media/orbita-dec26-69-apk-documents-review.webp) | [![Выбор пользователя](media/orbita-dec26-69-apk-documents-permission.webp)](media/orbita-dec26-69-apk-documents-permission.webp) | [![Проводник](media/orbita-dec26-69-apk-documents-files.webp)](media/orbita-dec26-69-apk-documents-files.webp) |

26 декабря 2026 года на телефоне 69o в QEMU x86-64 браузер получил
152 813 байт оригинального выпуска. Проверены подписи Android v2/v3
на хосте и v2 в самом госте. После установки виртуальный телефон
запустили повторно с тем же диском без сетевого адаптера. Код DEX
вызвал DocumentsContract. После отдельного нажатия **Открыть**
появился системный Проводник Orbita. Сравнение двух кадров 480 × 1040
с прямым запуском из дока выявило различия только в строке состояния
с часами и индикатором сети. Копии APK в загрузках и каталоге приложений
побайтно совпали с исходным файлом. Получены `DOCUMENTS_SIGNATURE_V2_V3_PASS`
и `X86_64_APK_DOCUMENTS_CONTRACT_PASS`.

### Адаптивный значок DocumentsUI Shortcut

| Рабочий стол | Карточка приложения |
| --- | --- |
| [![Ярлык с папкой](media/orbita-dec26-69-apk-adaptive-launcher.webp)](media/orbita-dec26-69-apk-adaptive-launcher.webp) | [![Карточка с папкой](media/orbita-dec26-69-apk-adaptive-review.webp)](media/orbita-dec26-69-apk-adaptive-review.webp) |

В повторном прогоне на 69p в обоих местах видна синяя иконка из ресурсов
самого APK. Метка APK в правом нижнем углу отличает ярлык Android от
встроенного Проводника в доке. После запуска вторая проверка завершилась
`X86_64_APK_DOCUMENTS_CONTRACT_PASS`. При попиксельном сравнении кадров
Проводника все отличия остались внутри строки состояния, на высоте
от 16 до 33 пикселей включительно.
