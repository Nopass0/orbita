# Ярлыки и выбор из списка в Android-приложениях

## Открыть установленное приложение

После [установки](apk.md) найдите приложение по имени в системном поиске
или по идентификатору пакета. Слова `apk` и `android` также находят ярлыки.
На ПК они доступны в сетке меню и в списке. На телефоне первые приложения
занимают свободные ячейки под основными значками. Если места нет, пользуйтесь
поиском. Перестановка основных приложений и дока сохраняется независимо.

Одна и та же метка **APK** появляется на всех импортированных ярлыках.
Коснитесь ярлыка, сверьте идентификатор в карточке и нажмите **Открыть**.
Название и картинку задаёт сам APK. Они не подтверждают личность автора.
Настройки, файлы и приложения берутся только из текущего профиля.

```mermaid
flowchart TD
    A[Изменился том или язык] --> B[Каталог профиля]
    B --> C[Имя пакета и версия файла]
    C -->|Файл изменился| D[Манифест и таблица ресурсов]
    C -->|Без изменений| E[Повторно использовать ярлык]
    D --> F[Имя и PNG либо первая буква]
    F --> G[Метка APK и поиск]
    E --> G
    G -->|Нажатие| H{Та же версия файла}
    H -->|Нет| B
    H -->|Да| J[Карточка приложения]
    J -->|Открыть| K[Сверить установленную копию и выполнить onCreate]
```

[Каталог](../crates/orbita-ui/src/shell/android_menu.rs) проверяет
до 24 имён. Неизменившиеся значки повторно не декодируются. За кадр
читаются ресурсы максимум одного нового ярлыка, без загрузки DEX.
При смене языка названия выбираются заново. В [таблице ресурсов](../crates/orbita-apk/src/resources/table/icon.rs)
подходит простая PNG-картинка `drawable` или `mipmap` ближайшей к 320 dpi
плотности. Пределы составляют 160 КиБ и 256×256 пикселей.
[Адаптивный значок](apk-execution.md) может состоять из сплошного фона
и растрового переднего плана. Для неподдерживаемого XML используется
обычная версия PNG. Девятиполосные растровые изображения и ссылки на
темы не разворачиваются. Если картинка недоступна, остаётся буква
на подложке системного цвета.

Для меню в [HTML v1](../assets/shell/v1/layout.html) оставьте
`data-action="packages"` внутри `nav id="launcher"`.
В [CSS](../assets/shell/v1/style.css) `--launcher-apks: 0` скрывает
ярлыки из поиска и меню. Значение `1` включает их. Параметр
`--phone-apk-rows` задаёт до трёх дополнительных рядов на экране
телефона. По умолчанию доступен один. Значение `0` убирает значки
с домашнего экрана, сохраняя поиск. Уменьшать размеры штатных кнопок
или сдвигать док для размещения дополнительных приложений не требуется.

На Orbita Phone ARM64 с двумя процессорами и памятью 384 МиБ проверен
[опубликованный APK](apk-release.md) Hello World Self-Aware. После
холодного запуска с отключённой сетевой картой исходная и установленная
копии совпали. Касание ярлыка показало карточку приложения. После нажатия
«Открыть» появились четыре строки из DEX. Короткое нажатие оставило
подпись на месте, удержание показало временное сообщение приложения.
Получены `ARM64_APK_HOME_ICON_PASS` и `ARM64_APK_WEB_RELEASE_PASS`.

| Имя и PNG из APK | Повторная проверка перед открытием |
|---|---|
| ![APK на домашнем экране](media/orbita-dec24-64-apk-home.webp) | ![Карточка перед запуском](media/orbita-dec24-64-apk-home-review.webp) |

## Элементы выбора

В [примере «Места»](../crates/orbita-apk/tests/picker/PickerActivity.java)
введите `so`. Появятся Sofia, South Pier и South Park. Выберите название,
откройте выпадающий список, коснитесь другого названия или ячейки сетки.
Каждое действие обновляет заголовок из DEX. Для проверки на рабочем столе
измените ширину окна. Число столбцов подстраивается под доступное место.

| Элемент | Обработка |
|---|---|
| `ListView` | Простая строка, одиночный или множественный выбор. Режим `choiceMode` должен соответствовать макету элемента адаптера |
| `Spinner` | При создании выбран первый элемент, пока приложение не задаст другой через `setSelection`. Выбор другой строки вызывает `onItemSelected`. Нажатие назад закрывает меню без изменения значения |
| `AutoCompleteTextView` | После `completionThreshold` символов по правилам UTF-16 фильтрует названия по началу строки или слова без учёта регистра. Касание подсказки заменяет значение поля |
| `GridView` | Обычный `TextView`, до шести столбцов, `auto_fit`, ширина, вертикальный и горизонтальный интервалы. Касание передаёт исходный номер элемента в `onItemClick` |
| `TextWatcher` | У самой Activity должны быть три метода интерфейса. Обработчик назначается полю явно. Виджет передаёт только собственное допустимое изменение |

