# Какие APK видны Android-приложению

Пример [«Приложения»](../crates/orbita-apk/tests/catalog/Catalog.apk)
вызывает `getPackageManager().getInstalledPackages(0)`. По умолчанию
он видит только собственный пакет. [Исходный код](../crates/orbita-apk/tests/catalog/CatalogActivity.java)
использует стандартные классы Android, системный список и надписи в окне Activity.

## Проверка видимости

1. В текущем профиле установите другое поддерживаемое Android-приложение.
2. Установите и откройте `Catalog.apk`. Установка и запуск требуют
   отдельных нажатий. Только при открытии появится системный запрос.
3. Выберите **Не разрешать**. В списке останется одна запись с ID
   `dev.orbita.catalog`. Кнопка «Следующее» снова покажет её.
4. Закройте приложение и откройте его повторно. Нажмите **Разрешить**.
   Кнопкой «Следующее» можно просмотреть названия, версии и ID
   остальных APK этого профиля. Сведения доступны на один запуск.

Вопрос появляется только у пакета, который объявляет
`android.permission.QUERY_ALL_PACKAGES` и содержит вызов
`getInstalledPackages` в проверенном коде DEX. Запрос привязан
к текущему файлу получателя. Блокировка и потеря фокуса закрывают
незавершённый запрос. Подмена файла прерывает передачу.

После подтверждения оболочка читает название на языке системы, ID
и версию из сведений о ярлыке. Она обрабатывает по одному пакету за
кадр и перед запуском сверяет версии файлов. Возвращается один
снимок списка объёмом до 24 записей, включая само приложение.
В снимок не входят открытые файлы, настройки приложений, ключи
или содержимое APK. Установки и удаления во время работы Activity
будут видны при следующем открытии. Уже переданные приложению данные
нельзя отозвать задним числом.

| Вызов или поле | Поддержка |
| --- | --- |
| `getPackageManager()` | Менеджер видимых приложений текущего профиля |
| `getPackageArchiveInfo(path, 0)` | Данные [выбранного APK](apk-archive.md) только в обработчике результата выбора |
| `getInstalledPackages(0)` | Чтение списка через `List.size` и `List.get` |
| `PackageInfo` | `packageName`, `versionName`, `versionCode` и `applicationInfo` |
| `ApplicationInfo` | `packageName`, `loadLabel`, `PackageManager.getApplicationLabel`, `dataDir` и `sourceDir` своего пакета |
| `canRequestPackageInstalls()` | Возвращает `false`. Создание установочной сессии из APK недоступно. |

Поле `ApplicationInfo.dataDir` содержит имя
[личного каталога](apk-native.md#каталог-данных-текущего-приложения)
при вызове `Context.getApplicationInfo()` и при запросе собственного
пакета через менеджер. Для других видимых записей и выбранного
внешнего архива поле равно `null`, даже если ID в архиве совпадает с ID
запущенной программы. Передача списка не даёт прав чтения и записи.

Поле `ApplicationInfo.sourceDir` и метод `Context.getPackageCodePath()`
дают один и тот же [путь к установленному APK](apk-native.md#чтение-собственного-apk).
Для чужой записи, выбранного внешнего архива или отозванной версии поле
равно `null`. Просмотр списка приложений не открывает их файлы.

Этот API нужен в том числе [App Updater](apk-updater-gallery.md).
Для его запуска ещё требуются другие возможности DEX, Android UI,
планировщика и доставка статуса `PackageInstaller`. [Courier](apk-archive.md#session)
поддерживает отдельную сессию установки. Проверка списка через Catalog
не означает, что сторонний менеджер уже работает.

## Повторить проверку

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --catalog --out target/Catalog.apk
cargo test --locked -p orbita-apk --features storage package_manager
cargo test --locked -p orbita-ui --lib package_list_consent
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-catalog.py --download --out target/apk-catalog \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

Сценарий начинает с временного диска и проверенного исходного
[Hello World Self-Aware](apk-release.md). Сначала в системе
устанавливается этот APK. Затем из браузера телефона устанавливается
Catalog. Выдача разрешения должна показать обе записи и сохранить
исходные байты обоих пакетов. Для проверки без внешней сети вместо
`--download` передайте `--apk FILE --apksig JAR` из проверки
Hello World Self-Aware. Ни один APK не исполняется на хосте.

### Результат в гостевой системе

| Системный запрос | Собственная запись | Второй установленный APK |
| --- | --- | --- |
| [![Согласие](media/orbita-dec26-69-apk-catalog-permission.webp)](media/orbita-dec26-69-apk-catalog-permission.webp) | [![Catalog](media/orbita-dec26-69-apk-catalog-owner.webp)](media/orbita-dec26-69-apk-catalog-owner.webp) | [![Hello World Self-Aware](media/orbita-dec26-69-apk-catalog-other.webp)](media/orbita-dec26-69-apk-catalog-other.webp) |

26 декабря 2026 года на телефоне 69n в QEMU x86-64 после
подтверждения Catalog увидел две записи. Кнопка переключила
`dev.orbita.catalog` версии 1.0 на `com.appliberated.helloworldselfaware`
версии 1.1.0 и обратно. Для второго приложения в этом прогоне
вместо локализованного названия выведен ID. Сценарий сравнил байты
установленных APK с исходными файлами и проверил, что браузер
выполнил единственный запрос `/catalog.apk`. Получен
`X86_64_APK_PACKAGE_MANAGER_PASS`.

### Имя из ресурсов приложения

На телефоне 69o тот же сценарий повторён с чтением ресурсов ярлыка.
Во второй записи теперь отображается **Hello World Self-Aware**,
а ниже остаются ID, версия и номер сборки. Повторная проверка
завершилась с `X86_64_APK_PACKAGE_MANAGER_PASS`.

[![Вторая запись с названием из ресурсов](media/orbita-dec26-69-apk-catalog-label.webp)](media/orbita-dec26-69-apk-catalog-label.webp)
