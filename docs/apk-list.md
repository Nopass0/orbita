# Списки и выбор строки в Android-приложениях

В `ListActivity` Java-приложение передаёт названия через
`ArrayAdapter<String>`. Orbita создаёт обычные области нажатия в
границах Android-карточки. Вытянутый список прокручивается пальцем,
колесом или ползунком. Над ним остаётся заголовок, если под заголовком
помещаются две строки. При меньшей высоте прокручивается весь экран.

```mermaid
flowchart TD
    A[AndroidManifest и classes.dex] --> B[Сверить ListActivity и обработчик]
    B --> C[Проверить неизменяемый массив строк]
    C --> D[Отдельные решения об установке и запуске]
    D --> E[Вызов onCreate и setListAdapter]
    E --> F[Строки в пределах видимой части экрана]
    F --> G{Жест}
    G -->|Вертикальное движение| H[Прокрутить без выбора]
    G -->|Касание| I[Передать номер в onListItemClick]
    H --> F
    I --> K{Обработчик завершён}
    K -->|Да| L[Обновить видимые значения]
    K -->|Ошибка| N[Отменить изменения события]
```

[Разбор литералов](../crates/orbita-apk/src/dex/read/arrays.rs) принимает
только полную однократную инициализацию `static final String[]`.
Обращения к другим объектам, переходы и вызовы во время такой
инициализации отклоняются. Код классов при проверке архива не исполняется.
Одна программа содержит до четырёх таких массивов. Всего в Activity
может быть до 48 объектов, включая созданные строки и контейнеры.

[Адаптер](../crates/orbita-apk/src/activity/list.rs) поддерживает
`android.R.layout.simple_list_item_1` и один `ListView`
с `android.R.id.list`, последний в вертикальной разметке, или стандартный
список без заданной разметки. Обработчик получает `ListView`, текущий
`View` и позицию с нуля. В этом варианте DEX нельзя читать последний
аргумент `long id`. Пользовательские адаптеры, `RecyclerView` и
динамическая подмена массива пока недоступны. Варианты одиночного
и множественного выбора, `GridView`, `Spinner` и подсказки при наборе
разобраны в [описании элементов выбора](apk-controls.md).

В [оформлении приложений](../assets/apps/packages/v1/style.css)
`--android-list-row-height` задаёт высоту строки от 44 до 72 пикселей.
Выделение и отметка меняются вместе с системной темой. Движение
пальца отменяет начатый выбор даже при отпускании над другой строкой.

## Собственный тест

[Transit](../crates/orbita-apk/tests/transit/TransitActivity.java)
предлагает 30 остановок вымышленного маршрута. Выбор первой показывает
`№ 1 · Marina`. Последняя строка меняет заголовок на `№ 30 · Lighthouse`.
В английской локали заголовок формируется без символа номера.
В тесте телефона 480×1040 проверены выбор первой и последней строк,
два движения для прокрутки и отдельное касание закреплённого заголовка.

```sh
cargo test --locked -p orbita-apk --features storage --lib
cargo test --locked -p orbita-ui --lib android_list
python3 scripts/build-android-example.py --tools "$SDK" --transit --out target/Transit.apk
python3 scripts/build-android-example.py --tools "$SDK" --transit \
  --verify-only --out crates/orbita-apk/tests/transit/Transit.apk
```

## Пример из стороннего проекта

Взяты [исходные файлы ListViewDemo](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection/List/app/src/main)
из проекта CommonsWare, LLC, © 2008–2012. В
[Java-классе](https://github.com/commonsguy/cw-omnibus/blob/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection/List/app/src/main/java/com/commonsware/android/list/ListViewDemo.java)
указана [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
Эта проверка относится к собственной сборке сторонних исходников.
В [проверке опубликованного APK](apk-release.md) используется другая программа.

[Сценарий](../scripts/qemu-apk-commons.py) сверяет длины и SHA-256 восьми
файлов из указанной ревизии, а также четырёх [инструментов SDK](apk.md).
Временная сборка использует неизменённые Java-класс, манифест и ресурсы,
без Gradle и без процессоров аннотаций. AAPT2 собирает ресурсы,
`javac -proc:none` и D8 создают один DEX для API 14. Google apksig
подписывает архив временным ключом и проверяет схемы v1 и v2.
Приложение не устанавливается на хост. Ключ и APK остаются только
во временном каталоге на время выполнения сценария.

В вариантах с локальными исходниками и `--download` на OpenJDK 21.0.13
получен `APK_COMMONS_BUILD_PASS`. Из-за временного ключа подписи архивов
различаются. Совпали SHA-256 внутренних файлов.

| Файл | SHA-256 |
|---|---|
| `AndroidManifest.xml` | `0f1854b955a0648eade94b91d6787e3da5db1832443520e4c628389813a6ef73` |
| `classes.dex` | `b1f4380534d65bacb5690e5bf6492c57de74f88660ad1b351ea02b07f9749119` |
| `resources.arsc` | `e49c2b375930853ba2d9a4f38b72c2dbd8b725597d5969ad09202d57c9364902` |
| `res/layout/main.xml` | `02676687ae8f6289ffb890f66b01cc071567b12cef586ef603c02f89a7b8c350` |

`SDK` содержит AAPT2, `android.jar`, `r8.jar` и `apksig.jar`.
`SOURCE` указывает на `Selection/List/app/src/main`. Вместо
`--source "$SOURCE"` можно явно передать `--download` для получения
исходных файлов с GitHub. Первый вызов только собирает архив.

```sh
python3 -B scripts/qemu-apk-commons.py --tools "$SDK" --source "$SOURCE" \
  --verify-only --out target/commons-check
cargo build --release --locked -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-commons.py --tools "$SDK" --source "$SOURCE" \
  --efi "$PHONE_EFI" --out target/commons-phone
python3 -B scripts/qemu-apk-commons.py --tools "$SDK" --source "$SOURCE" \
  --arm --image "$ARM_IMAGE" --out target/commons-arm
```

Каждая машина получает новый том OrbitaFS, работает без сети и требует
явных нажатий для установки и открытия. Сценарий сверяет содержимое
заголовка по изменению пикселей, проверяет прокрутку и совпадение
байтов APK до и после запуска. Конкретные подписи проверяются по кадрам.


## Проверка в QEMU

На ARM64 в QEMU virt, два Cortex-A72, 384 МиБ ОЗУ, VirtIO 480×1040
получен `ARM64_APK_COMMONS_PASS`. В первоначальном состоянии заголовок
пуст. После касания первой строки он содержит `lorem`, после движения
пальца к концу списка сохраняет это значение. Отдельное нажатие на
нижнюю строку меняет заголовок на `purus`. Копия в каталоге приложений и
исходный файл побайтно совпали после выполнения. Сеть отсутствовала.
На телефоне UEFI x86-64 с двумя виртуальными процессорами и экраном
480×1040 тот же сценарий завершился `X86_64_APK_COMMONS_PASS`.
Получены те же четыре SHA-256 содержимого архива, что и в таблице.

![Выбор последней строки в ListViewDemo на ARM64](media/orbita-dec24-63-apk-commons.webp)

Проверка [Transit](apk-state.md) дополнительно охватывает загрузку из
браузера и восстановление выбора после выключения виртуальной машины.
