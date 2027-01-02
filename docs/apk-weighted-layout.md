# Адаптация Android-разметки к окну Orbita

[Gauge](../crates/orbita-apk/tests/gauge/Gauge.apk) показывает число,
горизонтальную шкалу, кнопку и подпись. В [исходной разметке](../crates/orbita-apk/tests/gauge/res/layout/column.xml)
заданы два пустых промежутка с разным весом. На высоком экране второй
получает вдвое больше места. На низком или узком экране текст переносится,
промежутки сокращаются до нуля, а содержимое при необходимости прокручивается.
В начале видно **42%** и 420 из 1000 делений. Нажатие **Mark complete**
передаётся [обработчику APK](../crates/orbita-apk/tests/gauge/GaugeActivity.java).
Он выводит **100%** и заполняет шкалу.

```mermaid
flowchart TD
    A["Манифест и ресурсы APK"] --> B["Проверка XML и классов элементов"]
    B --> C["Измерить текст, кнопки и отступы"]
    C --> D{"Свободное место по высоте?"}
    D -->|Есть| E["Разделить по весам View и Space"]
    D -->|Нет| F["Уменьшить интервалы и включить прокрутку"]
    E --> G["Отрисовать содержимое окна Orbita"]
    F --> G
    G -->|Нажатие на кнопку| H["Проверенный метод DEX"]
    H -->|Изменились текст или шкала| C
```

## Правила разметки

* Для `View` и `Space` поддерживается роль пустого промежутка в корневом
  вертикальном `LinearLayout` высотой `match_parent`. Высота промежутка
  равна `0dp`. Вес `layout_weight` конечный, от 1/65536 до 1024.
  Допустимая ширина от 0 до 1024 dp, `match_parent` или `wrap_content`.
  Промежуток не получает нажатия и не может иметь идентификатор,
  обработчик, рисунок, фоновый цвет или собственную подпись.
* `TextView` со значением `wrap_content` по ширине наследует горизонтальное
  выравнивание колонки, если не задал его сам. Явные `textStyle="normal"`
  и `textStyle="bold"` меняют шрифт и размеры строк. В XML и при вызове
  `setTextSize` диапазон размеров текста составляет 10–96 для `TextView`
  и 10–42 для подписей элементов управления.
* [Горизонтальная шкала](apk-controls.md#ползунок-и-индикатор)
  принимает `?android:attr/progressBarStyleHorizontal` и известные
  системные стили `Widget.*.ProgressBar.Horizontal`. Проверяются
  позиция специального атрибута `style`, его тип, пространство
  имён и код ресурса. Неподдерживаемый стиль не даёт создать шкалу.
* `android:theme` из `activity` имеет приоритет над одноимённым параметром
  `application`. Псевдоним использует тему целевой Activity. Поддерживаются
  прямые темы Holo, Holo.Light, Holo.Light.DarkActionBar, Material,
  Material.NoActionBar, Material.Light, Material.Light.DarkActionBar
  и Material.Light.NoActionBar. Для неизвестной темы из манифеста остаётся
  системная палитра. Цвета приложения ограничены областью содержимого.
  Предупреждения, кнопки доступа и навигация всегда оформляются системой.
  О других вариантах выбора темы см. [Темы окна](apk-window.md).

## Значок приложения

[Значок Gauge](../crates/orbita-apk/tests/gauge/res/drawable/meter.xml)
состоит из трёх цветных контуров Android VectorDrawable. При проверке
пакета и при чтении установленного ярлыка используется один разборщик.
Оболочка растеризует проверенные контуры в изображение 96 × 96,
сохраняя прозрачность. Поддерживаются статические `path` с `pathData`,
цветом заливки или ссылкой на локальный цвет, `fillAlpha` и `fillType`.
Применяются ограничения в 32 контура, 8192 байта данных путей суммарно
и 16 КиБ на документ. Содержимое APK не может добавлять произвольную
разметку, сетевые ссылки или скрипты. При неподдерживаемом рисунке
система использует запасной значок. Вложенные группы, анимация контуров,
градиенты и преобразования координат пока не поддерживаются.

## Проверка

Из корня репозитория выполните команды с уже подписанным примером.

```sh
cargo test --locked -p orbita-apk --features startup-probe --lib -- \
  resources::layout resources::table::icon resources::table::styles \
  manifest::tests::activity_theme activity::meter
cargo test --locked -p orbita-ui --features test-kit --lib -- \
  android_gauge android_vector_launcher reviewed_and_installed_android_tiles
```

Для повторной сборки примера используйте
`python3 scripts/build-android-example.py --gauge --tools /путь/к/инструментам`.
При пересборке создаётся новый тестовый ключ.

Отдельные тесты читают только метаданные и ресурсы оригинального
`app.lightmeter` 1.0, без выполнения его кода на хосте. Файл поставляется
отдельно. Проверенный SHA-256 составляет
`e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861`.

```sh
export ORBITA_LIGHT_METER_APK=/path/to/LightMeter.apk
cargo test --locked -p orbita-apk --features startup-probe --lib -- \
  public_light_meter_is_read_as_data_only --ignored
cargo test --locked -p orbita-ui --features test-kit --lib -- \
  android_light_meter_vector_reads_launcher_art_only --ignored
```
