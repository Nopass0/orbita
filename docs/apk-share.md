# Отправка текста в Android-приложение

В сборке 69f Orbita Phone проверено подлинное приложение
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Оно не объявляет экран для запуска из меню. После установки в карточке
доступна кнопка **Поделиться…**. Введите строку, нажмите **Отправить**.
Только тогда срабатывает Android `ACTION_SEND`. Результат можно отклонить
или перенести в системный буфер отдельной кнопкой **Скопировать**.

| Подпись и фильтр | Результат DEX | Проверка вставки |
| --- | --- | --- |
| [![CopyText в установщике](media/orbita-dec26-69-apk-copy-review.webp)](media/orbita-dec26-69-apk-copy-review.webp) | [![Ответ CopyText](media/orbita-dec26-69-apk-copy-reply.webp)](media/orbita-dec26-69-apk-copy-reply.webp) | [![Проверка через Ctrl+V](media/orbita-dec26-69-apk-copy-paste.webp)](media/orbita-dec26-69-apk-copy-paste.webp) |

## Из ShareOut в CopyText

[ShareOut](../crates/orbita-apk/tests/shareout/ShareOutActivity.java)
показывает два способа передать текст. Кнопка **Share** использует
`CharSequence` и обычный SEND. Кнопка **Choose** использует строку
и системный выбор через `Intent.createChooser`. В обоих случаях
приложение предлагает строку для просмотра. Адресата выбираете вы.

В [«Альбоме»](apk-chooser.md) тот же вызов `Intent.createChooser`
открывает выбор фотографии, системную камеру или подтверждение ссылки.

Повторить два полных прогона можно с исходным APK CopyText 1.0,
библиотекой apksig 8.8.2 и собранным примером `gui_workflow_disk`.
Понадобится чистый выходной каталог для каждого гостя. На x86-64 нужна
сборка с `phone,test-kit` для регистрации событий ring 3.

```sh
python3 -B scripts/qemu-apk-shareout.py --arm --cpus 2 --image "$IMAGE" \
  --verifier "$VERIFIER" --apk "$COPYTEXT" --apksig "$APKSIG" --out target/share-arm
python3 -B scripts/qemu-apk-shareout.py --efi "$EFI" --pkg "$PKG" \
  --code "$OVMF_CODE" --vars "$OVMF_VARS" --verifier "$VERIFIER" \
  --apk "$COPYTEXT" --apksig "$APKSIG" --out target/share-x86
```

На первой загрузке запросы к локальному серверу получают два APK.
Сценарий сверяет сохранённые и установленные пакеты. На второй загрузке
сетевой карты уже нет. Сценарий отменяет передачу `cancel 10`, заменяет
ввод на `orbita 69`, выбирает CopyText и подтверждает действия
«Отправить» и «Скопировать». В конце он проверяет вставку и чтение
девяти байт из `/home/user/Документы/без имени.txt`.

