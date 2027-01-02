# Несколько DEX в одном Android-приложении

При [установке APK](apk.md) Orbita может связать `classes.dex`,
`classes2.dex`, `classes3.dex` и `classes4.dex` в одну программу.
У [Jot](apk-state.md) редактор открывает предпросмотр, объявленный
во втором файле. У [Basket](../crates/orbita-apk/tests/basket/BasketActivity.java) нажатие кнопки вызывает
статический метод из другого файла. Обоим приложениям достаточно
обычного разрешения пользователя на установку и отдельного нажатия
«Открыть». Фонового запуска и выдачи Android-разрешений нет.

## Как связываются файлы

```mermaid
flowchart TD
  Z[Один снимок APK] --> N[Имена записей и общий объём DEX]
  N --> D[Чтение каждой записи DEX с проверкой длины и CRC]
  D --> F[Проверка каждого файла и локальных таблиц]
  D --> P[Первые 112 байт для диагностики]
  F --> S[Классы и объявления экранов из манифеста]
  S --> B[По дескрипторам собрать цепочку предков Activity]
  B --> H[Связать вызовы родителя и статических методов]
  H --> I[Связать проверенные идентификаторы ресурсов]
  I --> C[Проверка команд в пределах их исходного файла]
  C --> O[Общие индексы строк, полей, методов и экранов]
  O --> R[Готовая программа в карточке приложения]
  R -->|Нажатие Открыть| A[Создание первой Activity]
  A -->|Явный Intent| E[Переход на другой экран]
```

При открытии карточки на x86‑64 и ARM64 загрузчик работает с одним
неизменяемым снимком APK. Для несжатой записи
[читатель ZIP](../crates/orbita-zip/src/lib.rs) после проверки размера
и CRC возвращает срез этого снимка. Это относится к DEX, манифесту,
таблице ресурсов и XML разметки. Для Deflate выделяется буфер в пределах
оставшегося лимита. Загрузчик освобождает временные буферы DEX до показа
карточки. Подготовки к следующему открытию и кэша распакованных DEX нет.

