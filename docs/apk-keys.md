# Аппаратные клавиши в Android-приложении

Пример [«Навигация»](../crates/orbita-apk/tests/pad/Pad.apk) показывает,
как [обработчики Activity](../crates/orbita-apk/tests/pad/PadActivity.java)
принимают события физической клавиатуры. Нажмите стрелку и подержите её.
При автоповторе в окне меняется число повторений. После отпускания
Activity покажет код клавиши и количество отдельных нажатий.

| Клавиша Orbita | Код Android |
| --- | --- |
| ↑ | `KEYCODE_DPAD_UP` · 19 |
| ↓ | `KEYCODE_DPAD_DOWN` · 20 |
| ← | `KEYCODE_DPAD_LEFT` · 21 |
| → | `KEYCODE_DPAD_RIGHT` · 22 |
| Пробел | `KEYCODE_SPACE` · 62 |
| Enter | `KEYCODE_ENTER` · 66 |

Rust-обработчик вызывает `onKeyDown` и `onKeyUp` текущей Activity.
В `KeyEvent` доступны `getKeyCode`, `getAction`, `getRepeatCount`,
`getMetaState` и `hasNoModifiers`. В одном кадре обрабатывается до
16 событий с общим лимитом времени интерпретатора. При смене окна
или блокировке состояние нажатий сбрасывается. Отпускание без нажатия
в текущем окне игнорируется.

Ввод доступен только в активном приложении, когда его не забрали
поле ввода, меню, запрос согласия или другое окно. Перед обработкой
оболочка сверяет текущий файл пакета. Текст, системные сочетания и
буквенные клавиши не передаются через этот интерфейс. Назначение
кнопок питания, громкости и других клавиш конкретного телефона
в эту проверку не входит.

```sh
python3 -B scripts/build-android-example.py --tools /path/to/sdk --pad --out target/Pad.apk
cargo test --locked -p orbita-apk --features storage keys
cargo test --locked -p orbita-ui --lib hardware_keys
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-web.py --pad --out target/apk-keys \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

### Проверка в гостевой системе

| Стрелка вправо | Стрелка вверх | Enter |
| --- | --- | --- |
| [![Первое нажатие, код 22](media/orbita-dec26-69-apk-pad-right.webp)](media/orbita-dec26-69-apk-pad-right.webp) | [![Второе нажатие, код 19](media/orbita-dec26-69-apk-pad-up.webp)](media/orbita-dec26-69-apk-pad-up.webp) | [![Третье нажатие, код 66](media/orbita-dec26-69-apk-pad-enter.webp)](media/orbita-dec26-69-apk-pad-enter.webp) |

26 декабря 2026 года телефон 69k в QEMU x86-64 скачал через
браузер и установил `Pad.apk` размером 8 396 байт. Между двумя
стрелками сценарий нажал `Q`. Область ответа осталась неизменной.
После отпускания Enter счётчик показал три нажатия. Получены
`X86_64_APK_WEB_PASS` и `X86_64_APK_KEYS_PASS`.
