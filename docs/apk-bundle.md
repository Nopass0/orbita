# Значения Bundle между экранами APK

[EnvelopeActivity](../crates/orbita-apk/tests/envelope/EnvelopeActivity.java)
берёт заметку из поля ввода, считает число символов и записывает текст,
заголовок, длину и флаг пустой строки в `android.os.Bundle`.
[NoteActivity](../crates/orbita-apk/tests/envelope/NoteActivity.java) открывается
по явному адресу внутри того же подписанного пакета. Кнопка Edit возвращает
к исходному экрану с набранным текстом.

```mermaid
sequenceDiagram
    participant E as EnvelopeActivity
    participant I as Intent
    participant N as NoteActivity
    E->>E: new Bundle(original)
    E->>E: Очистить original
    E->>I: putExtras(values)
    E->>E: Удалить текст из values
    E->>N: startActivity(intent)
    N->>I: getExtras()
    I-->>N: Отдельная копия
    N->>N: Прочитать длину и очистить копию
    N->>I: getCharSequenceExtra(EXTRA_TEXT)
    I-->>N: Текст из исходного Intent
    N->>E: finish()
```

## Возможности

- `Bundle` поддерживает создание, подсказку размера, копирование,
  `size`, `isEmpty`, `containsKey`, `remove`, `clear` и `putAll`.
- Ячейка содержит `int`, `boolean`, простой текст или `null`. Работают
  варианты `String` и `CharSequence` с явным значением по умолчанию или
  без него. Присутствующий ключ со значением `null` отличается от
  отсутствующего. Неподходящий тип возвращает значение по умолчанию.
- `Intent.getExtras()` выдаёт копию либо `null`, когда дополнительных
  значений нет. У локального явного намерения есть `putExtras`,
  `replaceExtras`, `removeExtra`, чтение и запись простого `CharSequence`.
  Содержимое замораживается при вызове `startActivity`.
- При приёме текста через `ACTION_SEND` доступны `EXTRA_TEXT` и
  `Intent.getClipData()` с одним текстовым элементом. Это ровно выбранный
  пользователем текст. В нём нет URI и ссылки на системный буфер обмена.
  Локальное содержимое буфера приложения от входящего текста не меняется.
- В снимке `ACTION_BATTERY_CHANGED` доступны те же поля, что и при чтении
  [заряда](apk-battery.md) через отдельные методы Intent.

## Границы

За один вызов разрешено создать до восьми Bundle. У каждого может быть
восемь ключей. Размер, переданный конструктору, не выделяет память заранее.
Длина строк и общий объём копирования ограничены бюджетом обработчика.
Слишком большое слияние отклоняется целиком. В этих данных отсутствуют
ссылки на другие объекты DEX, файловые дескрипторы и разрешения.
[Результат камеры](apk-camera.md) остаётся отдельным типом. Обычный Bundle
не может получить фотографию через перенос ссылки или подмену ключа.
Пока нет вложенных Bundle, `Parcel`, общих `Parcelable` и восстановления
состояния Activity после завершения процесса.

## Проверка

```sh
cargo test --locked -p orbita-apk --features storage -- bundle
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --envelope --out target/new-envelope.apk
cargo run --locked -p orbita-apk --example inspect-apk -- --android-api crates/orbita-apk/tests/envelope/Envelope.apk
```

Пять тестов проверяют обе Activity на DEX, Unicode, пустую строку, отмену
изменений в копии, перегрузки методов, ограничения памяти, попытки выдать
результат камеры за простые данные и изоляцию текста. Новая подпись
примера при собственной сборке относится к другому ключу.

[Повторный статический отчёт](android-api-report.md) показал, что у
Droid-ify 0.7.9 появились обработчики ещё для 10 сигнатур, у Neo Store
1.3.3 и AppMan 1.7 для восьми, у Galleries 1.0.0 для семи, у YouTube Link
Copier 1.0 для двух. Эти числа характеризуют только разрешение методов.
Проверка запуска этих приложений по ним невозможна.

## Проверка в госте

```sh
python3 -B scripts/qemu-apk-devices.py --envelope --efi "$PHONE_EFI" --pkg "$PKG_IMG" --verifier target/release/examples/gui_workflow_disk --out target/envelope
```

На [двух экранах в QEMU](screenshots.md#dec26-apk-envelope) с ядром 69envelope
проверены сохранение из браузера, явная установка, запуск, переход и
возврат в редактор. Файл в Загрузках и установленная копия совпали
с 8 396 байтами исходного APK. Локальный HTTP-сервер получил один GET.
После нажатия Preview внутри Activity отображается исходный текст
и его длина 17. Нажатие Edit восстанавливает прежнее поле.
Проверка завершилась маркером `X86_64_APK_DEVICES_PASS /envelope.apk`.
В журнале гостя ошибок нет.
