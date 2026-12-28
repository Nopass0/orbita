# Открытие и выполнение небольших Android-приложений

Проверки проводились на [поддерживаемом профиле Android](apk.md) внутри
Orbita Phone. APK открывается по явному действию пользователя.
Манифест и подписи на карточке не дают приложению системных прав.

## От значка к Activity

Приложение может выставить ярлык через `activity-alias`. Установщик
показывает имя и целевую Activity. Допустим только включённый и явно
экспортированный псевдоним с фильтром MAIN и LAUNCHER. Его цель должна
быть уже объявленной, включённой и экспортированной Activity этого APK.
Требования разрешений, совпадения имён и цепочки псевдонимов отвергаются.
[Проверка](../crates/orbita-apk/src/manifest/tests.rs) не меняет правила
[перехода между приватными Activity](apk-state.md) через Intent.

```mermaid
flowchart TD
    File[Снимок APK] --> Manifest[Декодирование AndroidManifest.xml]
    Manifest --> Alias[Псевдоним LAUNCHER]
    Alias --> Checks{Проверяемая цель}
    Checks -->|Нет| Status[Причина отказа]
    Checks -->|Да| Review[Значок, приложение и источник]
    Review --> Consent{Явное подтверждение}
    Consent -->|Есть| Changed{Снимок всё ещё совпадает}
    Changed -->|Нет| Status
    Changed -->|Да| Screen[Целевая Activity]
    Screen --> Click[Имя обработчика в ресурсах XML]
    Click --> Method[Публичный метод текущей Activity]
    Method --> Draw[Публикация после успешного события]
```

Контрольная сборка [Counter-alias.apk](../crates/orbita-apk/tests/counter/Counter-alias.apk)
использует прежний класс Counter. У самой Activity фильтра запуска нет.
В [манифесте](../crates/orbita-apk/tests/counter/AliasManifest.xml)
один псевдоним выключен, второй открывает счётчик. На ARM64 65p проверены
загрузка в браузере, явная установка, последовательность 20 → 27 → 24
и повторное открытие через ярлык без сети.

В [теме карточки](../assets/apps/packages/v1/style.css) настройка
`--android-apk-icon` принимает 0 для скрытия значка и 1 для показа.
Пакет не может предоставить стиль для кнопок установки. Декодер
[палитровых PNG](../crates/orbita-ui/src/gfx/bitmap/palette.rs)
поддерживает пиксели с 1, 2, 4 и 8 битами и таблицу прозрачности tRNS.
AAPT2 оптимизирует таким способом собственный значок Counter.
При невозможности чтения остаётся системная пиктограмма.
Для исходной и оптимизированной версии в хостовом тесте сопоставлены
все пиксели.

## Адаптивные значки Android

Вариант `adaptive-icon` поддерживает непрозрачный цвет фона и
квадратный растровый слой PNG из того же APK. Вариант может
указывать необязательную монохромную маску. Она не загружается.
[Чтение ресурсов](../crates/orbita-apk/src/resources/table/icon.rs)
проверяет полный путь и индекс. Лимит на XML составляет 16 КиБ.
Вложенные XML, векторные слои и сетевые адреса не разрешаются.

При [композиции слоёв](../crates/orbita-ui/src/gfx/bitmap/android.rs)
центральные 72 dp из 108 dp сохраняются в исходном буфере.
Прозрачность накладывается на фон один раз при декодировании.
Меню и карточка используют одинаковую маску Orbita, которая меняется
вместе с темой. Подпись приложения и метка APK остаются элементами
системного интерфейса.