Перед вводом учитывайте, что приложение с `TextWatcher` видит текст уже
при наборе. Не вводите пароли и другие личные данные. [Проверка события](../crates/orbita-apk/src/activity/watchers.rs)
определяет изменённый диапазон, учитывая пары UTF-16. Методы
`beforeTextChanged`, `onTextChanged` и `afterTextChanged` вместе
получают до 1024 инструкций и 16 КиБ для строковых операций.
Обработчик может обновить текст подписи. Запись настроек, переходы
между экранами, замена активного поля, взаимодействие с буфером обмена
и создание подсказок Toast в этом событии запрещены. При ошибке
изменения события отбрасываются.

[Адаптер](../crates/orbita-apk/src/activity/list.rs) берёт названия из
неизменяемого массива строк DEX. Все строки входят в общий предел
48 объектов на Activity. Допускается до четырёх адаптеров за событие.
[Разметка XML](../crates/orbita-apk/tests/picker/res/layout/main.xml)
определяет размещение, [системное оформление](../assets/apps/packages/v1/style.css)
задаёт высоту строк и полей, скругление и отступы. Полного Android UI,
кастомных адаптеров, динамического изменения массива, составных подсказок,
произвольных View, WebView, Android IME и системных данных автозаполнения нет.

<a id="spinner-listener"></a>
### Отдельный обработчик у каждого списка

