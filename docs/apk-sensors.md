# Датчики движения и окружающей среды в Android-приложениях

[Подписанный Sensors.apk](../crates/orbita-apk/tests/sensors/Sensors.apk)
читает освещённость и ускорение из [службы датчиков Orbita](sensors.md).
[Conditions.apk](../crates/orbita-apk/tests/conditions/Conditions.apk)
отображает данные ещё шести датчиков.
[Altitude.apk](../crates/orbita-apk/tests/altitude/Altitude.apk)
оценивает высоту по давлению, показывает среднее и минимальное давление.
[Compass.apk](../crates/orbita-apk/tests/compass/Compass.apk)
рассчитывает магнитный азимут и наклонение по двум датчикам.
Примеры используют публичные классы Android. Можно изучить
[слушатель движения и света](../crates/orbita-apk/tests/sensors/SensorsActivity.java),
[переключение шести датчиков](../crates/orbita-apk/tests/conditions/ConditionsActivity.java),
[расчёт высоты](../crates/orbita-apk/tests/altitude/AltitudeActivity.java)
и [обработчик компаса](../crates/orbita-apk/tests/compass/CompassActivity.java).
Orbita компилирует проверенный DEX для гостевого
процессора, а Rust обрабатывает запросы к устройству и доставляет события.

## Проверка вручную

1. Загрузите телефон с подключённым [эмулятором датчиков](sensors.md).
   Установите Sensors.apk и нажмите **Открыть**. На системном экране
   проверьте имя пакета `dev.orbita.sensors` и подпись.
2. Нажмите **Разрешить** и в приложении выберите **Light**. Введите
   `sensor light 3`, затем `sensor light 430` в терминале эмулятора. Значение на экране
   должно измениться без дополнительных нажатий.
3. Нажмите **Motion**. Команда `sensor accel 0 1000 0` даст округлённое значение
   `Y 10 m/s²`, а `sensor accel 0 0 1000` даст `Y 0 m/s²`.
4. Нажмите **Stop** и измените показания. Должна остаться надпись
   `Stopped`. Снова откройте пакет и откажитесь от доступа. Обе кнопки
   датчиков должны показать `No sensor`. При запуске без подключённого
   устройства это же состояние доступно сразу, без запроса разрешения.

В **Conditions** нажимайте **Next sensor**, чтобы по очереди увидеть
угловую скорость, магнитное поле, расстояние, давление, влажность и
температуру воздуха. Для проверки единиц измерения задайте
`sensor gyro 1800 0 -900`. Вокруг оси X это 180°/с, на экране после округления
появится `Gyro X 3 rad/s`. **Stop** отключает слушателя.

В **Altitude** при опорном давлении 1013,25 гПа получится 0 м. Введите
`sensor pressure 85000` и проверьте надпись `1,482 m at 850.0 hPa`.
Для высоты и минимального давления приложение выбирает `Locale.US`.
Среднее давление форматируется по языку системы. Например, в русской
локали дробная часть отделена запятой. Рядом указано имя канала
`Orbita barometer`. Высота вычисляется по упрощённой модели
изотермической атмосферы и зависит от погоды.

Перед запуском **Compass** задайте `sensor pose desk` и
`sensor magnetic 0 400 0`. После подтверждения доступа приложение ждёт
первую пару измерений. Показания помогают проверить направление осей.

| Команда эмулятора | Магнитный азимут | Наклонение |
| --- | --- | --- |
| `sensor magnetic 0 400 0` | 0° | 0° |
| `sensor magnetic 250 0 -250` | 270° | −45° |
| `sensor magnetic -250 0 250` | 90° | 45° |
| `sensor magnetic 0 0 500` | `Unstable field` | Нет показаний |

Верните исходный вектор. Проверьте, что снова видны 0° и 0°. Нажмите
**Stop**, измените поле ещё раз. Подписки должны остаться отключёнными.
Если один из датчиков недоступен, приложение выводит `No compass`.

## Разрешение и отзыв

Экран согласия принадлежит системе. Он появляется перед запуском, если
проверенная стартовая Activity реализует `SensorEventListener`, DEX
содержит регистрацию и устройство передало свежие данные. Orbita показывает
только доступные каналы. Нажатие, открывшее запрос, не может его подтвердить.
При смене окна или по истечении минуты система закрывает запрос.

Согласие распространяется на один запуск в активном окне. Оно не
записывается на диск. Смена Activity, потеря фокуса, замена приложения
или устройства, изменение состава датчиков, откат часов и потеря
свежих показаний прекращают подписку. Чтобы вернуть доступ, откройте
приложение снова. Без разрешения `getDefaultSensor` возвращает `null`.
Установка проверяется повторно перед передачей каждого нового события.

