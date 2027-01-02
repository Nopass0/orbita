# Датчики движения и окружающей среды в Android-приложениях

[Подписанный Sensors.apk](../crates/orbita-apk/tests/sensors/Sensors.apk)
читает освещённость и ускорение из [службы датчиков Orbita](sensors.md).
[Conditions.apk](../crates/orbita-apk/tests/conditions/Conditions.apk)
отображает данные ещё шести датчиков.
Оба примера используют публичные классы Android. Их исходники содержат
[слушатель движения и света](../crates/orbita-apk/tests/sensors/SensorsActivity.java)
и [переключение шести датчиков](../crates/orbita-apk/tests/conditions/ConditionsActivity.java).
Orbita компилирует проверенный DEX для гостевого
процессора, а Rust обрабатывает запросы к устройству и доставляет события.

## Проверка вручную

1. Загрузите телефон с подключённым [эмулятором датчиков](sensors.md).
   Установите Sensors.apk и нажмите **Открыть**. На системном экране
   проверьте имя пакета `dev.orbita.sensors` и подпись.
2. Нажмите **Разрешить** и в приложении выберите **Light**. Введите
   `light 3`, затем `light 430` в терминале эмулятора. Значение на экране
   должно измениться без дополнительных нажатий.
3. Нажмите **Motion**. Команда `accel 0 1000 0` даст округлённое значение
   `Y 10 m/s²`, а `accel 0 0 1000` даст `Y 0 m/s²`.
4. Нажмите **Stop** и измените показания. Должна остаться надпись
   `Stopped`. Снова откройте пакет и откажитесь от доступа. Обе кнопки
   датчиков должны показать `No sensor`. При запуске без подключённого
   устройства это же состояние доступно сразу, без запроса разрешения.

В **Conditions** нажимайте **Next sensor**, чтобы по очереди увидеть
угловую скорость, магнитное поле, расстояние, давление, влажность и
температуру воздуха. Для проверки единиц измерения задайте
`gyro 1800 0 -900`. Вокруг оси X это 180°/с, на экране после округления
появится `Gyro X 3 rad/s`. **Stop** отключает слушателя.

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
| `Sensor.getStringType()`, `Sensor.getReportingMode()` | Строковый идентификатор Android и режим выдачи измерений |
| `registerListener(this, sensor, delay)` | По одной подписке на канал в текущей Activity |
| `unregisterListener(this, sensor)`, `unregisterListener(this)` | Отмена одной или обеих подписок |
| `onSensorChanged(SensorEvent)` | Чтение `sensor`, `values`, `timestamp`, `accuracy` в пределах вызова |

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
python3 -B scripts/test_qemu_apk_sensors.py
cargo test --locked -p orbita-mobile --lib sensor
cargo test --locked -p orbita-apk --features startup-probe --lib sensor
cargo test --locked -p orbita-ui --features test-kit --lib sensor
```

Для гостевой проверки нужны тестовые сборки телефона и `gui_workflow_disk`
из этого дерева. Используйте отдельную папку для каждого запуска.

```sh
for mode in allow deny absent conditions
do
  python3 -B scripts/qemu-apk-sensors.py --case "$mode" \
    --arm --image "$HANDSET_IMAGE" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/arm-sensors-$mode"
  python3 -B scripts/qemu-apk-sensors.py --case "$mode" \
    --efi "$PHONE_EFI" --pkg "$PACKAGES" --verifier "$GUI_WORKFLOW_DISK" \
    --out "target/x86-sensors-$mode"
done
```

Сценарий сверяет экран, журнал нативных событий и исходный файл
с установленной копией. Для `allow` и `conditions` сценарий сохраняет `sensor-events.json`
с последовательностью входных данных и числом обработанных событий.