[Switchboard](../crates/orbita-apk/tests/switchboard/SwitchboardActivity.java)
создаёт два адаптера с разными обработчиками. Откройте первый список
и выберите Seoul, затем во втором выберите Noon. Повторите с Lima и Dawn.
Над каждым списком отдельный `TextView`. Он меняется только по вызову
`onItemSelected` из DEX. В [Plant Light](apk-sensors.md#plant-light)
обработчики меняют тип освещения и вид растения.

[Проверка классов](../crates/orbita-apk/src/dex/read/classes/selection.rs)
распознаёт статический абстрактный класс без полей с пустым
`onNothingSelected`. Для частного конструктора D8 может добавить
делегирующий конструктор. Проверяются его тело и нулевой аргумент.
Также поддерживается обработчик самой Activity.

* `getCount` и `getSelectedItemPosition` возвращают размер и индекс
  из состояния конкретного виджета. `setSelection(int)` и
  `setSelection(int, boolean)` проверяют индекс и владельца строки.
  Второй вариант принимает флаг анимации. Отдельный эффект для этого
  флага пока не реализован.
* До первой раскладки приложение может установить исходный выбор.
  При изменении в запущенной Activity вызовы для одного списка за один
  проход объединяются. Они делят лимит работы с вызвавшим их методом.
  Изменение программой не даёт права действовать от имени пользователя.
* [Гостевая проверка](../scripts/qemu-apk-switchboard.py) сопоставляет
  подписи, выбранные значения, все варианты открытого меню, записи
  вызовов и исходный подписанный файл. Для двух гостей используются
  одинаковые критерии.

```sh
python3 scripts/qemu-apk-switchboard.py --arm --out target/spinner-arm
python3 scripts/qemu-apk-switchboard.py --out target/spinner-x86
```

## Ползунок и индикатор

[Уровни](../crates/orbita-apk/tests/levels/LevelsActivity.java) используют
`SeekBar` и горизонтальную шкалу `ProgressBar`. Перетащите ползунок,
коснитесь свободной точки шкалы, затем нажмите «Лимит 10» и «Сбросить».
Подпись меняется в `onProgressChanged`. Флаг `fromUser` отличает жест
от программной смены значения. Индикатор доступен только для чтения.

[Исполнитель](../crates/orbita-apk/src/activity/meter.rs) проверяет
методы `onStartTrackingTouch`, `onProgressChanged` и `onStopTrackingTouch`.
Все вызовы одного события используют общий лимит инструкций. Неудачное
действие не публикует частичного изменения. [Системный ползунок](../crates/orbita-ui/src/apps/packages/android/runner/meter.rs)
учитывает акцент, захват указателя, вертикальную прокрутку и режим
ограничения анимаций. В приложение передаётся целое значение от 0 до
`max`, где верхний предел может достигать 65 535. Координаты указателя
остаются в оболочке. Для краткой подписи слева в горизонтальном ряду
поддерживается ограничение ширины в `ems`. Неопределённый ход операции,
несколько индикаторов внутри одной шкалы и пользовательские графические
оформления Android не поддерживаются.

## Группа вариантов и кнопка с двумя подписями

В [приложении «Опрос»](../crates/orbita-apk/tests/survey/SurveyActivity.java)
выберите другой вариант. Повторное касание выбранной строки сохраняет
значение и счётчик изменений. Переключатель запрещает или разрешает
очистку. При сбросе восстанавливается начальный вариант.

`RadioGroup` содержит вертикальный ряд `RadioButton` с уникальными
идентификаторами. Связь между родителем и выбором проверяется при
чтении XML и при вызове метода `check`. Значение можно получить через
`getCheckedRadioButtonId` или очистить через `clearCheck`. Изменение
получает `RadioGroup.OnCheckedChangeListener`. Для кнопок внутри группы
отдельные слушатели `CompoundButton` пока недоступны. У самостоятельной
`ToggleButton` доступен `CompoundButton.OnCheckedChangeListener`.
Текст берётся из `textOn` и `textOff` выбранного языка либо из
стандартной пары `ON` и `OFF`.

## Как проверить

Используйте [набор инструментов Android SDK](apk.md) и отдельный
каталог для каждого результата. Первая команда собирает собственный пример.
Вторая сверяет подпись уже включённого файла.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --picker --out target/Places.apk
python3 -B scripts/build-android-example.py --tools "$SDK" --picker \
  --out crates/orbita-apk/tests/picker/Picker.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$SDK" --levels --out target/Levels.apk
python3 -B scripts/build-android-example.py --tools "$SDK" --levels \
  --out crates/orbita-apk/tests/levels/Levels.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$SDK" --survey --out target/Survey.apk
python3 -B scripts/build-android-example.py --tools "$SDK" --survey \
  --out crates/orbita-apk/tests/survey/Survey.apk --verify-only
cargo test --locked -p orbita-apk --features storage --lib
cargo test --locked -p orbita-ui --lib -- android launcher
```

В [наборе проверок](../scripts/qemu-apk-adapters.py) используются
исходники [CommonsWare, LLC, Selection](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection)
с лицензией [Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0).
Ревизия и SDK совпадают с [проверкой ListViewDemo](apk-list.md).
Сценарий проверяет длину и SHA-256 каждого файла, собирает приложение
без изменений с помощью AAPT2, `javac -proc:none` и D8, создаёт
временную подпись и проверяет схемы v1 и v2. Исходники и APK
сторонних приложений не входят в образ. Данные приложения остаются
на временном диске. В QEMU при этих испытаниях нет сетевой карты.
На хосте сторонние программы не запускаются.

`SDK` содержит локальные SDK-инструменты. `TREE` указывает на каталог
`Selection` указанной ревизии. Вместо `--source` можно явно передать
`--download` для получения только зафиксированных файлов с GitHub.
Ключ `--verify-only` завершает проверку до запуска QEMU.
Для UEFI замените `--arm --cpus 2 --image "$ARM_IMAGE"` на
`--efi "$PHONE_EFI"`.

```sh
cargo build --release --locked -p orbita-build --example gui_workflow_disk
for demo in AutoComplete Checklist Spinner Grid
do
    python3 -B scripts/qemu-apk-adapters.py --tools "$SDK" --demo "$demo" \
      --source "$TREE/$demo/app/src/main" --arm --cpus 2 --image "$ARM_IMAGE" \
      --out "target/adapters-$demo"
done
python3 -B scripts/qemu-apk-web.py --arm --cpus 2 --image "$ARM_IMAGE" \
  --home-icon --out target/apk-home
```

В последней команде [сценарий загрузки](apk-state.md) использует
локальный HTTP-сервер для первого запуска, затем загружает телефон
без сетевой карты и открывает приложение с домашнего экрана.

На сборке 64p для ARM64 QEMU с двумя Cortex-A72, 384 МиБ ОЗУ
и дисплеем VirtIO 480×1040 прошли все четыре сценария. Ни один из них
не требует настройки приложения по имени пакета.

| Проверка | Наблюдаемый результат |
|---|---|
| `ARM64_APK_AUTOCOMPLETE_PASS` | Ввод `lo` ещё не показывает список. После `lor` появляется `lorem`. Касание подставляет слово и обновляет заголовок через `TextWatcher` |
| `ARM64_APK_SPINNER_PASS` | Переход с `lorem` на `ipsum` меняет подпись и выделение. Повторное открытие и возврат сохраняют значение |
| `ARM64_APK_CHECKLIST_PASS` | После выбора двух строк снятие первой отметки, прокрутка и возврат сохраняют вторую |
| `ARM64_APK_GRID_PASS` | Касания в первом и третьем столбцах, затем во втором ряду меняют заголовок на `lorem`, `dolor` и `amet` |

| Подсказка | Выпадающий список | Несколько отметок | Выбор ячейки |
|---|---|---|---|
| ![Ввод lor](media/orbita-dec24-64-apk-suggestion.webp) | ![Выбран ipsum](media/orbita-dec24-64-apk-spinner.webp) | ![Две отметки](media/orbita-dec24-64-apk-checklist.webp) | ![Заголовок amet](media/orbita-dec24-64-apk-grid.webp) |

### Проверка ползунка стороннего приложения

Исходники [WidgetCatalog/SeekBar](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/WidgetCatalog/SeekBar)
получены из той же ревизии CommonsWare по Apache 2.0. Для сборки его
манифесту нужен системный стиль `Theme.Material`. При линковке AAPT2
читает таблицу ресурсов из [Android 5.1.1_r9 в Maven Central](https://repo.maven.apache.org/maven2/org/robolectric/android-all/5.1.1_r9-robolectric-r2/android-all-5.1.1_r9-robolectric-r2.jar).
Сохраните этот файл как `$SDK/android-all.jar`. Дополнительный файл
не входит в classpath компилятора, в APK и в гостевую систему.

| Артефакт | SHA-256 |
|---|---|
| Платформа для AAPT2, 57 432 352 байта | `edced221f686f89ad592b3354bb7fbfeca8537268298cc0d8a2b0b62e740316a` |
| DEX сторонней программы | `2f2acbc36baebf213ef8c1b65b602ca52276b3eb1b6f04e64bce6b8cfa3dc0fb` |
| Таблица ресурсов сторонней программы | `45d7b36ea3e101fb510f90e483c3cccad47d372ad413cc5435d95c35ff49eedd` |
| [Собственное приложение Уровни](../crates/orbita-apk/tests/levels/Levels.apk) | `0ff1d8ee4342e1c16407a6814af294d429858d363eda76f829c5dad55216a04b` |

```sh
python3 -B scripts/qemu-apk-adapters.py --tools "$SDK" --demo SeekBar \
  --source "$TREE/../WidgetCatalog/SeekBar/app/src/main" --resources "$SDK/android-all.jar" \
  --arm --cpus 2 --image "$ARM_IMAGE" --out target/apk-seekbar
```

### Проверка групп выбора

Сценарии [RadioButton](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Basic/RadioButton)
и [ToggleButton](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Basic/ToggleButton)
используют ту же ревизию исходников CommonsWare и Android SDK.
Дополнительный архив Android 5.1 не требуется.

```sh
for demo in RadioButton ToggleButton
do
    python3 -B scripts/qemu-apk-adapters.py --tools "$SDK" --demo "$demo" \
      --source "$TREE/../Basic/$demo/app/src/main" --arm --cpus 2 --image "$ARM_IMAGE" \
      --out "target/adapters-$demo"
done
```

| Артефакт | SHA-256 |
|---|---|
| DEX RadioButtonDemo | `4cb13efdfd47d633aeabe2c60afb08538ebf2dd3b4984c0bdcb327ebcc5a9b3a` |
| DEX ToggleButtonDemo | `2909f0995ce375f8826827801370386dae2f578d1bdad28eed412a42b2238db4` |
| [Собственное приложение Опрос](../crates/orbita-apk/tests/survey/Survey.apk) | `d17f95aad62321be1772cca13eff50eb0c77318445d070e46c9509f8d31382f4` |


### Проверка выбора и перемещения

В QEMU virt на ARM64 с двумя Cortex-A72 и 384 МиБ проверены три
неизменённых примера CommonsWare. Для каждого использовались отдельный
чистый том и запуск без сетевой карты. На сборке 64a в RadioButtonDemo
выбраны сначала Rock, затем Paper. Повторное нажатие сохранило выбор.
В ToggleButtonDemo проверено переключение в обе стороны. В SeekBarDemo
на 65p проверены выбор середины, перемещение к максимуму и минимуму.
Поле `ems` резервирует место под цифры отдельно от отступов, поэтому
число 50 сохраняет оба знака.

| RadioButton | ToggleButton | SeekBar |
|---|---|---|
| ![Выбран Paper](media/orbita-dec24-65-apk-radio.webp) | ![Включённый переключатель](media/orbita-dec24-65-apk-toggle.webp) | ![Значение 50 в SeekBarDemo](media/orbita-dec24-65-apk-seek.webp) |