Если у приложения нет дочернего экрана или открытого списка, кнопка
**Назад** закрывает сеанс. Оболочка повторно проверяет установленный
пакет и отзывает доступ к датчикам. Видимая Activity проходит
`onPause`, `onStop` и `onDestroy`, когда приложение их реализует.
Если окно уже остановлено, остаётся только `onDestroy`. При ошибке
обработчика или исчерпании лимита инструкций оставшиеся вызовы
пропускаются. Оболочка удаляет очередь сообщений и возвращается к
каталогу. Заменённый на диске APK закрывается без вызова его кода.

```mermaid
sequenceDiagram
    participant Hub as Служба датчиков
    participant UI as Оболочка Orbita
    actor Owner as Пользователь
    participant SDK as orbita-apk
    participant App as Activity
    Hub-->>UI: Каналы, номер сеанса и время приёма
    UI->>Owner: Подтвердить доступ для подписанного пакета
    Owner->>UI: Разрешить на один запуск
    UI->>SDK: Каналы текущего сеанса
    SDK->>App: onCreate
    App->>SDK: getDefaultSensor и registerListener
    loop С активной подпиской
        Hub-->>UI: Новое измерение
        UI->>UI: Проверка фокуса, времени и версии APK
        UI->>SDK: Показания разрешённых датчиков
        SDK->>App: onSensorChanged
        App-->>UI: Обновлённое представление
    end
    App->>SDK: unregisterListener
```

## Доступная часть API

| Вызов | Поведение |
| --- | --- |
| `getSystemService(SENSOR_SERVICE)`, `getSystemService(SensorManager.class)` | Системный диспетчер датчиков |
| `SensorManager.getDefaultSensor(int)`, `Sensor.getType()` | Один из восьми типов ниже при наличии датчика |
| `Sensor.getName()` | Имя логического датчика Orbita без серийного номера |
| `Sensor.getStringType()`, `Sensor.getReportingMode()` | Строковый идентификатор Android и режим выдачи измерений |
| `registerListener(this, sensor, delay)` | По одной подписке на канал в текущей Activity |
| `unregisterListener(this, sensor)`, `unregisterListener(this)` | Отмена одной или всех подписок |
| `onSensorChanged(SensorEvent)` | Чтение `sensor`, `values`, `timestamp`, `accuracy` в пределах вызова |
| `values.clone()`, `System.arraycopy` | Копия в собственный `float[]` приложения, сохраняемая между вызовами |
| `SensorManager.getRotationMatrix` | Матрицы поворота и наклонения 3×3 или 4×4. В свободном падении и при вертикальном поле возвращается `false` |
| `SensorManager.getOrientation`, `SensorManager.getInclination` | Азимут, тангаж, крен и магнитное наклонение в радианах по осям устройства |

| Тип Sensor | Данные Orbita | Значения в SensorEvent | Доставка |
| --- | --- | --- | --- |
| `TYPE_ACCELEROMETER` (1) | тысячные доли g | X, Y, Z в м/с² с учётом гравитации | Периодическая |
| `TYPE_MAGNETIC_FIELD` (2) | десятые доли мкТл | X, Y, Z в мкТл | Периодическая |
| `TYPE_GYROSCOPE` (4) | десятые доли °/с | X, Y, Z в рад/с | Периодическая |
| `TYPE_LIGHT` (5) | лк | лк | При изменении |
| `TYPE_PRESSURE` (6) | Па | гПа | Периодическая |
| `TYPE_PROXIMITY` (8) | мм | см | При изменении |
| `TYPE_RELATIVE_HUMIDITY` (12) | промилле | проценты | При изменении |
| `TYPE_AMBIENT_TEMPERATURE` (13) | десятые доли °C | °C | При изменении |

Для датчика с выдачей при изменении первое измерение после подписки
отправляется сразу при получении, следующие только при смене значения.
`timestamp` содержит время приёма
в гостевой системе в наносекундах с точностью до миллисекунды.
Устройство не сообщает о калибровке, поэтому `accuracy` равна
`SENSOR_STATUS_UNRELIABLE`. Метод `onAccuracyChanged` должен присутствовать,
события изменения точности не синтезируются.

Приложение получает максимум одно событие за кадр и десять событий в
секунду суммарно. При `SENSOR_DELAY_NORMAL` интервал для канала составляет
не менее 200 мс. Явная задержка в микросекундах округляется вверх до
миллисекунд с нижней границей 100 мс. Доступен только последний свежий
снимок. Если за 1,6 секунды новый ответ не принят, доступ
отзывается. Фоновое накопление измерений, координаты, шагомер, микрофон и кнопки
устройства через этот API недоступны. Эмулятор использует синтетические
данные. Для физического смартфона нужен драйвер конкретного датчика.