В [обоих прогонах](screenshots.md#dec28-share) зарегистрировано
по шесть запусков скомпилированного кода. Число запросов к службам
по порядку равно 2, 13, 19, 23, 2, 22. Два последних запуска выполняют
код исходного CopyText, первые четыре относятся к ShareOut. Эти числа
не измеряют время от касания до появления экрана.

## Из редактора

1. Установите CopyText или [Echo](../crates/orbita-apk/tests/echo/).
2. Выделите слово или фрагмент одной строки. В меню правки нажмите
   **Поделиться текстом…** или используйте **Ctrl+E**.
3. Выберите получателя. Проверьте строку в открывшемся окне. Можно
   изменить её или нажать «Закрыть», чтобы отменить отправку.
4. Нажмите **Отправить**. Если приложение вернуло текст, сначала
   проверьте его и затем нажмите **Скопировать** по желанию.

Допустима одна непустая строка до 256 единиц UTF-16 и 512 байт UTF-8.
Выбирается только выделенный фрагмент. Исходный файл, путь, остальные
вкладки и буфер обмена получателю недоступны. Список строится по
манифестам установленных пакетов без запуска кода. Система проверяет
снимок пакета при выборе, в фоновом задании и перед выдачей строки.
Замена получателя требует повторного выбора. Блокировка сбрасывает
диалог с переданным фрагментом.

## Как работает мост

Приёмник должен быть включён, доступен извне, не требовать разрешения
для запуска и объявлять SEND, DEFAULT и `text/plain` либо `text/*`
в одном фильтре. Для отдельного обработчика без ярлыка обязателен явный
`android:exported="true"`. Он завершает обработку сразу и возвращает
текст на проверку пользователю.

Если один экран принимает и MAIN, и SEND, **Отправить** открывает его
с выбранной строкой. Для APK с целевым API до 31 допустимо историческое
значение `exported` по умолчанию. Это правило требует двух независимых
фильтров и того же общедоступного стартового экрана. Скрытые компоненты,
псевдонимы и получатели с правами на URI исключены. Запуск с ярлыка
по-прежнему открывает приложение без текста.

`Intent.getAction`, `getType`, `getStringExtra` и `getData` возвращают данные
текущей отправки. Поддерживаются `ClipData.newPlainText`, `setPrimaryClip`,
`android.text.ClipboardManager.setText` и `Toast.makeText`. Сообщение
«Copied to clipboard» относится к частному буферу Activity. Чтения
системного буфера из DEX нет. Произвольные MIME-типы, вложения и фоновые
службы в этот сценарий не входят.

### Как проверить получателя без запуска

В терминале Orbita выполните `android inspect CopyText.apk`. У CopyText
строка `activity -` означает отсутствие ярлыка запуска. Строка
`SEND text/plain io.github.AbdurazaaqMohammed.copy.MainActivity` указывает
класс, который может принять обычный текст. Карточка APK показывает
`SEND · text/plain` для такого получателя и `MAIN + SEND`, если текст
принимает сам стартовый экран, как в Relay. Отдельная Activity при наличии
другой стартовой Activity не входит в этот профиль.

На компьютере разработчика те же сведения можно получить у локального
файла. Второй вызов ищет конструктор и `onCreate(Bundle)` выбранного
класса во всех DEX. Если у Activity две роли, её методы выводятся один раз.

```sh
cargo run --locked -p orbita-apk --example inspect-apk -- CopyText.apk
cargo run --locked -p orbita-apk --example inspect-apk -- --lifecycle CopyText.apk
```

Для фильтров `text/*` и `text/plain` отчёт указывает доступный в Orbita
тип `text/plain`. Проверка не отправляет строку, не выполняет DEX и
не подтверждает пригодность пакета для установки.

### Интерактивное получение текста

[Личные заметки](../crates/orbita-apk/tests/relay/Relay.apk) показывают
разницу между событиями MAIN и SEND. С ярлыка открывается подсказка
«Share a note». Если поделиться текстом из редактора, кнопка
**Keep here** сохранит и прочитает строку через `getPrimaryClip`,
`getItemCount`, `getItemAt` и `coerceToText`. Используется только буфер
текущего запуска. **Forward** обращается к недоступному компоненту.
Orbita показывает сообщение и оставляет на экране прежние данные.
Ссылка в браузер автоматически не отправляется.

[Код Activity](../crates/orbita-apk/tests/relay/NoteActivity.java) делит
свободное место между кнопками в отношении 3 к 1 через
`LinearLayout.LayoutParams`. Для высоких окон учитывается вес элемента.
В коротких сохраняется минимальная высота кнопок и появляется прокрутка.
Надписи из `StringBuilder` могут содержать до 16 строк в `TextView`
и до четырёх в кнопках.

```sh
python3 -B scripts/build-android-example.py --relay --tools /path/to/tools --out /tmp/Relay.apk
cargo test --locked -p orbita-ui --lib -- android_interactive_share android_weighted_buttons
```

## Повторная проверка

В репозитории есть [Echo](../crates/orbita-apk/tests/echo/EchoActivity.java)
и [его пакет](../crates/orbita-apk/tests/echo/Echo.apk), собранный D8.
Сторонний APK в репозиторий не включён. Тест умеет скачивать известную
версию с проверкой SHA-256. Для работы без внешней сети замените
`--download` параметрами `--apk /путь/CopyText.v1.0.apk` и
`--apksig /путь/apksig-8.8.2.jar`.

```sh
cargo test --locked -p orbita-apk --features storage text_share
cargo test --locked -p orbita-ui android_text_share
cargo test --locked -p orbita-ui share_text
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-share.py --download --out target/proof-copytext \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
python3 -B scripts/qemu-apk-share.py --download --editor --out target/proof-editor \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

В прогоне 26 декабря 2026 года независимый Android ApkVerifier сверил
сертификат X.509 v1 и подпись APK v2. Браузер в QEMU загрузил все 10 128
байт с временного HTTP-сервера на хосте. Содержимое загрузки и установленной
копии совпало с оригиналом побайтно. После отправки «orbita 69» и отдельного
копирования тест снова открыл редактор, вставил текст через Ctrl+V и
сопоставил изображение поля с исходным вводом. Получены
`COPYTEXT_V2_X509_V1_PASS` и `X86_64_APK_COPYTEXT_SEND_PASS`.

### Из редактора Orbita в CopyText

| Выбор в редакторе | Ответ приложения | Проверка вставки |
| --- | --- | --- |
| [![Выделенная строка и получатель](media/orbita-dec26-69-apk-editor-picker.webp)](media/orbita-dec26-69-apk-editor-picker.webp) | [![Приватный ответ CopyText](media/orbita-dec26-69-apk-editor-reply.webp)](media/orbita-dec26-69-apk-editor-reply.webp) | [![Вставка в пустое поле](media/orbita-dec26-69-apk-editor-paste.webp)](media/orbita-dec26-69-apk-editor-paste.webp) |

Сборка 69i, QEMU x86-64, 2 vCPU, 480×1040. Браузер скачал CopyText
с локального сервера. Сценарий `qemu-apk-share.py --editor` установил
исходный APK размером 10 128 байт, вернулся на домашний экран и открыл
редактор. После Ctrl+A и Ctrl+E, выбора приложения и подтверждения
DEX получил строку `orbita 69`. После отдельной команды копирования
Ctrl+V вернул ту же строку. В журнале отмечены `X86_64_APK_EDITOR_SEND_PASS`
и `X86_64_APK_COPYTEXT_SEND_PASS`.

### Поделиться ссылкой с sView URL opener

| Установка | Открытие с рабочего стола | Выбор получателя в редакторе |
| --- | --- | --- |
| [![Подписанный APK](media/orbita-dec26-69-apk-sview-installed.webp)](media/orbita-dec26-69-apk-sview-installed.webp) | [![Первый запуск MAIN](media/orbita-dec26-69-apk-sview-main.webp)](media/orbita-dec26-69-apk-sview-main.webp) | [![Выбор приложения](media/orbita-dec26-69-apk-sview-picker.webp)](media/orbita-dec26-69-apk-sview-picker.webp) |

| Проверка строки | Два действия из DEX | Отсутствует приложение sView |
| --- | --- | --- |
| [![Подтверждение передачи строки](media/orbita-dec26-69-apk-sview-typed.webp)](media/orbita-dec26-69-apk-sview-typed.webp) | [![Действия для изображения и видео](media/orbita-dec26-69-apk-sview-sent.webp)](media/orbita-dec26-69-apk-sview-sent.webp) | [![Уведомление об отсутствии получателя](media/orbita-dec26-69-apk-sview-image.webp)](media/orbita-dec26-69-apk-sview-image.webp) |

Проверен [релиз v3](https://github.com/JackDesBwa/sViewURL/releases/tag/v3)
приложения `org.desbwa.sviewurl`. Исходный [APK](https://github.com/JackDesBwa/sViewURL/releases/download/v3/sViewURL.apk)
весит 20 814 байт. В нём DEX 035, 6 классов и 44 ссылки на методы.
SHA-256 файла `a68501fd8a7fef120bc2b6dc122f0bb8eb7924679ed1b12a45b1547cf85b8950`.
SHA-256 сертификата `f04f50ee6bf2e3e70d6621beeb4651260cb72fcb95f37f0d898121f1b5dd4897`.

Сборка 69t, QEMU x86-64, 2 vCPU, 480×1040. Android apksig проверил
подпись. Браузер Orbita скачал APK с временного HTTP-сервера на хосте.
Установщик проверил подпись v2. Содержимое загрузки и установленной
копии совпало с файлом релиза побайтно. Для запуска гостя перезагрузили
с отключённой сетевой картой. При открытии с рабочего стола получена
инструкция. На кадре 69t длинный текст обрезан справа.

После выделения `https://example.org/` в редакторе, Ctrl+E, выбора
приложения и подтверждения DEX получил `ACTION_SEND` с `EXTRA_TEXT`.
Вызваны оба [обработчика](https://github.com/JackDesBwa/sViewURL/blob/v3/src/main/java/org/desbwa/sviewurl/MainActivity.java).
Каждый запрашивает конкретный компонент отдельного приложения
`com.sview`. Оно отсутствует, поэтому Orbita сообщила об ошибке,
оставила кнопки доступными и никому не передала ссылку.
Просмотр изображения и воспроизведение видео этим тестом не проверяются.

```sh
python3 -B scripts/qemu-apk-sview.py --download --out target/apk-sview \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

Для локальных копий замените `--download` на `--apk /path/to/sViewURL.apk
--apksig /path/to/apksig.jar`. Флаг `--verify-only` выполняет только проверку
релиза. Результаты полного прогона в журнале — `SVIEW_SIGNATURE_V2_PASS`
и `X86_64_APK_SVIEW_INTERACTIVE_SEND_PASS`.

### CopyText после выключения и загрузки без сети

| Установленный пакет | Выбор в редакторе | Буфер приложения до подтверждения |
| --- | --- | --- |
| [![Установка CopyText](media/orbita-dec26-69-apk-copy-cold-installed.webp)](media/orbita-dec26-69-apk-copy-cold-installed.webp) | [![Редактор нашёл получателя после перезагрузки](media/orbita-dec26-69-apk-copy-cold-picker.webp)](media/orbita-dec26-69-apk-copy-cold-picker.webp) | [![Ответ DEX до копирования в систему](media/orbita-dec26-69-apk-copy-cold-reply.webp)](media/orbita-dec26-69-apk-copy-cold-reply.webp) |

| Введённый текст | Удаление в редакторе | Восстановление из буфера Orbita |
| --- | --- | --- |
| [![До передачи](media/orbita-dec26-69-apk-copy-cold-written.webp)](media/orbita-dec26-69-apk-copy-cold-written.webp) | [![Пустой документ](media/orbita-dec26-69-apk-copy-cold-empty.webp)](media/orbita-dec26-69-apk-copy-cold-empty.webp) | [![После Ctrl+V](media/orbita-dec26-69-apk-copy-cold-pasted.webp)](media/orbita-dec26-69-apk-copy-cold-pasted.webp) |

На телефоне 69u в QEMU x86-64 использован оригинальный пакет
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Браузер скачал его с временного HTTP-сервера на хосте. В первой загрузке
пользователь сохранил файл и подтвердил установку. Затем тот же диск
открыли в новом процессе QEMU без сетевой карты. Все 10 128 байт
загрузки и установленной копии совпали с проверенным файлом.

В режиме `--editor` редактор заново нашёл получателя. После подтверждения
кнопкой «Отправить» обработчик DEX вернул `orbita 69`. Отдельная кнопка
«Скопировать» передала эту строку из частного буфера в буфер Orbita.
Тест вернулся в исходный редактор, удалил весь текст и вставил результат
через Ctrl+V. В области 81 × 32 пикселя от точки (13, 110) различий
между исходной и восстановленной строками нет. Буфер хоста не использовался.
Результаты — `X86_64_APK_EDITOR_SEND_PASS`, `X86_64_APK_COPYTEXT_SEND_PASS`
и `X86_64_APK_COPYTEXT_COLD_PASS`.

На отдельном чистом диске повторён запуск из «Приложения → Android»
без редактора. После холодной загрузки доступны ввод строки, отправка,
копирование результата и повторная вставка в пустое поле получателя.
Обе команды в разделе [повторной проверки](#повторная-проверка) используют
изолированную вторую загрузку. Содержимое исходного APK в репозиторий
не добавляется.

### Перенос текста sView URL opener

| До переноса на 69t | После переноса на 69v |
| --- | --- |
| [![Подсказка обрывается](media/orbita-dec26-69-apk-sview-main.webp)](media/orbita-dec26-69-apk-sview-main.webp) | [![Подсказка полностью в двух строках](media/orbita-dec26-69-apk-sview-wrap.webp)](media/orbita-dec26-69-apk-sview-wrap.webp) |

Телефон 480 × 1040 в QEMU x86-64. Исходный пакет sView URL opener v3
размером 20 814 байт передан по локальному HTTP. После установки гость
отключён от сети и запущен с того же диска. Главное окно теперь показывает
обе строки инструкции. Тест `scripts/qemu-apk-sview.py` проверяет их
отдельно от кнопок выбора типа. Повторно пройдена отправка URL из
редактора с обоими вариантами MIME и возвратом после неподдерживаемого
вызова внешнего проигрывателя. Результат `X86_64_APK_SVIEW_INTERACTIVE_SEND_PASS`.

<a id="copytext-arm64"></a>
### Повторная проверка на ARM64

Для запуска нужны оригинальный CopyText 1.0, Android apksig 8.8.2, образ
Orbita Phone и утилита проверки диска `gui_workflow_disk`. Укажите пути
к этим четырём файлам. Каталог для результатов должен быть новым.

```sh
python3 scripts/qemu-arm-copytext.py --apk CopyText.apk --apksig apksig.jar \
  --image Orbita-Phone.Image --verifier target/release/examples/gui_workflow_disk \
  --ram 384 --cpus 2 --out target/copytext-arm64
```

Первая загрузка получает APK из локального HTTP-источника через браузер
телефона. Вторая использует тот же диск без сетевого адаптера. Обработчик
SEND запускается в EL0. Редактор после вставки сохраняет девять байтов
`orbita 69`. Тест сверяет их с файлом на диске и проверяет события исполнения
`ARM64_APK_EL0_PASS` до итоговой строки `ARM64_APK_COPYTEXT_COLD_PASS`.

[Сохранённый документ в гостевой системе](screenshots.md#copytext-arm-426).

## Две загрузки без сетевого адаптера

Задание [Published APKs on offline Orbita Phone](../.github/workflows/phone-receivers.yml)
проверяет sView URL opener v3, CopyText 1.0 и YouTube Link Copier 1.0. Выберите `arm64`, `x86_64`
или `both`. На хосте загружаются оригиналы APK и Android apksig 8.8.2.
До каждой установки проверяются размер, SHA-256, подпись v2 и сертификат
издателя. Классы APK на хосте не запускаются.

Для каждого приложения создаётся отдельный том OrbitaFS с одной
проверенной загрузкой. При первом включении проверяется отсутствие
установленной копии до нажатия кнопки установки. До открытия приложения
должно быть ровно ноль событий исполнения. При втором включении
проверяются исходный APK, установленная копия и сохранность байтов.
Обе загрузки проходят без сетевой карты.

* Для sViewURL сначала открывается инструкция. Затем редактор выделяет
  `https://example.org/` и передаёт строку через подтверждение.
  Обе кнопки запрашивают отсутствующий компонент `com.sview`. Для каждой
  проверяются собственный путь в DEX, надпись о недоступном приложении
  и возврат к обеим кнопкам. Изображение и видео не загружаются.
* Для CopyText редактор передаёт `orbita 69`. После отдельного подтверждения
  копирования редактор очищает текст, вставляет ответ и сохраняет файл
  `/home/user/Документы/без имени.txt`. В файле должны быть ровно девять
  заданных байтов. Буфер обмена хоста не используется.
* Для [YouTube Link Copier](#link-copier) выход должен отличаться от входа.
  Проверяется точная строка, полученная после исполнения кода APK.

В отчёте `boots` содержит события каждой загрузки. В строке события идут
размер машинного кода, число обращений к ядру и число шагов. На x86-64
разные события получают отдельные PID. На ARM64 проверяется изоляция EL0.
В артефакт входят только числовые отчёты и выбранные кадры 480 × 1040.
Диагностические кадры при ненулевом `exit` не подтверждают успешный тест.

### Повторный запуск на локальных файлах

Для готового образа ARM64 и собранного `gui_workflow_disk` выполните
следующую команду, указав оригинальный APK и Android apksig 8.8.2.

```sh
python3 -B scripts/qemu-apk-receivers.py --arm --ram 768 \
  --image target/orbita-phone-arm64.Image --out target/proof-sview-offline \
  --receiver sview --apk /path/to/sViewURL.apk --apksig /path/to/apksig.jar
```

Для CopyText используйте `--receiver copytext`, соответствующий APK и
новый каталог результатов. Для x86-64 замените `--arm --ram 768 --image …`
на `--cpu-accelerator kvm --efi … --pkg …`.

<a id="link-copier"></a>
## Проверка ссылки с YouTube Link Copier

В [оригинальном выпуске 1.0](https://github.com/yuhrim/youtube-link-copier/releases/tag/v1.0)
есть приёмник `ACTION_SEND`. Приложение запускается из меню отправки
выделенного текста. У него нет обычного стартового окна.
[Галерея](screenshots.md#jan02-70-share) показывает весь путь после выбора текста.

* Размер файла 45 927 байтов. SHA-256 файла
  `8d753e31c6b6327e65b23f4745c9b983bf4471b6eb7147c8a8d23a4d06b7cb87`.
* [Проверка на хосте](../scripts/fixtures/VerifyStoreApk.java) требует схемы
  v2 и v3 и сертификат с SHA-256
  `ac5fcd356cc6e4bf8fc4d036e4fb36bb25cb3fbae32c907569606affd3662670`.
  Эти значения принадлежат тесту. Диспетчер вызовов Android их не использует.
* Вход `https://youtu.be/abcdefghijk`. После выбора получателя выполняются
  конструктор и `onCreate`. [Статический инициализатор](../crates/orbita-apk/src/dex/read/constants.rs)
  создаёт объекты [Pattern](apk-regex.md) и [HashSet](apk-maps.md) только при
  первом обращении к классу. Дальше вызываются методы [URI](apk-uri.md)
  и строковые операции. Пользователь может отказаться от копирования.
* На новом диске после явного копирования, очистки редактора, вставки и
  сохранения проверяется содержимое файла `/home/user/Документы/без имени.txt`.
  Ожидаются только байты `https://www.youtube.com/watch?v=abcdefghijk`.
  На обоих процессорах у конструктора два обращения к ядру за два шага,
  у `onCreate` 273 обращения за 361 шаг. Воспроизведение YouTube этот
  сценарий не проверяет.

Локальная команда для DEX без QEMU

```sh
ORBITA_YOUTUBE_LINK_COPIER_APK="$PWD/YouTubeLinkCopier-1.0.apk" \
  cargo test --locked -p orbita-apk --lib -- --ignored original_youtube_link_copier
```

Для прогона на телефоне в команде выше замените получателя на
`--receiver linkcopier`, передайте тот же файл через `--apk` и укажите пустой
каталог вывода. Установленный файл имеет путь
`/home/user/Android/com.lemoncode.youtubelinkcopier.apk`. Бинарник
стороннего приложения не включён в репозиторий.
