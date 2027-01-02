# Измерение света в оригинальном APK

[LightMeter 1.0, build-1](https://github.com/KrisHHFI/One_Prompt_Light_Meter_App/releases/tag/build-1)
содержит два файла DEX. Сборка на стороне Orbita не нужна. В первом файле
находятся идентификаторы ресурсов приложения, во втором сама Activity и
подписки на нажатия. [Кадры из QEMU](screenshots.md#jan02-70-lightmeter)
показывают запуск, удержание, сброс и отказ.

```mermaid
sequenceDiagram
    actor U as Пользователь
    participant OS as Orbita Phone
    participant A as LightMeter в EL0 или CPL3
    participant S as Служба датчиков Orbita
    U->>OS: Установить и открыть
    OS->>OS: Сверить подпись, код и ресурсы
    OS->>U: Запросить чтение датчиков
    OS->>A: Создать окно, onCreate, onResume
    A->>OS: Получить SensorManager и TYPE_LIGHT
    alt Есть доступ и свежая выборка
        A->>S: registerListener
        S->>A: onSensorChanged
        A->>OS: Текст, шкала и состояние кнопок
        U->>A: Hold reading
        S->>A: Новое значение
        A->>OS: Обновить экстремумы, сохранить показание
    else Нет доступа или устройства
        OS-->>A: null
        A->>OS: Показать причину и отключить кнопки
    end
    U->>OS: Выйти на главный экран
    OS->>A: onPause
    OS->>S: Отозвать доступ окна
```

Перенос на другую архитектуру использует те же [правила связывания
ресурсов](apk-multidex.md), [обработчики D8](apk-listeners.md) и
[подписки датчиков](apk-sensors.md). Выборка создаётся виртуальным
источником Orbita. Её получает собственный Java-метод приложения,
скомпилированный для процессора гостя. На стороне ОС написаны обработчики
Android и Java в [orbita-apk](../crates/orbita-apk/src/activity.rs).
В тесте нет подключения к сети, Android, ART или виртуальной машины Java
внутри гостя.

## Как читать показания

| Что сделано | Крупное число, лк | Минимум и максимум, лк |
|---|---:|---:|
| Первая выборка 430 лк | 430 | 430 и 430 |
| Свет уменьшен до 3 лк | 302 | 3 и 430 |
| Нажато Hold reading, затем подано 33 000 лк | 302 | 3 и 33 000 |
| Нажато Resume, затем подано 400 лк | 7 198 | 3 и 33 000 |
| Нажато Reset min / max | 7 198 | Строка очищена |
| Подано 100 лк | 5 069 | 100 и 100 |

Показание и шкалу вычисляет приложение. После первой выборки оно берёт
70 % от предыдущего сглаженного значения и 30 % от нового. Во время
удержания меняются экстремумы и внутреннее сглаженное значение.
На экране остаются прежнее число, экспозиция и длина шкалы.
При первом измерении получаются 527 из 1 000 и EV 7,4 для ISO 100.

## Повторная проверка

Нужны [неизменённый APK](https://github.com/KrisHHFI/One_Prompt_Light_Meter_App/releases/download/build-1/LightMeter.apk)
и Android apksig 8.8.2. В репозитории этих внешних файлов нет.
[Проверяющий код](../scripts/fixtures/VerifyStoreApk.java) читает подпись
v2. Классы Android-приложения не загружаются в JVM хоста.

| Проверка | Ожидается |
|---|---|
| Файл | 12 433 байта |
| SHA-256 APK | `e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861` |
| SHA-256 сертификата | `9d438b72708b8e2b26bf274387331afb5685f45c8f3e72654bd2324d0798b629` |

```sh
export ORBITA_LIGHT_METER_APK="$PWD/LightMeter.apk"
cargo test --locked -p orbita-apk --lib -- --ignored light_meter
python3 -B -m unittest discover -s scripts -p test_qemu_apk_lightmeter.py
for mode in allow deny absent
do
  python3 -B scripts/qemu-apk-lightmeter.py --case "$mode" \
    --apk "$ORBITA_LIGHT_METER_APK" --apksig "$APKSIG" \
    --arm --ram 768 --image "$IMAGE" --verifier "$VERIFIER" \
    --out "target/lightmeter-arm64-$mode"
done
```

Для x86-64 замените `--arm --ram 768 --image "$IMAGE"` на
`--efi "$PHONE_EFI" --pkg "$PKG"` и используйте новые каталоги.
Подготовка образов описана в [инструкции по датчикам](apk-sensors.md).
Флаг `--download` позволяет получить файлы на хосте перед запуском
вместо явных `--apk` и `--apksig`.

При доступе [сценарий](../scripts/qemu-apk-lightmeter.py) проверяет
12 входов в машинный код приложения, 502 защищённых обращения и 258
вычислительных шагов. При отказе и без датчика ожидаются по четыре
входа, 71 обращение и 20 вычислительных шагов. Проверки включают
неизменность обеих копий пакета, форму и заполнение шести областей
гостевого кадра, доступность обеих кнопок и тишину после ухода с экрана.
В `result.json` сохраняются счётчики. Эталонные строки и числа проверяются
отдельно [тестом модели](../crates/orbita-apk/src/tests/light_meter.rs).
Тест не измеряет физическую точность датчика конкретного телефона.