## Воспроизводимая проверка

Проверьте подпись сохранённого примера. Сборка без `--verify-only`
создаёт одноразовый ключ. Для такой сборки задайте другой путь в `--out`,
чтобы сохранить проверяемую версию APK.

```sh
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --sensors \
  --out crates/orbita-apk/tests/sensors/Sensors.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --conditions \
  --out crates/orbita-apk/tests/conditions/Conditions.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --altitude \
  --out crates/orbita-apk/tests/altitude/Altitude.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --compass \
  --out crates/orbita-apk/tests/compass/Compass.apk --verify-only
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --sunset \
  --out crates/orbita-apk/tests/sunset/Sunset.apk --verify-only
python3 -B scripts/test_qemu_apk_sensors.py
python3 -B scripts/test_qemu_apk_plantlight.py
cargo test --locked -p orbita-mobile --lib sensor
cargo test --locked -p orbita-apk --features startup-probe --lib -- sensor decimal altitude compass vector signed_sunset window_
cargo test --locked -p orbita-apk --features startup-probe --lib -- close_root root_destroy
cargo test --locked -p orbita-ui --features test-kit --lib -- sensor android_root_back
```

Для гостевой проверки нужны тестовые сборки телефона и `gui_workflow_disk`
из этого дерева. Используйте отдельную папку для каждого запуска.

```sh
for mode in allow deny absent conditions disconnect altitude compass
do
  python3 -B scripts/qemu-apk-sensors.py --case "$mode" \
    --arm --ram 768 --image "$HANDSET_IMAGE" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/arm-sensors-$mode"
  python3 -B scripts/qemu-apk-sensors.py --case "$mode" \
    --efi "$PHONE_EFI" --pkg "$PACKAGES" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/x86-sensors-$mode"
done
```

Сценарий сверяет экран, журнал нативных событий и исходный файл
с установленной копией. Для `allow` и `conditions` сценарий сохраняет `sensor-events.json`
с последовательностью входных данных и числом обработанных событий.

Режим `altitude` меняет давление с 101 325 до 85 000 Па и обратно.
При повторном измерении высота должна вернуться к исходной, минимум
должен остаться снижен, а среднее должно измениться. Стенд проверяет
три строки на экране, счётчики событий и подпись пакета.

Режим `compass` проверяет чередование двух подписок, смену азимута и
наклонения, вырожденное поле и возврат к северу. После нажатия **Stop**
стенд меняет поле и проверяет отсутствие новых вызовов.

В режиме `disconnect` стенд намеренно прекращает ответы на запросы
после первого измерения 430 лк. Затем он возвращает устройство
с освещённостью 3 лк. Обработчик старой подписки больше не должен
вызываться. Повторная попытка чтения в этом окне показывает `No sensor`.

Отчёт `sensor-health.json` сохраняет сведения о доступности, паузах между
запросами на хосте и истечении сеансов в госте. Показания и координаты
в отчёт не попадают. При таймауте в режимах `allow`, `conditions`, `compass` и `altitude` флаг
`--retry-stale` допускает один новый запуск в каталоге `retry`, если
отладочный гость зафиксировал разрыв дольше 1600 мс. Старый сеанс
не восстанавливается. Новый запуск начинается с отдельного диска
и повторного подтверждения системного запроса.

### Совместимость с внешним APK

