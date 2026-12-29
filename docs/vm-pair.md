# Две виртуальные машины Orbita

Пара позволяет проверить обмен файлами, принять звонок на одном телефоне и
изменить положение второго. У каждой машины свои процесс QEMU, том OrbitaFS,
виртуальные модем и датчики, монитор QMP и журнал. Включённые устройства
появляются в гостевых ОС через именованные порты VirtIO.

Режимы Bluetooth и USB моделируются программно на одном хосте. Между гостями
передаются байты файла. Для USB доступность зависит от состояния виртуального
кабеля. Радиоконтроллер Bluetooth HCI, радиочастотная связь, MTP, ADB и
физическое USB-устройство в этом тесте не участвуют.

## Первый запуск

Понадобятся Unix-хост с `AF_UNIX` и `flock`, Python 3.10 или новее и QEMU
с TCG. Для ARM64 задайте `QEMU_ARM_BIN`, если `qemu-system-aarch64`
отсутствует в PATH. Для x86-64 используются `QEMU_BIN`, `ORBITA_VM_OVMF_CODE`
и `ORBITA_VM_OVMF_VARS`. Для нестандартной установки QEMU доступен
`QEMU_DATA`, а для локального диска пакетов — `ORBITA_PAIR_PACKAGES`.

Из корня репозитория соберите CLI и телефон. Подготовьте новый короткий путь
к приватному каталогу. Файлы виртуальных машин остаются в нём после выхода.

```sh
cargo build --locked -p orbita-vm
target/debug/orbita-vm build-handset
target/debug/orbita-vm pair init "$HOME/orbita-lab" --profile tools/orbita-vm/profiles/phones.json
target/debug/orbita-vm pair run "$HOME/orbita-lab"
```

Эквивалентный вызов из исходников — `python3 -B scripts/orbita_pair.py`
вместо `target/debug/orbita-vm pair`. Пример с двумя уже готовыми образами,
телефоном ARM64 в слоте A и телефоном UEFI x86-64 в слоте B.

```sh
target/debug/orbita-vm pair init "$HOME/orbita-mixed" --a arm64 --b phone \
  --a-image /path/to/phone.Image --b-image /path/to/BOOTX64.EFI
target/debug/orbita-vm pair show "$HOME/orbita-mixed"
target/debug/orbita-vm pair run "$HOME/orbita-mixed" --headless --smoke --timeout 300
```

`run` по умолчанию открывает два окна. `--headless` оставляет внешнее
управление через CLI и QMP. `--smoke` завершает обе машины после первого
кадра и обнаружения канала передачи каждым гостем. Маркер
`ORBITA_PAIR_BOOT_PASS` сам по себе не подтверждает передачу файла.

## Как передать файл

1. На обеих машинах откройте «Передача рядом» и выберите одинаковый режим.
   Устройствам соответствуют слоты A и B. Виртуальный кабель можно
   присоединять и отсоединять с хоста во время работы.
2. В «Файлах» откройте меню одного документа из домашней папки и выберите
   передачу. Проверьте имя второго устройства и нажмите «Отправить».
3. На втором устройстве сравните имя и размер, затем примите или отклоните
   запрос. До согласия получатель видит только описание. Отклонённый запрос
   не создаёт файл.
4. Откройте `/home/user/Загрузки` на принимающей стороне. Повторный приём
   `photo.jpg` создаёт `photo (2).jpg`, затем `photo (3).jpg`. Длинное имя
   сокращается по границам UTF-8 с учётом ограничения в 56 байт для старых томов и
   места для обычного расширения. Оригинал на отправителе остаётся прежним.

На один файл приходится до 4 МиБ включительно. Доступен одиночный обычный
файл под `/home/user`. Символьные и жёсткие ссылки, скрытые компоненты,
каталог Android и неоднозначные имена исключены. Гость не может выбрать
папку за вторую сторону или исполнить полученный файл автоматически.
Если оба пользователя отправили файлы одновременно, занятые получатели
отклонят оба предложения. Повторите одну передачу после закрытия сообщений.

## Внешние действия

Запустите команды из второго терминала. Все действия адресованы A, B или
общему кабелю. Применяются только виртуальные состояния. Для звонка
используйте вымышленный номер.