В [Counter-adaptive.apk](../crates/orbita-apk/tests/counter/Counter-adaptive.apk)
есть обычная и [адаптивная](../crates/orbita-apk/tests/counter/adaptive.xml)
версии. Первая проверяет резервный значок, вторая проверяет выбор
слоя и цвета из разных таблиц.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --alias --adaptive --out target/Counter-adaptive.apk
cargo test --locked -p orbita-apk --features storage adaptive_icon
cargo test --locked -p orbita-ui --lib gfx::bitmap::android
```

## Передача данных после нажатия

В XML `android:onClick` сопоставляется с таблицей методов именно
текущей Activity. Требуется публичный метод экземпляра `void имя(View)`.
Синтетические, статические и bridge-методы для этого не подходят.
Имена не передаются в системную оболочку и не разрешают вызов методов
другого класса. В собственном [приложении Fares](../crates/orbita-apk/tests/fares)
одно имя `show` встречается на обоих экранах. В форме выбора пассажиров
оно открывает расчёт с параметром `group`, в результате возвращает назад.
Проверены суммы при переходе от обычного к групповому тарифу.

Для стороннего [Intent Extras Demo](https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Activities/Extras/app/src/main)
взята ревизия `f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6` репозитория
CommonsWare под Apache 2.0. [Сценарий](../scripts/qemu-apk-adapters.py)
фиксирует хеши исходных файлов и использует неизменённые Java, ресурсы
и манифест. Android apksig проверяет созданную одноразовую подпись v1 и v2.
APK запускался только в ARM64 65p с чистым диском без сетевой карты.
На хосте выполнялись лишь проверка, сборка и управление тестом.
Пакет и сторонние исходники не распространяются с системой.

| До открытия второго экрана | После `putExtra` и `getStringExtra` |
|---|---|
| В XML кнопке назначен метод `showOther` первой Activity. Ключ передан через строковое поле `static final`. Нажатие передаёт строку через явный Intent. Назад возвращает ту же первую Activity. Повторное нажатие снова передаёт данные. | ![Вторая Activity в Extras](media/orbita-dec24-65-apk-extras.webp) |

## Расчёт стоимости без потери копеек

В собственном [Split.apk](../crates/orbita-apk/tests/split/Split.apk)
можно ввести сумму, выбрать число участников от двух до двадцати,
добавить 10% и нажать **Split the bill**. Вся арифметика и формирование
строк находятся в [Java программы](../crates/orbita-apk/tests/split/SplitActivity.java).
Сумму 10,00 для троих она делит на 2 × 3,33 и 1 × 3,34. При сумме 100,05
и 10% чаевых получается 110,06. При двух участниках каждый платит 55,03.
Эти сценарии проверены на хосте исполнителем Orbita в
[тестах исходного APK](../crates/orbita-apk/src/tests/split.rs).

Обработчик использует `Integer.parseInt` для ASCII-цифр, `String.substring`
с индексами UTF-16 и `StringBuilder.append`. Идентификатор построителя
живёт только в рамках текущего события. За событие доступно до 32
построителей по 512 кодовых единиц. Строка результата ограничена
1 024 байтами. Неверные границы, выход за пределы `int` и недопустимые
суррогатные пары прерывают событие без публикации изменений. Общего
механизма исполнения Java-исключений нет. [Список сигнатур](../crates/orbita-apk/src/dex/strings.rs)
включает также операции со строками и явное основание от 2 до 36.

## Как перепроверить

Используйте [описанный комплект Android SDK](apk.md) и путь к ARM64
в переменной `ARM_IMAGE`. Внешние файлы при `--download` проверяет
[сборщик примеров](../scripts/qemu-apk-commons.py).
Команды создают собственные APK с новыми временными ключами. Хеши
архивов ниже относятся к примерам в дереве исходников.

```sh
cargo test --locked -p orbita-apk --features storage --lib
python3 -B scripts/build-android-example.py --tools "$SDK" --alias
python3 -B scripts/build-android-example.py --tools "$SDK" --fares
python3 -B scripts/build-android-example.py --tools "$SDK" --split
python3 -B scripts/qemu-apk-web.py --arm --cpus 2 --image "$ARM_IMAGE" \
  --alias --home-icon --out target/apk-alias
python3 -B scripts/qemu-apk-adapters.py --tools "$SDK" --demo Extras --download \
  --arm --cpus 2 --image "$ARM_IMAGE" --out target/apk-extras
```

| Проверяемый файл | SHA-256 |
|---|---|
| Counter-alias.apk | `b543c964c0447106da0ef546d9e6eef3bef8f47abaff9c00163efa14e8892a28` |
| Fares.apk | `bc8a7964ae60ba304a833c100537779256a31e18c8bcac8631f6cc65cd4ddc57` |
| Split.apk | `15f089653c612f9babc336db3449587f0d7e3bf7761daa362b54fa54db918728` |
| classes.dex из Extras | `83339e86e68b864ce2b13d3132324bfca183f6ad6fef94ffdb11680be306f90b` |

## Разбор неподдерживаемых APK

Команда `android inspect` и карточка [показывают](../crates/orbita-apk/src/headers.rs)
возможные причины отказа. Проверяются признаки DEX, величины таблиц,
разрядность и машина ELF в пределах небольшого заголовка. Для каждого
[уже извлечённого DEX](apk-multidex.md#как-связываются-файлы) карточка
использует до 112 байт из тех же данных. Отдельный просмотр заголовка
в команде или при отказе в извлечении ограничен 112 байтами результата
и 4 КиБ входа Deflate на запись.
При большом числе записей после первых 16 показывается число пропущенных.
Предварительный просмотр заголовков не проверяет подпись и весь код,
не даёт разрешений и не заменяет [проверку APK v2](apk-signatures.md)
в карточке установки. Отдельный режим
`inspect-apk --manifest` позволяет сверить бинарный манифест.
[Пример Telegram-FOSS](telegram-foss.md) показывает, почему совпадения
архитектуры недостаточно для работы Android-приложения.