Диагностика читает до 112 байт из каждой уже извлечённой записи.
На [Jot-split.apk](../crates/orbita-apk/tests/jot/Jot-split.apk)
это две полные распаковки DEX без двух дополнительных запусков Deflate
для заголовков. Несжатая таблица ресурсов объёмом 2100 байт остаётся
в снимке. Если проверка второй записи завершилась ошибкой, для её
строки остаётся [ограниченный просмотр заголовка](apk-execution.md#разбор-неподдерживаемых-apk).
Он не меняет причину отказа и не разрешает запуск.

[Разбор таблиц](../crates/orbita-apk/src/dex/read.rs) завершается
до построения обработчиков. [Связывание](../crates/orbita-apk/src/dex/read/link.rs)
использует дескрипторы классов, имена и полные сигнатуры методов.
Например, `Price.of(int)` можно вызвать из другого DEX, если класс
относится к тому же пакету и статический метод не закрыт модификатором
`private`. Прямой вызов другого экрана запрещён. Для него нужен явный
`Intent`, имя из манифеста и соответствующий класс Activity. Порядок
файлов в ZIP и размещение основной Activity внутри DEX не меняют результат.

Отказ в запуске вызывают пропущенные номера, ведущие нули, повторные
объявления одного класса, отсутствие кода вызываемого метода, ошибка
проверки целостности любого DEX и превышение общего лимита. Каждое
обращение к таблице проверяется относительно исходного DEX, затем
переносится в общую программу. Отсутствие строки или поля нельзя
компенсировать индексом из соседнего файла.

| Общий предел | Значение на все DEX вместе |
|---|---|
| Объём данных после распаковки | 4 МиБ |
| Строки и текст | 2048 записей и 256 КиБ |
| Типы и прототипы методов | 512 записей каждого вида |
| Поля и методы | 256 и 512 ссылок соответственно |
| Классы и экраны | 32 и 8 |
| Код и статические массивы строк | 32 768 слов кода и 4 массива |

Число DEX не увеличивает бюджет отдельного события в 4096 инструкций.
Ограничения всего [профиля Android](apk.md) сохраняются. В частности,
произвольный доступ к полям другого DEX, JNI, подгрузка кода во время
работы и многокомпонентная установка из нескольких APK не поддерживаются.
[Telegram X](telegram-android.md) превышает эти пределы ещё до запуска.

## Идентификаторы ресурсов из другого DEX

[Вариант Jot](../crates/orbita-apk/tests/jot/Jot-ids.apk) собран из тех же
исходников с параметром AAPT2 `--non-final-ids`. Теперь обе Activity читают
идентификаторы через команду `sget`. Редактор берёт `R.id.entry` из второго
DEX, а предпросмотр берёт `R.layout.preview` и `R.string.count` из первого.

[Загрузчик](../crates/orbita-apk/src/dex/read/resource_ids.rs) принимает
только классы `R$id`, `R$layout`, `R$string` и `R$color` пакета манифеста
с открытыми статическими полями `int`. В первом DEX D8 записал по паре
`const` или `const/high16` и `sput` на каждое поле в порядке объявления.
Во втором DEX D8 в режиме `--release` перенёс все значения в таблицу
`static_values`, оставив в `<clinit>` один `return-void`. Смешивать эти
формы в одном классе нельзя. Вызовы, переходы, повторная запись и
неполный набор значений отклоняются.

[Jot-constants](../crates/orbita-apk/tests/jot/Jot-constants.apk)
содержит ещё один формат D8. У `R$id` только закрытый пустой конструктор,
все семь значений находятся в `static_values`. Класс не содержит
`<clinit>`. Такой же способ упаковки встречается в [LightMeter](apk-lightmeter.md).
Объявления полей должны соответствовать полному набору целых значений,
принадлежащих ресурсам приложения. Допустимы `public static int`
и `public static final int`. Доступ на запись из DEX закрыт.

При связывании проверяются локальный индекс, имя класса, имя и тип поля.
Компиляторы x86-64 и ARM64 получают числовую константу. Тело `<clinit>`
учитывается в общем лимите кода и не получает точки входа. Обычные методы
не могут менять поля. Для доступа к самим ресурсам действуют прежние
проверки `resources.arsc`.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --jot --multidex --non-final-ids
python3 -B scripts/build-android-example.py --tools "$SDK" --jot --multidex --constant-ids
cargo test --locked -p orbita-apk --features storage --lib resource_ids
cargo test --locked -p orbita-apk --features storage --lib multidex
python3 -B scripts/qemu-apk-web.py --jot --multidex --non-final-ids \
  --efi "$PHONE_EFI" --pkg "$PKG" --verifier "$VERIFIER" --out target/jot-ids-x86
python3 -B scripts/qemu-apk-web.py --jot --multidex --non-final-ids \
  --arm --image "$ARM_IMAGE" --cpus 2 --verifier "$VERIFIER" --out target/jot-ids-arm
```

### Освобождение исполнителя при переходе между экранами

После завершения обработчика Orbita освобождает его отображения памяти
до публикации запроса `startActivity`. Иначе родитель продолжает занимать
единственный слот ring 3 на x86-64, когда дочерний экран уже пытается
запустить `onCreate`. Один бюджет по-прежнему охватывает все вложенные
вызовы внутри события. Такое же правило действует при ответе на запрос
камеры, вводе с клавиатуры, изменении ползунка и долгом нажатии.

```mermaid
sequenceDiagram
    participant E as Редактор
    participant K as Ядро Orbita
    participant V as Предпросмотр
    E->>K: onClick передаёт Intent
    K->>K: Завершить событие и освободить исполнителя
    K->>V: Создать вторую Activity и вызвать onCreate
    alt Экран готов
        V-->>K: Проверенные элементы интерфейса
        K-->>E: Сохранить состояние редактора в истории
    else Ошибка
        K-->>E: Оставить черновик открытым
    end
```

[Проверка в двух гостевых системах](screenshots.md#dec28-jot-ids)
включает возврат без записи, повторный переход, сохранение и холодный
запуск без сети.

## Родитель Activity в соседнем файле

У [StepsMulti](../crates/orbita-apk/tests/inherited/) дочерний экран
`StepActivity` размещён в `classes.dex`. Заголовок Reading log устанавливает
`BaseActivity` из `classes2.dex`. Загрузчик проверяет всю цепочку имён
до `android.app.Activity`. Числа из локальных таблиц разных DEX
не сравниваются между собой. Для конструктора без аргументов и
`onCreate(Bundle)` разрешён только вызов ближайшего родителя первым
действием соответствующего метода. Цикл, пропущенный родитель и
повторный вызов отклоняются.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --inherited --multidex
python3 -B scripts/qemu-apk-inherited.py --multidex --efi "$PHONE_EFI" \
  --pkg "$PKG" --verifier "$VERIFIER" --out target/steps-multi-x86
python3 -B scripts/qemu-apk-inherited.py --multidex --arm --cpus 2 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/steps-multi-arm64
```

Пример сборки создаёт новый APK с одноразовым ключом. Сценарии
используют из репозитория подписанный `StepsMulti.apk`. У него и
`Steps.apk` одинаковое имя пакета и разные сертификаты. Каждый вариант
проверяйте на отдельном чистом томе.

28 декабря 2026 года на Orbita Phone `ffd354a7` прошли оба сценария.
До нажатия «Открыть» код приложения не выполнялся. После каждого
нажатия «Finished a page» [тест](../scripts/qemu-apk-inherited.py)
сверял счётчик и заголовок на экране, а также побайтно сравнивал
исходный и установленный APK с файлом из репозитория.
[Кадры обоих прогонов](screenshots.md#dec28-steps).

В каждом журнале зафиксированы четыре события — конструктор,
`onCreate` и два вызова `onClick`. На них пришлось 55 обращений
к службам Orbita и 6 вычислительных шагов в каждом прогоне.
Orbita [скомпилировала методы DEX](apk-native.md) в машинный код
для x86-64 (1064 байта, ring 3) и ARM64 (1508 байт, EL0).
QEMU запускал саму Orbita. Для приложения не требовались Android,
ART или Dalvik.

<a id="inherited-create"></a>
## Когда экран наследует onCreate

В [StepsBase](../crates/orbita-apk/tests/stepsbase/) класс из манифеста
получает макет и заголовок от двух разных родителей. Сам он определяет
обработчик кнопки `finished(View)`. На каждом нажатии меняется число
прочитанных страниц. Все четыре класса работают с одним экраном.

```mermaid
flowchart TD
    P["PageActivity · обработчик кнопки"] -->|нет onCreate| B["BookActivity · макет XML"]
    B -->|invoke-super| S["SectionActivity · счётчик"]
    S -->|нет onCreate| T["TitleActivity · заголовок"]
    T -->|invoke-super| A["android.app.Activity"]
```

Первые два класса определены в `classes.dex`, следующие два в
`classes2.dex`. Orbita проверяет границы Java-пакетов и все конструкторы,
затем связывает событие экрана с `BookActivity.onCreate`. В его первом
вызове D8 указывает `SectionActivity`. Этот класс наследует метод,
поэтому исполнение продолжает `TitleActivity.onCreate`. Проверяется
ссылка именно на непосредственного родителя. Подменить её адресом
более далёкого предка, вызвать метод второй раз или ввести другой
получатель нельзя. Конструктор проверяется на каждом уровне отдельно.
Если ни один класс приложения не определяет `onCreate`, загрузчик
отклоняет такой экран.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --steps-base --verify-only \
  --out crates/orbita-apk/tests/stepsbase/StepsBase.apk
cargo test --locked -p orbita-apk --features storage inherited_on_create
cargo test --locked -p orbita-apk --features storage constructor_only_base
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-inherited.py --steps-base --efi "$PHONE_EFI" \
  --pkg "$PKG" --verifier "$VERIFIER" --out target/steps-base-x86
python3 -B scripts/qemu-apk-inherited.py --steps-base --arm --cpus 2 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/steps-base-arm64
```

Для пересборки с временным тестовым ключом уберите `--verify-only` и
укажите новый путь в `--out`. Тесты связывания проверяют оба порядка
DEX на хосте. У неподписанного варианта с переставленными DEX публичный
интерфейс установки обязан отказать. Тесты с гостем используют только
исходный подписанный APK.

<a id="inherited-application"></a>
## Запуск Application до первого экрана

В [LaunchBase](../crates/orbita-apk/tests/launchbase/) у указанного
в манифесте `LaunchApplication` есть только конструктор. Оба обработчика
он наследует от `ReadingApplication`. Классы `SessionApplication` и
`JournalApplication` находятся в другом Java-пакете в `classes2.dex`.
У `SessionApplication` нет собственного `attachBaseContext`. Для
`onCreate` компилятор Java добавляет публичный синтетический метод,
который вызывает одноимённый метод непубличного родителя.

```mermaid
sequenceDiagram
    participant OS as Orbita
    participant R as ReadingApplication
    participant S as SessionApplication
    participant J as JournalApplication
    participant P as PageActivity
    OS->>R: attachBaseContext после четырёх конструкторов
    R->>J: super через SessionApplication
    J-->>R: записаны имя пакета и 1
    R-->>OS: 12
    OS->>R: onCreate
    R->>S: super.onCreate
    S->>J: синтетический метод
    J-->>R: 123 и число запусков
    R-->>OS: 1234
    OS->>P: конструктор и onCreate
    P-->>OS: имя пакета и 0 при первом запуске
```

[Загрузчик](../crates/orbita-apk/src/dex/read/application.rs)
проверяет до четырёх родителей и заранее связывает каждый переход
с телом метода по имени класса, имени метода и сигнатуре. У конструктора
первой командой должен быть вызов конструктора непосредственного
родителя. У обработчика требуется `invoke-super` с исходным получателем
и исходным контекстом для `attachBaseContext`. Синтетический метод
должен сразу вернуть управление после вызова родителя.

В этом профиле у `Application` нет полей, интерфейсов и статических
инициализаторов. Доступны прямолинейные вычисления, имя пакета,
приватные `SharedPreferences` и `getApplicationContext` в `onCreate`.
Базовый контекст не даёт разрешений на устройства, сеть и файлы.
Для запуска Application загрузчик заранее определяет верхнюю границу числа операций.
Если вся последовательность помещается в 4096 шагов, три фазы используют
одно защищённое адресное пространство с убывающим остатком шагов.
Редакторы, временные строки и права жеста между фазами не переходят.
Для более длинной последовательности сохранены отдельные лимиты
и отдельные адресные пространства. В LaunchBase все три фазы требуют
84 шага, включая 72 обращения к службам. Адресное пространство
освобождается перед конструктором Activity.
Код запускается только при открытии приложения. Вложенный переход
между экранами не повторяет запуск. Ошибка любого этапа прерывает
открытие до сохранения изменений. При закрытии состояние экземпляра
освобождается без вызова `onTerminate`. Повторное открытие создаёт
новый экземпляр с сохранёнными данными текущей установки и профиля.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --launch-base --verify-only \
  --out crates/orbita-apk/tests/launchbase/LaunchBase.apk
cargo test --locked -p orbita-apk --features storage --lib application
python3 -B scripts/test_qemu_arm_apps.py
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-inherited.py --launch-base --efi "$PHONE_EFI" \
  --pkg "$PKG" --verifier "$VERIFIER" --out target/launchbase-x86
python3 -B scripts/qemu-apk-inherited.py --launch-base --arm --cpus 2 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/launchbase-arm64
```

Оба гостевых теста используют подписанный APK из репозитория
и новый диск `seed-android-launchbase`. Проверяются отсутствие исполнения
до нажатия «Открыть», три события до первого кадра приложения,
заголовок и смена счётчика 0 → 1 → 2 после двух нажатий. Ошибка порядка
инициализации показывает −1. Для пересборки используйте `--launch-base`
без `--verify-only` и новое имя файла в `--out`. Каждый раз создаётся
временный тестовый ключ, поэтому подписи пересобранных APK отличаются.

## Передача Context в статический метод при запуске

[LaunchCount](../crates/orbita-apk/tests/launchcount/CountApplication.java)
хранит число открытий приложения. На этапе подключения контекста
`Ledger.open(this)` сохраняет имя пакета. Затем
`Ledger.record(getApplicationContext())` увеличивает счётчик.
Оба [метода](../crates/orbita-apk/tests/launchcount/Ledger.java)
находятся в `classes2.dex`. [Первый экран](../crates/orbita-apk/tests/launchcount/CountActivity.java)
сразу показывает имя пакета и текущее значение. После сброса кнопкой
Reset следующее открытие снова показывает 1.

```mermaid
sequenceDiagram
    participant OS as Orbita
    participant App as CountApplication
    participant Log as Ledger
    participant UI as CountActivity
    OS->>App: конструктор и attachBaseContext
    App->>Log: open(this)
    Log-->>App: имя сохранено
    OS->>App: onCreate
    App->>Log: record(getApplicationContext())
    Log-->>App: счётчик увеличен
    OS->>UI: конструктор и onCreate
    UI-->>OS: заголовок и число запусков
```

[Загрузчик](../crates/orbita-apk/src/dex/read/application.rs)
связывает `invoke-static` и его форму `/range` по полному имени класса,
имени метода и сигнатуре `(Landroid/content/Context;)V`.
Метод должен быть объявлен в обычном вспомогательном классе пакета
запускающей Activity. Для вызова из другого Java-пакета у метода
и класса требуется доступ `public`. Приватный метод недоступен.
Входной аргумент может поступить из `this`, исходного параметра
`attachBaseContext` или результата `getApplicationContext` в `onCreate`.
Копирование регистра сохраняет происхождение значения. Перезапись
константой, строкой или результатом вычисления сбрасывает его.

Обе фазы по-прежнему начинаются с вызова родителя. В обычном
`onCreate` допустима ссылка прямо на `android.app.Application`,
если ни один промежуточный класс не переопределяет метод. Проверка
охватывает все DEX независимо от их порядка. Явный `final onCreate`
можно унаследовать. Его переопределение отклоняется. Конструкторы
и синтетические переходники обязаны обращаться к прямому родителю.

У вызываемого метода те же ограничения, что у вызывающей фазы.
Недоступны вложенные вызовы локальных методов, циклы, обработчики
исключений, интерфейс и службы устройств. Для каждой фазы проверка
тела выполняется один раз. Каждое обращение учитывается в общем
лимите шагов. У подписанного примера на конструктор уходит 2 операции,
на подключение контекста 3 + 13, на создание 5 + 14. Всего 37 операций
до создания Activity. Это число команд, время запуска по нему
определить нельзя.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --launch-count --verify-only \
  --out crates/orbita-apk/tests/launchcount/LaunchCount.apk
cargo test --locked -p orbita-apk --features storage --lib context_helper
cargo test --locked -p orbita-apk --features storage --lib application
```

Для новой сборки укажите `--launch-count` без `--verify-only`
и новый путь в `--out`. Оба DEX создаются из исходных классов.
Тестовый ключ для подписи создаётся заново.

### Имена классов Activity и Application

[TypeNames](../crates/orbita-apk/tests/typenames) содержит Activity
в первом DEX и собственный класс Application во втором. При запуске
`NameApplication.onCreate` вызывает `getApplicationContext().getClass()`
и отбрасывает результат. Сам вызов проверяет ссылку. Затем экран
сравнивает результат `getClass()` с литералом класса, полученным через
`const-class`, и показывает имя через `Class.getName()`.

| Действие | Ожидаемая строка |
| --- | --- |
| Первый экран и кнопка Activity | `dev.orbita.typenames.NameActivity` |
| Кнопка Application | `dev.orbita.typenames.NameApplication` |
| Кнопка String | `java.lang.String` |

[Обработчик](../crates/orbita-apk/src/activity/java.rs) различает
активную Activity, собственную или стандартную Application, строку,
упакованное целое и объект Class. Для Activity используется индекс
объявленного экрана из этого пакета. Только такой тип принимается
конструктором явного Intent. Имена экранов сохраняются при импорте
`Class.getName`. Все ссылки проверяются внутри Orbita.

Разрешены `invoke-virtual` и `invoke-virtual/range` с одним получателем.
Если результат нужен, его забирает следующая команда
`move-result-object`. В фазе `Application.onCreate` допустима проверка
доказанного контекста с отброшенным результатом, в том числе перед
условной записью в статическое поле. Нулевой получатель завершает
событие с ошибкой. Перехват `NullPointerException`, загрузка классов
по имени и произвольная рефлексия остаются за пределами профиля.

```sh
python3 scripts/build-android-example.py --tools "$SDK" --type-names \
  --out target/TypeNames.apk
python3 scripts/build-android-example.py --tools "$SDK" --type-names \
  --verify-only --out crates/orbita-apk/tests/typenames/TypeNames.apk
cargo test --locked -p orbita-apk --lib runtime_class_names
```

### Статический Context между экранами

В [SessionOwner](../crates/orbita-apk/tests/sessionowner/SessionApplication.java)
приложение передаёт `getApplicationContext()` в [Session.open](../crates/orbita-apk/tests/sessionowner/Session.java)
из второго DEX. Метод запоминает контекст, если поле пусто и аргумент
отличен от `null`. [Первый экран](../crates/orbita-apk/tests/sessionowner/HomeActivity.java)
показывает имя пакета, а [второй](../crates/orbita-apk/tests/sessionowner/SessionActivity.java)
сравнивает сохранённое значение с контекстом того же приложения.

```mermaid
sequenceDiagram
    participant A as SessionApplication
    participant S as Session
    participant H as Первый экран
    participant D as Второй экран
    A->>S: open(getApplicationContext())
    S-->>H: current() возвращает Application
    H->>D: открыть сведения о сеансе
    D->>S: close() записывает null
    D->>H: finish() или системная кнопка назад
    H->>S: Refresh вызывает current()
    S-->>H: null
```

[Поле](../crates/orbita-apk/src/dex/read/classes.rs) должно быть
статическим, изменяемым, типа `Landroid/content/Context;`. Разрешено
только исходное значение `null`. Вспомогательный класс в пакете Activity
может быть абстрактным, если он наследует `Object`, не реализует
интерфейсы, не имеет полей экземпляра и виртуальных методов, а все
его поля имеют этот тип. Произвольный статический инициализатор запрещён.

Команды `sget-object` и `sput-object` доступны только внутри
класса, объявившего поле. Для доступа из другого DEX вызывается
проверенный статический метод. Смещение поля вычисляется при связывании
всего пакета. [Состояние](../crates/orbita-apk/src/activity/contexts.rs)
занимает один бит на индекс поля, всего 32 байта на копию состояния
при лимите 256 полей. Установленный бит обозначает текущую Application.
Записать Activity, параметр `attachBaseContext` или посторонний
идентификатор нельзя. При ошибке изменения события отбрасываются.

На переходе между экранами и при возврате через `finish()` или «Назад»
передаётся последнее состояние. После закрытия оно не сохраняется
на диск. У другого запуска собственные значения полей.
В примере нажмите Session details, затем Close and return и Refresh.
На первом экране появится No session. Кнопка Open session возвращает
имя пакета.

В статическом методе, вызванном из `Application.onCreate`, допускается
пара проверок на `null` перед записью исходного аргумента. Оба перехода
могут вести только на завершающий `return-void`. На x86-64 и AArch64
проверки выполняются машинными командами. Чтение и запись проходят
через проверенные обращения к ядру. При пустом поле и корректном
аргументе метод занимает пять операций. При пустом аргументе — четыре,
при уже установленном поле — три. Для общей оценки запуска учитывается
самый длинный путь. Во время выполнения учитывается пройденный путь.
Включая конструктор и `onCreate`, первый запуск Application примера
требует 12 операций, среди них 10 обращений к службам.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --session-owner --verify-only \
  --out crates/orbita-apk/tests/sessionowner/SessionOwner.apk
cargo test --locked -p orbita-apk --features storage --lib context
```

#### Две Activity на телефоне

Для теста нужен `gui_workflow_disk`, собранный с командой `seed-android-sessionowner`, и образ Orbita Phone с журналом нативных обращений. Сценарий берёт проверенный `SessionOwner.apk` из `crates/orbita-apk/tests/sessionowner` и создаёт временный том OrbitaFS. Укажите свободный каталог вывода для каждого запуска.

```bash
python3 -B scripts/test_qemu_apk_sessionowner.py -v
python3 -B scripts/qemu-apk-sessionowner.py --arm --cpus 2 --ram 384 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/sessionowner-arm64
python3 -B scripts/qemu-apk-sessionowner.py --efi "$PHONE_EFI" --pkg "$PKG" \
  --verifier "$VERIFIER" --out target/sessionowner-x86
```

Независимая проверка подписи и новая сборка с одноразовым ключом выполняются локально. Переменная `TOOLS` задаёт каталог Android SDK для примеров. У нового APK другой ключ. Сценарий проверяет SHA-256 подписанного файла из репозитория.

```bash
python3 -B scripts/build-android-example.py --tools "$TOOLS" --session-owner \
  --verify-only --out crates/orbita-apk/tests/sessionowner/SessionOwner.apk
python3 -B scripts/build-android-example.py --tools "$TOOLS" --session-owner \
  --out target/SessionOwner-new.apk
```

На каждой строке таблицы стенд проверяет содержимое обеих копий APK, видимую надпись, кнопки и все предыдущие события. Каждая пара означает число обращений к службам и число выполненных операций. До нажатия «Открыть» оба счётчика равны нулю.

| Кадр | Действие | Ожидаемая надпись | События |
|---|---|---|---|
| owner | Открыть | dev.orbita.sessionowner | 10/12, 2/2, 17/21 |
| shared | Session details | Same application | 5/5, 2/2, 16/20 |
| closed | Close session | Session closed | 7/8 |
| returned | Close and return | dev.orbita.sessionowner | 5/6 |
| refreshed | Refresh | No session | 8/10 |
| empty-detail | Session details | No session | 5/5, 2/2, 16/19 |
| empty-return | Close and return | No session | 5/6 |
| reopened | Open session | dev.orbita.sessionowner | 17/20 |
| already-open | Open session | dev.orbita.sessionowner | 16/18 |
| shared-again | Session details | Same application | 5/5, 2/2, 16/20 |

После `finish()` домашний экран восстанавливает прежнее представление. Обработчик `Refresh` затем читает поле и показывает новое состояние. Стенд сравнивает ширину и контрастные маски надписей в стандартном режиме 480×1040, включая совпадение «No session» между экранами с разным числом кнопок. Во время повторного открытия он ждёт завершения обработчика по журналу. Кадры сохраняются в PPM. Файл `result.json` содержит архитектуру, хеш APK, размер нативного кода, список кадров и счётчики. Успешная проверка заканчивается сообщением `ARM64_APK_ANDROID_SESSIONOWNER_PASS` либо `X86_64_APK_ANDROID_SESSIONOWNER_PASS`.

## Наследуемые поля Activity

В [StepsApp](../crates/orbita-apk/tests/stepsapp/) родитель из пакета
`dev.orbita.reading` создаёт `TextView` в `onCreate`. В конструкторе
он присваивает полю `pagesPerTap` значение 1. Дочерний класс из
`dev.orbita.stepsapp` показывает виджет и меняет его текст при нажатии.
Для поля `progress` D8 указывает в ссылке дочерний класс, для
`super.pagesPerTap` указывает родителя. При [разборе полей](../crates/orbita-apk/src/dex/read/fields.rs)
система ищет объявление по типу и имени в цепочке классов того же APK.
Ссылки на одно и то же объявление получают общий номер поля в экземпляре
экрана, даже если они пришли из разных файлов DEX.

```mermaid
flowchart LR
    A["PageActivity.progress"] --> B["Поиск объявления в цепочке классов"]
    C["BaseActivity.pagesPerTap"] --> B
    B --> D["Проверка типа, видимости и команды DEX"]
    D --> E["Поле в текущем экземпляре Activity"]
```

Разрешены обычные изменяемые поля экземпляра `int`, `boolean`,
`String`, `CharSequence` и поддерживаемые разновидности `View`.
У полей базового класса не может быть модификаторов `static`, `final`
или `volatile`. Закрытое поле доступно только объявившему его классу.
Обращение через посторонний экран отклоняется до запуска.

## Общий контекст приложения

В [StepsApp](apk.md#наследование-activity) экран и абстрактный родитель
находятся в разных DEX и в разных Java-пакетах внутри одного APK.
Ниже приведены команды пересборки и независимых проверок на двух архитектурах.
Они проверяют отсутствие событий при установке, имя пакета в заголовке,
изменение счётчика от нуля до двух и совпадение файла до и после запуска.
Для x86-64 нужен образ `phone,v8-browser,test-kit` с журналом событий ring 3.

[Кадры двух проверок](screenshots.md#dec28-stepsapp) от 28 декабря сняты
с одного APK с SHA-256 `be8fd3a6cc8609594045a9293b6f897d5503f8038ee3e21d4e61ace4f00f4df7`.
В каждом прогоне зарегистрированы четыре события, 65 обращений к службам
и одиннадцать вычислительных шагов. Размер машинного кода составил 1446 байт
для x86-64 и 1992 байта для ARM64.

```sh
python3 -B scripts/build-android-example.py --tools "$SDK" --steps-app
python3 -B scripts/qemu-apk-inherited.py --steps-app --efi "$PHONE_EFI" \
  --pkg "$PKG" --verifier "$VERIFIER" --out target/steps-app-x86
python3 -B scripts/qemu-apk-inherited.py --steps-app --arm --cpus 2 --ram 384 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/steps-app-arm64
```

## Воспроизводимые примеры

Сборки используют те же исходники, ресурсы, AAPT2 и D8, что и
однофайловые примеры. Вторая группа классов обрабатывается отдельным
вызовом D8. Каждая итоговая сборка подписана временным тестовым ключом.
Новый запуск сборки создаёт другой ключ. Хеши ниже относятся только
к приведённым файлам.

| APK | Содержимое `classes2.dex` | SHA-256 |
|---|---|---|
| [Jot](../crates/orbita-apk/tests/jot/Jot-split.apk) | `PreviewActivity` | `578305000b8df0ae4a4202432039915d25e79b25ac02ff17c3223f8197c497ea` |
| [Jot с постоянными ID](../crates/orbita-apk/tests/jot/Jot-constants.apk) | `PreviewActivity`, `R$id` | `b25a5c8c6117eb74578687462c2d2261187d3451731c6ba7fddb1a760e72f11c` |
| [Jot с полями R](../crates/orbita-apk/tests/jot/Jot-ids.apk) | `PreviewActivity`, `R$id` | `471480f8c3271eb411e5f4e2a8f144c00ac06c88895c9480579e8eb073fac3d4` |
| [Basket](../crates/orbita-apk/tests/basket/Basket-split.apk) | `Price` | `0182dc2e9514fe3277be3e9a98699c66805cd398dc9d0a486e6d2e7667688e90` |
| [StepsMulti](../crates/orbita-apk/tests/inherited/StepsMulti.apk) | `BaseActivity` | `d138c597898b34d774a343d95140884b32c3ec2dc2919d4c395ffc6203eadc77` |

Для проверки нужны [инструменты Android SDK](apk.md). Android ApkVerifier
подтвердил подписи v2 на хосте. Встроенный установщик не подтверждает
личность издателя.

```sh
cargo test --locked -p orbita-zip --lib checked_view
cargo test --locked -p orbita-apk --features storage --lib tests::headers
cargo test --locked -p orbita-apk --features storage --lib multidex
python3 -B scripts/build-android-example.py --tools "$SDK" --jot --multidex \
  --out crates/orbita-apk/tests/jot/Jot-split.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$SDK" --basket --multidex \
  --out crates/orbita-apk/tests/basket/Basket-split.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$SDK" --inherited --multidex \
  --out crates/orbita-apk/tests/inherited/StepsMulti.apk --verify-only
python3 -B scripts/qemu-apk-web.py --arm --cpus 2 --image "$ARM_IMAGE" \
  --jot --multidex --home-icon --out target/apk-multidex
```

[Тесты чтения заголовков](../crates/orbita-apk/src/tests/headers.rs)
останавливают проверку Jot при любом дополнительном запросе заголовка.
В отдельном архиве с повреждённой второй записью они проверяют ровно
один такой запрос и отказ в запуске. Для несжатых записей тест ZIP
сопоставляет адрес и длину среза с исходными данными.

[Тесты](../crates/orbita-apk/src/tests/multidex.rs) переставляют файлы
местами, чтобы проверить оба направления ссылок. Для Jot проверяются
черновик, переход назад, сохранение и восстановление данных. Для Basket
после нажатия двух кнопок проверяются число позиций и итоговая сумма.


## Два DEX на телефоне ARM64

В QEMU virt на сборке 64a с двумя Cortex-A72, 384 МиБ и VirtIO 480×1040
Jot со вторым DEX загружен через браузер. После явной установки пользователь
ввёл `12 345` и открыл предварительный просмотр на второй Activity.
Проверены возврат в редактор, сохранение и повторное открытие ярлыка
после холодного запуска без сетевой карты. Проверка `ARM64_APK_MULTIDEX_PASS`
включает восстановление строки на экране.

![Записка после холодного запуска](media/orbita-dec24-65-apk-note.webp)

### Гостевая проверка LaunchCount

Соберите образ Orbita Phone с поддержкой вызовов из Application,
а также тестовую утилиту с командой `seed-android-launchcount`.
Используйте новые каталоги для кадров и журнала.

```sh
python3 -B scripts/test_qemu_arm_apps.py
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-inherited.py --launch-count --efi "$PHONE_EFI" \
  --pkg "$PKG" --verifier "$VERIFIER" --out target/launchcount-x86
python3 -B scripts/qemu-apk-inherited.py --launch-count --arm --cpus 2 \
  --image "$ARM_IMAGE" --verifier "$VERIFIER" --out target/launchcount-arm64
```

Сценарий проверяет исходные байты APK в Загрузках, отдельное подтверждение
установки и отсутствие событий до нажатия «Открыть». На кадре `one`
ожидается число 1. После кнопки Reset на кадре `reset` должен появиться
0. Четыре события должны иметь те же счётчики, что и проверенные на хосте
образы машинного кода для обеих архитектур.

На обеих архитектурах [снимки](screenshots.md#dec28-launch-count) и журнал
подтвердили четыре события и 71 вызов служб. ARM64 работал в EL0 с двумя
CPU и 384 МиБ, x86‑64 в пользовательском режиме. Оба запуска без сети.