```sh
target/debug/orbita-vm pair status "$HOME/orbita-lab"
target/debug/orbita-vm pair stats "$HOME/orbita-lab"
target/debug/orbita-vm pair usb "$HOME/orbita-lab" off
target/debug/orbita-vm pair usb "$HOME/orbita-lab" on
target/debug/orbita-vm pair event "$HOME/orbita-lab" a battery 53+
target/debug/orbita-vm pair event "$HOME/orbita-lab" b signal 12
target/debug/orbita-vm pair event "$HOME/orbita-lab" b sim 5g
target/debug/orbita-vm pair event "$HOME/orbita-lab" b ring +10000000001
target/debug/orbita-vm pair event "$HOME/orbita-lab" b hangup
target/debug/orbita-vm pair event "$HOME/orbita-lab" a pose left
target/debug/orbita-vm pair event "$HOME/orbita-lab" a tilt -30 15
target/debug/orbita-vm pair event "$HOME/orbita-lab" a light 90
target/debug/orbita-vm pair event "$HOME/orbita-lab" a button lock
```

| Действие | Аргументы |
| --- | --- |
| `battery` | `none` или проценты 0–100, суффикс `+` показывает зарядку |
| `signal` | 0–31 или 99 для неизвестного уровня |
| `sim` | `none`, `pin`, `search`, `denied`, `2g`, `3g`, `4g`, `5g`, `roaming` |
| `ring`, `hangup`, `busy` | Номер для входящего, завершение или занято |
| `pose`, `tilt` | `portrait`, `left`, `right`, `desk`, `night` или два угла наклона |
| `button` | `lock`, `up` или `down` |
| `light`, `proximity`, `temperature`, `humidity`, `pressure`, `steps` | Значение соответствующего виртуального датчика |
| `accel`, `gyro`, `magnetic` | Три оси в единицах [модуля датчиков](../scripts/orbita_sensors.py) |
| `location` | `off` или тестовые широта, долгота и высота |

`status` различает подключение сокета, работу процесса, первый кадр и
обнаруженный гостем порт. `stats` раздельно считает подключения, кадры,
отброшенные сообщения, переданные байты USB и Bluetooth, предложения и
ответы о сохранённых копиях. Статистика не содержит имён файлов, содержимого
или номеров телефонов. Счётчики относятся к текущему процессу брокера.
При отключении кабеля продолжается передача Bluetooth. Команда
`disconnect DIR b` отключает весь канал B до `connect DIR b`. Операционная
система и виртуальные датчики продолжают работать.

## Управление каждой VM

```sh
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" a status
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" a tap 130 940
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" a hold 65 278
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" a swipe 368 8 368 570
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" b key esc
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" b screenshot
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" b pause
target/debug/orbita-vm pair qmp "$HOME/orbita-lab" b resume
target/debug/orbita-vm pair stop "$HOME/orbita-lab" b
target/debug/orbita-vm pair start "$HOME/orbita-lab" b
target/debug/orbita-vm pair stop "$HOME/orbita-lab" all
```

Координаты телефона задаются в пикселях исходного экрана 480×1040.
Команда `hold` удерживает палец 1,1 секунды и отпускает его, например для
вызова меню файла. Для рабочего стола в конце `tap`, `hold` или `swipe` добавьте ширину и высоту.
`screenshot` по явной команде создаёт новый PPM в папке выбранной машины.
Не держите QMP открытым другим клиентом при использовании этих команд.

Перед `stop` дождитесь сохранения гостевых данных. Команда запрашивает
завершение QEMU, при зависании останавливает процесс. Сохранение в гостевой
VFS подтверждается раньше физической синхронизации тома. После остановки
одного слота второй остаётся доступным, а `start` подключает тот же диск.
Когда обе машины остановлены, следующую сессию открывают через `run`.

## Профили и сценарии

Готовые шаблоны задают [два ARM64](../tools/orbita-vm/profiles/phones.json),
[разные архитектуры](../tools/orbita-vm/profiles/mixed.json) или
[ПК и телефон](../tools/orbita-vm/profiles/desktop.json). Для двух x86-64
достаточно `--a phone --b phone`. Поле `image` со значением `null` в шаблоне
указывает на обычный артефакт сборки. `init` разрешает его в абсолютный путь.
В `pair.json` можно независимо изменить параметры загружаемых гостей перед
запуском. Принимаются 1–4 vCPU, 384–1024 МиБ ОЗУ и 16–256 МиБ на диск.
Размер уже существующего тома должен совпадать с профилем.
`--a-camera` и `--b-camera` подключают демонстрационный видеопоток.