[LightMeter 1.0](https://github.com/KrisHHFI/One_Prompt_Light_Meter_App/releases/tag/build-1)
использует `SensorManager`, `Locale.US`, `String.format`,
арифметику `float` и `double`, логарифмы и округление. Для проверки
импортов без запуска нужен исходный `LightMeter.apk` из релиза `build-1`.
Его SHA-256 равен
`e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861`.

```sh
ORBITA_LIGHT_METER_APK="$PWD/LightMeter.apk" \
  cargo test --locked -p orbita-apk --features startup-probe --lib \
  original_light_meter_java_math_and_sensor_imports -- --ignored
```

Проверка охватывает три дескриптора `SensorManager` и 13 дескрипторов
Java в двух DEX. Для запуска отдельно проверяются подпись, разметка,
жизненный цикл и обработчики событий.

<a id="plant-light"></a>
### Подписанный Plant Light

[Plant Light 1.0](https://github.com/axel3762/plantlightapp/releases/tag/latest)
содержит два DEX. Для воспроизведения проверки загрузите `PlantLight.apk`
из сборки `143dd03`. Ссылка `latest` может меняться. Сверьте SHA-256
`ab56a4e686e68fea059515fd817a99ab44dc936f74a3b27020df9da3f8eba1e0`.

```sh
ORBITA_PLANT_LIGHT_APK="$PWD/PlantLight.apk" \
  cargo test --locked -p orbita-apk --features startup-probe --lib \
  original_plant_light_ -- --ignored
python3 -B scripts/qemu-apk-plantlight.py --verify-only \
  --apk PlantLight.apk --apksig "$ANDROID_TOOLS/apksig.jar"
```

На хосте проверяются пять обращений к датчикам, 12 методов Java,
72 сигнатуры Android, подпись, связи двух DEX и точки вызова служб
на обеих архитектурах. Конструктор `View` и родительский `onDraw`
связываются только внутри проверенного наследника `GraphView`.
Само стороннее приложение запускается в отдельной виртуальной машине.
Стенд закрепляет размер, SHA-256 и отпечаток ключа подписанта V2.
Исходный APK в репозиторий не входит.

Режим `allow` проверяет изменение освещённости 430 → 8 500 → 430 лк.
Стенд удерживает максимум, пока приложение не добавит точку на график.
Проверяются обе стороны пика, смена чисел на экране и число вызовов
из `onSensorChanged`, `Handler` и `onDraw`. В режимах `deny` и `absent`
кнопка **Start day log** должна быть недоступна. После касания на графике
не должно появиться замеров.

```sh
for mode in allow deny absent
do
  python3 -B scripts/qemu-apk-plantlight.py --case "$mode" \
    --apk PlantLight.apk --apksig "$ANDROID_TOOLS/apksig.jar" \
    --arm --ram 768 --image "$HANDSET_IMAGE" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/arm-plantlight-$mode"
  python3 -B scripts/qemu-apk-plantlight.py --case "$mode" \
    --apk PlantLight.apk --apksig "$ANDROID_TOOLS/apksig.jar" \
    --efi "$PHONE_EFI" --pkg "$PACKAGES" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/x86-plantlight-$mode"
done
```

Добавьте `--controls` при `--case allow`, чтобы нажать **Start day log**,
проверить затемнение внутри приложения и восстановить уровень при
**Stop day log**. Затем стенд выбирает **LED grow light** и
**Fern / low-light**. При тех же 430 лк результат меняется с примерно
8 до 7 мкмоль/(м²·с), а на экране появляется вывод о недостатке света.
Стенд также сверяет содержимое приватного хранилища `plantlight`,
оба индекса в `SharedPreferences` и отпечаток установленного APK.
Короткий журнал служит проверкой интерфейса. Для оценки дневной дозы
света приложению нужны реальные показания в течение дня.

Для проверки закрытия добавьте `--controls --close`. Стенд нажимает
**Назад**, сверяет завершение `onPause` и `onDestroy` в гостевом журнале,
меняет освещённость и ждёт дольше периода таймера. В каталоге новых
вызовов в APK быть не должно. Повторное открытие требует нового
разрешения. До ответа пользователя приложение не выполняет код, а
сохранённые настройки источника и растения остаются на диске.
Затем стенд повторно разрешает доступ при 430 лк и сохраняет кадр
`renewed-choices`. Он сверяет оба поля в `.prs`, маски подписей
**LED grow light** и **Fern / low-light**, показания и нативные вызовы
новой Activity. Кадр `restored` относится к более ранней проверке
возврата освещения до выбора растения.

Параметр `--download` разрешает загрузить недостающие входные файлы.
Если издатель переместил тег и заменил APK, проверка остановится до
запуска гостя. Используйте сохранённую копию сборки с указанной суммой.

### Яркость и сообщения главного потока

[Sunset.apk](../crates/orbita-apk/tests/sunset/Sunset.apk) и его
[исходный код](../crates/orbita-apk/tests/sunset/SunsetActivity.java)
показывают, как менять яркость одного окна через
`Window.getAttributes()`, `LayoutParams.screenBrightness` и
`Window.setAttributes()`. Нажмите **Start**. Надписи **Evening** и
**Night** последовательно сменятся на **Ready**. Нажатие **Cancel**
или уход из активного окна отменяет запланированный вызов через
`Handler.removeCallbacks`. Параметры `-1` и `0…1` означают системный
режим и относительную яркость. На экран накладывается затемнение
внутри активной карточки. Оболочка ограничивает затемнение по контрасту
текста с его фоном. Системные запросы, настройки яркости
устройства и остальные окна сохраняют свои уровни.
