# Батарея в Android-приложениях

Мост на Rust читает последний образец `Stats.devices.battery` окна Orbita.
Перед запуском, при обработке `ACTION_SEND` и на следующих кадрах доступны
наличие батареи, процент и направление тока. Переходы окна и повторная
отрисовка сами по себе не вызывают DEX. Запрос не опрашивает контроллер,
не выдаёт серийный номер, напряжение, историю, источник или состояние SIM.

`Context.getSystemService(BATTERY_SERVICE)` и
`Context.getSystemService(BatteryManager.class)` дают доступ к `isCharging()` и
`getIntProperty` для `BATTERY_PROPERTY_CAPACITY` и `BATTERY_PROPERTY_STATUS`.
Поддержан снимок `registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED))`.
В его `Intent` доступны `present`, `level`, `scale` и `status`. Ранее полученный
снимок остаётся прежним при изменении заряда. Регистрация обработчика,
другие рассылки и доступ к произвольным системным службам закрыты.

При отсутствии батареи `present` равен `false`. Свежий образец с нулевым
зарядом отличается от отсутствующего. Неизвестные числовые свойства
возвращают `Integer.MIN_VALUE` для приложений с `targetSdkVersion` от 28 и
ноль для более ранних целей Android. Из ста процентов заряда не делается
вывод о подключении к электросети. Если направление тока неизвестно,
состояние также остаётся неизвестным.

## Проверка

`crates/orbita-apk/tests/charge/ChargeActivity.java` собирается публичными
инструментами Android. При собственном запуске сборщика укажите новый путь,
поскольку подпись создаётся одноразовым ключом.

```sh
python3 scripts/build-android-example.py --tools "$ANDROID_TOOLS" --charge --out target/charge-new.apk
cargo test -p orbita-apk --features storage activity::power
cargo test -p orbita-ui --lib android_battery_manager
```

Контрактные тесты выполняют подписанный DEX, проверяют отсутствие батареи,
смену направления и новый образец при нажатии Refresh. Для воспроизводимого
теста интерфейса использованы входные данные эмулятора модема и прошивки.
Поддержка физического датчика зависит от драйвера устройства.
