# Счётчик Android на Orbita

## Собственный пример

[Исходный код Tally](../crates/orbita-apk/tests/tally/TallyActivity.java)
и [подписанный Tally.apk](../crates/orbita-apk/tests/tally/Tally.apk)
показывают работу отдельного Java-объекта в Activity. Пакет собирается
из исходников Android SDK. Подсистема Orbita проверяет DEX, исполняет
его через нативные обработчики Rust и сохраняет значения в профиле
приложения. Системные разрешения не требуются.

Установите пакет через экран Android на тестовом телефоне Orbita.
Нажмите **Decrease** при нуле, дважды **Increase**, затем **Decrease**.
Должно остаться значение 1. Повторно откройте пакет в том же профиле
и проверьте **Reset**. После сброса должно быть 0.

```sh
python3 -B scripts/build-android-example.py --tools "$ANDROID_TOOLS" --tally \
  --out crates/orbita-apk/tests/tally/Tally.apk --verify-only
cargo test --locked -p orbita-apk --features startup-probe --lib -- \
  tally_private private_creation private_mutation
```

Для собственной сборки укажите свежий путь в `--out` и уберите
`--verify-only`. У нового файла будет собственный тестовый ключ.

## Внешний пакет

[Orbit Counter 1.0.1](https://github.com/changwenting-web/orbit-counter-android-public/releases/tag/1.0.1)
использует Android 26+, целевой API 35. Исходный APK распространяется
автором отдельно от Orbita.

| Проверка | Значение |
| --- | --- |
| Имя файла | `orbit-counter-1.0.1.apk` |
| Идентификатор | `com.changwenting.orbitcounter` |
| Размер | 11 216 байт |
| SHA-256 файла | `a9388c0827499efd99172efea9e12c2556885f02646001890010f01d70bb5d1a` |
| SHA-256 сертификата APK v2 | `515c01e08ffb015a365642c73903bee21b63b672b338839b567d508583850e1b` |

Статическая проверка выполняется без вызова кода APK.

```sh
export ORBITA_ORBIT_COUNTER_APK="$PWD/orbit-counter-1.0.1.apk"
cargo test --locked -p orbita-apk --features startup-probe --lib -- \
  --ignored original_orbit_counter_signed_imports_and_admission_without_launch
```

Тест проверяет точный файл и сертификат, 28 импортов Android, статическую
совместимость DEX и соответствие нативных путей ARM64 и x86_64.
Android ApkVerifier можно запустить независимо от Rust.

```sh
python3 -B scripts/qemu-apk-orbit-counter.py --verify-only \
  --apk "$ORBITA_ORBIT_COUNTER_APK" --apksig "$ANDROID_TOOLS/apksig.jar" \
  --out target/orbit-counter-verify
```

## Стенд QEMU

Нужны образы Orbita Phone с тестовой поддержкой APK и
`gui_workflow_disk` из этой же ревизии. Сборка описана в
[проверке датчиков](apk-sensors.md). Сценарий создаёт временный диск,
проверяет размер, SHA-256 и сертификат v2 до загрузки гостя. Дальше
он подтверждает установку в гостевом интерфейсе, сравнивает исходный
и установленный пакеты и запускает Activity. На компьютере сборки APK
не исполняется.

```sh
python3 -B scripts/qemu-apk-orbit-counter.py --arm --ram 768 \
  --image "$HANDSET_IMAGE" --verifier "$GUI_WORKFLOW_DISK" \
  --apk "$ORBITA_ORBIT_COUNTER_APK" --apksig "$ANDROID_TOOLS/apksig.jar" \
  --out target/arm-orbit-counter
python3 -B scripts/qemu-apk-orbit-counter.py \
  --efi "$PHONE_EFI" --pkg "$PACKAGES" --verifier "$GUI_WORKFLOW_DISK" \
  --apk "$ORBITA_ORBIT_COUNTER_APK" --apksig "$ANDROID_TOOLS/apksig.jar" \
  --out target/x86-orbit-counter
```

С флагом `--rotate` после второго увеличения стенд меняет показания
виртуального акселерометра и проверяет восстановление счётчика через
`onSaveInstanceState` при повороте вправо и обратно. Для этого нужен
образ с поддержкой поворота дисплея. Параметр `--download` явно разрешает
сценарию скачать недостающие тестовые файлы. При переданных локальных
путях сеть не нужна.

В `result.json` записываются проверенный SHA-256 APK, пары нативных
счётчиков для каждого события и измерения кадров. Стенд ищет по фону
контейнер приложения и три кнопки, сравнивает подписи и растровые
контуры значений при переходах 0 → 0 → 1 → 2 → 1 → 0. Для каждой кнопки
проверяются восемь наиболее светлых точек внутри подписи. На тёмном фоне
оригинальной темы их контраст должен составлять не менее 4,5:1.

[Кадры с поворотом](screenshots.md#jan02-70-rotation) получены на ARM64.
При восстановлении для каждого из двух экземпляров `onCreate`
выполнено 157 обращений к службе и 210 шагов. Исправлена запись в
`SharedPreferences` на этом этапе. Сохранение и восстановление Bundle
не дают приложению разрешений на внешние действия.

## Границы реализации

У класса счётчика нет внешних зависимостей. Конструктор вызывается
в `onCreate`, а методы изменения обращаются к собственному приватному
полю типа `int`. Проверяются принадлежность поля классу, готовность
экземпляра и переходы у конструктора. Изменение финального поля
отклоняется. Для более общих классов с потоками, сторонними библиотеками
или произвольной иерархией объектов потребуются дополнительные API.

Виджеты заполняют только область приложения. Цвета текста сопоставляются
с фоном с учётом прозрачности. Кнопки сохраняют минимальную область
касания Orbita. Для заголовка 星轨计数器 и других надписей служит
[Orbita Han](../assets/fonts/OFL-OrbitaHan.txt). Материал шрифта читается
при первом подходящем символе. Поднабор содержит 3 755 иероглифов
GB 2312 первого уровня, пунктуацию и полноширинные символы. Проверить
воспроизводимость можно с пакетом Debian `fonts-noto-cjk`
версии `1:20240730+repack1-1` и `fonttools` 4.61.1.

```sh
python3 -B scripts/build-han-font.py \
  /usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc --out /tmp/orbita-han.otf
cmp /tmp/orbita-han.otf assets/fonts/OrbitaHan-Regular.otf
```