[Сценарий датчиков и звонка](../tools/orbita-vm/scenarios/mobile.json)
и [отключение кабеля](../tools/orbita-vm/scenarios/cable.json) состоят из
шагов `at_ms`, `guest`, `event` и `args`. Последовательность целиком
проверяется до отправки. Допустимы до 256 шагов в пределах часа, со временем
от начала сценария по неубыванию. В ошибке возвращается номер отклонённого
шага. Внешние команды оболочки, пути файлов или произвольный QMP сценарием
не принимаются.

```sh
target/debug/orbita-vm pair scenario "$HOME/orbita-lab" tools/orbita-vm/scenarios/mobile.json --check
target/debug/orbita-vm pair scenario "$HOME/orbita-lab" tools/orbita-vm/scenarios/mobile.json
target/debug/orbita-vm pair scenario "$HOME/orbita-lab" tools/orbita-vm/scenarios/cable.json
```

## Границы изоляции и проверки

```mermaid
sequenceDiagram
    participant A as Orbita A
    participant Host as Локальный брокер
    participant B as Orbita B
    A->>Host: HELLO, режим и имя
    Host->>B: HELLO
    B->>Host: HELLO в том же режиме
    Host->>A: HELLO
    A->>Host: OFFER, имя файла и размер
    Host->>B: Предложение
    opt Получатель согласился
        B->>A: ACCEPT через брокер
        loop Ограниченное окно данных
            A->>B: Фрагмент с точным смещением
            B->>A: Подтверждение количества байтов
        end
        B->>B: Запись копии под свободным именем
        B->>A: SAVED или ERROR
    end
```

`a/disk.img` и `b/disk.img` — отдельные приватные тома. В каждом каталоге
доступны `serial.log`, `qemu.log` и собственный `qmp.sock`. Для перезапуска
предыдущие журналы получают числовой суффикс. `run/a.sock`, `run/b.sock`
и `run/control.sock` создаются только в приватном каталоге владельца с правами
0700. Сетевые адаптеры, общая папка и общий буфер обмена отсутствуют.
Пользователь хоста, запускающий стенд, остаётся доверенным оператором.
Это предел локальной изоляции. Канал не шифрует данные внутри хоста.

Гости согласуют версию протокола через порт `org.orbita.nearby.v1`.
Смена кабеля или процесса меняет поколение, устаревшие пакеты отбрасываются.
Длина кадра ограничена 4096 байт, отправитель держит до восьми фрагментов
без подтверждения. При потере связи незавершённые данные отзываются.

```sh
cargo test --locked -p orbita-mobile -p orbita-vm
cargo test --locked -p orbita-ui --lib system::nearby
python3 -B scripts/test_orbita_nearby.py
python3 -B scripts/test_orbita_pair.py
```

[Проверка пары](../tools/orbita-vm/tests/pair_transport.rs) соединяет два
экземпляра гостевого Rust-кода с реальным Python-брокером, требует согласия
и сверяет все байты в обе стороны. Команда `pair run --smoke` проверяет загрузку двух систем и
подключение двух портов.

## Передача между двумя гостями через Проводник

Для повторения полного сценария на Unix соберите ARM64 Image и утилиту
чтения дисков. Последняя команда требует нового каталога, оставляет оба
тома для проверки и завершает только созданные ей виртуальные машины.

```sh
cargo run --locked -p orbita-vm -- build-handset
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-nearby.py --out "$(mktemp -d)/phones"
```

В каждой ВМ тест открывает «Сеть» и «Передача рядом» касаниями. Затем
удерживает файл и выбирает отправку из меню. До подтверждения счётчик
переданных байтов остаётся нулевым. При первом запросе по USB стенд
отсоединяет кабель. После подключения требуется новое предложение и
подтверждение. По завершении скрипт останавливает оба гостя, открывает
диски только на чтение, сравнивает содержимое и сохраняет `proof.json`
с SHA-256 и счётчиками каналов. Успех отмечен `ORBITA_PAIR_FILES_PASS`.

| Этап | Телефон A | Телефон B |
|---|---|---|
| Bluetooth, A → B, 95 017 байт | ![A ожидает ответа](media/orbita-dec24-pair-bluetooth-waiting-a.webp) | ![B подтверждает передачу](media/orbita-dec24-pair-bluetooth-approval-b.webp) |
| USB, B → A, 333 017 байт | ![A подтверждает передачу](media/orbita-dec24-pair-usb-approval-a.webp) | ![B ожидает ответа](media/orbita-dec24-pair-usb-waiting-b.webp) |
| Загрузки на разных дисках | ![На A лежит файл B](media/orbita-dec24-pair-downloads-a.webp) | ![На B лежит файл A](media/orbita-dec24-pair-downloads-b.webp) |
