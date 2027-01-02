# Галерея Orbita OS

<a id="jan02-70-courier"></a>

## 2 января · Одно приложение Android запрашивает установку другого

В гостевой системе ARM64 [Courier](apk-archive.md#session) получает
по выбору пользователя копию **Sample.apk**. Выдать доступ ко всей
папке нельзя. Справа показана отмена уже подготовленной сессии.

<a href="media/orbita-jan02-70-courier-first-picker.webp"><img src="media/orbita-jan02-70-courier-first-picker.webp" width="200" alt="Выбор пакета в Загрузках"></a> <a href="media/orbita-jan02-70-courier-first-confirm.webp"><img src="media/orbita-jan02-70-courier-first-confirm.webp" width="200" alt="Разрешение передать один APK"></a> <a href="media/orbita-jan02-70-courier-discarded.webp"><img src="media/orbita-jan02-70-courier-discarded.webp" width="200" alt="Подготовка отменена"></a>

Во второй попытке Courier передаёт пакет на системную проверку подписи.
Запись в OrbitaFS происходит после нажатия **Установить**. На третьем
кадре виден новый путь к установленному пакету.

<a href="media/orbita-jan02-70-courier-staged.webp"><img src="media/orbita-jan02-70-courier-staged.webp" width="200" alt="Пакет готов к проверке"></a> <a href="media/orbita-jan02-70-courier-native-review.webp"><img src="media/orbita-jan02-70-courier-native-review.webp" width="200" alt="Системная проверка подписи и разрешений"></a> <a href="media/orbita-jan02-70-courier-installed-target.webp"><img src="media/orbita-jan02-70-courier-installed-target.webp" width="200" alt="Установленный Counter"></a>

Из системной карточки открыт **Counter**. Оба нажатия обрабатывает
установленный пакет в собственном процессе. Начальное значение 20
меняется на 27 и 24.

<a href="media/orbita-jan02-70-courier-counter-27.webp"><img src="media/orbita-jan02-70-courier-counter-27.webp" width="200" alt="Значение 27 после прибавления семи"></a> <a href="media/orbita-jan02-70-courier-counter-24.webp"><img src="media/orbita-jan02-70-courier-counter-24.webp" width="200" alt="Значение 24 после вычитания трёх"></a>

<a id="jan02-70-touch"></a>

## 2 января · Рисование пальцем в Android View

[Touch](apk-custom-view.md#рисование-пальцем) получает координаты внутри поля.
При касании и движении точка бирюзовая. Приложение отмечает отпускание
жёлтым. При выходе за край поля система отменяет жест. Поддерживается один
указатель. Кадры с виртуального телефона ARM64.

<a href="media/orbita-jan02-70-touch-press.webp"><img src="media/orbita-jan02-70-touch-press.webp" width="200" alt="Нажатие в верхней части поля"></a> <a href="media/orbita-jan02-70-touch-corner.webp"><img src="media/orbita-jan02-70-touch-corner.webp" width="200" alt="Перемещение вниз и вправо"></a> <a href="media/orbita-jan02-70-touch-release.webp"><img src="media/orbita-jan02-70-touch-release.webp" width="200" alt="Конечная точка после отпускания"></a>

Для [Plant Light](apk-sensors.md#plant-light) проверены возврат к
исходному показанию 430 лк после яркого света, затемнение окна при
старте журнала и новый запрос разрешения после закрытия приложения.

<a href="media/orbita-jan02-70-plant-restored.webp"><img src="media/orbita-jan02-70-plant-restored.webp" width="200" alt="Показание 430 лк после пика"></a> <a href="media/orbita-jan02-70-plant-logging.webp"><img src="media/orbita-jan02-70-plant-logging.webp" width="200" alt="Журнал активен и окно затемнено"></a> <a href="media/orbita-jan02-70-plant-renew.webp"><img src="media/orbita-jan02-70-plant-renew.webp" width="200" alt="Повторный запрос разрешения на датчики"></a>

После повторного разрешения датчика приложение показало 430 лк.
Сохранились светодиодная лампа и папоротник. График нового сеанса пуст.

<a href="media/orbita-jan02-70-plant-reopened.webp"><img src="media/orbita-jan02-70-plant-reopened.webp" width="200" alt="Новый сеанс с выбранной лампой и папоротником"></a>

<a id="jan02-70-plant"></a>

## 2 января · От показаний датчика до рекомендации для растения

В Orbita Phone запущен [оригинальный Plant Light 1.0](apk-sensors.md#plant-light).
Виртуальный датчик света в QEMU передаёт 430, затем 8 500 и снова 430 лк.
График строит само приложение. Пик остаётся на графике после
снижения яркости. В выпадающих списках выбраны светодиодная лампа и
папоротник. На последнем кадре виден результат для этой пары настроек.

<a href="media/orbita-jan02-70-plant-bright.webp"><img src="media/orbita-jan02-70-plant-bright.webp" width="200" alt="Показания при 8 500 лк"></a> <a href="media/orbita-jan02-70-plant-graph.webp"><img src="media/orbita-jan02-70-plant-graph.webp" width="200" alt="След максимума после уменьшения яркости"></a>

<a href="media/orbita-jan02-70-plant-list.webp"><img src="media/orbita-jan02-70-plant-list.webp" width="200" alt="Выбор вида растения"></a> <a href="media/orbita-jan02-70-plant-fern.webp"><img src="media/orbita-jan02-70-plant-fern.webp" width="200" alt="Рекомендация для папоротника"></a>

[Switchboard](apk-controls.md#spinner-listener) отдельно проверяет,
что при выборе города обработчик времени не вызывается.
У каждого списка свой объект, созданный приложением.

<a href="media/orbita-jan02-70-switch-city.webp"><img src="media/orbita-jan02-70-switch-city.webp" width="200" alt="Открыт список городов"></a> <a href="media/orbita-jan02-70-switch-noon.webp"><img src="media/orbita-jan02-70-switch-noon.webp" width="200" alt="Выбрано новое время"></a>

<a id="jan02-70-sketch"></a>

## 2 января · Приложение рисует свой график

[Sketch](apk-custom-view.md) хранит ряд значений в объекте View.
По нажатию **Sample** появляется новый отсчёт. После очистки добавлена одна точка.
На ARM64 и x86-64 пять снимков области графика совпали попиксельно, включая
повторный показ без изменений. Все кадры этого раздела сняты на ARM64.

<a href="media/orbita-jan02-70-sketch-start.webp"><img src="media/orbita-jan02-70-sketch-start.webp" width="200" alt="Исходная кривая"></a> <a href="media/orbita-jan02-70-sketch-next.webp"><img src="media/orbita-jan02-70-sketch-next.webp" width="200" alt="Добавлен новый отсчёт"></a>

<a href="media/orbita-jan02-70-sketch-empty.webp"><img src="media/orbita-jan02-70-sketch-empty.webp" width="200" alt="Точки графика удалены"></a> <a href="media/orbita-jan02-70-sketch-single.webp"><img src="media/orbita-jan02-70-sketch-single.webp" width="200" alt="Новая серия с одной точкой"></a>

<a id="jan02-70-rotation"></a>

## 2 января · Поворот экрана в приложениях Android

На ARM64 в QEMU с 768 МиБ памяти запущен [оригинальный Orbit Counter 1.0.1](apk-orbit-counter.md).
На счётчике 2. Меняется положение виртуального телефона. После обоих
поворотов остаётся 2, исходные надписи приложения читаются. Кнопки
уменьшения и сброса снова доступны. Нажатие на сброс даёт 0.

<a href="media/orbita-jan02-70-counter-side.webp"><img src="media/orbita-jan02-70-counter-side.webp" width="656" alt="Счётчик 2 после поворота направо"></a>

<a href="media/orbita-jan02-70-counter-two.webp"><img src="media/orbita-jan02-70-counter-two.webp" width="202" alt="Значение 2 до поворота"></a> <a href="media/orbita-jan02-70-counter-return.webp"><img src="media/orbita-jan02-70-counter-return.webp" width="202" alt="Значение 2 после возврата"></a> <a href="media/orbita-jan02-70-counter-reset.webp"><img src="media/orbita-jan02-70-counter-reset.webp" width="202" alt="Сброс на 0"></a>

[Rotation](apk-viewport.md#recreation) дополнительно считает вызовы
восстановления. После первого нажатия на **Add one** видна пара 1/0.
При повороте вправо появляется 1/1, а нажатие по новым координатам даёт 2/1.
На вертикальном экране видна пара 2/2. Вторая строка кнопок также реагирует.

<a href="media/orbita-jan02-70-rotation-landscape.webp"><img src="media/orbita-jan02-70-rotation-landscape.webp" width="656" alt="Первое восстановление в альбомной ориентации"></a>

<a href="media/orbita-jan02-70-rotation-second.webp"><img src="media/orbita-jan02-70-rotation-second.webp" width="656" alt="Добавлена единица касанием после поворота"></a>

<a href="media/orbita-jan02-70-rotation-added.webp"><img src="media/orbita-jan02-70-rotation-added.webp" width="220" alt="Одно нажатие до поворота"></a> <a href="media/orbita-jan02-70-rotation-back.webp"><img src="media/orbita-jan02-70-rotation-back.webp" width="220" alt="Два нажатия, два восстановления"></a>

[Adaptive](apk-viewport.md#recreation) сам запрашивает горизонтальную ориентацию.
Список кнопок перестраивается при выборе `layout-land-night`. Затем запуск
`setRequestedOrientation(-1)` возвращает управление системе. Горизонтальные
кадры показаны в направлении чтения. Сырые снимки и журнал лежат в каталоге
результатов каждого прогона.

<a href="media/orbita-jan02-70-adaptive-side.webp"><img src="media/orbita-jan02-70-adaptive-side.webp" width="656" alt="Wide night и два действия в одном ряду"></a>

<a href="media/orbita-jan02-70-adaptive-open.webp"><img src="media/orbita-jan02-70-adaptive-open.webp" width="202" alt="Автоматический режим, 0 поворотов"></a> <a href="media/orbita-jan02-70-adaptive-back.webp"><img src="media/orbita-jan02-70-adaptive-back.webp" width="202" alt="Портретный режим, 2 поворота"></a> <a href="media/orbita-jan02-70-adaptive-auto.webp"><img src="media/orbita-jan02-70-adaptive-auto.webp" width="202" alt="Снова автоматический режим"></a>

<a id="jan02-70-canvas"></a>

## 2 января · Рисование и измерения в подписанных APK

[Plot и Dial](apk-canvas.md) рисуют через `Canvas`, `Paint`, `Path` и `Bitmap`.
В Plot меняются кривая, текущая точка и подпись. Нажатие **Next reading**
возвращает исходные 240 лк. Во всех 53 550 пикселях графика результат
возврата совпал с исходным на ARM64 и x86-64.

<a href="media/orbita-jan02-70-plot-first.webp"><img src="media/orbita-jan02-70-plot-first.webp" width="202" alt="Plot 240 лк"></a> <a href="media/orbita-jan02-70-plot-next.webp"><img src="media/orbita-jan02-70-plot-next.webp" width="202" alt="Plot 420 лк"></a> <a href="media/orbita-jan02-70-plot-return.webp"><img src="media/orbita-jan02-70-plot-return.webp" width="202" alt="Возврат к 240 лк"></a>

<a href="media/orbita-jan02-70-dial-initial.webp"><img src="media/orbita-jan02-70-dial-initial.webp" width="220" alt="Dial до изменения"></a> <a href="media/orbita-jan02-70-dial-changed.webp"><img src="media/orbita-jan02-70-dial-changed.webp" width="220" alt="Dial после изменения"></a>

[Compass и Altitude](apk-sensors.md) получают измерения виртуальных датчиков.
Смена направления поля даёт 270° и −45°. При вырожденной матрице компас
предупреждает о нестабильном поле. Во втором примере давление 850 гПа
соответствует оценке высоты 1 482 м. Это проверка реакций APK
на заданные данные датчиков в госте QEMU.

<a href="media/orbita-jan02-70-compass-north.webp"><img src="media/orbita-jan02-70-compass-north.webp" width="202" alt="Направление на магнитный север"></a> <a href="media/orbita-jan02-70-compass-west.webp"><img src="media/orbita-jan02-70-compass-west.webp" width="202" alt="Поворот магнитного поля"></a> <a href="media/orbita-jan02-70-compass-pole.webp"><img src="media/orbita-jan02-70-compass-pole.webp" width="202" alt="Нестабильное поле"></a>

<a href="media/orbita-jan02-70-altitude-high.webp"><img src="media/orbita-jan02-70-altitude-high.webp" width="220" alt="Давление 850 гПа"></a> <a href="media/orbita-jan02-70-altitude-return.webp"><img src="media/orbita-jan02-70-altitude-return.webp" width="220" alt="Возврат к 1 013,25 гПа"></a>

<a id="jan02-70-lightmeter"></a>

## 2 января · Оригинальный LightMeter получает показания от Orbita

Снимки ARM64 в QEMU TCG, 768 МиБ ОЗУ, virtio-gpu, 480×1040, масштаб
100 %. Во всех окнах исполняется [один публичный APK](apk-lightmeter.md).
Изображения сохранены из QMP без замены текста и без потерь.
Вместо физического датчика работает виртуальный источник телефона.

| Первый замер | После затемнения | Удержание |
|---|---|---|
| [![430 лк](media/orbita-jan02-70-lightmeter-bright.webp)](media/orbita-jan02-70-lightmeter-bright.webp) | ![302 лк](media/orbita-jan02-70-lightmeter-dark.webp) | ![Удержание](media/orbita-jan02-70-lightmeter-held.webp) |

| Пик 33 000 лк при удержании | Возобновление | Обновление показания |
|---|---|---|
| ![Изменилась строка максимума](media/orbita-jan02-70-lightmeter-peak.webp) | ![Отпущена кнопка](media/orbita-jan02-70-lightmeter-resume.webp) | ![7 198 лк](media/orbita-jan02-70-lightmeter-daylight.webp) |

| Сброс диапазона | Новый диапазон | Доступ запрещён |
|---|---|---|
| ![Без минимума и максимума](media/orbita-jan02-70-lightmeter-cleared.webp) | ![От 100 до 100 лк](media/orbita-jan02-70-lightmeter-new.webp) | ![Нет показаний и кнопки неактивны](media/orbita-jan02-70-lightmeter-unavailable.webp) |

<a id="jan02-70-share"></a>

## 2 января · Обмен ссылкой между приложениями в Orbita Phone

### Редактор → YouTube Link Copier → редактор

На телефоне выбран короткий адрес `https://youtu.be/abcdefghijk`.
Установленный из [публичного APK](https://github.com/yuhrim/youtube-link-copier/releases/tag/v1.0)
обработчик получил ровно эту строку. Своим кодом он распознал идентификатор
и вернул ссылку формата `watch?v=…`. После подтверждения копирования
редактор вставил и сохранил все 43 байта результата. Это проверка обмена
текстом без сетевой карты. Видео во время теста не открывается.

| Выбор получателя | Ответ APK | Вставка в редактор |
|---|---|---|
| <img src="media/orbita-jan02-70-link-picker.webp" width="220" alt="Получатель из установленных пакетов"> | <img src="media/orbita-jan02-70-link-reply.webp" width="220" alt="Преобразованная ссылка до копирования"> | <img src="media/orbita-jan02-70-link-pasted.webp" width="220" alt="Полный адрес в редакторе Orbita"> |

Кадры ARM64. [Подпись, путь и повторная проверка](apk-share.md#link-copier).

<a id="jan02-70-apk"></a>

## 2 января · Подписанные APK вызывают службы Orbita

QEMU TCG, Orbita Phone 480×1040, масштаб 100 %. На ARM64 вывод идёт
через virtio-gpu BGRA8888, на x86-64 через virtio-2d. Скриншоты
сняты через QMP без изменения размера. Во всех примерах один и тот
же APK проходит проверку подписи и исполняется с правами пользователя
на обеих архитектурах. DEX компилируется в код для EL0 или CPL3,
обработчики API написаны на Rust. Каждый пример начинается с нового диска.

### Заказ приходит в центр уведомлений

Установленный [Pending](../crates/orbita-apk/tests/pending) называется
**Orders**. Нажатие на карточку вызвало его собственный закрытый экран.
На первой иллюстрации видны два разных отправителя. Уведомление об
установке создала система. Уведомление о заказе создал APK.

| Центр уведомлений, ARM64 | После нажатия, ARM64 |
| --- | --- |
| [![Уведомление о заказе](media/orbita-jan02-70-pending.webp)](media/orbita-jan02-70-pending.webp) | [![Заказ готов, забрать у стойки 6](media/orbita-jan02-70-detail.webp)](media/orbita-jan02-70-detail.webp) |

[Сценарий нажатия](../scripts/qemu-apk-pending.py) проверил и возврат.
Открытие шторки не запускает приложение. Два дополнительных события
в журнале появились только после нажатия на уведомление. При возврате
карточка исчезла. [Условия доступа](apk-notifications.md).

### Обновление и отмена в одной карточке

После отказа пользователя в истории осталась только карточка установки.
После подтверждения [Notices](../crates/orbita-apk/tests/notices) отправило
заказ. Закрыли шторку, нажали **Update** и открыли её снова.
Текст изменился в прежней карточке. После отмены видна только установка.

| Первое сообщение | После Update | После Cancel |
| --- | --- | --- |
| ![Заказ готов](media/orbita-jan02-70-notice-ready.webp) | ![Заказ выдан](media/orbita-jan02-70-notice-collected.webp) | ![Карточка снята](media/orbita-jan02-70-notice-cancel.webp) |

### Данные от виртуального устройства

В [Sensors](../crates/orbita-apk/tests/sensors) после подтверждения
доступа нажали **Light** и изменили вход датчика. APK получил новые
значения через `onSensorChanged`. Отдельно проверены отказ и отсутствие
датчика. Физический телефон в этом тесте не подключался.

| Разрешение | Яркий свет | Слабый свет |
| --- | --- | --- |
| [![Запрос доступа в Orbita](media/orbita-jan02-70-permission.webp)](media/orbita-jan02-70-permission.webp) | [![430 люкс](media/orbita-jan02-70-bright.webp)](media/orbita-jan02-70-bright.webp) | [![3 люкса](media/orbita-jan02-70-dim.webp)](media/orbita-jan02-70-dim.webp) |

[Сценарий проверки датчиков](../scripts/qemu-apk-sensors.py) ·
[Проверка виртуального вибромотора](apk-haptics.md)

### Один момент времени в двух поясах

[Meridian](../crates/orbita-apk/tests/meridian) показывает
29 февраля 2024 года, 23:30 UTC. В Непале в этот момент уже 1 марта.
После выбора `Local time` приложение получило пояс чистого профиля
Orbita, UTC. На обеих архитектурах совпали все шесть событий с 280
вызовами служб и 64 вычислениями, а также пиксельные маски подписей.

| UTC | Непал |
| --- | --- |
| [![29 февраля в UTC](media/orbita-jan02-70-utc.webp)](media/orbita-jan02-70-utc.webp) | [![1 марта в Непале](media/orbita-jan02-70-nepal.webp)](media/orbita-jan02-70-nepal.webp) |

[Повторить переключение часовых поясов](../scripts/qemu-apk-meridian.py)

### Изменения коллекций из DEX

| Ballot, ARM64 | Stock, x86-64 |
| --- | --- |
| [![Количество голосов](media/orbita-jan02-70-ballot.webp)](media/orbita-jan02-70-ballot.webp) | [![Одна оставшаяся позиция](media/orbita-jan02-70-stock.webp)](media/orbita-jan02-70-stock.webp) |

Первое приложение считает голоса, второе обходит складские остатки,
меняет количество через `Map.Entry.setValue` и удаляет пустые позиции
через `Iterator.remove`. [Описание проверок](apk-maps.md) и
[сценарии в госте](../scripts/qemu-apk-services.py).

<a id="jan02-source"></a>

## 2 января · Запуск команды из OrbitaFS и смена прав

Сборка `07752672`, стандартное ядро x86-64, QEMU TCG, один процессор,
768 МиБ памяти. Рабочий стол 1920×1080, UEFI GOP, программная отрисовка,
масштаб 100 %. В домашнем каталоге под именем `old` лежит статическая
версия `cksum` из sbase. Вторая попытка запуска после снятия права
исполнения заканчивается кодом 1. После возврата права программа снова
вычисляет `2338217840` для тех же 12 байт.

![Команда cksum в терминале Orbita до и после смены прав](media/terminal-source-20270102.webp)

[Входные данные и результаты трёх команд](native-compatibility.md#static-commands-gop)
проверены по файлам тома после остановки.

<a id="jan02-journals"></a>

## 2 января · Ответ сервера и локальный отказ в DevTools

Браузер Orbita с прямым запуском V8. Сборка `7419de4d`, x86-64,
QEMU с KVM, UEFI GOP, программная отрисовка при масштабе 100 %.
[Тестовая страница](../scripts/fixtures/web/journal.html) работает с локальным
сервером стенда. Вкладка «Сеть» показывает ответ HTTP 404 на запрос
прогноза. В «Консоли» фильтр `warn` оставляет две строки из четырёх.
Вторая строка объясняет, почему другой запрос не покинул браузер.

| Рабочий стол, 1920×1080 | Телефон, 480×1040 |
|---|---|
| ![Фильтр предупреждений на рабочем столе](media/orbita-jan02-desktop-console-filtered.webp) | <img src="media/orbita-jan02-phone-console-filtered.webp" alt="Предупреждения на телефоне" width="205"> |
| ![Ответ 404 на рабочем столе](media/orbita-jan02-desktop-network-response.webp) | <img src="media/orbita-jan02-phone-network-response.webp" alt="Ответ 404 на телефоне" width="205"> |

В обоих прогонах [сценарий](browser-v8.md#запись-проверки-журналов-devtools)
сверил обращения к серверу и фактические записи из OrbitaFS. Телефон
использует вертикальный экран испытательного стенда.

<a id="dec30-mainqueue"></a>

## 30 декабря · Отложенная задача и повторное чтение в Orbita Phone

| MainQueue на x86-64 | AppRead на ARM64 |
|---|---|
| ![Вторая пара задач завершена](media/orbita-dec30-x64-mainqueue.png) | ![Заголовок прочитан при повторном открытии](media/orbita-dec30-arm-appread.png) |

Кадры 480×1040 при масштабе 100 %, программная отрисовка. Внешний
стенд QEMU TCG, вывод через UEFI GOP на x86-64 и virtio-gpu на ARM64.
Сборка ядра и оболочки `bb1d7794`, сеть выключена. Примеры подписаны
тестовыми ключами. Каждый APK установлен через карточку и проверен на
обеих архитектурах. В [MainQueue](apk-native.md#главная-очередь-android)
нажатие и два вызова `run` повторились дважды. В [AppRead](apk-native.md#проверка-appread-в-orbita-phone)
после записи заголовка следующее открытие подтвердило его содержимое.
После очистки новый запуск снова показал **Ready**. Сверены все
11 событий и пять состояний хранилища в журнале каждой платформы.

<a id="dec30-shared"></a>

## 30 декабря · Запуск с USB и общий файл в OrbitaFS

На настольных кадрах QEMU загружает Orbita x86-64 через UEFI GOP.
Размер 1920×1080, масштаб 100 %. В приложениях использованы их
исходные файлы. Для проверок диска и команд выбран TCG, для Telegram
и Discord выбран KVM. Все четыре сценария работали без сети.

| Telegram Desktop с USB | Discord Setup после Retry |
|---|---|
| ![Приветствие Telegram](media/orbita-dec30-usb-release.webp) | ![Установщик Discord](media/orbita-dec30-discord-retry.webp) |

[Telegram на двух ядрах](https://github.com/Nopass0/orbita/actions/runs/52797905368)
открыл приветствие за 1875,997 мс по медиане трёх холодных запусков
выбранной сборки, контроль дал 2063,555 мс. Отсчёт ведётся от отпускания
кнопки до получения снимка. В [установщике Discord](https://github.com/Nopass0/orbita/actions/runs/52804599703)
повторная попытка вернула экран приостановки. После Cancel процесс завершился.
Клиент Discord ещё не установлен.

| [Steam](steam.md) спрашивает об установке | Проверка отмены и ссылок |
|---|---|
| ![Вопрос сценария](media/orbita-dec30-steam-question.webp) | ![После Esc](media/orbita-dec30-steam-checked.webp) |

Сценарий `debian-setup` из пакета Steam дошёл до `yad`. После Esc
ответ на вопрос равен 1. Проверены обе ссылки и отсутствие незавершённой
установки. Загрузка клиента в этот тест не входит.

| [Win64 изменил файл и прочёл его размер](desktop-files.md) | Linux прочитал его после перезагрузки |
|---|---|
| ![Результат Win64](media/orbita-dec30-win-info.webp) | ![Результат второй загрузки](media/orbita-dec30-win-check.webp) |

Linux записал исходный файл. Программа Win64 увеличила результат до 8193
байт и вернула ему длину 30 байт. После перезагрузки программа Linux
сверила содержимое, размер и время изменения в той же OrbitaFS.

### Приложения и проверка подписанного файла на телефоне

Размер кадров 480×1040, масштаб 100 %, программная отрисовка.
На x86-64 вывод через UEFI GOP, на ARM64 через virtio-gpu. Стенд QEMU TCG.

| Hello World Self-Aware 1.1.0 на x86-64 | Тот же выпуск на ARM64 |
|---|---|
| ![Долгое нажатие на x86-64](media/orbita-dec30-release-x64.webp) | ![Долгое нажатие на ARM64](media/orbita-dec30-release-arm.webp) |

После долгого нажатия исходный APK подтвердил копирование. Текст остался
в буфере приложения. Два отдельных тестовых APK на ARM64 повторно открыли
экран после запуска своего провайдера. В журнале Origin 102 вызова служб
Orbita, в Epoch 84. В каждом тесте проверено шесть событий.

| Origin повторно проверил authority | Epoch повторно запустил провайдер |
|---|---|
| ![Authority OK](media/orbita-dec30-origin-arm.webp) | ![Provider ready](media/orbita-dec30-epoch-arm.webp) |

| Карточка Telegram FOSS Beta 10.14.3 на x86-64 | SHA-256 файла в терминале |
|---|---|
| ![Сертификат и файл](media/orbita-dec30-foss-hash.webp) | ![Вставка из буфера](media/orbita-dec30-foss-paste.webp) |

[Telegram FOSS](telegram-foss.md) превышает текущий предел установки.
В этом тесте проверены просмотр файла размером 125 978 938 байт, подпись
APK v2 и вставка полного SHA-256 из карточки. Код приложения не запускался.

## 2026-12-30 · Инструменты разработчика на телефоне

[Локальная страница и её журнал](https://github.com/Nopass0/orbita/actions/runs/52800790904)
открыты в Orbita Phone x86-64, UEFI GOP, 480×1040, 100 %. Стенд QEMU/KVM.
Один процесс V8 исполнил документ. Все действия выполнены через интерфейс
браузера. Фильтры и сортировка не вызвали повторных сетевых запросов.

| Три запроса Fetch по размеру | Выбранный ответ HTTP 404 | Предупреждение в консоли |
|---|---|---|
| ![Сеть](media/orbita-dec30-phone-fetch.webp) | ![Заголовки и длительность](media/orbita-dec30-phone-404.webp) | ![Фильтр warn](media/orbita-dec30-phone-warn.webp) |

Стенд отдельно проверил текстовые выгрузки из OrbitaFS. После успешного
теста конвертер попытался открыть отсутствующий кадр ошибки. При [повторной
загрузке](https://github.com/Nopass0/orbita/actions/runs/52803968954)
конвертер пропустил отсутствующий файл. Проверка и выгрузка кадров прошли.

<a id="dec30-native"></a>

## 2026-12-30 · Telegram и Яндекс Браузер из исходных пакетов

[Telegram Desktop](telegram-short-click.md#измерение-передачи-щелчка)
прошёл шесть запусков. В каждой паре заново загружали Orbita, открывали
программу в Проводнике и переходили через форму входа к настройкам.
У [Яндекс Браузера](linux-commands.md#проверка-окна-с-библиотекой-виджетов)
сняты обе галочки при первом запуске. Основное окно показывает штатное
сообщение об отсутствии сети. Процесс завершился с кодом 139 до ввода
тестового адреса. Открытие документа в этом прогоне не подтверждено.

| Настройки Telegram | Основное окно Яндекс Браузера до сбоя |
| --- | --- |
| ![Настройки без входа в учётную запись](media/orbita-dec30-tg-input.webp) | ![Автономный режим Яндекс Браузера](media/orbita-dec30-yandex-address.webp) |

Оба запуска на x86-64 в QEMU с KVM, UEFI GOP, 1920×1080, масштаб 100 %,
программный вывод, без сети. Приложения использовали Wayland в Orbita.
Виртуализация на стенде служит для загрузки ОС. Исходные двоичные
файлы сохранили заголовки ELF и обращения к Linux ABI.

<a id="dec30-phone"></a>

## 2026-12-30 · Часы и сохранение настроек в APK

Orbita Phone на ARM64 исполнила нажатия двух подписанных
[тестовых APK](apk-native.md). В Timepiece две проверки времени
прошли подряд. Между ними работа приложения продолжалась в том же
адресном пространстве. Сами показания часов на диск не выводились.

В Margin поставили флажок переноса строк, затем повторно открыли
приложение и проверили состояние и файл настроек. После снятия флажка
повторное открытие снова показало отключённый перенос.

| Timepiece после второго нажатия | Margin после включения и открытия | После выключения |
| --- | --- | --- |
| ![Успешное чтение часов](media/orbita-dec30-timepiece.webp) | ![Перенос сохранился](media/orbita-dec30-margin-on.webp) | ![Флажок снят](media/orbita-dec30-margin-off.webp) |

QEMU TCG, ARM64 virt, ядро `a17459e9`, 768 МиБ памяти, virtio-gpu 2D,
программная отрисовка, 480×1040, масштаб 100 %, без сети.
Прикладной код исполнялся в EL0. Timepiece вернул управление четыре
раза и сделал 46 обращений к ядру. У Margin шесть возвратов и
129 обращений. Сценарии воспроизводятся через `qemu-apk-timepiece.py`
и `qemu-apk-margin.py` с параметром `--arm`.

<a id="dec30-v8"></a>

## 2026-12-30 · Сеть и индикаторы в системном браузере

В [панели инструментов разработчика](browser-devtools.md) выделены
три обращения Fetch, включая намеренную ошибку HTTP 404. Поиск по типу,
статусу и времени оставил одну запись. После очистки фильтра список
снова показывает все обращения, а сортировка по объёму меняет порядок
без повторной загрузки. Три экспортированных журнала сети и один файл
консоли прочитаны с диска OrbitaFS и проверены побайтно.

| Шкала запросов | Карточка ответа 404 | Сортировка по размеру |
| --- | --- | --- |
| ![Шкала времени и параллельность](media/orbita-dec30-network.webp) | ![Отфильтрованный ответ](media/orbita-dec30-response.webp) | ![Три ответа Fetch](media/orbita-dec30-bytes.webp) |

В [тестовой странице](../scripts/fixtures/web/indicators.html) обработчик
кнопки читает копию запроса, затем передаёт оригинал через `fetch`.
Локальный сервер сверяет источник, тип и все 12 288 байт тела POST.
При ответе 200 обе видимые шкалы выросли с 64 до 192 пикселей при
ширине дорожки 256 пикселей. Уровень сигнала сменил красный цвет
на зелёный. Дополнительный байт в исходном запросе вызывает
`RangeError` до передачи. Отдельно проверены подписи обеих шкал.

| Открытие страницы | Получение данных после нажатия |
| --- | --- |
| ![Заполнена четверть каждой шкалы](media/orbita-dec30-progress-before.webp) | ![Заполнено три четверти каждой шкалы](media/orbita-dec30-progress-after.webp) |

Оба запуска выполнены на x86-64 в QEMU TCG, UEFI GOP, программный
рендеринг, 1920×1080, масштаб 100 %. Ядро `fd05e43f`, прямой запуск
V8 из ORBIMG. Для воспроизведения передайте `scripts/qemu-web.py`
параметры тестового носителя и по отдельности `--journal --v8-journal`
и `--indicators`. Журнал подтверждает вход в V8 и получение ответа.
Время TCG не используется для оценки производительности на компьютере.

<a id="dec30-reboot"></a>

## 2026-12-30 · Один файл после перезагрузки Orbita

[Первая загрузка](desktop-files.md#две-загрузки-с-одним-диском)
проверила резервирование пространства и даты файла в `/home`. После
новой загрузки программа Windows открыла этот файл, сверила обе даты
с точностью до 100 нс и записала результат. Случайная строка совпала
на обоих кадрах и в отдельно прочитанных файлах на томе OrbitaFS.

| Linux, 19 вызовов | Win64 из исходного PE, 12 вызовов |
| --- | --- |
| ![Создание документа в первой загрузке](media/orbita-dec30-reboot-linux.webp) | ![Проверка документа после перезапуска](media/orbita-dec30-reboot-win.webp) |

QEMU TCG, UEFI GOP, программный рендеринг, 1920×1080, масштаб 100 %.
Оба процесса работали в ring 3 и завершились с кодом 0. Обе программы
написаны для проверки файлового API.

<a id="cold-desktop-dec29"></a>

## 2026-12-29 · Telegram Desktop без предварительного запуска

[Три холодных запуска](https://github.com/Nopass0/orbita/actions/runs/52569165828)
на KVM с одного образа USB без сети. От отпускания кнопки до приветствия прошло
2,051–2,127 с. Медиана до формы после нажатия Start составила 683 мс,
до панели после нажатия Settings — 903 мс. В аккаунт не входили.
На снимках третий запуск. Отдельная попытка записи не прошла проверку
непрерывности, её кадры в результаты не включены.

| Приветствие | Форма входа | Настройки |
|---|---|---|
| ![Приветствие](media/orbita-dec29-tg-welcome-short.webp) | ![Форма входа](media/orbita-dec29-tg-form-short.webp) | ![Настройки](media/orbita-dec29-tg-settings-short.webp) |

[В другом тесте](https://github.com/Nopass0/orbita/actions/runs/52562876903)
изменение способа копирования при fork не показало устойчивого ускорения.
[Кадр контрольной сборки](media/orbita-dec29-tg-fork-welcome.webp)

## 2026-12-29 · Домашняя папка Orbita для Linux и Windows

В [проверке дат одного документа](desktop-files.md#даты-общего-документа)
программа Linux зарезервировала место и задала время обращения и записи.
Исходный файл Win64 PE из `/pkg` проверил обе даты и прочитал данные.
Видимые строки печатают сами программы через перенаправленные потоки.
[Предыдущая проверка резервирования](media/orbita-dec29-linux-win-reserved.webp)

| Linux, 19 вызовов | Win64, 12 вызовов |
|---|---|
| ![Терминал после записи и проверки дат](media/orbita-dec29-linux-dates.webp) | ![Содержимое документа и результат проверки FILETIME](media/orbita-dec29-win-dates.webp) |

## 2026-12-29 · Файлы данных Яндекс Браузера

[Сравнение повторных отображений](linux-commands.md#повторные-отображения-данных-с-usb)
показало экономию около 135 МБ чтения на один запуск. Справа результат
[отдельной проверки без JIT](https://github.com/Nopass0/orbita/actions/runs/52567688207).
Диалог закрывается, адрес остаётся исходным. Навигация не подтверждена.

| Первый диалог | Попытка ввода адреса |
|---|---|
| ![Первый диалог](media/orbita-dec29-y-data-reuse.webp) | ![Попытка ввода адреса](media/orbita-dec29-y-jitless.webp) |

## 2026-12-29 · Доступ из подписанных APK

Пакеты из [проверок Orbita Phone](apk-window.md) открывают системный
диалог документа, могут отказаться от выбора и прочитать одобренный
документ. На последнем снимке видны ранее сохранённые параметры.
Это отдельные тестовые APK.

| Folio, запрос | Folio, результат | OpenText, отказ | OpenText, чтение |
|---|---|---|---|
| ![Folio, запрос](media/orbita-dec29-apk-folio-approve.webp) | ![Folio, результат](media/orbita-dec29-apk-folio-doc.webp) | ![OpenText, отказ](media/orbita-dec29-apk-open-cancel.webp) | ![OpenText, чтение](media/orbita-dec29-apk-open-doc.webp) |

| Сеанс пакета | Документ Leaf | Повторный вход в Panels |
|---|---|---|
| ![Сеанс пакета](media/orbita-dec29-apk-path-owner.webp) | ![Документ Leaf](media/orbita-dec29-apk-leaf.webp) | ![Повторный вход в Panels](media/orbita-dec29-apk-panels.webp) |

## 2026-12-29 · Перемотка и отдельное окно видео

Встроенный браузер Orbita воспроизвёл локальный тестовый ролик,
позволил перемотать его в плавающем окне и вернуться к просмотру
внутри вкладки. На цветовой таблице видна позиция воспроизведения.

| Картинка в картинке | Возврат во вкладку |
|---|---|
| ![Картинка в картинке](media/orbita-dec29-web-local-scrubbed.webp) | ![Возврат во вкладку](media/orbita-dec29-web-local-resumed.webp) |

[Отдельные сетевые проверки V8](https://github.com/Nopass0/orbita/actions/runs/52562249148)
подтвердили загрузку страниц. Кадры самого ролика или трансляции не появились.

| Страница YouTube | Страница Twitch |
|---|---|
| ![Страница YouTube](media/orbita-dec29-web-youtube-profile.webp) | ![Страница Twitch](media/orbita-dec29-web-twitch-profile.webp) |

## 2026-12-29 · Холодный запуск Telegram и Яндекс Браузера

В [двух сериях с USB](desktop-usb-profile.md#замеры-чтения-полного-архива)
стенд QEMU/KVM с нативной Orbita шесть раз попарно сравнил чтение
по 64 и 128 КиБ. Ни сеть, ни предзапуск, ни готовая копия процесса
не использовались. В показанной серии время от отпускания кнопки до
приветствия составило по медиане 1925 мс с чтением по 128 КиБ.

![Telegram Desktop показывает приветствие в окне Orbita](media/orbita-dec29-telegram-128k.webp)

[У Яндекс Браузера](linux-commands.md#повторное-использование-страниц-одного-файла-после-exec)
во второй серии сократился объём чтения с 710 до 447 МБ. На снимке слева
первый диалог оригинальной программы. В отдельной проверке справа
после снятия двух флажков и попытки ввода появилась ошибка вкладки.
Строка не изменилась, страница не открылась.

| [Первый диалог](https://github.com/Nopass0/orbita/actions/runs/52551290885) | [Ошибка вкладки](https://github.com/Nopass0/orbita/actions/runs/52552240256) |
|---|---|
| ![Первый диалог Яндекс Браузера](media/orbita-dec29-yandex-shared-exec.webp) | ![Браузер сообщает об ошибке страницы](media/orbita-dec29-yandex-address-error.webp) |

## 2026-12-29 · APK, меню и файлы в Orbita Phone

В [подписанном примере меню](https://github.com/Nopass0/orbita/actions/runs/52543589544)
пользователь выбирает дополнительную команду. Во [втором примере с двумя DEX](https://github.com/Nopass0/orbita/actions/runs/52546622094)
приложение очищает ссылку на контекст, затем получает её снова.
[Третий пример](https://github.com/Nopass0/orbita/actions/runs/52553293578)
читает собственный заголовок APK и проверяет его сохранение и удаление
на томе Orbita. Проверяются и интерфейс, и события в ядре. Здесь показаны
прикладные функции на тестовых пакетах из репозитория.

| Команда, x86-64 | Сброс, ARM64 | Сеанс, x86-64 | Сохранение, ARM64 | После удаления, ARM64 |
|---|---|---|---|---|
| ![Выбрана дополнительная команда](media/orbita-dec29-apk-actions-extra.webp) | ![Сеанс очищен](media/orbita-dec29-apk-slots-clear.webp) | ![Сеанс восстановлен](media/orbita-dec29-apk-slots-restore.webp) | ![Заголовок проверен](media/orbita-dec29-apk-paths-save.webp) | ![Файл удалён](media/orbita-dec29-apk-paths-check.webp) |

## 2026-12-29 · Страницы просмотра в браузере Orbita

В [прогоне 52542596541](https://github.com/Nopass0/orbita/actions/runs/52542596541)
два отдельных запуска QEMU/KVM x86‑64 с нативной сборкой V8 получили
HTTP 200. На странице YouTube появился плеер с кнопкой, у канала NASA
на Twitch отрисовалась панель навигации. После действия Play оба теста
вернули `no_start`. Ни ролик, ни трансляция не воспроизвелись.
Это последние кадры записей экрана 1280×720, 4 кадра/с, без звука.
Частота записи не характеризует скорость отрисовки приложения.

| Страница просмотра YouTube | Канал Twitch |
|---|---|
| ![Чёрное поле проигрывателя и кнопка](media/orbita-dec29-youtube-button.webp) | ![Заголовок канала и верхняя панель](media/orbita-dec29-twitch-nasa-tab.webp) |

## 2026-12-29 · Окно браузера, отмена установки и повторное открытие APK

### Яндекс Браузер из Linux-пакета

На [стенде 52541956118](https://github.com/Nopass0/orbita/actions/runs/52541956118)
запущен исполняемый файл версии 26.12.1.2549 из проверенного DEB.
Orbita загружена через UEFI x86‑64 с защищённой флешки, QEMU/KVM,
1 CPU, 3072 МиБ, GOP 1920×1080, штатный масштаб. Сеть отключена.
Первый кадр с двумя галочками появился через 7,404 с от нажатия.
Проверены два последовательных кадра после каждого действия.
Сначала снята отправка статистики, затем назначение браузером по
умолчанию. После ОК видна вкладка с адресом browser.yandex.ru.
Содержимое страницы не загрузилось.

| Перед подтверждением | После подтверждения |
|---|---|
| ![Обе опции отключены](media/orbita-dec29-yandex-clear.webp) | ![Первая вкладка Яндекс Браузера](media/orbita-dec29-yandex-tab.webp) |

### Повтор и отмена в установщике Discord

В [отдельной загрузке](https://github.com/Nopass0/orbita/actions/runs/52539675282)
с теми же параметрами стенда работали `discord` и `updater_bootstrap`
из пакета 1.0.177. При отсутствии сети кнопка Retry снова привела
к приостановленной установке. Через 411 мс после отпускания Cancel
уже был виден Проводник. У помощника код выхода 130, у родителя 2.
Записей на флешку не было. Клиент не установился.

| Повторная попытка | После отмены |
|---|---|
| ![Нажатие Retry](media/orbita-dec29-discord-retry.webp) | ![Проводник после Cancel](media/orbita-dec29-discord-exit.webp) |

### Обработчики Android на двух архитектурах

[Восемнадцать тестовых APK](https://github.com/Nopass0/orbita/actions/runs/52538577676)
проверены на Orbita Phone x86‑64 с KVM и ARM64 в QEMU, 480×1040, без сети.
На каждой архитектуре прошли 20 загрузок, 2221 вызов и 92 снимка.
Подписанные примеры проверяют компиляцию отдельных методов и события
в окнах Orbita. На втором кадре обработчик снова использует поле
фрагмента после открытия экрана.

| Caption, x86‑64 | Fields, ARM64 |
|---|---|
| ![Сохранённая подпись](media/orbita-dec29-apk-caption-x64.webp) | ![Повторное нажатие](media/orbita-dec29-apk-fields-arm.webp) |

## 2026-12-29 · Проверка исходных файлов, действий в окнах и APK

### Тестовый образ для флешки

В сборке `9248af51` проверена поставляемая EFI-программа с обычным
профилем `desktop-usb-fast`. Стенд QEMU/TCG, UEFI x86‑64, OVMF, один
CPU, 3072 МиБ, GOP 1920×1080, штатный масштаб. Сеть отключена.
Защищённый USB-носитель 68 МиБ сохранил свою контрольную сумму.
Из Проводника открыт исходный `weston-simple-shm` размером 31328 байт.
После выбора было 18 чтений, 571392 байта и ноль записей. Проверено
изменение пикселей во время движения и завершение по Esc с кодом 0.
Эта проверка воспроизводимости под TCG не служит замером скорости компьютера.

| Выбор файла | Движение в окне | Завершение |
|---|---|---|
| ![Weston в Проводнике](media/orbita-dec29-portable-file.webp) | ![Работа Weston с флешки](media/orbita-dec29-portable-move.webp) | ![Возврат после Esc](media/orbita-dec29-portable-closed.webp) |

### Холодный запуск Telegram и действия в Discord Setup

В обоих тестах использованы QEMU/KVM с UEFI x86‑64, OVMF, один CPU,
3072 МиБ, GOP 1920×1080 и штатный масштаб. В каждой загрузке защищённый
USB, нет сетевой карты, автоматического открытия и готового процесса.
В [повторной проверке порта](https://github.com/Nopass0/orbita/actions/runs/52535389966)
показаны кадры первого запуска с экспериментальной настройкой.
До приветствия от нажатия прошло 2137 мс. После отпускания кнопки
приветствия экран входа обнаружен за 273 мс. Данные не вводились.

| Приветствие | Экран входа |
|---|---|
| ![Первое окно исходного Telegram](media/orbita-dec29-port-window.webp) | ![Переход к входу](media/orbita-dec29-port-gesture.webp) |

[Discord Setup 1.0.177](https://github.com/Nopass0/orbita/actions/runs/52531916511)
снова показывает паузу после Retry. После Cancel на снимке снова видны
файлы. От начала нажатия запуска до этого снимка прошло 3282 мс,
из них 411 мс после отпускания Cancel. Код выхода помощника — 130,
основного процесса — 2. Это запись незавершённой установки.

| Повторить | Отмена | Возврат |
|---|---|---|
| ![Нажатие Retry](media/orbita-dec29-retry-setup.webp) | ![Нажатие Cancel](media/orbita-dec29-cancel-setup.webp) | ![Файлы после отмены](media/orbita-dec29-return-setup.webp) |

### Передача данных между Activity и Fragment

[Orbita Phone для ARM64](https://github.com/Nopass0/orbita/actions/runs/52534802567),
QEMU virt, 768 МиБ, 480×1040, штатный масштаб, без сети. Пример
Args читает обновлённую строку Bundle при создании страницы. Проверены
шесть событий, 98 вызовов и четыре кадра, включая второе нажатие.
Код обработчиков выполняется как машинный код ARM64 в пользовательском режиме.

| Исходная строка | После нажатия | Новое открытие |
|---|---|---|
| ![Аргументы страницы](media/orbita-dec29-args-opened.webp) | ![Кнопка с новой подписью](media/orbita-dec29-args-pressed.webp) | ![Восстановление исходного состояния](media/orbita-dec29-args-reopened.webp) |

## 2026-12-29 · Оригинальный установщик Discord в Orbita

[Проверка исходного DEB 1.0.177](https://github.com/Nopass0/orbita/actions/runs/52524181139)
из Проводника на сборке `aa7aaa44`. Стенд QEMU/KVM, UEFI x86‑64,
OVMF, один CPU, 3072 МиБ, GOP 1920×1080, штатный масштаб. Загрузка
с защищённого USB без сети. Установщик использует исходные файлы
`discord` и `updater_bootstrap` и данные `launcher.conf`.
Окно Discord Setup предлагает повторить попытку или отменить установку.
Клиент Discord в этом испытании не скачивался.

| Выбор оригинального файла | Окно дочерней программы |
|---|---|
| ![Выбор Discord в Проводнике](media/orbita-dec29-discord-launcher.webp) | ![Офлайн-установка приостановлена](media/orbita-dec29-discord-setup.webp) |

До того, как стенд получил сообщение об открытии окна, прошло 445 мс
с момента нажатия, включая 181 мс удержания кнопки. На кадрах через
1,19 и 3,75 с после нажатия все пиксели совпали. За весь прогон
прочитано 11 172 864 байта за 224 операции, записей на USB не было.
Из этого теста нельзя определить отклик на кнопки. Отдельная проверка
повторяет попытку без сети и проверяет закрытие окна по Cancel.

## 2026-12-29 · Telegram с USB, окно Weston и ресурсы APK

### Запуск исходных программ из Проводника

UEFI x86‑64, OVMF, GOP 1920×1080, штатный масштаб. Стенд QEMU/KVM
с 3072 МиБ памяти, без сети и внутреннего диска. Исходные программы
с защищённой флешки, без автоматического запуска. В [двух сериях](desktop-usb-profile.md#обычный-запуск-с-защищённой-флешки)
приветствие Telegram появляется быстрее с тремя оптимизациями в каждой
из 12 пар. После нажатия на кнопку приветствия проверяется переход
к экрану входа. Проверка заканчивается до ввода данных пользователя.

| 1 CPU, первая серия | 2 CPU, повторная серия | Переход к входу, 2 CPU |
|---|---|---|
| ![Открыт Telegram на одном процессоре](media/orbita-dec29-tg-fast-one.webp) | ![Приветствие Telegram на двух процессорах](media/orbita-dec29-tg-fast-two.webp) | ![Telegram после нажатия](media/orbita-dec29-tg-fast-login.webp) |

В отдельной загрузке с одним CPU и системными библиотеками в EFI
открыт неизменённый `weston-simple-shm` из Debian. Ядро получило
два разных кадра, а после Esc приложение завершилось с кодом 0.
С момента выбора файла до первого кадра прочитано 951 296 байт
за 22 операции. Записей на носитель не было.

| Первый снимок | Следующий кадр | После Esc |
|---|---|---|
| ![Начальный кадр Weston](media/orbita-dec29-weston-first.webp) | ![Изменение содержимого Weston](media/orbita-dec29-weston-motion.webp) | ![После закрытия Weston](media/orbita-dec29-weston-exit.webp) |

### Работа с несколькими DEX и строковыми массивами

Orbita Phone, 480×1040, штатный масштаб, без сетевой карты.
В локальном тесте ARM64 на QEMU virt приложение Classpath переходит
между кодом двух DEX в одном пакете. Тест проверяет шесть событий
и 54 вызова. Возврат к экрану повторно использует тот же установленный пакет.

| Дополнительный DEX | Возврат на экран |
|---|---|
| ![Дополнительный DEX на ARM64](media/orbita-dec29-multi-arm-secondary.webp) | ![Возвращение в Activity](media/orbita-dec29-multi-arm-activity.webp) |

В [проверке 11 тестовых APK](https://github.com/Nopass0/orbita/actions/runs/52520338739)
на каждую архитектуру пришлись 13 загрузок, 1559 вызовов и 62 кадра.
На ARM64 использован QEMU virt, на x86‑64 — QEMU/KVM с UEFI.
Palette изменяет полученную копию массива, затем повторное чтение
показывает значение из ресурсов. На обеих архитектурах проверены
шесть событий, 86 вызовов и пять снимков приложения.

| Открытие на ARM64 | Изменённая копия на ARM64 | Последний элемент на x86‑64 |
|---|---|---|
| ![Окно Palette](media/orbita-dec29-palette-arm-open.webp) | ![Значение изменено в копии](media/orbita-dec29-palette-arm-copy.webp) | ![Повторная проверка последнего элемента](media/orbita-dec29-palette-x64-last.webp) |

## 2026-12-29 · Проверка готового компактного образа UEFI

Проверена [точная копия образа](desktop-usb-compact-fat.md#проверка-готового-образа-без-пересборки)
68 МиБ, SHA‑256 `9ea21db6e5fa996e18b2cc5a0b04ac1fc55783a4d48f5b4473307ddef899e0b4`.
UEFI x86‑64, OVMF, GOP 1920×1080, штатный масштаб, QEMU TCG,
один процессор и 3072 МиБ памяти. Загрузка только с USB, без сети,
внутреннего диска и сохранённого процесса. Проводник запускает исходный
`weston-simple-shm` из Debian, 31 328 байт. До первого кадра после выбора
прочитано 572 928 байт с устройства за 21 операцию. На этом программном
стенде от нажатия до наблюдения кадра прошло 16,45 с. Измерение включает
отрисовку и снятие кадров. Оно не характеризует быстродействие на ПК.

| Каталог | Выбор программы | Первый кадр |
|---|---|---|
| ![Каталог программ](media/orbita-dec29-demo-programs.webp) | ![Карточка приложения](media/orbita-dec29-demo-selected.webp) | ![Окно Weston](media/orbita-dec29-demo-first.webp) |

| Установившийся размер | Следующий кадр колец | Выход по Esc |
|---|---|---|
| ![Фиксированная граница](media/orbita-dec29-demo-stable.webp) | ![Рисунок изменился в той же области](media/orbita-dec29-demo-motion.webp) | ![Проводник после выхода с кодом 0](media/orbita-dec29-demo-closed.webp) |

## 2026-12-29 · Файл приложения и передача данных между программами

Orbita Phone на ARM64, QEMU virt, 480×1040, программная отрисовка,
стандартный масштаб, без сети. Проверки проходят на отдельных томах
OrbitaFS. Обе загрузки проверяют исходные и установленные байты APK.

### CopyText и sView URL opener

[Обе архитектуры](https://github.com/Nopass0/orbita/actions/runs/52513010953)
прошли одинаковые [сценарии](apk-share.md) с исходными подписанными APK.
Здесь кадры ARM64 после перезагрузки. Пользователь разрешает копирование
в системный буфер. Редактор вставляет текст в пустой документ. Проверка
файловой системы сверяет все девять байт `orbita 69` после сохранения.

| Отправка текста | Вставка из буфера | Документ на диске |
|---|---|---|
| ![Подтверждение передачи](media/orbita-dec29-copytext-sent.webp) | ![Девять знаков в редакторе](media/orbita-dec29-copytext-insert.webp) | ![Сохранённый документ](media/orbita-dec29-copytext-save.webp) |

sView URL opener получил `https://example.org/`. Обе кнопки запрашивают
конкретный внешний пакет `com.sview`. Его нет на тестовом томе, поэтому
два запуска приводят к одному предупреждению. Воспроизведение не проверялось.

| Выбор операции | Запрос изображения | Запрос видео |
|---|---|---|
| ![Получатель ссылки](media/orbita-dec29-sview-panel.webp) | ![Ответ на запрос изображения](media/orbita-dec29-sview-image.webp) | ![Ответ на запрос видео](media/orbita-dec29-sview-movie.webp) |

### Чтение собственного установленного APK

В отдельном тесте с 384 МиБ памяти приложение проверяет заголовок и длину
своего файла. Проверка на хосте сверяет содержимое сохранённых настроек
с исходным APK и числом чтений. После перезагрузки приложение видит
сохранённую единицу, повторное чтение увеличивает счётчик до двух.

| Первое чтение | После перезагрузки | Второе чтение |
|---|---|---|
| ![Первая проверка файла](media/orbita-dec29-self-first.webp) | ![Восстановленный счётчик](media/orbita-dec29-self-restored.webp) | ![Повторная проверка файла](media/orbita-dec29-self-next.webp) |

## 2026-12-29 · Хранение данных APK и ранние выходы приложений с USB

### Orbita Phone на ARM64

QEMU virt, программная отрисовка 480×1040, стандартный масштаб, без сети.
При проверке Pocket обе загрузки используют одну OrbitaFS, по 384 МиБ
оперативной памяти. Приложение сохраняет единицу, после перезагрузки
читает её из файла и увеличивает счётчик до двух.

| Первая запись | После перезагрузки | Ещё одно нажатие |
|---|---|---|
| ![Сохранена единица](media/orbita-dec29-pocket-arm-first.webp) | ![Прочитана единица](media/orbita-dec29-pocket-arm-restored.webp) | ![Сохранена двойка](media/orbita-dec29-pocket-arm-next.webp) |

[Note size](https://github.com/Nopass0/orbita/actions/runs/52507106259)
обрабатывает ошибку чтения числа в параметрах приложения. На снимках
вручную сохранённое некорректное значение и результат повторного открытия.

| Запись неверного значения | Восстановление |
|---|---|
| ![Saved invalid](media/orbita-dec29-note-invalid.webp) | ![Size restored](media/orbita-dec29-note-restored.webp) |

[Tune](https://github.com/Nopass0/orbita/actions/runs/52508555004)
получает уведомление о теме и в том же вызове меняет флаг. После отмены
подписки приложение меняет тему обратно. При повторном открытии флаг
прочитан. Новая запись темы меняет только один параметр. Снимки сделаны
в одном прогоне с шестью проверенными состояниями.

| Два уведомления | Повторное открытие | Изменилась только тема |
|---|---|---|
| ![Heard twice](media/orbita-dec29-tune-nested.webp) | ![Already heard](media/orbita-dec29-tune-reopened.webp) | ![Theme changed](media/orbita-dec29-tune-changed.webp) |

### Оригинальные файлы Discord и Яндекс Браузера

Orbita OS x86-64, QEMU KVM, UEFI GOP 1920×1080, программная композиция,
масштаб 100 %, сеть отключена. Из проверенных пакетов взяты только
основные исполняемые файлы. Оба процесса завершились до первого окна.
На снимках видны «Файлы» и уведомление об окончании задания.
[Discord](https://github.com/Nopass0/orbita/actions/runs/52505954528)
вернул код 1 после двух оборотов планировщика.
[Яндекс Браузер](https://github.com/Nopass0/orbita/actions/runs/52506601313)
завершился с кодом 139 после 42 оборотов. Причину по этим данным определить
нельзя. В обоих случаях на защищённом носителе не было записей.

| Discord | Яндекс Браузер |
|---|---|
| ![Выход из Discord с кодом 1](media/orbita-dec29-usb-discord-exit.webp) | ![Завершение Яндекс Браузера с кодом 139](media/orbita-dec29-usb-yandex-exit.webp) |

## 2026-12-29 · Два клиента с USB, файлы Windows и подписанные APK

Настольные прогоны выполнены в Orbita OS x86-64 с UEFI GOP 1920×1080,
масштаб 100 %, программная композиция. QEMU загружает Orbita целиком.
Приложения получают системные службы самой Orbita. В этих испытаниях
у гостевой машины нет сетевого адаптера.

### Исходные файлы с USB

В [профиле с частными таблицами читателя](desktop-usb-profile.md#результаты-двух-серий-с-частными-таблицами)
проверяли два неизменённых файла из «Файлов» в KVM. После загрузки
клиента Telegram первое нажатие открывает форму входа. Учётные данные
не вводились. На снимках один запуск.

| Приветствие | Переход к входу |
|---|---|
| ![Первое окно Telegram](media/orbita-dec29-tg-root.webp) | ![Результат нажатия Start Messaging](media/orbita-dec29-tg-login.webp) |

[Исходный Weston](https://github.com/Nopass0/orbita/actions/runs/52499629828)
рисует кольца. [Отдельная серия](https://github.com/Nopass0/orbita/actions/runs/52497815386)
проверяет переименование в `shm` и восстановление «Файлов» после Escape.
Эти кадры получены в трёх независимых загрузках.

| Первое окно | Работа с другим именем | Закрытие под исходным именем |
|---|---|---|
| ![Первый кадр Weston](media/orbita-dec29-weston-small-root.webp) | ![Изменение колец в shm](media/orbita-dec29-shm-window.webp) | ![Снова видна папка](media/orbita-dec29-weston-return.webp) |

### Приложение Windows в отдельной папке

В QEMU TCG неизменённый `xxd.exe` из w64devkit запущен пять раз.
Первые два процесса превратили 37 байт в 79 байт текста и восстановили
исходные данные. Третий прочёл последние пять байт. Чтение и запись
по пути `../source.hex` отклонены. Контрольная сумма UEFI SHA-256
`7fb4d1cadeb1cd376be7c260ba26333a40987445eb3f65552f980e86f334dbf8`.

| Преобразование и обратная проверка | Попытка выйти за пределы папки |
|---|---|
| ![Файлы после двух запусков xxd](media/orbita-dec29-win-encode.webp) | ![Отказ доступа за пределами папки](media/orbita-dec29-win-protected.webp) |

### Телефон и приватное хранилище

На телефоне Orbita использованы 480×1040 и стандартный масштаб,
ARM64 в QEMU virt TCG и x86-64 в QEMU KVM. Кадры [первой серии](https://github.com/Nopass0/orbita/actions/runs/52496167612)
показывают приложение Pocket на ARM64 до и после повторной загрузки.
Файл `counter.bin` находится в приватном хранилище приложения.

| Первая запись | После загрузки | Следующая запись |
|---|---|---|
| ![Значение 1](media/orbita-dec29-apk-arm1.webp) | ![Значение восстановлено с диска](media/orbita-dec29-apk-arm2.webp) | ![Значение 2](media/orbita-dec29-apk-arm3.webp) |

Приложение Members проверяет членство в коллекции. В [повторной серии](https://github.com/Nopass0/orbita/actions/runs/52498231211)
на каждой архитектуре прошли шесть сценариев, восемь загрузок и 949
вызовов служб. Все APK в этой серии собраны из учебных исходников SDK.
Проверка охватывает используемые ими методы Android.

| Members на ARM64 | Members на x86-64 |
|---|---|
| ![Отметка гостя на ARM64](media/orbita-dec29-apk-arm-present.webp) | ![Отметка гостя на x86-64](media/orbita-dec29-apk-x64-present.webp) |

## 2026-12-29 · Сигнал текущему потоку и холодный запуск команд

Orbita OS x86-64, UEFI GOP, программная композиция, масштаб 100 %.
В первом случае использовался стенд QEMU TCG 1920×1080, в остальных
QEMU KVM 1280×720. Каждый снимок сделан после отдельной загрузки.

В [тесте очереди сигналов](linux-commands.md#доставка-данных-определённому-потоку)
терминал сначала отказал в запуске без разрешения. После явного разрешения
тот же файл длиной 16 584 байта выполнил 57 системных вызовов. Неизвестных
вызовов нет. Совпали все 64 байта вывода и исходные байты программы,
код выхода 0. Вызов 297 направлялся текущему потоку. Доставку между
разными потоками это испытание не подтверждает. SHA-256 UEFI
`7a35fc38bd9493c5d5f0d8f53eacd1b76c7a8a72ff2089c007d1acf619f90694`.

![Проверка очереди сигналов в терминале Orbita](media/orbita-dec29-signal-target.webp)

[Сравнение стеков](command-buffers.md#измерение-начального-стека)
при первом запуске трёх команд sbase. Для каждой приведён один снимок
первого раунда. Время измерялось внутри системы отдельно от захвата.

| cat, 32 КиБ | wc, 52 КиБ | cksum, 52 КиБ |
|---|---|---|
| ![Содержимое файла](media/orbita-dec29-stack-cat.webp) | ![Подсчёт строк и слов](media/orbita-dec29-stack-wc.webp) | ![Контрольная сумма файла](media/orbita-dec29-stack-cksum.webp) |

## 2026-12-29 · Исходные файлы с живого USB в «Файлах»

Orbita OS x86-64, UEFI GOP 1920×1080, масштаб 100 %, программная
композиция, сеть выключена. Обычное действие «Запустить» открывает
исходный исполняемый файл из `/programs`. На носитель за время каждого
прогона записано 0 байт.

[Две свежие загрузки](https://github.com/Nopass0/orbita/actions/runs/52486657844)
на QEMU KVM с одним vCPU и 3072 МиБ, ядро `3a2efdf0` с
[измерением запуска](desktop-usb-profile.md#исходный-клиент-из-debian).
У программы из Debian 14.0.2-1 совпал SHA-256 до и после переименования.
Показаны первый кадр с исходным именем и два кадра после стабилизации
координат с коротким именем. Esc завершил оба процесса с кодом 0.

![Первое окно weston-simple-shm](media/orbita-dec29-weston-file.webp)
![Тот же клиент под именем shm](media/orbita-dec29-weston-renamed.webp)
![Изменение колец без смещения окна](media/orbita-dec29-weston-renamed-motion.webp)

Отдельный прогон Telegram Desktop, QEMU TCG, обычный `desktop-usb-files`
с `desktop-owner-gdtr` и `desktop-private-fork`. Приложение и системный том
читаются с USB без внешнего индекса. От нажатия до приветствия прошло
1049,654 с, от следующего нажатия до экрана входа 104,557 с.
Эти числа включают программную эмуляцию CPU. Доступ в аккаунт и
доставка сообщений не проверялись.

![Приветствие Telegram с USB](media/orbita-dec29-tg-usb-first.webp)
![Переход к экрану входа Telegram](media/orbita-dec29-tg-usb-click.webp)

<a id="dec29-xxd"></a>
## 29 декабря · Запись из Win64 в папку OrbitaFS

| Создание файлов и чтение конца | Проверка соседнего файла |
|---|---|
| ![Дамп и последние пять байт](media/orbita-dec29-win-xxd-write.webp) | ![Отказ на чтение и запись](media/orbita-dec29-win-xxd-protected.webp) |

Сборка UEFI 66a6d7149533, два процессора x86-64 в QEMU TCG, GOP 1920×1080,
масштаб 100 %. Исходная [xxd.exe из W64DevKit](native-compatibility.md)
получила доступ к `/home/user/grant`. Сама программа создала `dump.hex`
и `copy.bin`. Тест прочитал данные обратно из OrbitaFS и сверил каждый
байт. Две попытки использовать `../source.hex` закончились кодами 2 и 3.
Содержимое соседнего файла осталось прежним.

<a id="dec29-linux-trap"></a>
## 29 декабря · Точка останова и возврат в исходную программу

| Файл без права запуска | После разрешения запуска |
|---|---|
| ![Отказ до выдачи права](media/orbita-dec29-linux-trap-stop.webp) | ![Возврат из SIGTRAP в терминале](media/orbita-dec29-linux-trap.webp) |

Отладочный образ UEFI x86-64 в QEMU TCG, один процессор, GOP 1920×1080,
масштаб 100 %. [Тест на C](../scripts/fixtures/source-command/breakpoint.c)
запускается из терминала с разрешением владельца. Ядро возвращает
управление обработчику на отдельном стеке, затем восстанавливает регистры.
Сценарий сверил 80 байт ответа, статус 0 и все 16 576 байт исходной
программы на томе OrbitaFS. Проверка касается выполнения тестовой
программы. Поведение рендерера Яндекс Браузера измеряется отдельно.

<a id="dec29-usb-files"></a>
## 29 декабря · Запуск Telegram с USB из Проводника

| Выбор файла | Первое окно | После одного нажатия |
|---|---|---|
| ![Путь к Telegram](media/orbita-dec29-usb-selected.webp) | ![Приветствие приложения](media/orbita-dec29-usb-files-first.webp) | ![Вход в Telegram](media/orbita-dec29-usb-files-login.webp) |

Испытание [образа с исходными программами](native-compatibility.md#сборка-носителя-с-исходными-программами),
x86-64, QEMU TCG, один процессор, GOP 1920×1080, масштаб 100 %.
Загрузочный диск с защитой от записи был единственным диском.
Интерфейс Проводника выбрал файл `/programs/Telegram` (279 234 536 байт).
Стенд нажал «Запустить» и один раз «Start Messaging». Окно PID 2
показало приглашение к входу. Сеть отключена, авторизация не проверялась.

С выбора до последнего кадра контроллер прочитал 156 086 272 байта,
записей не было. На загруженном стенде TCG от нажатия до первого видимого
приветствия прошло 991,18 с. Время включает работу эмулятора и захват экрана.
В этом прогоне файл индекса системных библиотек присутствовал на диске.
Ядро режима `desktop-usb-files` использовало полный архив.

<a id="dec29-ranges"></a>
## 29 декабря · Сортировка строк и обмен документами в Orbita Office

| Сортировка количества | Вставка диапазона |
|---|---|
| ![Строки в порядке 7, 7, 12](media/orbita-dec29-ranges-sort.webp) | ![Копия диапазона](media/orbita-dec29-ranges-paste.webp) |

| Редактор документа | Презентация из Проводника |
|---|---|
| ![Редактирование документа](media/orbita-dec29-office-doc.webp) | ![Два слайда](media/orbita-dec29-office-deck.webp) |

Кадры получены в двух отдельных запусках x86-64 в QEMU TCG, GOP
1920×1080, масштаб 100 %. В [сценарии с диапазонами](office.md#диапазоны-и-сортировка-строк)
сопоставили книгу XLSX и три экспорта CSV. В полном сценарии три процесса
завершились с кодом 0. Презентацию открыли через Проводник и сохранили
ещё раз. Две копии PPTX совпали побайтно.

<a id="dec29-android-reports"></a>
## 29 декабря · Доступ к изображению и сохранение отчётов из APK

| Установка Blocks | Разрешение для PNG Info | Отчёт Blocks | Отчёт PNG Info |
|---|---|---|---|
| ![Пакет в списке](media/orbita-dec29-blocks-install.webp) | ![Разрешение](media/orbita-dec29-png-access.webp) | ![42 блока](media/orbita-dec29-blocks-report.webp) | ![RGB, 8 бит](media/orbita-dec29-png-report.webp) |

[Два учебных APK](apk-native.md) установлены в отдельных сеансах
Orbita OS, ARM64 в QEMU TCG, программный вывод 480×1040, масштаб 100 %.
В каждом сеансе проверили отмену, подтверждение доступа к одному PNG
размером 170 438 байт и сохранение по кнопке. Прочитали с тома OrbitaFS
закрытый файл приложения и сравнили каждый байт с ожидаемым содержимым.
До нажатия кнопки записи на диске не было. Переименование временного
файла выполняет код из APK.

<a id="dec29-gdtr"></a>
## 29 декабря · Холодный запуск Telegram и чтение документов OrbitaFS

| Telegram Desktop из исходного файла | Экран после одного нажатия |
|---|---|
| ![Окно приветствия](media/orbita-dec29-cold-gdtr.webp) | ![Экран входа](media/orbita-dec29-cold-gdtr-click.webp) |

[Испытание ядра с GDTR](native-compatibility.md#сравнение-первого-кадра-на-kvm)
на QEMU KVM, AHCI, один vCPU, 3 072 МиБ. Сеть отключена. До команды
открытия не прочитано ни одного байта программы.

| Windows x64, два чтения одного пути | Linux x86-64, подсчёт строк, слов и байтов |
|---|---|
| ![Вывод nroff до и после замены файла](media/orbita-dec29-pe-folder.webp) | ![Вывод wc после первого нажатия Enter](media/orbita-dec29-linux-wc.webp) |

Консольные программы запущены из домашней папки на двух новых томах
в QEMU TCG. Для `nroff.exe` выдан доступ к одной папке, для `wc`
проверено чтение 12 байт. Во всех четырёх кадрах используется
программный вывод 1920×1080, масштаб 100 %.

<a id="dec29-android-attach"></a>
## 29 декабря · Первые методы Telegram FOSS в Orbita

| ARM64 | x86-64 |
|---|---|
| ![Исключение в исходном методе MultiDex на ARM64](media/orbita-dec29-attach-arm.webp) | ![Тот же вызов в мобильном профиле x86-64](media/orbita-dec29-attach-x64.webp) |

На каждом стенде загружена Orbita в QEMU TCG. На ARM64 используется
программный вывод, на x86-64 — virtio-2d, в обоих случаях 480×1040
и масштаб 100 %. Показан терминал испытательного образа после команды
`apk-prologue --attach`. Журнал подтверждает привязку контекста
владельцу файла и созданное клиентом исключение в методе 779.
Экрана входа в Telegram FOSS в этом испытании нет.
[Протокол и условия](telegram-foss.md#подключение-базового-контекста).

<a id="dec29-picked"></a>
## 29 декабря · Запуск Linux-программы с доступом к одной папке

| Подтверждение в Проводнике | Две записи через открытый файл | Отзыв доступа |
|---|---|---|
| ![Путь программы, папка и предупреждение о записи](media/orbita-dec29-picked-confirm.webp) | ![Клиент обновил один файл через два дескриптора](media/orbita-dec29-picked-saved.webp) | ![После замены папки процесс остановлен](media/orbita-dec29-picked-revoke.webp) |

Исходный `orb-folder` запущен в Orbita x86-64 с двумя vCPU QEMU TCG,
программный вывод 1920×1080, масштаб 100 %. В обеих загрузках первое
предложение отменено клавишей Esc. Вторая попытка подтверждена явно.
Проверка диска после каждой записи показала 7, 16 и 22 байта.
При обычном закрытии клиент вернул 0. При подмене папки в другой
загрузке ядро остановило процесс с кодом 125. На диске остались
22 байта в переименованной папке и пять исходных байт в замещающей.
[Как выдать и отозвать разрешение](native-compatibility.md#выбор-папки-в-проводнике).

<a id="dec29-index"></a>
## 29 декабря · Telegram Desktop с чтением системных библиотек по страницам

| Исходный файл | После одного нажатия |
|---|---|
| ![Telegram Desktop из каталога программ](media/orbita-dec29-index-first.webp) | ![Переход от приветствия к выбору способа входа](media/orbita-dec29-index-login.webp) |

Telegram Desktop 7.5.4 для Linux x86-64, один vCPU QEMU TCG, 3 072 МиБ,
программный вывод 1920×1080, масштаб 100 %. Запуск из `/programs/Telegram`
на отдельном защищённом диске AHCI. На экране авторизации остановились
без доступа к сети и учётной записи. Объёмы прочитанных данных проверены
по [счётчикам ядра и устройства](native-compatibility.md#первый-кадр-с-постраничным-чтением).

<a id="dec29-yandex"></a>
## 29 декабря · Первое окно Яндекс Браузера и локальная проверка щелчка

| Обычная первая загрузка | Диагностический запуск с локальным документом |
|---|---|
| ![Окно первичной настройки Яндекс Браузера](media/orbita-dec29-yandex-window.webp) | ![После щелчка фон остался бирюзовым](media/orbita-dec29-yandex-clicked.webp) |

В обоих случаях использован образ ORBIMG из пакета Яндекс Браузера
26.12.1.2549-1 для amd64. KVM, 4 096 МиБ, программный вывод
1920×1080, масштаб 100 %. В первом случае браузер показал окно 960×600
через 1 511 мс по счётчику Wayland, после закрытия вернул 0.

В отдельной загрузке без мастера настройки и с диагностическим
`--jitless` окно 992×640 появилось через 2 289 мс. Браузер нарисовал
начальный фон локального документа. После нажатия цвет не сменился,
процесс остановился с кодом 139. [Проверка состава пакета](linux-commands.md#сверка-файлов-из-пакета-яндекс-браузера)
относится ко второму запуску. Общее задание CI завершилось ошибкой.

<a id="dec29-provider"></a>
## 29 декабря · Закрытый провайдер Android и настройки OrbitaFS

| Установка | Первый экран | Второй экран |
|---|---|---|
| ![Launch journal 1.2 установлен](media/orbita-dec29-provider-installed.webp) | ![Провайдер записал имя пакета](media/orbita-dec29-provider-initial.webp) | ![После перехода счётчик равен единице](media/orbita-dec29-provider-next-1.webp) |

Подписанный [пример 1.2](apk-native.md#закрытый-contentprovider-при-холодном-запуске)
выполняет код провайдера перед запуском Application. Имя пакета из закрытых
настроек и счётчик запуска доступны обеим Activity. Проверка журнала
подтверждает единственный запуск Application, переход и возврат.

Кадры сняты на ARM64 в QEMU TCG, программный вывод 480×1040, масштаб 100 %.
Семь событий совпали на двух архитектурах. Размер исполняемого кода
примера составил 3 329 байт на x86-64 и 4 728 байт на ARM64.

<a id="dec29-usb"></a>
## 29 декабря · Telegram Desktop с загрузочного тома USB

| Команда в Orbita | Первое окно | После одного нажатия |
|---|---|---|
| ![Команда bg с путём к исходному файлу](media/orbita-dec29-usb-command.webp) | ![Telegram Desktop 7.5.4](media/orbita-dec29-usb-first.webp) | ![Переход к экрану входа](media/orbita-dec29-usb-login.webp) |

Orbita OS x86-64 в QEMU TCG, один процессор, 3 ГиБ, UEFI GOP 1920×1080,
масштаб 100 %. Загрузчик, библиотеки и исходный файл Telegram находятся
на одном защищённом USB-устройстве. Снимки передают последовательность
действий. По времени на программном стенде от начала чтения до первого
кадра прошло 545,08 с. Проверка выполнялась без сети и входа в аккаунт.
[Условия доступа к диску](native-compatibility.md#запуск-обычного-файла-с-загрузочного-тома-usb).

<a id="dec29-factory"></a>
## 29 декабря · Запуск Android-приложения через фабрику компонентов

| Установка | Первый экран | Второй экран |
|---|---|---|
| ![Установленный пакет Launch journal](media/orbita-dec29-factory-installed.webp) | ![Один запуск Application](media/orbita-dec29-factory-initial.webp) | ![Второй экран читает тот же счётчик](media/orbita-dec29-factory-next-1.webp) |

[Launch journal 1.1](apk-native.md#фабрика-компонентов-android) установлен
на чистом томе. Между экранами приложение передаёт управление через
локальный Intent. Число запусков в OrbitaFS остаётся равным единице.
Возврат также проверен. Фабрика создала Application и обе Activity.

Кадры получены на ARM64 в QEMU TCG, программный вывод 480×1040, масштаб 100 %.
Порядок семи событий совпал на x86-64 и ARM64. При выполнении примера
использовано 2 546 и 3 660 байт машинного кода соответственно.

<a id="dec29-document"></a>
## 29 декабря · Выбор документа из Android-приложения

| Окно Orbita | Передача копии | Экран приложения |
|---|---|---|
| ![Выбор одного документа](media/orbita-dec29-document-selected-picker.webp) | ![Подтверждение передачи](media/orbita-dec29-document-selected-confirm.webp) | ![Прочитаны данные Note.txt](media/orbita-dec29-document-document.webp) |

Подписанный пример [«Вложение» 1.1](apk-content.md#имя-и-размер-выбранного-документа)
установлен в чистую Orbita Phone. При отмене программа осталась без файла.
При подтверждении она прочитала имя `Note.txt`, тип `text/plain`, размер
22 байта и начало `Orbi`. Приложению доступна одна копия, временная
ссылка отзывается при возврате из обработчика.

Кадры получены на ARM64, QEMU TCG, программный вывод 480×1040, 100 %.
В обеих архитектурах проверены шесть событий с одинаковыми результатами.
Размер кода обработчиков составил 5 828 байт на ARM64 и 4 359 байт на x86-64.

<a id="dec29-toast"></a>
## 29 декабря · Сторонний APK с сообщением при запуске

| Установка | Сообщение программы | Возврат в каталог |
|---|---|---|
| ![Проверка APK](media/orbita-dec29-toast-review.webp) | ![Hello World](media/orbita-dec29-toast-message.webp) | ![Каталог](media/orbita-dec29-toast-catalog.webp) |

[Hello World Toast 1.4.0](apk-release.md#завершение-activity-после-одного-сообщения)
установлен из неизменённого APK официального релиза. В госте ARM64
выполнено 788 байт машинного кода приложения, на x86-64 — 563.
В обоих случаях приложение показало сообщение из собственных ресурсов,
завершило Activity и не оставило приватного состояния. До и после запуска
сценарий сверяет содержимое исходного и установленного APK.

<a id="dec29-pnginfo"></a>
## 29 декабря · Чтение свойств изображения через выбор файла

| Явный доступ | Свойства изображения | Отчёт сохранён |
|---|---|---|
| ![Подтверждение доступа](media/orbita-dec29-png-confirmed-confirm.webp) | ![Цвет и глубина](media/orbita-dec29-png-confirmed.webp) | ![Сохранённый отчёт](media/orbita-dec29-png-saved.webp) |

[PNG Info](apk-native.md#поиск-значения-в-массиве-экземпляра) получает
выбранный пользователем документ только после подтверждения. На обоих
процессорах проверены отмена, повторное открытие, результат RGB 8 бит
для файла `Glacier.png` из 170 438 байт и содержимое приватного отчёта.
Получены одинаковые семь событий. Размеры машинного кода составили
7 456 байт на x86-64 и 9 452 на ARM64.

Обе серии снимков получены в тестах Orbita Phone ARM64, QEMU TCG,
программный вывод 480×1040 с масштабом 100 %. На x86-64 проверены
те же действия в портретной области UEFI.

<a id="dec29-disk"></a>
## 29 декабря · Холодный запуск Telegram с чтением по запросу

| Чистая сессия | Первое окно | После одного нажатия |
|---|---|---|
| ![Терминал Orbita](media/orbita-dec29-disk-terminal.webp) | ![Начать общение](media/orbita-dec29-disk-welcome.webp) | ![Переход к входу](media/orbita-dec29-disk-after-click.webp) |

Orbita x86-64 UEFI, QEMU TCG, 1 CPU, 3072 МиБ, программный вывод
1920×1080 при 100 %. После команды `bg --window /programs/Telegram`
читатель и основной процесс работали с одной версией исходного файла.
[Учёт диапазонов](native-compatibility.md#первое-окно-с-чтением-программы-по-запросу)
показал 100 466 038 байт программы до первого кадра и отсутствие
записи на тестовый диск. После клика изменилось 28,41 % пикселей
области сравнения. Сеть отключена, вход в аккаунт не выполнялся.

<a id="dec29-direct"></a>
## 29 декабря · Исходный Telegram Desktop в Orbita

| До команды | Первое окно с кнопкой | После одного нажатия |
|---|---|---|
| ![Терминал](media/orbita-dec29-direct-terminal.webp) | ![Начать общение](media/orbita-dec29-direct-welcome.webp) | ![Переход к входу](media/orbita-dec29-direct-after-click.webp) |

[Тестовая сборка](native-compatibility.md#первое-окно-из-исходного-файла-telegram)
загружена в QEMU TCG x86-64 с одним процессором и 3 072 МиБ памяти.
Режим 1920×1080, программный вывод, масштаб 100 %. До команды с диска
прочитана только информация о наличии программы. Исполняемый файл
Telegram 7.5.4 занимает 279 234 536 байт. Его путь и содержимое
сохранены, приложение открыло собственное окно через Wayland.
Первый кадр принят через 63,911 с от начала чтения файла в программном
стенде. Приложение обработало одно нажатие и изменило 28,36 % пикселей
в области сравнения. Сеть отключена, данные учётной записи не вводились.

<a id="dec29-blocks"></a>
## 29 декабря · Чтение одного PNG через Android API

| Запрос доступа | Расчёт двух размеров блока | Сохранение отчёта |
|---|---|---|
| ![Выбор PNG](media/orbita-dec29-blocks-confirmed-confirm.webp) | ![Результат](media/orbita-dec29-blocks-confirmed.webp) | ![Файл отчёта](media/orbita-dec29-blocks-saved.webp) |

Здесь показан запуск [Blocks](apk-native.md#цепочки-конструкторов-и-чтение-заголовка-png)
в Orbita ARM64 на стенде QEMU TCG, 480×1040, масштаб 100 %, программная
отрисовка. Сначала пользователь отменяет запрос, затем открывает
`Glacier.png` размером 170 438 байт. Приложение читает заголовок IHDR,
рассчитывает размеры и сохраняет результат в `blocks.txt`. На ARM64
и x86-64 получены одинаковые семь событий и одинаковый отчёт на диске.
Машинный код приложения занимает 8 644 и 6 787 байт соответственно.

<a id="dec29-efi-window"></a>
## 29 декабря · Двойной щелчок по исходному файлу Debian

| Выбор файла | Работа приложения | Запуск запрещён |
|---|---|---|
| ![Файл в Проводнике](media/orbita-dec29-efi-source-files-selected.webp) | ![Кадр Weston](media/orbita-dec29-efi-source-window-frame-1.webp) | ![Файл без права исполнения](media/orbita-dec29-efi-source-window-noexec.webp) |

Первые два снимка получены в обычной сборке с профилем
`desktop-source-window`, третий в отдельной диагностической сборке
с теми же системными библиотеками. Тестовый стенд QEMU TCG, один
виртуальный процессор x86-64, программная отрисовка, 1920×1080, 100 %.
Два снимка окна на разных кадрах отличаются на 44,76 % по метрике
теста. Escape доставлен одним нажатием, клиент завершился с кодом 0.
В третьем случае проверка прав остановила запуск ещё до чтения заголовков.
[Состав библиотек и порядок проверки](native-compatibility.md#системные-библиотеки-для-обычного-рабочего-стола-и-live-usb).

<a id="dec29-intervals"></a>
## 29 декабря · Два Java-объекта в приложении Intervals

| Урок | Перемена | Вместе | Повторный выбор |
|---|---|---|---|
| ![50 минут](media/orbita-dec29-intervals-lesson.webp) | ![15 минут](media/orbita-dec29-intervals-break.webp) | ![65 минут](media/orbita-dec29-intervals-total.webp) | ![Снова 50 минут](media/orbita-dec29-intervals-lesson-again.webp) |

Тестовое приложение из двух DEX установлено через экран проверки APK
в мобильной Orbita. Кадры ARM64 сняты в QEMU TCG с программной отрисовкой
при масштабе 100 %, 480×1040. Конструктор и обработчики выполняются в EL0.
Ещё одна загрузка на x86-64 с тем же APK дала ту же последовательность
состояний. Сценарий `scripts/qemu-apk-intervals.py` сверяет исходный
и установленный файлы, смену видимых цифр и подписей и пять событий.
В двух вариантах получилось 2 728 и 2 008 байт машинного кода соответственно.
[Профиль объектов](apk-native.md#экземпляры-в-нескольких-dex).

<a id="dec29-files"></a>
## 29 декабря · Программа из Проводника и выбранная папка

| Поиск и выбор | Первый снимок окна | Запись из другого приложения |
|---|---|---|
| ![Выделенная программа](media/orbita-dec29-files-selected.webp) | ![Исходный Weston](media/orbita-dec29-files-window.webp) | ![Клиент сохранил изменения](media/orbita-dec29-files-saved.webp) |

| Нет права запуска | Повреждена библиотека | Доступ к папке отозван |
|---|---|---|
| ![Права владельца](media/orbita-dec29-files-permission.webp) | ![Ошибка допуска](media/orbita-dec29-files-component.webp) | ![Остановка после подмены папки](media/orbita-dec29-files-revoke.webp) |

В пяти загрузках x86-64 в QEMU TCG с одним процессором использовались
программная отрисовка, разрешение 1920×1080 и масштаб 100 %. На первом
томе через Ctrl+F найден оригинальный файл Debian `weston-simple-shm`
длиной 31 328 байт. После двойного щелчка клиент выдал 132 кадра
и завершился по Escape. При 788 системных вызовах незнакомых номеров
не зарегистрировано. В двух отрицательных проверках процесс приложения
не создавался. Отказ в праве исполнения опередил запуск читателя.
Повреждение libffi обнаружено при проверке системных компонентов.

Для двух оставшихся загрузок первая команда в Терминале выдала исходному
`orb-folder` доступ к одной папке. Файл на диске содержал 7, 16 и 22 байта
на трёх этапах. В первой загрузке приложение завершилось с кодом 0.
Во второй оболочка переименовала папку и создала на её месте новую.
Ядро завершило процесс с кодом 125. Повторное чтение с диска подтвердило
сохранность обеих версий. [Условия проверки](native-compatibility.md#исходный-файл-в-окне-wayland).

<a id="dec29-measure"></a>
## 29 декабря · Размер выбранного файла в Android-приложении

| Разрешение | Размер | Отчёт записан |
|---|---|---|
| ![Подтверждение](media/orbita-dec29-apk-confirmed-confirm.webp) | ![Размер файла](media/orbita-dec29-apk-confirmed.webp) | ![Сохранение](media/orbita-dec29-apk-saved.webp) |

На иллюстрациях показан телефон Orbita ARM64 в QEMU TCG, экран
480×1040 с программной отрисовкой в масштабе 100 %. Сценарий повторён
в мобильной сборке x86-64 UEFI. Установлен подписанный [Measure.apk](apk-native.md#размер-выбранного-файла-и-java-long).
Первый запрос отменён, второй разрешён. Приложение получает копию
`Glacier.png` через URI. На обеих архитектурах измерено 170 438 байт, а после
нажатия Save report стенд сверил содержимое `size.txt`, исходный PNG и
установленный пакет. Семь событий на каждой архитектуре исполняются
кодом, сгенерированным для соответствующего процессора.

<a id="dec29-weston"></a>
## 29 декабря · Исходный оконный клиент из домашнего каталога

| Окно | Следующий снимок | После Esc |
|---|---|---|
| ![Первый снимок](media/orbita-dec29-weston-start.webp) | ![Обновление](media/orbita-dec29-weston-frame-1.webp) | ![Клиент завершился](media/orbita-dec29-weston-closed.webp) |

На x86-64 в QEMU TCG с одним процессором, программной отрисовкой и масштабом 100 %
в новой загрузке Orbita выполнена одна команда `bg --window ./weston-simple-shm`.
На диск записан оригинальный файл Debian x86-64 с правом исполнения. Данные
проверенного системного каталога загружены с отдельного тома. Читатель
заголовка получил PID 1, сам клиент — PID 2. Окно 960×600 обновилось 266 раз,
доля изменившихся пикселей между снимками составила 44,76 %. На одно нажатие
Esc клиент ответил штатным выходом. За 1 573 вызова не зарегистрировано
ENOSYS и ошибок протокола. В трёх других загрузках окно не появилось без
разрешения либо при повреждении libffi или libwayland-client.
[Ограничения и воспроизведение](native-compatibility.md#исходный-файл-в-окне-wayland).

<a id="dec29-win-document"></a>
## 29 декабря · Передача одного документа в Win64

| Перетаскивание | Подтверждение | Чтение | Результат |
|---|---|---|---|
| ![Выбор](media/orbita-dec29-file-hover.webp) | ![Только чтение](media/orbita-dec29-file-approval.webp) | ![Диалог Win64](media/orbita-dec29-file-prompt.webp) | ![Код 0](media/orbita-dec29-file-result.webp) |

QEMU x86-64, TCG, два процессора, GOP 1920×1080, масштаб 100%.
Сценарий `scripts/qemu-compat-window.py --document` запускает тестовый
`viewer.exe` через терминал. EXE проверяет запрет записи и чтения соседнего
файла, читает 16 384 байта до диалога и ещё 25 после него. Независимая
проверка OrbitaFS сверяет исходные файлы и ответ.

<a id="dec29-win64-file"></a>
## 29 декабря · Оконный файл Win64 из терминала

| Проверка перед запуском | Диалог приложения | Ответ |
|---|---|---|
| ![Проверка файла](media/orbita-dec29-win-review.webp) | ![Вызов MessageBoxW](media/orbita-dec29-win-dialog.webp) | ![Результат вычисления](media/orbita-dec29-win-result.webp) |

QEMU x86-64, TCG, два процессора, GOP 1920×1080, масштаб 100%.
Сценарий `scripts/qemu-compat-window.py --direct` вызывает `run window.exe`,
затем `./window.exe`. В первом случае ввод подтверждён, во втором отменён.
Проверены ответы программы в окне и на диске, восстановление после диалога
и неизменность исходного PE. В отдельном запуске оригинальный
[W64DevKit 2.12.1](media/orbita-dec29-win-devkit.webp) открыл диалог
о невозможности запуска оболочки и завершился с кодом 2.

<a id="dec29-telegram-folder"></a>
## 29 декабря · Telegram Desktop с папкой в OrbitaFS

| Настройки клиента | Файлы после закрытия |
|---|---|
| ![Настройки Telegram](media/orbita-dec29-folder-settings.webp) | ![Списки каталога, программы и службы](media/orbita-dec29-folder-home-services.webp) |

QEMU x86-64 с TCG, один процессор, 3 ГиБ, GOP 1920×1080, масштаб 100%.
`scripts/qemu-telegram-folder.py` открыл Telegram Desktop 7.5.4 в режиме
`test-demand-block` без сетевого адаптера. После закрытия ядро сообщило
код 0 и 1015 кадров без ошибок протокола. Утилита проверки повторно
открыла диск и прочитала журнал, настройки и два файла с именами
по 62 байта. В них 588 и 100 байт соответственно. Полный сценарий
не включает вход в аккаунт или отправку сообщений.

<a id="dec28-discord"></a>
## 28 декабря · Установщик Discord в Orbita

![Discord Setup ожидает повторной попытки установки](media/orbita-dec28-discord.webp)

[Холодный запуск 52400732972](https://github.com/Nopass0/orbita/actions/runs/52400732972)
на Orbita x86-64 в QEMU с KVM без сетевого адаптера. Размер рабочего стола
1920×1080, окно Wayland 960×600, снимок 1:1. Официальный DEB 1.0.177
содержит загрузчик и помощник обновления. После импорта начальный кадр
получен на 68-й миллисекунде от старта задания в ядре. На снимке виден
последующий экран паузы установки. Проверены появление и закрытие окна.
Функции основного клиента этим испытанием не проверялись.

<a id="dec28-apk-share"></a>
## 28 декабря · Передача текста из двух APK в редактор Orbita

| Перед отправкой | Документ после вставки и сохранения |
|---|---|
| ![Подтверждение текста и получателя](media/orbita-dec28-apk-send-review.webp) | ![Документ с ответом Echo](media/orbita-dec28-apk-saved.webp) |

Проверка в Orbita Phone x86-64, QEMU TCG, два CPU, virtio-vga,
480×1040, масштаб снимка 1:1. В тесте `scripts/qemu-apk-intents.py`
из папки загрузок по очереди установлены Album, Folders, Echo и ShareOut.
После отмены прямой отправки выбран новый текст и подтверждён получатель.
Echo добавляет префикс к зафиксированному тексту. Через системный буфер
обмена результат попадает в редактор. Все 15 байт сохранённого документа
проверены в OrbitaFS. Сетевого устройства у стенда нет.

<a id="dec28-yandex"></a>
## 28 декабря · Первое окно Яндекс Браузера

![Первичная настройка Яндекс Браузера в отдельном окне Orbita](media/orbita-dec28-yandex.webp)

Яндекс Браузер 26.12.1.2549 для amd64. Полный кадр 1920×1080 с масштабом
1:1, окно 960×600 на приватном дисплее Wayland. Проверка в QEMU с KVM, без
сетевого устройства. Флажки и кнопка видны в исходном состоянии. Ввод и
подтверждение условий не выполнялись. После закрытия основной процесс
завершился с кодом 0. Один дочерний процесс упал, [проверка окна](linux-commands.md#совмещение-чтения-с-проверкой-версии-файла)
осталась красной.

<a id="dec28-v8-extended"></a>
## 28 декабря · Полный скрипт в 8 МиБ на V8

![Счётчик на Vue 3.5.13 до и после клика](media/orbita-dec28-v8-extended.webp)

Два фрагмента снимков одной вкладки Orbita. На локальной странице браузер
получил gzip, распаковал 8 388 608 байт и вызвал код в конце файла.
Сервер подтвердил /v8/41 при первом показе и /v8/42 после клика.
В [сценарии проверки](browser-v8.md) требуется отдельный процесс V8
и прямой вход в его образ. Время программной эмуляции зависит от нагрузки.

<a id="dec28-type-names"></a>
## 28 декабря · Имена классов Android

![Проверка Activity, Application и String в Orbita на ARM64](media/orbita-dec28-type-names.webp)

После запуска TypeNames показывает имя Activity. Нажатия Application и String
меняют строку над кнопками. Два повторных перехода проверяют, что старое
значение не осталось на экране. На ARM64 и x86-64 совпали пять состояний,
включая текст, число пикселей и семь событий. Размер сгенерированного кода
составил 1 872 и 1 364 байта соответственно.

[Сценарий для QEMU](../scripts/qemu-apk-typenames.py) проверяет подписанный
[APK из двух DEX](../crates/orbita-apk/tests/typenames/) без Android VM.
[Отдельная проверка Telegram X](telegram-android.md#проверки-класса-в-telegram-x)
касается только байткода.

<a id="dec28-hls-range"></a>
## Перемотка HLS в пределах одного файла

![Шестой кадр после перехода в следующую часть записи](media/orbita-dec28-byterange.webp)

Браузер Orbita в QEMU x86_64 с UEFI GOP, 1920 × 1080 при 100 %.
Локальный сервер последовательно отдал страницу, список и один файл
fMP4. В `scripts/qemu-hls.py --single-file` стенд проверил кадр 0,
кадр 6 после перехода и кадр 11 после продолжения, а также 39 окон
PCM. В повторной пробе с `--ts` получены те же кадры и 44 окна PCM.
Содержимое создано для проверки, сетевые запросы не выходили в интернет.

<a id="dec28-display-cancel"></a>
## Отмена поворота второго монитора

![Пробный поворот на 90 градусов на втором выходе до отмены](media/orbita-dec28-cancel-rotation.webp)

QEMU x86_64 с двумя выходами virtio‑gpu 2D, второй выход 1024 × 768
при масштабе 100 %. Сохранён исходный кадр выхода при пробном повороте
на 90°. В `scripts/qemu-displays.py` проверены отмена, масштаб 125 %,
дублирование, возврат по таймеру, переподключение и восстановление при
следующей загрузке. Отдельный запуск `--ultrawide` проверил 5120 × 1440.
Повторный отказ драйвера моделируется отдельно в тестах оболочки.

<a id="dec28-session-owner"></a>
## Общий сеанс двух экранов Android

![Второй экран видит сеанс, завершает его, первый экран после обновления показывает No session](media/orbita-dec28-session-owner.webp)

[SessionOwner](apk-multidex.md#две-activity-на-телефоне) в QEMU ARM64,
virtio‑gpu, три кадра 480 × 1040 в масштабе 100 %. Слева направо показаны
проверка владельца, результат закрытия на втором экране и обновление
первого экрана. Сценарий повторяет открытие и проверяет число операций
и обращений к службам для каждого из 18 событий.

<a id="dec28-hls-date"></a>
## Перемотка локального эфира с датами HLS

![Последний кадр тестового эфира после обновлений плейлиста](media/orbita-dec28-hls-date.webp)

Orbita в QEMU x86_64, вывод через UEFI GOP 1920 × 1080, масштаб 100 %.
`qemu-hls.py --live --program-date-time` проверяет перекрывающиеся
списки с метками времени UTC. Сегменты получены по одному разу. Стенд
сопоставил с эталоном кадры 11, 6 после перемотки и снова 11 после
продолжения. При включённом звуке проверены 42 окна PCM. Материал
создан локально для теста, подключение к видеосервисам здесь не требуется.

<a id="dec28-launch-count"></a>
## Первый запуск Android LaunchCount

![Проверка подписи пакета, число запусков 1 и сброс в 0](media/orbita-dec28-launch-count.webp)

Три кадра одного сеанса QEMU ARM64. Вывод через virtio‑gpu, каждый кадр
480 × 1040 в исходном масштабе. После подтверждения подписи Orbita
сохранила APK. События приложения появились только после команды открытия.
Слева показана проверка до установки, в центре начальное значение 1,
справа 0 после кнопки Reset.

На x86‑64 повторены те же действия. В обеих архитектурах гость выполнил
четыре события и 71 вызов служб. [Код и команды проверки](apk-multidex.md#гостевая-проверка-launchcount)
описывают передачу контекста приложения из одного DEX в другой.

<a id="dec28-phone-lift"></a>
## Отмена жеста «Домой» на телефоне

![Окно настроек во время движения вверх и после возврата к нижнему краю](media/orbita-dec28-phone-lift.webp)

Слева палец тянет настройки вверх. Справа он вернулся к нижнему краю
экрана без отрыва. После отпускания настройки остались открыты.
Сценарий проверил переход в раздел оформления, затем повторил полный
жест для выхода на домашний экран.

Оба кадра получены в QEMU x86‑64, программный рендерер, каждый кадр
480 × 1040 при масштабе 100 %. Приложение и фон смещаются при движении
в обе стороны. Время восстановления окна задаёт
[`--phone-lift-cancel-duration`](ui-customization.md#значки-и-экран-телефона).
По умолчанию это 140 мс. Проверку можно повторить с помощью
[`qemu-phone-lift.py`](../scripts/qemu-phone-lift.py).

<a id="dec28-android-tickets"></a>
## Пауза и продолжение в Android Tickets

![Слева выдача остановлена на номере 101, справа после продолжения выдан 102](media/orbita-dec28-android-tickets.webp)

Кадры из двух состояний одного запуска подписанного APK на Orbita Phone
в QEMU ARM64, программная отрисовка. Каждая половина имеет исходный
размер 480 × 1040. Слева после нажатия во время паузы остался номер 101.
Справа после Resume и следующего нажатия появился 102. Оба кадра без
увеличения. Проверка в QEMU x86‑64 дала ту же последовательность.

[Сценарий запуска и границы поддержки](telegram-android.md#счётчики-и-флаги-в-одной-activity)
содержит шаги установки и проверки. На каждой архитектуре сопоставлены
изменения цифр, подпись кнопки и семь событий в журнале исполнения.

<a id="dec28-office-reopen"></a>
## Повторное открытие презентации Office

Слайды о расписании созданы в Orbita. После показа обоих слайдов и выхода
из редактора открыли таблицу и презентацию через Проводник. Каждое
открытие запустило отдельный процесс. В новом окне видны заголовок,
подзаголовок и миниатюры обеих страниц.

![Файл Slides-001.pptx открыт в новом процессе Office](media/orbita-dec28-slides-reopen.webp)

QEMU TCG, x86-64, Software/GOP, 1920×1080, масштаб 100 %, 3 процессора,
1 ГиБ. Сценарий `scripts/qemu-office.py` сравнил текстовый экспорт слайдов
с образцом, обе версии PPTX по 6722 байта и оба экспорта листа в CSV.
[Как повторить проверку](office.md#проверка-через-меню-и-проводник).

<a id="dec28-paint-paste"></a>
## Из выделенной области в новый слой Paint

После Ctrl+Shift+F12 выделили мышью область 962×542. В Paint нажали
Ctrl+Shift+V. Снимок вписался в холст 640×416 с сохранением пропорций.
На слое 2 он занимает 640×360 пикселей, поля сверху и снизу прозрачны.
Вставку отменили, повторили и сохранили как `Drawing-001.orbpaint`.
Окно закрыли и открыли файл через Проводник в новом процессе.

| После вставки | После открытия проекта |
| --- | --- |
| ![Область рабочего стола на втором слое](media/orbita-dec28-paint-layer.webp) | ![Тот же слой после загрузки файла через Проводник](media/orbita-dec28-paint-reopened.webp) |

QEMU TCG, x86-64, Software/GOP, 1920×1080, масштаб 100 %.
Проверка `scripts/qemu-paint.py --paste` сравнила с исходным кадром
206 976 пикселей внутри вставки. При сравнении оставили отступ в 12 пикселей
со всех сторон. Размер сохранённого проекта составил 358 804 байта.

<a id="dec28-pip-seek"></a>
## Перемотка в плавающем окне

В локальном плеере отключили звук, поставили видео на паузу и
переместили ползунок к концу двухсекундной записи. После нажатия Esc
в окне браузера остался тот же одиннадцатый кадр, если считать с нуля.
На тестовой шкале видна отметка 1,83 с. Звук и воспроизведение
возобновили отдельно. После перехода к шестому кадру ролик доиграл до конца.

| Плавающий плеер | Возврат на страницу |
| --- | --- |
| ![Кадр 11 в плавающем окне](media/orbita-dec28-pip-seek.webp) | ![Кадр 11 на странице](media/orbita-dec28-inline-after-seek.webp) |

QEMU TCG, x86-64, два виртуальных процессора, Software/GOP,
1920×1080, масштаб 100 %. Вызов `scripts/qemu-web-player.py --v8-direct --pip-seek`
проверил запуск V8, контрольные кадры, 43 фрагмента PCM и сохранение
адреса страницы. Использовался локальный HTTP-сервер с тестовым роликом.

<a id="dec28-static-tls"></a>
## Начальные данные потока Win64

Программа [tls.rs](../scripts/fixtures/windows-tls/tls.rs) проверяет
инициализацию переменной потока компилятором, её изменение и нулевой хвост.
В обоих прогонах команда из терминала и запуск через `compat run` завершились
с кодом 0. Выход `STATIC_TLS_OK` вместе с переводом строки сверялся
по файлам, созданным в Orbita.

| Исходный PE32+ | Импортированный ORBIMG |
| --- | --- |
| [![Два запуска tls.exe](media/orbita-dec28-tls-exe.webp)](media/orbita-dec28-tls-exe.webp) | [![Два запуска tls.orbimg](media/orbita-dec28-tls-orbimg.webp)](media/orbita-dec28-tls-orbimg.webp) |

[Условия воспроизведения](compat.md#статические-данные-потока-win64).
Отдельные загрузки QEMU TCG, UEFI, 1920×1080. Обработчики TLS и загрузка
DLL в этом профиле не поддерживаются.

<a id="dec28-launchbase"></a>
## Запуск Application до первого экрана

В [LaunchBase](apk-multidex.md#inherited-application) обработчики запуска
находятся в родительских классах из двух DEX. Экран открывается после
инициализации контекста приложения. Проверка устанавливает APK из «Загрузок»,
видит ноль, нажимает «Finished a page» дважды и проверяет оба результата.

| ARM64 после первого нажатия | x86‑64 после второго нажатия |
| --- | --- |
| ![На экране счётчика одна страница](media/orbita-dec28-launchbase-arm.webp) | ![На экране счётчика две страницы](media/orbita-dec28-launchbase-x86.webp) |

Кадры сняты на двух отдельных загрузках QEMU TCG, 480×1040.
В обоих журналах отмечены 5 событий, 117 обращений к службам и 21 шаг
вычислений. Использованы `scripts/qemu-apk-inherited.py --launch-base`
и его вариант с `--arm`.

<a id="dec28-stepsbase"></a>
## Журнал чтения из APK с двумя DEX

[StepsBase](apk-multidex.md) установлен из «Загрузок» в двух отдельных
системах Orbita Phone. На каждом телефоне до первого нажатия было 0,
после первого 1, после второго 2. Один экран использует четыре класса.
Код унаследованного обработчика живёт в другом DEX.

| До нажатия, ARM64 | После одного, x86‑64 | После двух, ARM64 |
| --- | --- | --- |
| ![Ноль страниц](media/orbita-dec28-steps-zero.webp) | ![Одна страница](media/orbita-dec28-steps-one.webp) | ![Две страницы](media/orbita-dec28-steps-two.webp) |

QEMU TCG, 480×1040 без изменения размера, масштаб 100%. На ARM64
использован программный растр с выводом через virtio-gpu, на x86‑64
программный растр с дополнительным процессором. В обоих прогонах
`qemu-apk-inherited.py --steps-base` проверил экран, четыре события,
41 обращение к сервисам и пять вычислений. Выполнение в EL0 и ring 3
подтверждено отдельно в журналах этих сборок.

<a id="dec28-capturelarge"></a>
## Снимок большой области и сохранение из истории

Первый снимок 308×208 сделан в режиме «Не беспокоить». Он появился
в истории без всплывающего сообщения. После отключения тихого режима
на рабочем столе выделили область 962×542 и увидели уведомление.

Открытие и сохранение доступны для актуального снимка. Предпросмотр
511×288 проверен относительно замороженного экрана по центрам выборки.
При закрытии кнопкой, Escape и Enter исходный экран восстановился.
Затем проверка прочитала с диска полноразмерный PNG, сверила внутреннюю
область с исходным экраном и подтвердила сжатие с 1 564 212 до 551 332 байт.

| Выделение | Предпросмотр | Сохранение |
| --- | --- | --- |
| ![Выделенная область](media/orbita-dec28-capture-large.webp) | ![Уменьшенная копия](media/orbita-dec28-capture-scaled.webp) | ![Действия актуального снимка](media/orbita-dec28-capture-save.webp) |

`scripts/qemu-screenshot-dnd.py --large --assert-preview` с тестовым
диском и проверкой файла. QEMU TCG, x86-64, программный GOP 1920×1080,
масштаб 100 %, `test-kit` с включёнными действиями открытия и сохранения.
[Доступность действий в разных профилях](base-apps.md).

### Захват при параллельной отрисовке

![Открытый снимок с параллельной отрисовкой](media/orbita-dec28-capture-ap.webp)

QEMU TCG, x86-64, два виртуальных процессора, Software/GOP,
1920×1080 при 100 %. Второй процессор рисовал полосы кадра.
После завершения отрисовки те же проверки прошли для выделения
962×542 и предпросмотра 511×288. При сравнении сохранённого PNG
с экраном исключили рамку шириной 12 пикселей с каждой стороны.

<a id="dec28-mixapp"></a>
## Раздельная громкость приложений

Громкость активного окна «Видео» выставлена на 60 %, канала «Видео» на
80 %, общая на 50 %. Коэффициент 0,24 подтверждён в момент передачи
непустой очереди в AC’97. Проверены девять значений, включая отключение
звука у процесса и у канала, возврат уровня и сброс. Команда
`mixer apps` показывает PID и настройку процесса, его строка в «Звуке»
содержит кнопку «Сброс».

| Настройки звука | Команды для текущего PID |
| --- | --- |
| ![Громкость процесса и канала](media/orbita-dec28-mixer-client.webp) | ![Проверка команд микшера](media/orbita-dec28-mixer-terminal.webp) |

`scripts/qemu-mixer.py`, рабочий стол x86-64 с `test-kit`, QEMU TCG,
программный GOP 1920×1080, масштаб 100 %. Для проверки использован
виртуальный AC’97 с пустым приёмником. Запись звука и аналоговый выход
физического устройства не проверялись. [Управление звуком](audio.md).

<a id="dec28-office-formulas"></a>
## Условия в таблицах, сохранение и переходы между редакторами

В [Office](office.md) введены числа 18 и 24. Сумма дала 42. В соседнем
столбце `IF` вернула строку OK без вычисления деления на ноль во второй
ветви, `COUNTIF` нашла одно число от 20 и сравнение вернуло TRUE.
Тест читает строку каждой формулы и тип её вычисленного значения из XLSX.
После открытия таблицы в новом процессе из «Файлов» повторно сохранённый
CSV совпал с первым до последнего байта.

| Таблица перед закрытием | Показ второго слайда |
| --- | --- |
| ![Вычисления в Office](media/orbita-dec28-office-formulas.webp) | ![Второй слайд в режиме показа](media/orbita-dec28-office-playback.webp) |

QEMU x86-64, TCG, Software/GOP 1920×1080, масштаб 100 %.
Сценарий `scripts/qemu-office.py` также сохранил три абзаца с оформлением
в DOCX и два слайда в PPTX. Разбор Open XML выполнен повторно на хосте.

<a id="dec28-displays-restore"></a>
## Два экрана после смены режима и перезагрузки

В [настройках экрана](displays.md) второй монитор перенесли влево и
назначили главным. Его разрешение при изменении окна хоста выросло
с 1024×768 до 1600×900. Временный переход на 1280×720 без подтверждения
завершился возвратом к 1024×768. После отключения, подключения и новой
загрузки на втором экране сохранились док и верхняя панель.

| Расстановка экранов | Второй монитор после перезагрузки |
| --- | --- |
| ![Карта экранов](media/orbita-dec28-heads-map.webp) | ![Восстановленный главный экран](media/orbita-dec28-heads-main.webp) |

QEMU x86-64, TCG, один виртуальный процессор, VirtIO 2D с двумя выходами,
1280×800 и 1024×768, масштаб снимков 100 %. Сценарий
`scripts/qemu-displays.py --single` сверил профиль на OrbitaFS и
проверил зеркальный режим, поворот, масштаб и два устройства ввода.
При ограничении в 24 кадра/с зафиксированы 64 отправки с минимальным
интервалом 41 668 мкс. Это частота вывода кадров из гостя. Возможности
HDR и физическая частота развёртки монитора на этом стенде не измерялись.

<a id="dec28-tools-home"></a>
## Первый запрос в новой вкладке

[Панель сети](browser-devtools.md) открыта на домашнем экране браузера
Orbita. После ввода адреса первый запрос документа и три обращения Fetch
видны в той же панели. Один ответ HTTP 404 задан в локальном тесте намеренно.

| До ввода адреса | После первого перехода |
| --- | --- |
| [![Пустой журнал в новой вкладке](media/orbita-dec28-tools-home.webp)](media/orbita-dec28-tools-home.webp) | [![Запрос страницы и три обращения Fetch](media/orbita-dec28-tools-first.webp)](media/orbita-dec28-tools-first.webp) |

В QEMU TCG с экраном 1920×1080 проверены первая смена группы по F6,
экспорт до и после поиска, сортировка по объёму ответа и фильтр консоли.
Сценарий `scripts/qemu-web.py --journal --v8-journal` прочитал на диске
три отчёта сети и один отчёт консоли. Просмотр журнала повторных запросов
не вызвал.

<a id="dec28-devtools-network"></a>
## Как найти медленный или неудачный запрос

В [инструментах разработчика](browser-devtools.md) выбрана группа Fetch.
Видны три ответа, отсортированные по убыванию размера. Запрос HTML остаётся
в общем счётчике. Поиск `type:fetch status:4xx` оставил только ответ HTTP 404.
В карточке показаны заголовки и путь без параметров строки запроса.

| Сортировка трёх ответов по размеру | Заголовки ответа HTTP 404 |
| --- | --- |
| ![Запросы Fetch](media/orbita-dec28-network-size.webp) | ![Выбранный ответ](media/orbita-dec28-network-response.webp) |

QEMU x86-64, TCG, Software/GOP 1920×1080, масштаб 100 %, V8.
Сценарий `scripts/qemu-web.py --journal --v8-journal` прочитал с OrbitaFS
два экспорта сетевого журнала и предупреждение из консоли. Локальный
сервер получил один запрос документа и три запроса Fetch за весь прогон.
Сортировка и фильтрация не повторили запросы.

<a id="dec28-paint-pressure"></a>
## Толщина линии при рисовании пером

В [Paint](paint.md) верхний штрих нарисован кистью с чувствительностью
к нажиму. В трёх сечениях файла ширина линии составила 3, 21 и 37 пикселей.
Для второго штриха чувствительность выключена. Третий нарисован без
показаний нажима. У обоих контрольных штрихов ширина во всех сечениях
составила 37 пикселей.

![Три штриха кистью на одном слое](media/orbita-dec28-paint-pressure.webp)

QEMU x86-64, TCG, тестовое USB-перо через usbredir, Software/GOP,
1920×1080, масштаб 100 %. Сценарий `scripts/qemu-paint.py --pen`
дождался отпускания пера и прочитал сохранённый файл ORBPAINT с диска.
Проверка физического планшета в этот прогон не входила.

<a id="dec28-album"></a>
## Выбор фото и запрос камеры из одного APK

[«Альбом»](apk-chooser.md) открыл системный выбор файла. После подтверждения
изображение появилось в приложении. При первом отказе в съёмке Orbita
вернула отмену без обращения к датчику. После повторного запроса в
видоискателе появился тестовый кадр. APK получил только миниатюру,
когда пользователь подтвердил снимок. Переход по ссылке был отменён.

QEMU с двумя процессорами, по одному дисплею VirtIO GPU 480×1040,
масштаб 100 %. На x86-64 использован программный рендерер и 768 МиБ
памяти, на ARM64 — вывод BGRA8888 и 384 МиБ. В обоих прогонах
проверены девять событий и возвращённое изображение.

| Выбор фото на x86-64 | Камера на ARM64 | Результат на x86-64 |
| --- | --- | --- |
| ![Системные варианты фото](media/orbita-dec28-album-x86-picker.webp) | ![Видоискатель до подтверждения](media/orbita-dec28-album-arm-live.webp) | ![Фото в ImageView приложения](media/orbita-dec28-album-x86-result.webp) |

<a id="dec28-mse-codecs"></a>
## Независимые дорожки VP9, AV1 и AAC

В обоих прогонах браузер Orbita на V8 получил первое изображение из
MediaSource до запроса последней части фильма. На локальном сервере
лежит двухсекундная [тестовая таблица](video.md) со звуковой дорожкой.
Проверены кадры 0, 6 и 11, изменение скорости до 1,25×, перемотка и звук
на выходе AC97. Справа плавающее видео вынесено за границы плеера.
После выхода из этого режима тот же ролик остался на странице.

QEMU x86-64, UEFI, два виртуальных процессора, 3072 МиБ, GOP 1920×1080,
масштаб 100 %. Публичные видеосервисы в этих прогонах не участвовали.

| VP9 после перехода к середине | AV1 в режиме «Картинка в картинке» |
| --- | --- |
| ![Тестовая таблица VP9 и позиция 1 секунда](media/orbita-dec28-mse-vp9-seek.webp) | ![Плавающий кадр AV1 справа от плеера](media/orbita-dec28-mse-av1-pip.webp) |

<a id="dec28-stepsapp"></a>
## Один контекст приложения у двух классов Activity

[StepsApp](apk-multidex.md#общий-контекст-приложения) проверяет указатели
на `Application` и контекст в родительском классе. Только после успешного
сравнения в заголовке появляется имя пакета `dev.orbita.stepsapp`.
Дочерний класс из другого DEX при нажатии читает унаследованное поле
`pagesPerTap` и обновляет созданный родителем `progress`. Обе системы в QEMU
загрузили один подписанный APK, выполнили четыре события и проверили
сохранённые байты приложения. Экраны 480×1040, масштаб 100 %.

| ARM64, два ядра, EL0 | x86-64, два ядра, ring 3 |
| --- | --- |
| ![Одно нажатие, имя приложения в заголовке](media/orbita-dec28-stepsapp-arm.webp) | ![Два нажатия, тот же заголовок](media/orbita-dec28-stepsapp-x86.webp) |

<a id="dec28-tgx-review"></a>
## Проверка APK Telegram X на ARM64 с 384 МиБ памяти

Orbita Phone на QEMU virt, два Cortex-A72, VirtIO GPU BGRA8888,
480 × 1040, масштаб 100 %. Из карточки выпуска 0.29.1.1817
скопировали SHA-256 и передали в терминал через буфер обмена.
Контрольный файл на диске совпал с эталонными 64 цифрами.
Исходный APK сверили до и после проверки. Установки и запуска
не было. [Ограничения и размеры](telegram-android.md#память-для-просмотра-двух-выпусков).

| Карточка архива | Проверка в терминале |
| --- | --- |
| ![Карточка Telegram X и ограничение RSA](media/orbita-dec28-tgx-384-card.webp) | ![Запись хеша через буфер обмена](media/orbita-dec28-tgx-384-clipboard.webp) |

<a id="dec28-jot-ids"></a>
## Заметка в двух Activity

Orbita Phone скачала `Jot-ids.apk` через браузер. После ввода `12 345`
предпросмотр показал шесть символов. Возврат не записал черновик.
При повторном открытии нажали «Сохранить», проверили 77 байт настроек
на диске и перезагрузили телефон без сетевой карты.

| Предпросмотр на x86-64 | Восстановление на ARM64 |
| --- | --- |
| ![Текст и число символов](media/orbita-dec28-jot-preview.webp) | ![Заметка после перезагрузки](media/orbita-dec28-jot-restored.webp) |

28 декабря 2026 года, QEMU TCG, два CPU, 480×1040, масштаб 100 %.
На x86-64 UEFI использован GOP с virtio-gpu и 768 МиБ, на ARM64 virt
использован virtio-gpu 2D и 384 МиБ. [Условия теста и механизм перехода](apk-multidex.md#идентификаторы-ресурсов-из-другого-dex).

<a id="dec28-nroff"></a>
## Руководство в терминале Orbita

В QEMU TCG запущена утилита `nroff.exe` из W64DevKit 2.12.1.
Верхние строки показывают конец справки. Ниже виден результат
форматирования `plain.1`. Проверка читает сохранённые 232 байта с диска
и отдельно сверяет статус интерактивной команды. 28 декабря 2026 года,
два CPU, 768 МиБ, программная отрисовка, GOP 1920×1080, масштаб 100 %.
[Условия проверки](compat.md#форматирование-руководства-в-терминале).

![Справка и страница DEMO в терминале](media/orbita-dec28-nroff.webp)

<a id="dec28-steps"></a>
## Счётчик прочитанных страниц на ARM64 и x86-64

На обоих телефонах из «Загрузок» установили один и тот же `StepsMulti.apk`.
Код из `classes2.dex` задал заголовок Reading log, а код из `classes.dex`
показал счётчик. На каждом телефоне дважды нажали «Finished a page»
и проверили все три значения (0 → 1 → 2). Заголовок остался на месте.

| ARM64 после первого нажатия | x86-64 после второго нажатия |
| --- | --- |
| ![Reading log, прочитана одна страница](media/orbita-dec28-steps-arm.webp) | ![Reading log, прочитаны две страницы](media/orbita-dec28-steps-x86.webp) |

28 декабря 2026 года, Orbita Phone `ffd354a7`. Оба прогона прошли
в QEMU TCG без сети, с двумя CPU, virtio-gpu 2D 480×1040 и масштабом
100 %. На ARM64 virt выделено 384 МиБ, на x86-64 UEFI — 768 МиБ.
[Команды и проверка нативного исполнения](apk-multidex.md#родитель-activity-в-соседнем-файле).

<a id="dec28-async"></a>
## Работа со страницей до окончания загрузки скрипта

Локальная страница «Северная бухта» использует фиксированные данные
для теста. Первый запрос за данными отправил обработчик
`DOMContentLoaded`. В это время сервер удерживал ответ `/slow.js`.
Нажатие «Посмотреть прогноз на завтра» выполнило запрос `/unlock`
и разрешило серверу завершить ответ. Вторая кнопка проверила запись
и чтение значения в `localStorage` этой вкладки.

| Пока идёт загрузка | После получения скрипта | После второго нажатия |
| --- | --- | --- |
| [![Интерактивный график](media/orbita-dec28-v8-async-interactive.webp)](media/orbita-dec28-v8-async-interactive.webp) | [![Прогноз на завтра](media/orbita-dec28-v8-async-complete.webp)](media/orbita-dec28-v8-async-complete.webp) | [![Выбор сохранён](media/orbita-dec28-v8-async-saved.webp)](media/orbita-dec28-v8-async-saved.webp) |

Orbita `ac337178`, QEMU TCG x86-64, два CPU, 3072 МиБ,
UEFI GOP 1920×1080, масштаб 100 %. Выполнение V8 в отдельном процессе
из ORBIMG проверено по журналу. [Как повторить](browser-v8.md#проверка-медленного-скрипта).

<a id="dec28-share"></a>
## Текст между двумя установленными APK

В госте на каждом процессоре установлены оба приложения из браузера.
После холодной загрузки без сетевой карты первое предложение отправки
отменено. При повторной попытке ShareOut вызывает
`Intent.createChooser`. В окне подтверждения остаётся строка
`orbita 69`, хотя приложение изменило свой запрос после вызова.

| Выбор, ARM64 | Подтверждение, x86-64 | Ответ, ARM64 | Сохранение, x86-64 |
| --- | --- | --- | --- |
| ![Выбор CopyText](media/orbita-dec28-share-send.webp) | ![Отправитель и текст](media/orbita-dec28-share-confirm.webp) | ![Копирование по кнопке](media/orbita-dec28-share-copy.webp) | ![Сохранённая строка](media/orbita-dec28-share-save.webp) |

В обоих сценариях проверяется каждый переход. В таблице для сравнения
показаны разные шаги двух прогонов. Orbita Phone `d7e9d4a1`, QEMU TCG,
два CPU, virtio-gpu 2D 480×1040, масштаб 100 %. На ARM64 выделено
384 МиБ, на x86-64 UEFI 768 МиБ. [Команды и проверка на диске](apk-share.md#из-shareout-в-copytext).

<a id="dec28-motion"></a>
## Темп анимаций на рабочем столе и телефоне

Откройте «Настройки → Оформление» и прокрутите до «Анимации».
Первый кадр показывает режим «Быстро» на ПК. На втором после повторной
загрузки телефона по-прежнему выбран режим «Спокойно».

![Анимации на рабочем столе](media/orbita-dec28-motion-desktop.webp)

<img src="media/orbita-dec28-motion-phone.webp" alt="На телефоне сохранился спокойный темп" width="300">

Оба прогона выполнены в QEMU TCG x86-64 с четырьмя CPU и 768 МиБ ОЗУ
при масштабе 100 %. Рабочий стол использовал UEFI GOP 1920×1080
(`57df1fca`), телефон использовал virtio-gpu 2D 480×1040 (`582bb8c8`).
Для воспроизведения запустите `scripts/qemu-desktop-motion.py` и
`scripts/qemu-phone-motion.py` с `--reboot` и соответствующими образами
из `--help`. Оба сценария выбирают три темпа, выключают и включают
эффекты, закрывают настройки и после холодного старта на том же диске
проверяют положение переключателя и выбор темпа. На ПК дополнительно
проверяются ответы `prefs lang`, `prefs anim` и `prefs motion`.
Эти проверки измеряют сохранность выбора. Для оценки частоты кадров
нужен отдельный замер.

<a id="dec28-beacon"></a>
## Android-приложение Beacon на ARM64

Orbita Phone, ядро `1e225c18`, QEMU virt, два CPU, 384 МиБ,
virtio-gpu 480×1040, масштаб 100 %. После установки APK из браузера
кнопка Air temperature меняет показание на −12 °C. В этом примере D8
сгенерировал `neg-float` с одним регистром для чтения и записи.
Показания тестовые. [Как повторить](apk-native.md#проверка-в-установленном-приложении).

![Beacon с показанием Air -12 °C](media/orbita-dec28-beacon-arm.webp)

<a id="dec28-v8-plyr"></a>
## Картинка в картинке на странице с Plyr и V8

Orbita UEFI x86-64, ядро `881be6a9`, QEMU TCG, два CPU, 3072 МиБ,
программный GOP 1920×1080, масштаб 100 %. На снимке проигрыватель
отделён от страницы, у элемента video на его месте остаётся индикатор.
После Escape видео вернулось на страницу.

![Отделённый мини-плеер с тестовой таблицей и кнопкой возврата](media/orbita-dec28-v8-plyr.webp)

Локальный HTTP-сервер выдал первый фрагмент на 520 073 байта и дождался
сверки кадра 0 перед отправкой второго на 531 547 байт. При перемотке
и воспроизведении до конца проверены кадры 6 и 11. В сигнале AC97
найден 41 отрезок по 20 мс с ожидаемой частотой. Страница на Plyr 3.8.3
использует один процесс V8. Сценарий требует FFmpeg с libx264,
[образ V8](browser-v8.md) и `gui_workflow_disk`.

```sh
python3 -B scripts/qemu-web-player.py --mse large --pip --frames --v8-direct \
  --efi "$EFI" --pkg "$PKG" --out target/plyr-large
```

<a id="telegram-network"></a>
## Разовое сетевое разрешение для Telegram Desktop

Orbita UEFI x86-64, QEMU TCG, один CPU, 4 ГиБ, программный GOP 1920×1080,
масштаб 100 %. После точного поиска нажата отдельная кнопка в заголовке.
До отпускания кнопки показания чтения диска не изменились. Ядро запустило
проверенный профиль с исходящим TCP. Изолированный приёмник подтвердил
59 соединений и 17 093 байта, пересылки во внешнюю сеть не было.
[Повторить проверку](linux-desktop.md#tcp).

![Поиск приложения и кнопка «Открыть с сетью»](media/telegram-network-414.png)

<a id="telegram-smp-settings"></a>
## Настройки Telegram Desktop при частичном обновлении кадров

Orbita UEFI x86-64, GOP 1920×1080 при 100%, QEMU TCG, три виртуальных
процессора, 3 072 МиБ. После нажатия Start Messaging проверка открыла
настройки без авторизации и вернулась к экрану входа. За весь сеанс
клиент передал 116 буферов. При 111 изменениях система скопировала
только часть данных. Общий объём копирования из памяти клиента составил
152 872 316 из 186 001 824 байт. Сюда не входит вывод на монитор.

![Настройки официального клиента после холодного запуска](media/telegram-native-settings-411.png)

<a id="settings-language-persist"></a>
## Настройки языка после смены темы

Orbita UEFI x86-64, QEMU TCG, два процессора, 512 МиБ, GOP 1920×1080,
масштаб 100%. После выбора светлой темы и английского языка команда
`open settings language` открыла раздел Language. Снимок сделан после
завершения перехода и двух последовательных обновлений рабочего стола
с устойчивым изображением. После перезагрузки на этом же диске
приложение SDK `sysinfo` прочитало `light/en`.

![Открытый раздел Language и выбранный English](media/appearance-settings-en-418.png)

<a id="dec27-file-check-and-first-frame"></a>
## Холодный запуск Telegram Desktop

Orbita UEFI x86-64, QEMU TCG, один процессор, 3072 МиБ, GOP 1920×1080,
масштаб 100%. Все четыре кадра сняты при одном запуске Telegram Desktop
7.5.4 из поиска. Клиент работал автономно, без входа в аккаунт.

При открытии поиска и перед нажатием Enter счётчик чтения диска приложений
был равен 125 952 байтам. После нажатия прочитано ещё 355 050 496 байт.
Пакет занимает 354 961 776 байт. Индикатор сначала показывает ход чтения,
затем [проверки целостности](linux-desktop.md). После неё приостановки
таймера нет, отсчёт продолжается до появления окна клиента.

[![Чтение Telegram с диска](media/orbita-dec27-tg-read.webp)](linux-desktop.md)
[![Проверка данных пакета Telegram](media/orbita-dec27-tg-files.webp)](linux-desktop.md)
[![Файлы проверены, клиент ещё готовит окно](media/orbita-dec27-tg-wait.webp)](linux-desktop.md)
[![Окно Telegram с кнопкой Start Messaging](media/orbita-dec27-tg-screen.webp)](linux-desktop.md)

По часам хоста первое видимое окно появилось через 106,94 с. Через 107,43 с
кнопка Start Messaging оставалась на месте в двух последовательных кадрах.
После нажатия открылась форма входа. На время повлияли программное исполнение
процессора и запись экрана. Замеров на физическом ПК пока нет.

<a id="dec27-v8-calls"></a>

### Вход в функцию и возврат в отладчике V8

Рабочий стол x86-64 с программным GOP, 1920×1080 при 100 %, два vCPU,
3072 МиБ, QEMU TCG. `qemu-web.py --v8-inspector --stack --stack-steps`
запустил одну и ту же локальную страницу в двух процессах V8. Во второй
загрузке сценарий остановился перед вызовом, вошёл в две функции и вернулся
в вызывающий код. Чтение стека и цепочка шагов не отправили новый запрос
к `/reading/6`. Ответ получен после F8.

| Ctrl+F11, вход в `twice` | Ctrl+Shift+F11, возврат к `update` |
|---|---|
| ![В стеке три кадра и аргумент reading со значением 3](media/orbita-dec27-v8-calls-stack.webp) | ![После возврата осталось два кадра, результат metres равен 6](media/orbita-dec27-v8-calls-step-out.webp) |

<a id="dec27-restore"></a>

### Возврат Telegram из дока

QEMU TCG, один vCPU, 3072 МиБ, x86-64, программная отрисовка GOP,
1920×1080 при 100 %. После открытия официального клиента 7.5.4 в
автономном профиле сценарий [проверки дока](linux-desktop.md) свернул
и восстановил единственное окно процесса, затем открыл настройки.
Ввод номера телефона и подключение к серверам в этот сценарий не входят.

| Свёрнутое окно | Снова на экране |
|---|---|
| ![Док с миниатюрой свёрнутого Telegram](media/orbita-dec27-dock-minimized.webp) | ![После возврата видно настоящее окно приветствия](media/orbita-dec27-dock-restored.webp) |

<a id="dec27-steps"></a>

### Один подписанный APK на двух процессорах

Orbita Phone, QEMU TCG, 480×1040, масштаб 100 %, два виртуальных ядра.
Слева прошивка x86-64 с VirtIO 2D после первого нажатия. Справа
ARM64 virt с Cortex-A72 и VirtIO GPU BGRA8888 после второго. Заголовок
`Reading log` задаёт базовый класс, число изменяет обработчик кнопки
дочернего класса. На обеих архитектурах сценарий
[`qemu-apk-inherited.py`](../scripts/qemu-apk-inherited.py) проверяет
отдельно каждую цифру и отсутствие запуска до команды «Открыть».

| x86-64, ring 3 | ARM64, EL0 |
|---|---|
| ![Steps после первого нажатия на x86-64](media/orbita-dec27-steps-x86.webp) | ![Steps после второго нажатия на ARM64](media/orbita-dec27-steps-arm64.webp) |

<a id="dec27-apk-hash-arm64"></a>

### Карточка Telegram X и буфер обмена на ARM64

Orbita Phone ARM64, QEMU virt, два Cortex-A72, 768 МиБ, VirtIO GPU
BGRA8888, 480×1040, масштаб 100 %. После копирования хеша из карточки
Telegram X 0.29.1.1817 текст передан в терминал клавишами Ctrl+V.
Содержание проверено чтением временного файла. Журнал показал защиту
страниц EL0 при загрузке и ни одного события исполнения APK.

![Вставка SHA-256 Telegram X в терминал Orbita Phone ARM64](media/orbita-dec27-telegram-paste-arm64.webp)

<a id="dec27-apk-hash"></a>

### Копирование SHA-256 файла из карточки Telegram X

Мобильная Orbita x86‑64, UEFI, QEMU TCG, VirtIO 2D 480×1040,
масштаб 100 %. После нажатия кнопки рядом с хешем пользователь
возвращается на главный экран и открывает терминал. Вставка Ctrl+V
не выполняет команду. В [проверке](telegram-android.md#контрольная-сумма-в-orbita)
затем отдельно введено перенаправление вывода и нажат Enter.
Прочитаны все 64 символа. Код Telegram X не запускался.

| Подпись и хеш файла | Вставка в терминале |
|---|---|
| ![Карточка Telegram X с SHA-256 и предупреждением RSA](media/orbita-dec27-telegram-hash.webp) | ![Перед выполнением команды echo в Orbita](media/orbita-dec27-telegram-paste.webp) |

<a id="dec27-orbimg"></a>

### Исполняемые файлы Linux и Windows в терминале

Orbita x86‑64, UEFI, `test-kit,v8-browser`, QEMU TCG, два vCPU,
768 МиБ, GOP 1920×1080 при 100 %. Тест `scripts/qemu-compat.py` с
`--reject-sources --import-files --require-image` использует временный
диск. Старые файлы в него добавлены специально для проверки отказа.

| Четыре отказа в запуске и импорте | Вывод из двух ORBIMG и запуск с аргументом |
|---|---|
| ![Терминал отклонил оба старых файла](media/orbita-dec27-refused.webp) | ![Вывод двух программ и аргумент 42](media/orbita-dec27-direct-args.webp) |

На диске сохранились оба исходника по 9 040 байт. Все четыре статуса
равны 1. Выходной файл импортёра не появился. Подготовленный образ Linux
занимает 473 байта. Утилита Win64 преобразована в Orbita в образ на
1 448 байт. Для трёх входов в ring 3 ядро записало коды 23, 27, 23 и
ноль неизвестных вызовов. Длины вывода из OrbitaFS составили 17, 20 и
19 байт. [Сценарий запуска](compat.md#прямой-запуск-из-терминала).

<a id="dec27-arm-camera"></a>

### Разрешение на камеру в Android-приложении на ARM64

[«Открытка»](apk-camera.md#снимок-из-apk-в-arm64) на QEMU virt с двумя
Cortex‑A72 и 384 МиБ памяти. VirtIO GPU, 480×1040, штатный масштаб.
До согласия приложение не получает кадры. После съёмки оно видит
только подтверждённое изображение 192×108 из тестового потока.

| Запрос права | Ответ на отказ |
|---|---|
| ![Запрос камеры](media/orbita-dec27-camera-arm-permission.webp) | ![Приложение после отказа](media/orbita-dec27-camera-arm-denied.webp) |

| Проверка перед отправкой | Изображение в Activity |
|---|---|
| ![Подтверждение](media/orbita-dec27-camera-arm-confirm.webp) | ![Принятый снимок](media/orbita-dec27-camera-arm-result.webp) |

<a id="dec27-arm-release"></a>

### Два опубликованных APK на ARM64

QEMU virt, два Cortex‑A72, VirtIO GPU 480×1040 в штатном масштабе.
[Hello World Self‑Aware](apk-release.md#запуск-скомпилированного-приложения-на-arm64)
скачан с тестового HTTP-сервера и установлен с подтверждением при
384 МиБ ОЗУ. После перезагрузки без сети приложение открыто через ярлык.

| Сохранение файла | Повторная загрузка телефона |
|---|---|
| ![Предложение сохранить APK](media/orbita-dec27-apk-arm-offer.webp) | ![Ярлык APK на рабочем столе](media/orbita-dec27-apk-arm-shortcut.webp) |

На том же типе процессора с 768 МиБ памяти [Telegram X](telegram-android.md#проверка-в-arm64-с-компилятором-dex)
доступен только для просмотра. Значок и имя взяты из APK.
Подпись проверена отдельно на машине сборки.

| Hello World после удержания | Ограничения для Telegram X |
|---|---|
| ![Сообщение приложения после долгого нажатия](media/orbita-dec27-apk-arm-long-press.webp) | ![Карточка Telegram X без установки](media/orbita-dec27-apk-arm-telegram-x.webp) |

<a id="dec27-setup-commands"></a>

### Одни и те же программы до и после установки

[Мастер Orbita Setup](setup.md#запуск-команд-в-деморежиме-и-после-установки),
QEMU TCG, 3 vCPU x86‑64, GOP 1920×1080 при 100 %. Первый экран из
деморежима в памяти, второй получен после входа с PIN без USB.
В обоих случаях Win64 и Linux x86‑64 передали по каналу семь байтов,
сравнение в оболочке разрешило запуск GNU Hello. Проверены три разных
PID и отсутствие неизвестных вызовов.

![Двоичный канал в деморежиме до установки](media/orbita-dec27-setup-demo-commands.webp)

![Повтор после загрузки с SATA без USB](media/orbita-dec27-setup-no-usb-commands.webp)

<a id="dec27-el0"></a>

### Исполнение методов APK на ARM64

[Компиляция DEX и проверка прав](apk-native.md#исполнение-на-телефоне-arm64)
на QEMU virt, Cortex-A72, 384 МиБ, VirtIO GPU 480×1040 в штатном масштабе.
Integer обработал умножение и ошибку деления на ноль. Words пересчитал
символы без пробела на двух ядрах. Сеть и хранилище хоста отключены.

| 6 × 7 | Два слова без учёта пробела |
|---|---|
| ![Результат 42](media/orbita-dec27-el0-calculator-result.webp) | ![Пять символов](media/orbita-dec27-el0-words-no-spaces.webp) |

На этой же плате после подтверждения в системном диалоге File inspector
прочитал PNG объёмом 170 438 байтов. В отдельном тесте оба файла для
x86‑64 остались без изменений, запуск завершился ошибкой архитектуры.

| Получение файла через «Поделиться» | Проверка архитектуры |
|---|---|
| ![Тип и размер PNG в APK](media/orbita-dec27-el0-received.webp) | ![Терминал отклонил файлы для другого процессора](media/orbita-dec27-el0-compat-rejected.webp) |

<a id="dec27-live-commands"></a>

### Telegram и двоичный канал между Windows и Linux на Live USB

[Две загрузки одного IMG](live-usb.md#два-объёма-памяти-на-одном-образе)
в QEMU TCG, один vCPU x86‑64, GOP 1920×1080 при 100 %. Сеть отключена.
С 4096 МиБ из меню открылись форма входа и настройки Telegram Desktop.
После закрытия клиента две сборки xxd передали семь байтов по каналу,
в том числе два нулевых. Оболочка сравнила результат и запустила GNU Hello.

![Настройки входа в Telegram в автономном режиме](media/orbita-dec27-live-settings.webp)

![Передача данных и вывод GNU Hello после закрытия Telegram](media/orbita-dec27-live-commands.webp)

С 1536 МиБ система пропустила загрузку большого пакета. В поиске нет
недоступного приложения. Передача данных и сравнение снова прошли.

![Поиск на том же Live USB при 1536 МиБ](media/orbita-dec27-live-commands-low.webp)

<a id="dec27-native-echo"></a>

### Linux и Windows без декодера инструкций в прошивке

[Две сборки sbase echo](compat.md#дополнительная-проверка-утилитой-sbase)
создали разные файлы в личной папке. Проверены точные байты, аргумент
`-n` и нулевой код каждого из шести процессов в ring 3. Сборка
`test-kit,v8-browser`, QEMU TCG, 2 vCPU x86-64, GOP 1920×1080 при 100 %.

![Вывод двух сборок sbase echo и чтение записанных файлов](media/orbita-dec27-native-echo.webp)

<a id="dec27-pe32"></a>

### Возврат в приложение x86 после MessageBoxW

После OK программа PE32 вычислила и вывела результат. Карточка показывает
разрядность x86 и код завершения. Отдельно проверены отмена и перенос
обоих ответов через буфер обмена в терминал. В обоих процессах по четыре
вызова ядра. Сборка и экран те же, что в проверке sbase.

![Результат программы window32.exe в Orbita](media/orbita-dec27-pe32.webp)

<a id="dec27-native-form"></a>

### Ресурсы диалога NSIS в Orbita

[Просмотрщик NSIS](compat.md#проверка-на-программе-nsis) открыл
вторую страницу. Win64-код обработал нажатие Next в том же процессе
ring 3. Орбита отобразила ресурсы страницы 104 и кнопки программы.
Проверены семь страниц, в том числе переход назад и завершение
по Cancel. Это просмотр шаблонов без установки программ.
QEMU TCG, 2 vCPU x86-64, GOP 1920×1080, 100 %, `test-kit,v8-browser`.

![Второй ресурс диалога NSIS с кнопками перехода](media/orbita-dec27-form.webp)

<a id="dec27-readers"></a>

### Два приложения Windows и один документ

[Сценарий Lab](../scripts/qemu-test-kit.py) передал `note.txt` двум
отдельным процессам в Orbita. Программы для x86 и x86-64 открыли файл
по имени, прочитали его частями и записали результаты в стандартный
поток. В каждом случае 9 вызовов ядра, код выхода 0 и 47 байт UTF-8
с окончанием CRLF. Тест отдельно сравнил оба результата и оригинал.
QEMU TCG, q35, 4 vCPU x86-64, программный вывод GOP 1280×800 при 100 %,
ядро `test-kit,v8-browser`.

![Две команды запуска и совпадающие русские строки в терминале](media/orbita-dec27-readers.webp)

<a id="dec27-portable"></a>

### Установленная программа Linux после перезагрузки

В [проверке Portable](../scripts/qemu-compat-portable.py) на диске
после перезапуска обнаружен `gunzip.orbimg` размером 29 612 байт.
Это результат импорта gunzip из klibc-utils Debian. В карточке видны
формат ORBIMG, ABI Linux, кнопка удаления и отдельный запуск.
Проверка распаковала 64 байта, сравнила их с эталоном и после удаления
сверила исходный файл. QEMU TCG, q35, 2 vCPU x86-64, программный вывод
GOP 1920×1080 при 100 %, ядро `test-kit,v8-browser`.

![Карточка gunzip.orbimg после повторной загрузки системы](media/orbita-dec27-portable.webp)

<a id="dec27-v8-react"></a>

### Кнопка React в окне Browser SDK

[Страница из сценария проверки](../scripts/qemu-v8-react.py) использует
React 18.3.1 и ReactDOM 18.3.1. После фокусировки кнопки через Tab
и двух нажатий Enter значение изменилось с 20 на 22. Все три состояния
подтверждены отдельными запросами к локальному HTTP-серверу.
У клиента SDK и процесса V8 разные PID. Сценарий закрывает вкладку
вместе с окном и проверяет завершение обоих процессов.
QEMU TCG, q35, 1 vCPU x86-64, 1536 МиБ ОЗУ, e1000, программный вывод
GOP 1920×1080 при 100 %, ядро `test-kit,v8-browser`.

![В окне приложения число на кнопке React изменилось на 22](media/orbita-dec27-v8-react.webp)

<a id="dec27-v8-console"></a>

### JavaScript в Терминале Orbita

Выражение с `BigInt`, файл с `Promise` и скрипт из стандартного ввода
записали в файлы числа 42, 43 и 44. В четвёртом запуске причина
`TypeError` попала в поток ошибок, код выхода равен 1.
Следующие две команды выполняются в чистых контекстах.
[Примеры команд](scripting.md) и проверка `scripts/qemu-v8-console.py`.
QEMU TCG, q35, 1 vCPU x86-64, 1536 МиБ, программный вывод GOP
1920×1080 при 100 %, ядро с `test-kit,v8-browser`.

![Шесть команд Терминала с V8 и сообщение об ошибке](media/orbita-dec27-v8-console.webp)

<a id="dec27-clickdot"></a>

### Щелчки в клиенте Weston Clickdot

[Клиент Weston 14.0.2 из Debian](linux-commands.md#проверка-координат-щелчков)
запущен командой `bg --window weston-clickdot` в двух отдельных процессах.
Второй щелчок переместил бирюзовый прицел в точку (994, 602).
Клавиша Esc закрыла приложение через его собственный обработчик.
Внутри рамки видны заголовок из Fontconfig и кнопки Weston.
QEMU TCG, q35, 1 vCPU x86-64, 1536 МиБ ОЗУ, без сетевой карты,
программная отрисовка GOP 1920×1080 при 100 %. Буфер клиента 1024×664.

![Прицел и линия после щелчков в приложении Weston](media/orbita-dec27-clickdot.webp)

<a id="dec28-peer-folder"></a>

### Окно и файл в двух процессах

[Проверка доступа к папке](linux-commands.md#проверка-окна-и-файла-в-гостевой-системе)
с `--renderer --mode close --cpus 2`. Orbita OS, UEFI GOP 1920×1080 при
масштабе 100 %, QEMU TCG x86-64, 1536 МиБ, без сети. Родитель принимает
щелчки и пишет файл, дочерний процесс рисует. После двух щелчков на
диске проверены 22 байта. В журнале три кадра из адресного пространства
дочернего процесса и три отпускания кнопки. Код завершения 0.

![Сохранённый файл в окне с отдельным процессом отрисовки](media/orbita-dec28-peer-folder.webp)

<a id="dec28-chromium-peer"></a>

### Первый кадр Chromium 156

Chromium 156.0.8078.79 из Debian, `about:blank`, штатные параметры
[сценария](../scripts/qemu-chromium-window.py). Orbita OS с дополнительной
диагностикой дочерних процессов, UEFI GOP 1920×1080, 100 %, QEMU TCG
x86-64 с 4096 МиБ без сети. Окно 992×642. После обновления чтения
`wl_shm` получен первый кадр, копирование заняло 32 мс из 205 650 мс
до показа в гостевой системе. Время до начала задания сюда не входит.
Окно закрылось с кодом 0. Сценарий вернул `child_fault` из-за сбоев
четырёх групп дочерних процессов. Для проверки загрузки сайтов этого
кадра недостаточно.

![Первый кадр Chromium с пустой вкладкой на рабочем столе Orbita](media/orbita-dec28-chromium-peer.webp)

<a id="dec27-wayland-shm"></a>

### Клиент Wayland из Debian

[Окно weston-simple-shm](linux-commands.md#окна-wayland) в Orbita, QEMU q35
TCG x86-64 с 1 vCPU и 1536 МиБ. GOP 1920×1080, программная отрисовка,
масштаб 100 %, без сетевой карты. Запуск из терминала
`bg --window weston-simple-shm`. Кадр клиента 960×600 показан в масштабе 1:1,
рамку рисует рабочий стол. Тест сравнил две пары кадров и дождался
завершения двух отдельных процессов после Alt+F4.

![Программа Debian рисует цветные кольца в окне Orbita](media/orbita-dec27-wayland-shm.webp)

<a id="dec27-telegram-keyboard"></a>

### Клавиатура в Telegram Desktop

[Telegram Desktop 7.5.4](linux-desktop.md#клавиатура-в-окне-приложения)
в Orbita, QEMU q35 TCG x86-64 с 1 vCPU и 4096 МиБ. Использованы
GOP 1920×1080, программная отрисовка, масштаб 100 % и отдельная
сетевая карта e1000 с локальным приёмником без выхода в интернет.

![Открытая панель настроек Telegram](media/orbita-dec27-telegram-panel.webp)
![Экран входа сразу после Esc](media/orbita-dec27-telegram-escape.webp)

Положение мыши между кадрами не менялось. Тест сравнил изображение
с исходным экраном входа и проверил счётчик клавиатурных событий.
Проверка проходит без номера телефона и без учётной записи.

<a id="dec27-speed"></a>

### Измерение скорости в терминале

В [терминале](terminal.md#скорость-загрузки) запущена передача из локального
HTTP-сервера. Для обеих проверок использован QEMU q35 TCG x86-64 с 3 vCPU,
1024 МиБ, программной отрисовкой и масштабом 100%. На рабочем столе
использован GOP 1920×1080, на телефоне VirtIO 2D 480×1040.

![Скорость сети и объём передачи на рабочем столе](media/orbita-dec27-speed-desktop.webp)
![Скорость сети на телефоне](media/orbita-dec27-speed-phone.webp)

В первом запросе передано 3 МиБ. Гостевые часы показали 224 мс и 305 мс
соответственно. Второй запрос на снимках специально замедлен для проверки
Ctrl+C. После отмены запрошен файл с перенаправлением и блочной передачей
131072 байт. Затем проверен отказ при обрыве, а в отдельном запросе
`fetch measure` результат прочитан с диска после `fetch poll > rate.txt`.
Показания относятся только к этим сеансам с виртуальной сетевой картой.

<a id="dec27-clipboard"></a>

### Из текста в таблицу через системный буфер обмена

В одном окне [Office](office.md) выделены две строки с табуляциями.
После закрытия этого процесса в новой таблице нажата комбинация Ctrl+V.
Снимок получен в QEMU q35 TCG с 3 vCPU, 1024 МиБ, GOP 1920×1080,
программной отрисовкой и масштабом 100%.

![Две строки из буфера в ячейках A1–B2](media/orbita-dec27-clipboard-table.webp)

После Ctrl+X в первой ячейке её содержимое вставлено в третий процесс.
Проверены файлы CSV на 20 и 15 байт, а также текстовый файл из 5 байт.

<a id="dec27-office"></a>

### Редактирование документов, таблиц и слайдов

[Orbita Office](office.md) запущен на QEMU q35 TCG, 3 vCPU, 1024 МиБ,
GOP 1920×1080, масштаб системы 100%, программная отрисовка. Холст 1024×644
вписан в клиентскую область. Тест использовал обычные клавиши и указатель.
После записи в домашнюю папку файлы прочитаны с одноразового диска.

![Оформленный заголовок и текст](media/orbita-dec27-office-document.webp)
![Формула B3 и сумма рейсов](media/orbita-dec27-office-workbook.webp)
![Два слайда с разной палитрой](media/orbita-dec27-office-slides.webp)

Через Проводник книга повторно открыта в новом процессе. Из B3 получено
значение 42. Экспорт активного листа дал те же 34 байта CSV, что и при
первом сохранении. Оба процесса завершились с кодом 0.

![Таблица после повторного открытия из Проводника](media/orbita-dec27-office-reopened.webp)

<a id="dec27-dual"></a>

### Настройка двух экранов

В QEMU q35 TCG с двумя выходами VirtIO 2D экран 1024×768 перенесён
влево от основного 1280×800. На первом кадре масштаб 100%. На втором
показан результат изменения масштаба второго экрана до 125%.
Проверены смена основного экрана, поворот, возврат к прежнему разрешению
по таймеру и восстановление профиля после холодной загрузки.

![Перестановка двух дисплеев](media/orbita-dec27-arrange.webp)
![Второй дисплей с увеличенным интерфейсом](media/orbita-dec27-scale.webp)

<a id="dec27-net"></a>

### Маршруты VPN и свойства Bluetooth

Обе проверки выполнены на QEMU q35 TCG, 4 vCPU, 1024 МиБ, GOP 1280×800,
программная отрисовка, масштаб 100%. Для проверки маршрутов использован
локальный узел WireGuard. В счётчиках видны запрос и ответ на 56 байт.
Во второй проверке инспектор запросил свойства тестового USB-контроллера
без радиопоиска и сопряжения.

![Обмен с узлом внутри туннеля](media/orbita-dec27-vpn-usage.webp)
![Ответ контроллера в инспекторе устройств](media/orbita-dec27-bluetooth.webp)

<a id="dec27-live-hls"></a>

### Воспроизведение потока в системном браузере

В локальном сценарии [Live HLS](video.md) до явного нажатия Play браузер
запросил только страницу и плейлист. После обновления списка сегментов
воспроизведение дошло до кадра 11. Здесь показана перемотка к кадру 6.
Тест сравнил пиксели обоих кадров и нашёл 40 окон с ожидаемой частотой
PCM после включения звука. QEMU q35 TCG, 4 vCPU, 768 МиБ, AC97,
программная отрисовка на GOP 1920×1080, масштаб 100%.

![В браузере показан шестой кадр после перемотки](media/orbita-dec27-hls-seek.webp)

<a id="dec27-v8-inspector"></a>

### Точки останова и локальные переменные в V8

В [отладчике](browser-v8.md) браузера Orbita скрипт приостановлен на
четвёртой строке цикла. Во втором сценарии видны три кадра стека и значения
параметров функции `station`. После продолжения сервер в обоих тестах
получил ровно один запрос за результатом для текущего документа.
QEMU q35 TCG, 2 vCPU, 3072 МиБ, GOP 1920×1080, программная отрисовка,
масштаб 100%.

![Точка останова V8 в цикле](media/orbita-dec27-v8-stop.webp)
![Стек вызовов и четыре локальные переменные](media/orbita-dec27-v8-stack.webp)

<a id="dec27-win64-dialog"></a>

### Ответ приложения Win64 через карточку Orbita

В `qemu-compat-window.py` один EXE запущен дважды. При подтверждении
программа вывела `6 x 7 = 42`, при отмене — `Cancelled`. В каждом запуске
сохранились PID и число вызовов на момент остановки. Подробности в
[описании профиля](compat.md). QEMU q35 TCG, 2 vCPU, 768 МиБ, GOP
1920×1080, программная отрисовка, масштаб 100%.

![Приложение Windows спрашивает, показать ли результат умножения](media/orbita-dec27-win64-dialog.webp)

<a id="dec27-gunzip"></a>

### Распаковка в Orbita без исходного файла Linux

Тест `qemu-compat-upstream.py --deb … --compressed --import-files` записал
на диск только `gunzip.orbimg` и `sample.gz`. Проверены все 64 байта
после распаковки, версия, коды возврата и разные PID. QEMU q35 TCG,
2 vCPU, 768 МиБ, GOP 1920×1080, программная отрисовка, масштаб 100%.

![Данные из стандартного ввода распакованы утилитой Debian](media/orbita-dec27-gunzip.webp)

<a id="dec27-win64"></a>

### Запуск оригинальной программы Win64

В терминале Orbita утилита `make2compdb.exe` из W64DevKit 2.12.1
получила строку `gcc -o main main.c` через стандартный ввод. Проверены
JSON, код 0 и отдельные PID при выводе в терминал и файл. Снимок
`qemu-compat-upstream.py --exe` в QEMU q35 TCG, 2 vCPU, 768 МиБ,
GOP 1920×1080, программная отрисовка, масштаб 100%, без сети.

![JSON в терминале после выполнения в ring 3](media/orbita-dec27-win64.webp)

<a id="dec27-telegram-start"></a>

### Подготовка приложения к запуску

QEMU q35 TCG, 1 vCPU, 4096 МиБ, GOP 1920 × 1080, масштаб 100 %,
`test-kit,v8-browser`, общий диск с Telegram и автономным V8.

[![Проверка файлов Telegram](media/orbita-dec27-telegram-start.webp)](linux-desktop.md)

В этой проверке окно появилось через 0,20 с после Enter, карта памяти
программы была готова через 18,16 с. Первый собственный кадр Telegram
получен через 57,43 с. Процент показывает долю проверенных байтов.
После 100 % таймер продолжает работать до первой готовой поверхности.

<a id="dec27-live-telegram"></a>

### Telegram с загрузочного тома и запуск при нехватке памяти

Один и тот же [образ Live USB](live-usb.md) подключён через xHCI в
QEMU q35 TCG, 1 vCPU, GOP 1920 × 1080, масштаб 100 %, без сетевой карты.
Профили ядра `live-telegram,test-kit,v8-browser`. Носитель доступен
только для чтения. В обоих случаях работают рабочий стол и поиск.

| 4 ГиБ, настройки после входа в форму авторизации | 1536 МиБ, тяжёлый пакет пропущен до открытия файла |
| --- | --- |
| ![Настройки Telegram с USB](media/orbita-dec27-live-telegram.webp) | ![Пустой результат поиска](media/orbita-dec27-live-low.webp) |

На большем объёме памяти клиент выполнил 225 356 вызовов до закрытия,
201 кадр, 0 ENOSYS, 0 ошибок протокола и выход 0. На обоих объёмах
памяти после входа в ядро не было чтений, записей или сбросов на
тестовые внутренние SATA, NVMe и VirtIO. Хеши всех образов сохранились.
На физическом компьютере этот профиль ещё не проверялся.

<a id="dec27-telegram-menu"></a>

### Поиск Telegram на подготовленном диске

QEMU TCG q35, 1 vCPU, 3072 МиБ, GOP 1920 × 1080, масштаб 100 %,
`test-kit,v8-browser`, без сетевой карты. Запрос через Super и Enter
открыл первое окно Telegram Desktop 7.5.4 в чистом сеансе без терминала.

[![Telegram в поиске приложений](media/orbita-dec27-telegram-menu.webp)](linux-desktop.md)

В этой проверке 4 программы и 384 библиотеки хранятся в ORBIMG.
Клиент получил четыре нажатия. При закрытии зарегистрированы 87
кадров, 190 534 системных вызова, ноль ENOSYS, ноль ошибок протокола
и выход 0. Одновременно шли сборка и тесты. Время запуска в этих
условиях составило 203 с. [Команда проверки](linux-desktop.md).

<a id="dec27-telegram-kernel"></a>

### Telegram Desktop в процессе ядра Orbita

QEMU TCG q35, 1 vCPU, 3072 МиБ, GOP 1920 × 1080, масштаб 100 %,
`test-kit,v8-browser`, без сетевой карты. Подключены пустой тестовый
том и диск с двумя файлами. [Команды сборки и запуска](linux-desktop.md).

| Приветствие | Настройки из формы входа |
| --- | --- |
| ![Первое окно Telegram](media/orbita-dec27-kernel-telegram-welcome.webp) | ![Панель настроек Telegram](media/orbita-dec27-kernel-telegram-settings.webp) |

На первом прогоне от отправки команды до первого кадра прошло 85,39 с,
до перерисовки по первому клику ещё 4,02 с с момента нажатия. Тест
отдельно проверил положение кнопок, состояние после анимации, возврат
из настроек и исчезновение окна. При завершении записаны код 0,
103 кадра клиента, 201 502 системных вызова, 483 ответа ENOSYS,
две связи с дисплеем и ноль ошибок протокола. Время получено при
программной эмуляции CPU и параллельной сборке. Сравнения с Linux
на одинаковом физическом компьютере нет.

На том же стенде после [импорта четырёх файлов в ORBIMG v3](linux-desktop.md#преобразование-в-orbimg-v3)
замерено 83,79 с до первого кадра и 1,40 с от клика до обновления.
Проверены 229 кадров, четыре отпускания кнопки, отсутствие ошибок
оконного протокола и код завершения 0. Из 237 240 вызовов 507 вернули
ENOSYS. Фоновая нагрузка на машине сборки различалась.


<a id="dec27-android-services"></a>

### Камера и отправка текста в приложения Android

Сборка `phone,test-kit,v8-browser`, QEMU TCG q35, 2 vCPU, 768 МиБ,
GOP и VirtIO 2D с программной отрисовкой, исходные кадры 480 × 1040,
масштаб 1:1. Установщик получил оба APK с локального HTTP-стенда.

| «Открытка» после съёмки | Ответ CopyText 1.0 перед экспортом |
| --- | --- |
| ![Подтверждённая миниатюра в приложении](media/orbita-dec27-android-camera.webp) | ![Выделенная строка вернулась в ответе](media/orbita-dec27-android-send.webp) |

Отклонение запроса не активировало тестовый датчик VirtIO.
После разрешения и спуска кнопки приложение получило миниатюру
192 × 108. Максимальное из средних отклонений по цветовым каналам
от образца составило 0,40 в окне подтверждения и 0,65 в приложении.
После съёмки датчик больше не опрашивался.

При установке CopyText вызовов приложения не было. После холодного
старта без сети редактор передал выделение в CopyText. Подтверждённый
ответ скопирован через системный диалог. Проверена вставка в пустой
документ. [Воспроизведение и измерения](apk-native.md#проверка-на-телефоне).

<a id="dec27-android-integer"></a>

### Калькулятор Integer из APK на Orbita Phone

QEMU TCG q35, 2 vCPU, программная отрисовка, GOP и VirtIO 2D,
480 × 1040. Кадр в масштабе 1:1, без изменения размера. Образ
`phone,test-kit,v8-browser`, источник
[Integer.apk](../crates/orbita-apk/tests/calculator/Integer.apk).
После установки и отдельного открытия нажатия 6 × 7 = дали 42.
Деление на ноль изменило подсказку и сбросило значение. AC вернула
исходное состояние.

![Результат 42 в установленном Integer](media/orbita-dec27-android-integer.webp)

В логе десять событий ring 3, 281 вызов службы и 340 вычислительных
операций. Суммарно 284 мс по гостевым часам внутри обработчиков.
Эта величина не включает кадры интерфейса и паузы между нажатиями.
Сценарий также проверил исходные байты приложения после запуска.
[Команды воспроизведения](apk-native.md#проверка-на-телефоне).

<a id="dec27-paint-launcher"></a>

### Поиск и клавиатура в «Рисовании»

QEMU TCG q35, 3 vCPU, 1024 МиБ, GOP, программная отрисовка,
1920 × 1080 при 100 %. Сценарий `scripts/qemu-paint.py --shortcuts`
нашёл приложение по слову `paint`, создал и залил второй слой,
проверил отмену и повтор по пикселям. Проект сохранён через Ctrl+S.
После закрытия процесс запустился заново при открытии найденного
в Проводнике файла `Drawing-001.orbpaint`. Проверки цвета и обоих
слоёв прошли.

![Меню приложений с результатом поиска «Рисование»](media/orbita-dec27-paint-launcher.webp)

<a id="dec26-paint"></a>

### Рисование в окне приложения Orbita Paint

QEMU TCG q35, 3 vCPU, 1024 МиБ, GOP, программная отрисовка,
1920 × 1080 при 100 %. Контур гор нарисован движениями
виртуального графического планшета поверх второго слоя с солнцем.
Тест проверил пиксели двух вершин, заливку, отмену, повтор и скрытие
слоя. В предыдущем прогоне под нагрузкой оставались только две
крайние точки. Очередь событий во время захвата указателя
сохраняет промежуточные точки до заполнения буфера.

![Горы и закат в двух слоях](media/orbita-dec26-paint.webp)

<a id="dec26-setup-v8"></a>

### Установка автономной сборки с V8 и запуск без USB

QEMU TCG q35, 3 vCPU, 1200 МиБ, OVMF, программное рисование
в GOP. Слева мастер при 1280 × 800 с автоматическим масштабом 128 %.
Он обнаружил данные на выбранном диске и завершился без записи.
Справа отдельный запуск после [установки на пустой диск](setup.md)
с новой NVRAM, без USB. После входа запущен терминал, 1920 × 1080,
масштаб 100 %. В этом прогоне проверялись только виртуальные носители.

<img src="media/orbita-dec26-setup-occupied-v8.webp" width="46%" alt="Отказ записи на занятый диск"> <img src="media/orbita-dec26-setup-boot-v8.webp" width="52%" alt="Терминал установленной Orbita">

<a id="dec26-v8-modules"></a>

### ES-модули и Vue 3.5.13 внутри V8 15.8

Скриншот получен в Orbita, QEMU TCG q35, 2 vCPU, 3072 МиБ, GOP,
программная отрисовка 1920 × 1080 при 100 %. Локальный сервер принял
по одному запросу на три зависимости. После [проверки графа](browser-v8.md#es-модули-в-автономном-процессе)
он получил 41 и затем 42. Первое появление элемента подтверждено
через 11 582 мс от запроса страницы, ответ на клик через 864 мс.

![Счётчик после импорта, выполнения и нажатия](media/orbita-dec26-v8-esm.webp)

<a id="dec26-live-v8"></a>

### Автономная поставка Live USB и мобильная вкладка

Слева — [Orbita Live USB](live-usb.md#автономный-движок-для-live-usb),
QEMU TCG q35, 2048 МиБ, GOP, программная отрисовка, 1920 × 1080,
масштаб 100 %. После проверки калькулятора запущен подписанный пакет
`hello`. Проверки записи в домашнюю папку, чтения и возврата в терминал
прошли. Хеши тестовых SATA и NVMe остались прежними.

Справа — отдельная сборка `phone,test-kit,v8-browser`, портретный
экран virtio-gpu 480 × 1040, масштаб 100 %, программная отрисовка.
Запуск из образа с приложениями, касание и ответы 41 и 42 проверены
в QEMU TCG с выделенными для эмулятора ядрами хоста. При параллельной
компиляции в предыдущем запуске задача завершилась с кодом 125.

| Live USB | Мобильный браузер |
| --- | --- |
| ![Запуск калькулятора и hello](media/orbita-dec26-live-v8-files.webp) | <img src="media/orbita-dec26-phone-v8.webp" width="216" alt="Вкладка Vue после касания"> |

<a id="dec26-v8-native-tabs"></a>

### Независимые процессы V8 в двух вкладках

Кадры получены в настольной Orbita на QEMU TCG q35, 2 vCPU,
3072 МиБ, программный вывод через GOP, 1920 × 1080, масштаб 100 %.
В [тесте с Vue 3.5.13](browser-v8.md#процесс-v8-и-вкладки) два документа
обслуживаются процессами 8 и 9. У обоих свой адрес и свой счётчик.
После щелчка в первой вкладке и открытия второй возвращаемся в первую.
Затем переключаемся обратно и нажимаем кнопку во второй.

| Первая после возврата | Вторая до щелчка | Вторая после щелчка |
| --- | --- | --- |
| ![Первая, 42](media/orbita-dec26-v8-first-retained.webp) | ![Вторая, 41](media/orbita-dec26-v8-second-retained.webp) | ![Вторая, 42](media/orbita-dec26-v8-second-clicked.webp) |

<a id="dec26-orbimg"></a>

### Импорт программ в Orbita и запуск из ORBIMG

Оба кадра получены в настольной Orbita, 1920 × 1080, масштаб 100 %,
QEMU TCG q35, программный вывод через GOP, тестовая сборка с SSE2.
В [первом тесте](compat.md#импорт-в-orbimg) с двумя vCPU файлы на диске
Orbita после импорта Linux и Windows побайтово совпали с образами,
созданными `orbita-build`. Прямые запуски вернули коды 23, 27 и 23.

![Импорт двух файлов и три запуска в терминале](media/orbita-dec26-import.webp)

Во [втором тесте](compat.md#codex-cli-из-выпуска-linux) с одним vCPU
и 3072 МиБ на диске с программами есть только пакеты `hello`, `sysinfo`
и файл `codex.orbimg`. Все три команды вернули 0. Вывод совпал с запуском
исходного выпуска Linux в Orbita. Для `features list` также проверены по
байтам все 255 строк в сравнении с той же версией под Linux.

![Список функций из установленного образа Codex CLI](media/orbita-dec26-codex-image.webp)

<a id="dec26-codex-features"></a>

### Чтение конфигурации Codex CLI 0.180.0

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 1 vCPU и 3072 МиБ, тестовая сборка с SSE2.
В [сценарии](compat.md#codex-cli-из-выпуска-linux) с `--short-name --features-list`
все три запуска завершились с кодом 0. У команды `features list` было до
пяти потоков, обработано 1055 системных вызовов. Вывод совпал с запуском
этой версии под Linux в пустом профиле по всем 16 737 байтам (255 строк).
Проверка не требует входа. Установка расширений и работа с сервисом
не проверялись.

![Список функций Codex CLI в терминале](media/orbita-dec26-codex-features.webp)

<a id="dec26-codex-kernel"></a>

### Codex CLI 0.180.0 на ядре Orbita

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 1 vCPU, 3072 МиБ, стандартное ядро `x86_64-unknown-uefi`.
[Диск проверки](compat.md#codex-cli-из-выпуска-linux) содержит пакеты
`hello` и `sysinfo` и исходный Linux-бинарник Codex, 317 412 152 байта.
Программа сама выполнила перемещения при запуске. Загрузка на стороне
Orbita прошла без пакета `elf`, сеть отключена.

| Команда | Системные вызовы | Максимум потоков | Байт stdout | Код выхода |
| --- | ---: | ---: | ---: | ---: |
| `--version` | 394 | 3 | 18 | 0 |
| `--help` | 513 | 3 | 5620 | 0 |

В этой сборке Codex предупредил о невозможности создать псевдонимы
в PATH. После подключения тома процесса повторная проверка в сборке
с SSE2 прошла без этого предупреждения. Для `/pkg/codex` обработан
421 вызов версии и 536 вызовов справки, без неизвестных номеров. Дополнительно проверены первые восемь строк справки, 175 байт
через конвейер. Сеанс с учётной записью не проводился.

| Версия | Начало справки |
| --- | --- |
| [![Версия Codex CLI](media/orbita-dec26-codex-kernel.webp)](media/orbita-dec26-codex-kernel.webp) | [![Справка Codex CLI](media/orbita-dec26-codex-help.webp)](media/orbita-dec26-codex-help.webp) |

<a id="dec26-direct-x64"></a>

### Linux и Windows x86-64 с прямыми вызовами ядра

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP,
QEMU TCG q35, 2 vCPU. В одной сессии ядро с `test-kit,v8-browser` загрузило
с диска поставки `hello` и `sysinfo`. Тестовые программы находятся в
домашнем каталоге на временном системном диске. Пакета загрузчика на
диске нет. [Сценарий проверки](compat.md#прямой-запуск-из-терминала)
сверил результаты с диском и журналом ядра.

| Программа | PID | Системные вызовы | Байт в файле | Код выхода |
| --- | ---: | ---: | ---: | ---: |
| `./hello.elf` | 5 | 3 | 17 | 23 |
| `./hello.exe` | 6 | 3 | 20 | 27 |
| `./hello.elf 42` | 7 | 4 | 19 | 23 |

![Вывод трёх программ в терминале Orbita](media/orbita-dec26-console-kernel.webp)

<a id="dec26-69-tg-direct"></a>

### Telegram Desktop 7.5.4 через команду `bg telegram`

Настольная Orbita, 1920 × 1080, масштаб 100 %, программный вывод через GOP, QEMU TCG, 1 vCPU и 3072 МиБ. [Подготовленный диск](elf-runtime.md#быстрый-запуск-telegram-с-подготовленного-носителя) содержит официальный клиент Linux x86-64 с зависимостями. Гость открыл клиент без установки загрузчика. Сервер Wayland согласовал собственную рамку клиента. От команды до создания окна прошло 21,204 с, до первого кадра 58,365 с. Загрузка самой ОС в эти значения не входит.

После наведения на док проверены переход с приветствия к форме входа, открытие настроек, возврат к форме и закрытие окна внешней кнопкой. Процесс вернул 0. На втором снимке виден исходный терминал. В этом профиле сеть выключена, вход в аккаунт и обмен сообщениями не выполнялись.

| Миниатюра в доке | После закрытия |
| --- | --- |
| [![Приветствие и миниатюра Telegram](media/orbita-dec26-69-telegram-direct.webp)](media/orbita-dec26-69-telegram-direct.webp) | [![Терминал с командой запуска](media/orbita-dec26-69-telegram-closed.webp)](media/orbita-dec26-69-telegram-closed.webp) |

<a id="dec26-69-linux-direct"></a>

### Прямой запуск Linux x86-64 в терминале

Настольная Orbita, 1920 × 1080, QEMU TCG, 2 vCPU, программный вывод через GOP, масштаб 100 %. Оболочка запускает `./hello.elf` через обработчик ABI Orbita в пользовательском режиме. Программа вызывает `exit(23)` после записи. Сценарий `scripts/qemu-compat.py --native-linux` сверил 17 байт в файле `direct` с `Hello from Linux` и одним переводом строки. Код выхода проверяется отдельно по журналу. [Как повторить](elf-runtime.md#в-терминале).

![Вывод Linux-программы после перенаправления в файл](media/orbita-dec26-69-linux-direct.webp)

<a id="dec26-69-v8-article"></a>

### Обычный маршрут V8 с Vue 3.5.13

Настольная Orbita, 1920 × 1080, QEMU TCG, 2 vCPU, 3072 МиБ. Сервер вернул страницу `/article` с пустым контейнером и внешними скриптами. В журнале один процесс V8 15.8 и принятый ответ. Компонент отрисовал 41, после клика поменял число на 42, ширину индикатора и цвет кнопки. Обе фазы подтверждены отдельными HTTP-запросами. Время от запроса страницы до первого подтверждения составило 9 169 мс, от клика до второго подтверждения 500 мс. Это локальный сценарий с классическими скриптами. [Как повторить](browser-v8.md#как-отличить-v8-от-резервного-движка).

![Счётчик Vue в обычной вкладке с V8 после нажатия](media/orbita-dec26-69-v8-article.webp)

<a id="dec26-69-apk-journal"></a>

### Холодный запуск APK и сохранённая запись UTF‑8

Виртуальный телефон Orbita 69windows, QEMU x86‑64, 2 vCPU, 768 МиБ, 480×1040, GOP. Два раздельных гостевых прогона используют подписанные тестовые APK из репозитория. В каждом случае приложение один раз скачано по HTTP с локального стенда. Повторный запуск проходит с того же диска без сетевой карты.

В `scripts/qemu-apk-devices.py --application` объект `JournalApplication` увеличивает счётчик в `SharedPreferences`. На первом и втором экранах остаётся 1, даже после возврата. После холодной перезагрузки счётчик равен 2. Сценарий сравнивает все 125 байт личного журнала до и после каждой навигации.

| Первый запуск | Вторая Activity того же запуска |
| --- | --- |
| [![Первый запуск](media/orbita-dec26-69-apk-journal-start.webp)](media/orbita-dec26-69-apk-journal-start.webp) | [![Вторая Activity того же запуска](media/orbita-dec26-69-apk-journal-next.webp)](media/orbita-dec26-69-apk-journal-next.webp) |

В отдельном сценарии `--bytes` DEX записал строку «Привет, Orbita!» двумя фрагментами в `note.txt`. Проверка сверила все 92 байта записи OrbitaFS до и после перезапуска, в том числе имя пакета, SHA‑256 исходного APK, имя файла и само содержимое UTF‑8.

| Повторный запуск без сети | Записанный текст после перезагрузки |
| --- | --- |
| [![Повторный запуск без сети](media/orbita-dec26-69-apk-journal-relaunch.webp)](media/orbita-dec26-69-apk-journal-relaunch.webp) | [![Записанный текст после перезагрузки](media/orbita-dec26-69-apk-bytes-restored.webp)](media/orbita-dec26-69-apk-bytes-restored.webp) |

<a id="dec26-win32"></a>

### Windows x86 и x64 в Orbita

| Консольные программы Linux x64, Windows x64 и Windows x86 | Диалог Windows x86 | После нажатия «ОК» |
| --- | --- | --- |
| [![Вывод трёх программ](media/orbita-dec26-69-win-both-console.webp)](media/orbita-dec26-69-win-both-console.webp) | [![Вопрос из программы](media/orbita-dec26-69-win32-dialog.webp)](media/orbita-dec26-69-win32-dialog.webp) | [![Результат из window32.exe](media/orbita-dec26-69-win32-result.webp)](media/orbita-dec26-69-win32-result.webp) |

26 декабря 2026 года, загрузка 69windows, QEMU TCG, 2 vCPU, GOP 1920 × 1080. Сценарий [проверки](compat.md#воспроизводимая-проверка) сравнил данные, которые две консольные программы Windows записали в файлы. Оконное приложение `window32.exe` открывалось дважды. Два разных ответа вернули `6 x 7 = 42` и `Cancelled`. Каждый результат вставлен в терминал через буфер обмена и проверен на диске. Кадры сохранены без потерь. Эти маленькие исполняемые файлы из исходников проекта проверяют профиль `compat`.

<a id="dec26-apk-return"></a>

### Из APK в браузер и обратно по подтверждённой ссылке

Телефон в QEMU x86‑64, 69engine, кадры 480×1040. [Проверка](apk-browser-return.md) использует собственный подписанный Returning и локальную тестовую HTTPS-страницу. По кнопке Continue приложение запросило открытие сайта. В приватной вкладке ссылка с неверным `state` оставила браузер открытым. Правильная вызвала отдельный диалог передачи ответа тому же приложению.

| Страница в приватной вкладке | Системное подтверждение |
| --- | --- |
| [![Страница в приватной вкладке](media/orbita-dec26-69-apk-private-page.webp)](media/orbita-dec26-69-apk-private-page.webp) | [![Системное подтверждение](media/orbita-dec26-69-apk-private-reply.webp)](media/orbita-dec26-69-apk-private-reply.webp) |

Вторая Activity получила `Ready` из URI. По кнопке Back система вернула исходную Activity. По данным стенда был один запрос файла APK и один запрос сайта по TLS 1.3 и HTTP/1.1. История браузера не изменилась, установленный пакет совпал с исходным побайтно. `APK_BROWSER_RETURN_TLS13_PASS`. Вход в сторонний аккаунт не выполнялся.

| Данные получены через Intent | Возврат к первому экрану |
| --- | --- |
| [![Данные получены через Intent](media/orbita-dec26-69-apk-private-ready.webp)](media/orbita-dec26-69-apk-private-ready.webp) | [![Возврат к первому экрану](media/orbita-dec26-69-apk-private-back.webp)](media/orbita-dec26-69-apk-private-back.webp) |

<a id="dec26-telegram-qt"></a>

### Telegram Desktop 7.5.4 со своей строкой заголовка

| Наведение на значок дока | Настройки клиента |
| --- | --- |
| [![Telegram со своей строкой и реальной миниатюрой](media/orbita-dec26-69-telegram-qt-dock.webp)](media/orbita-dec26-69-telegram-qt-dock.webp) | [![Настройки, открытые в Telegram по нажатию](media/orbita-dec26-69-telegram-qt-settings.webp)](media/orbita-dec26-69-telegram-qt-settings.webp) |

26 декабря 2026 года. Telegram Desktop для Linux с сайта разработчика в
[изолированной доставке](elf-runtime.md#telegram-desktop-для-linux).
Orbita 69frame, QEMU TCG, 1 vCPU, 3 ГиБ памяти, GOP 1920 × 1080.
Снимки полного экрана сохранены без изменения пикселей в WebP. Qt рисует
три кнопки. Системный док показывает логотип из пакета и уменьшенный кадр
окна. В чистом профиле нажатия `Start Messaging` и `Settings` открыли
сначала способ входа, затем экран настроек. Нажатие на крестик внутри
панели вернуло к способу входа. Первый кадр клиента без прозрачных полей
занимает 720 × 500 пикселей. Сеть отключена, вход в аккаунт и отправка
сообщений не проверялись.

<a id="dec26-apk-restart"></a>

### Личные файлы APK после перезагрузки

В QEMU x86‑64 телефон 69frame с экраном 480×1040 установил тестовый Pocket с локального HTTP-стенда. Скрипт `scripts/qemu-apk-devices.py --pocket` проверил единственный `GET /pocket.apk`. После первого нажатия приложение записало значение 1 в `settings/counter.bin`. При повторном запуске без сетевой карты оно прочло 1, а второе нажатие сохранило 2. Проверка сверила все 95 байт записи OrbitaFS после каждой операции, включая SHA‑256 APK, имя пакета, каталог и байт файла. Маркер `APK_PRIVATE_FILES_REBOOT_PASS`.

| Повторный запуск без сети | Ещё одно нажатие |
| --- | --- |
| [![Повторный запуск без сети](media/orbita-dec26-69-apk-private-restored.webp)](media/orbita-dec26-69-apk-private-restored.webp) | [![Ещё одно нажатие](media/orbita-dec26-69-apk-private-next.webp)](media/orbita-dec26-69-apk-private-next.webp) |

<a id="dec26-route-device"></a>

### Android видит состояние сети Orbita

На сборке 69frame x86-64 в QEMU телефон 480×1040 получил подписанный
[Route.apk](../crates/orbita-apk/tests/route/RouteActivity.java) с
локального HTTP-сервера и установил его после подтверждения. После
обновления состояния на экране виден Ethernet. Второй запуск на том же диске
прошёл без сетевого устройства, в результате повторного нажатия **Refresh**
приложение по-прежнему показывает **Offline**. Проверены сохранность APK
и один запрос на сервер. `scripts/qemu-apk-devices.py --route` завершился
`APK_NETWORK_OFFLINE_REBOOT_PASS`. Запуск физического модема и внешнее
VPN-соединение этим тестом не проверяются.

| Виртуальный Ethernet | После перезагрузки без NIC |
| --- | --- |
| [![Виртуальный Ethernet](media/orbita-dec26-69-apk-ethernet.webp)](media/orbita-dec26-69-apk-ethernet.webp) | [![После перезагрузки без NIC](media/orbita-dec26-69-apk-offline.webp)](media/orbita-dec26-69-apk-offline.webp) |

<a id="dec26-terminal-download"></a>

### Закачка из терминала на ПК и телефоне

В QEMU x86-64 на сборке 69icon прогнали `scripts/qemu-terminal-guide.py --download`
и тот же сценарий с `--phone`. ПК использовал GOP 1920×1080. У телефона
`scanout=virtio-2d` 480×1040, масштаб 100%, метрики с меткой `backend=gop`.
Локальный HTTP-сервер приостановил ответ после 32 768 из 65 536 байт.
На обоих кадрах в терминале и уведомлении видны 50%. В этот момент файла
в «Загрузках» ещё не было. После возобновления сверили все байты на диске
и один запрос `GET /test`. Оба прогона завершились `TERMINAL_DOWNLOAD_PASS`.
Показанная скорость зависит от намеренной задержки ответа тестового сервера.

| Терминал ПК и уведомление | Панель над быстрыми клавишами |
| --- | --- |
| [![Терминал ПК и уведомление](media/orbita-dec26-69-terminal-progress.webp)](media/orbita-dec26-69-terminal-progress.webp) | [![Панель над быстрыми клавишами](media/orbita-dec26-69-terminal-mobile-progress.webp)](media/orbita-dec26-69-terminal-mobile-progress.webp) |

<a id="dec26-telegram-android"></a>

### Сведения о Telegram X на телефоне

[69icon](telegram-android.md) на виртуальном телефоне x86-64. Вывод VirtIO 2D 480×1040 с масштабом 100%, метка таймера `backend=gop`. В «Приложениях» выбран точный APK Telegram X 0.29.1.1817. Подлинный PNG извлечён из выбранного манифестом ресурса. Подпись проверена на хосте. Экран гостя показывает ограничения установки. Ни запуска мессенджера, ни входа в аккаунт не было.

| Файл в Загрузках | Просмотр APK и его значка |
| --- | --- |
| [![Файл в Загрузках](media/orbita-dec26-69-telegram-x-file.webp)](media/orbita-dec26-69-telegram-x-file.webp) | [![Просмотр APK и его значка](media/orbita-dec26-69-telegram-x-preview.webp)](media/orbita-dec26-69-telegram-x-preview.webp) |

<a id="dec26-telegram-settings"></a>

### Telegram Desktop и параметры клиента

| Переход к форме входа | Параметры официального клиента |
|:---:|:---:|
| [![Telegram после нажатия Start Messaging](media/orbita-dec26-69-telegram-login.webp)](media/orbita-dec26-69-telegram-login.webp) | [![Панель Settings в Telegram Desktop 7.5.4](media/orbita-dec26-69-telegram-settings.webp)](media/orbita-dec26-69-telegram-settings.webp) |

26 декабря 2026 года. Официальная Linux-версия Telegram 7.5.4 на рабочем столе Orbita, два последовательных нажатия в одноразовой ВМ без сетевого адаптера. Отображены полные кадры GOP после перехода в форму и открытия настроек. Окно закрылось через системный крестик, процесс завершился с кодом 0. Вход в аккаунт не выполнялся. Подробности в [документации запуска](elf-runtime.md).

<a id="dec26-terminal-checks"></a>

### Терминал на телефоне и ПК

Проверено на гостях x86-64 с `scripts/qemu-terminal-guide.py` и `--phone` на телефоне. На телефоне открыта «Справка», на ПК нажата F1. В обоих случаях Alt+→ показывает вторую страницу, Alt+← возвращает первую. Поиск `help fetch` оставляет четыре подходящие команды в новой таблице. Проверена команда `ps`, затем `sh run.sh > manual` со скриптом `help` и выгрузкой 16 разделов (5027 байт в этом образе). Конвейер `echo a,b | table -s , > result` дал точные четыре байта `a  b`. Оба прогона завершились `TERMINAL_GUIDE_PASS`.

| Панель быстрых действий | Первая страница справки |
| --- | --- |
| [![Панель быстрых действий](media/orbita-dec26-69-terminal-touch.webp)](media/orbita-dec26-69-terminal-touch.webp) | [![Первая страница справки](media/orbita-dec26-69-terminal-guide.webp)](media/orbita-dec26-69-terminal-guide.webp) |

| Поиск по командам | Справка на рабочем столе |
| --- | --- |
| [![Поиск по командам](media/orbita-dec26-69-terminal-search.webp)](media/orbita-dec26-69-terminal-search.webp) | [![Справка на рабочем столе](media/orbita-dec26-69-terminal-desktop.webp)](media/orbita-dec26-69-terminal-desktop.webp) |

Телефон работает в режиме VirtIO 2D, 480×1040, масштаб 100%. На рабочем столе использован UEFI GOP, 1920×1080. Кадры сохранены из QEMU без изменения пикселей.

<a id="dec26-telegram-linux"></a>

### Telegram Desktop 7.5.4 в окне Orbita

[![Официальный клиент Linux в гостевом окне Orbita с кнопкой Start Messaging](media/guest-telegram-orbita-welcome-2026-12-26.webp)](media/guest-telegram-orbita-welcome-2026-12-26.webp)

[![После клика по Start Messaging появилось приглашение войти с телефона](media/guest-telegram-orbita-form-2026-12-26.webp)](media/guest-telegram-orbita-form-2026-12-26.webp)

Один клик открывает «Scan From Mobile Telegram». Гость без сети. Вместо QR клиент ожидает подключения. Проверка остановлена перед вводом данных, в кадре видны обе панели управления окном.
Оба кадра из гостя x86-64 UEFI, QEMU TCG, 1920×1080, штатный масштаб.
Пакет передаёт поверхности Wayland через SDK. Снимки сделаны с UEFI GOP,
сохранены в WebP без потерь. После нажатия изменилось 31,2 % контрольной
области. Подробности есть в [журнале этапа](stages/stage-i-packages.md).

<a id="dec26-linux-notify"></a>

### Уведомление Linux от GDBus

[![Настоящая системная карточка Linux · GDBus и подтверждение доставки в окне приложения](media/guest-linux-gdbus-channel-2026-12-26.webp)](media/guest-linux-gdbus-channel-2026-12-26.webp)

Нажатие «Отправить» вызвало `Notify` из Linux-программы `gdbus`. В окне виден возвращённый номер 1, справа сверху — карточка Orbita. Гость работал без сети.
QEMU TCG, UEFI x86-64, 1920×1080, UEFI GOP, два виртуальных процессора, 1 ГиБ ОЗУ, стандартный масштаб. Сохранён полный кадр без потерь.

<a id="dec26-browser-float"></a>

## Страница под кнопками браузера

| Ссылка под адресом | После прокрутки до конца |
| --- | --- |
| ![Бирюзовая полоса видна между кнопками и по краям](media/orbita-dec26-69-toolbar-float.webp) | ![Последняя ссылка выше адреса](media/orbita-dec26-69-toolbar-end.webp) |

В госте QEMU TCG x86-64, UEFI, профиль телефона, программный рендеринг
480×1040 при штатном масштабе. Кадры сняты из буфера экрана и сохранены
в WebP без потерь. В тесте `qemu-web.py --phone --toolbar` локальная
страница содержит две соседние полосы разного цвета и ссылку под панелью.
Нажатие на адрес открывает редактор, а после прокрутки последняя ссылка
доступна. Сервер получил только `/coast` и `/arrival`.

| Ввод с выделением прежнего адреса | Переход без удаления по символам |
| --- | --- |
| ![Адрес и экранная клавиатура](media/orbita-dec26-69-toolbar-edit.webp) | ![Вторая страница открыта](media/orbita-dec26-69-toolbar-replaced.webp) |

В этой же проверке адрес ведёт на локальный узел QEMU. Новая строка
заменяет выделение за один ввод, кнопки пропускают фон новой страницы.

<a id="dec26-arm-terminal"></a>

### Быстрые команды терминала на ARM64

![Терминал в госте ARM64](media/orbita-dec26-69-terminal-arm64.webp)

Гость QEMU virt ARM64, VirtIO GPU, программный рендеринг при штатном масштабе
480×1040. Кадр без потерь из прогона `qemu-arm-audio.py --disconnected`.
После запуска из терминала проверены воспроизведение FLAC, фоновый режим,
пауза, продолжение и состояние после запуска без аудиоустройства.

<a id="dec26-phone-recents"></a>

### 26 декабря · Недавние приложения на телефоне

QEMU, Orbita Phone test-kit, virtio-2d 480 × 1040, масштаб 100 %.
[Повторить сценарий](phone-recents.md#воспроизведение).
Проверка сравнивает уменьшенные кадры с тремя открытыми окнами.
После смахивания калькулятора два свайпа между оставшимися карточками
возвращают к браузеру. Касание восстанавливает его в полный экран.
Кадры записаны до коррекции оттенка стеклянных кнопок на миниатюрах.

| Последнее окно | Горизонтальный свайп |
| --- | --- |
| [![Последнее окно](media/orbita-dec26-69-recents-about.webp)](media/orbita-dec26-69-recents-about.webp) | [![Горизонтальный свайп](media/orbita-dec26-69-recents-pan.webp)](media/orbita-dec26-69-recents-pan.webp) |

| Калькулятор в центре | Смахивание вверх |
| --- | --- |
| [![Калькулятор в центре](media/orbita-dec26-69-recents-calculator.webp)](media/orbita-dec26-69-recents-calculator.webp) | [![Смахивание вверх](media/orbita-dec26-69-recents-toss.webp)](media/orbita-dec26-69-recents-toss.webp) |

| Остались два окна | Возврат в браузер |
| --- | --- |
| [![Остались два окна](media/orbita-dec26-69-recents-browser.webp)](media/orbita-dec26-69-recents-browser.webp) | [![Возврат в браузер](media/orbita-dec26-69-recents-resumed.webp)](media/orbita-dec26-69-recents-resumed.webp) |

<a id="dec26-gdbus"></a>

### Уведомление Linux-приложения в Orbita

ПК, QEMU, 1920 × 1080, масштаб 100 %, программный рендер, UEFI GOP.

После нажатия «Отправить» клиент `/usr/bin/gdbus` из Debian отправил сообщение через гостевую службу D-Bus и получил `(uint32 1,)`. В правом верхнем углу виден системный баннер, в окне — подтверждение. Гость загружен без сетевого устройства.

[![GDBus перед отправкой уведомления](media/guest-linux-gdbus-ready-2026-12-26.webp)](media/guest-linux-gdbus-ready-2026-12-26.webp)
[![Настоящее уведомление GDBus на рабочем столе](media/guest-linux-gdbus-sent-2026-12-26.webp)](media/guest-linux-gdbus-sent-2026-12-26.webp)

<a id="dec26-wireguard-rules"></a>

### Маршруты в настройках WireGuard

Гостевой ПК, QEMU, 1280 × 800, программный рендер, вывод UEFI GOP,
масштаб 100 %. Два прямых исключения и одно правило VPN сохранены.
[Как настроить маршруты](vpn.md#правила-трафика)

[![Список из трёх правил](media/orbita-dec26-69-vpn-saved.webp)](media/orbita-dec26-69-vpn-saved.webp)

Гостевой телефон, QEMU, 480 × 1040, программный рендер, UEFI GOP,
масштаб 100 %. После добавления записи клавиатура скрыта, доступны все три переключателя.

[![Три правила в Orbita Phone](media/orbita-dec26-69-vpn-rules-phone.webp)](media/orbita-dec26-69-vpn-rules-phone.webp)

<a id="dec26-apk-tint"></a>

### Android Toast с двумя цветами

[Tint](apk-spans.md) в госте 69dock x86-64, QEMU, virtio-2d 480×1040 при
масштабе 100 %. Подпись «Только в приложении» рисует оболочка.

| Кнопка приложения | Подпись оболочки и два цвета |
| --- | --- |
| [![Кнопка приложения](media/orbita-dec26-69-tint-app.webp)](media/orbita-dec26-69-tint-app.webp) | [![Подпись оболочки и два цвета](media/orbita-dec26-69-tint-toast.webp)](media/orbita-dec26-69-tint-toast.webp) |

<a id="dec26-glass-dock"></a>

### Док и браузер после открытия с панели

Виртуальный ПК, 1280 × 800, масштаб 100 %, QEMU x86‑64, программный
рендер с выводом UEFI GOP. На первом кадре курсор над браузером.
На втором запущено приложение с прямым стыком панели и страницы.

| Наведение | Новая вкладка |
|---|---|
| [![Подъём значка под курсором](media/orbita-dec26-69-glass-dock.webp)](media/orbita-dec26-69-glass-dock.webp) | [![Панель и начало страницы](media/orbita-dec26-69-browser-top.webp)](media/orbita-dec26-69-browser-top.webp) |

<a id="dec26-storage-inspector"></a>

### Хранилища страницы в мобильных DevTools

Виртуальный телефон, 480 × 1040, масштаб 100 %, программный рендер.
В [проверке](../scripts/qemu-web.py) страница создала тестовые записи.
После тапа инспектор показывает значение выбранного ключа. Переключение
на соседнее хранилище не перезагружает страницу.

| localStorage | sessionStorage |
|---|---|
| [![Значение station](media/orbita-dec26-69-devtools-storage-value.webp)](media/orbita-dec26-69-devtools-storage-value.webp) | [![Значение report.section](media/orbita-dec26-69-devtools-storage-session-value.webp)](media/orbita-dec26-69-devtools-storage-session-value.webp) |

<a id="dec26-telegram-wayland"></a>

### Первый кадр официального Telegram Desktop

[![Приветственное окно Telegram Desktop для Linux, 978×618](media/guest-telegram-desktop-2026-12-26.webp)](media/guest-telegram-desktop-2026-12-26.webp)

Оригинальный клиент 7.5.4 запущен в ring 3 Orbita на двух виртуальных
процессорах x86‑64. Сервер Wayland принял поверхность клиента через
`wl_shm`. Это первый видимый кадр программы, снятый без сетевого адаптера
и аккаунта. [Проверка и ограничения](elf-runtime.md#первый-кадр-telegram-desktop).

<a id="dec26-apk-envelope"></a>

### Передача заметки в другую Activity

[Envelope](apk-bundle.md) в Orbita Phone x86-64, сборка 69envelope.
QEMU, 480 × 1040, программный рендер, вывод virtio-2d, масштаб 100 %.
После Preview открыт исходный текст из Bundle. Проверен и обратный
переход по кнопке Edit.

| Редактор заметки | Исходная строка и её длина |
| --- | --- |
| [![Редактор заметки](media/orbita-dec26-69-envelope-note.webp)](media/orbita-dec26-69-envelope-note.webp) | [![Исходная строка и её длина](media/orbita-dec26-69-envelope-preview.webp)](media/orbita-dec26-69-envelope-preview.webp) |

<a id="dec26-apk-fetch"></a>

### Установка второго APK через DownloadManager и GitHub

Проверка на [Orbita Phone в QEMU](apk-download-manager.md), сборка 69net18,
x86-64, экран 480 × 1040, virtio-2d, масштаб 1. Для двух доменов GitHub в
образ включена тестовая настройка прокси. Сначала запрос отменили, затем
разрешили заново.

| Запрос из Fetch | Подтверждение адреса github.com |
| --- | --- |
| [![Запрос из Fetch](media/orbita-dec26-69-fetch-main.webp)](media/orbita-dec26-69-fetch-main.webp) | [![Подтверждение адреса github.com](media/orbita-dec26-69-fetch-confirm.webp)](media/orbita-dec26-69-fetch-confirm.webp) |

| Скачано 120 512 байт, подпись ещё не проверена | После явного сохранения |
| --- | --- |
| [![Скачано 120 512 байт, подпись ещё не проверена](media/orbita-dec26-69-fetch-queue-ready.webp)](media/orbita-dec26-69-fetch-queue-ready.webp) | [![После явного сохранения](media/orbita-dec26-69-fetch-saved.webp)](media/orbita-dec26-69-fetch-saved.webp) |

| Установщик подтвердил подпись v2 | После перезапуска видны две установки |
| --- | --- |
| [![Установщик подтвердил подпись v2](media/orbita-dec26-69-fetch-review.webp)](media/orbita-dec26-69-fetch-review.webp) | [![После перезапуска видны две установки](media/orbita-dec26-69-fetch-catalog.webp)](media/orbita-dec26-69-fetch-catalog.webp) |

| Ярлыки обоих приложений без сети | Удержание вызвало сообщение приложения |
| --- | --- |
| [![Ярлыки обоих приложений без сети](media/orbita-dec26-69-fetch-home.webp)](media/orbita-dec26-69-fetch-home.webp) | [![Удержание вызвало сообщение приложения](media/orbita-dec26-69-fetch-long.webp)](media/orbita-dec26-69-fetch-long.webp) |

Файлы на отдельном диске гостя совпали с проверенными по размеру,
SHA-256 и подписи образцами. [Hello World Self-Aware](apk-release.md)
читает `Build.SERIAL` как `unknown`. Долгое нажатие меняет только буфер
этого приложения. Обычный системный буфер на этом шаге недоступен.
Сторонние APK и сертификат тестовой сети в эти материалы не включены.

<a id="dec26-glass-browser"></a>

### Стекло браузера и скачивание с PyPI

| Тёмная тема | Светлая тема |
| --- | --- |
| [![Тёмное стекло](media/orbita-dec26-69-glass-dark.webp)](media/orbita-dec26-69-glass-dark.webp) | [![Светлое стекло](media/orbita-dec26-69-glass-light.webp)](media/orbita-dec26-69-glass-light.webp) |

Нативный браузер из `open browser`, QEMU TCG, EFI 69glassB без сетевых
тестовых сертификатов, 1280×800, UEFI GOP, масштаб 1×. Обычное окно на
рабочем столе. Для второго кадра выполнена команда `theme light`.

| Передача | Сохранение через кнопку возле адреса | Результат |
| --- | --- | --- |
| [![Дуга у адреса](media/orbita-dec26-69-glass-progress.webp)](media/orbita-dec26-69-glass-progress.webp) | [![Выбор сохранения](media/orbita-dec26-69-glass-menu.webp)](media/orbita-dec26-69-glass-menu.webp) | [![Результат](media/orbita-dec26-69-glass-saved.webp)](media/orbita-dec26-69-glass-saved.webp) |

`scripts/qemu-web-online.py --archive`, QEMU TCG, изолированный EFI 69net17,
1920×1080, GOP, 1×. В этом диагностическом образе используется разрешённый
прокси среды. Открыт реальный [релиз Requests](https://pypi.org/project/requests/2.34.2/).
От запроса до завершения передачи архива прошло 483,144 мс. В госте
сохранено 142 856 байт, SHA-256 совпал с опубликованным. После закрытия
уведомления изменилось 145 пикселей в проверяемой части документа.
Прогон зафиксировал шесть одновременных запросов. Из 24 запросов
14 завершились успешно. Прокси отказал в доступе к аналитике, рекламе,
пожертвованиям и семи изображениям с другого домена. Сценарии страницы
опубликовали результат через 65,4 с при одновременной сборке.
Это не время передачи одного архива.

| Прямое скачивание на ПК | На телефоне |
| --- | --- |
| [![Результат на ПК](media/orbita-dec26-69-web-desktop-flat.webp)](media/orbita-dec26-69-web-desktop-flat.webp) | [![Результат на телефоне](media/orbita-dec26-69-web-mobile-flat.webp)](media/orbita-dec26-69-web-mobile-flat.webp) |

В том же тестовом профиле с `--download` и с `--phone --download` получен
один файл `pip-25.3-py3-none-any.whl`. ПК выводит 1920×1080 напрямую через GOP,
телефон использует программную отрисовку в 480×1040 и вывод virtio-2d.
В обоих гостях масштаб 1×. На дисках одинаковые 1 778 622 байта, SHA-256 начинается с `96559433`.
Пакет сохранён без установки. На ПК передача заняла 988,565 мс,
на телефоне 1313,135 мс. Время работы накопителя и ввода в эти значения
не входит. На более поздней сборке повышен контраст имени файла в меню.

<a id="dec26-apk-devices"></a>

### Обновление темы и показания батареи в приложениях Android

| Тёмная тема | После выбора светлой темы |
| --- | --- |
| [![Тёмная тема](media/orbita-dec26-69-viewport-dark.webp)](media/orbita-dec26-69-viewport-dark.webp) | [![После выбора светлой темы](media/orbita-dec26-69-viewport-light.webp)](media/orbita-dec26-69-viewport-light.webp) |

На телефоне 69vpn в QEMU смена темы из центра управления вызвала
`onConfigurationChanged` в приложении [Viewport](apk-viewport.md).
Обновление строки произошло без нажатия на кнопку APK.

| Новый заряд наверху, прежнее значение в APK | Повторный запрос показал зарядку |
| --- | --- |
| [![Новый заряд наверху, прежнее значение в APK](media/orbita-dec26-69-battery-snapshot.webp)](media/orbita-dec26-69-battery-snapshot.webp) | [![Повторный запрос показал зарядку](media/orbita-dec26-69-battery-charging.webp)](media/orbita-dec26-69-battery-charging.webp) |

| Заряд 0 % | Батарея отсутствует |
| --- | --- |
| [![Заряд 0 %](media/orbita-dec26-69-battery-zero.webp)](media/orbita-dec26-69-battery-zero.webp) | [![Батарея отсутствует](media/orbita-dec26-69-battery-absent.webp)](media/orbita-dec26-69-battery-absent.webp) |

Источник показаний в тесте [Charge](apk-battery.md) — эмулятор модема.
При отключении батареи значок исчез с экрана. Все кадры сохранены с
виртуального телефона 480 × 1040 без сжатия с потерями.

<a id="dec26-usb-volume"></a>

### 26 декабря · Кнопка громкости на USB HID

[![Изменение общей громкости на 67 процентов](media/orbita-dec26-69-usb-volume.webp)](media/orbita-dec26-69-usb-volume.webp)

Сборка `69volume`, QEMU TCG x86-64, GOP 1280 × 800. Виртуальный
USB-пульт снял заглушение звука и поднял общий уровень с 62 до 67%.
В профиле сохранены 67% для выхода и 100% для шести приложений.
Направление вывода в QEMU — AC97 с отключённым звуком хоста.
[Условия проверки](usb-hid.md).

<a id="dec26-devtools-network"></a>

### Браузер и вкладка «Сеть»

[![Язык страницы, этапы загрузки и тайминги CSS](media/guest-browser-network-2026-12-26.webp)](media/guest-browser-network-2026-12-26.webp)

Локальная страница показывает `navigator.userAgent` и список языков
из JavaScript. Внизу видна вкладка «Сеть» после F12 с измерениями
первой загрузки и реального запроса CSS. В QEMU TCG с Intel 82576 сервер
также получил `/language/ru`. [Как повторить](drivers/ethernet.md).

<a id="dec26-ble-settings"></a>

### 26 декабря · Два независимых подключения в разделе «Сеть»

[![Настройки сети, Bluetooth USB и Bluetooth LE в ВМ](media/orbita-dec26-69-ble-settings.webp)](media/orbita-dec26-69-ble-settings.webp)

`69hci`, QEMU x86-64 TCG, GOP 1280 × 800, тестовый профиль. Адаптер
заявил LE в ответе на разрешённое чтение свойств USB. Отдельный контроллер
H4 обслуживает виртуальную мышь HID over GATT. Раздельное отключение
проверено [скриптом](bluetooth-hid.md). Физическая мышь не подключалась.

<a id="dec26-usb-keys"></a>

### 26 декабря · Клавиатура и смена устройства во время ввода

[![Ввод с 6KRO, NKRO и PS/2 в терминале](media/orbita-dec26-69-usb-keys.webp)](media/orbita-dec26-69-usb-keys.webp)

Сборка `69hci`, QEMU TCG, GOP 1280 × 800. Синтетический USB-приёмник
открыл терминал через 6KRO и отправил восемь одновременных нажатий
через NKRO. В последней команде «A» введена с Shift ещё на USB,
а «bc» набрано после его отключения на PS/2. Тест сверил содержимое
обоих файлов в госте. [Сценарий](usb-hid.md).

<a id="dec26-usb-hci"></a>

### 26 декабря · Чтение версии USB-адаптера Bluetooth

[![Устройства, карточка USB Bluetooth HCI 5.3](media/orbita-dec26-69-usb-hci.webp)](media/orbita-dec26-69-usb-hci.webp)

Сборка `69hci`, профиль `test-kit`. Кадр QEMU TCG x86-64 через GOP
1280 × 800 после нажатия кнопки в карточке. Контроллер 1209:0070
программный. Гость прочёл версию HCI 5.3, код производителя 0x0077,
номера 0x1234 и 0xabcd и объявленную поддержку LE. Реального
радиосоединения или сопряжения не было. После замены адаптер с той же
парой идентификаторов ждал нового согласия. [Сценарий](bluetooth-hid.md).

<a id="dec26-vpn-shell"></a>

## Управление WireGuard через терминал

[Сценарий](../scripts/qemu-vpn.py) `--shell` в QEMU с одноразовым локальным профилем. Вывод со списком, маршрутами, результатом `ping` и состоянием записан на гостевой диск. Защищённый сеанс устанавливается перед проверкой ICMP. После этого кадра сценарий выключил туннель и прочитал `vpn=off` из гостевой файловой системы. [Команды и повторение проверки](vpn.md#терминал-и-сценарии).

![Последовательность команд VPN в Orbita](media/orbita-dec26-69-vpn-terminal.webp)

<a id="dec26-vpn"></a>

### WireGuard на ПК и телефоне

| Отправлен запрос и получен ответ | После отключения |
| --- | --- |
| [![Счётчики трафика VPN на ПК](media/orbita-dec26-69-vpn-desktop-usage.webp)](media/orbita-dec26-69-vpn-desktop-usage.webp) | [![Отключённый профиль на ПК](media/orbita-dec26-69-vpn-desktop-off.webp)](media/orbita-dec26-69-vpn-desktop-off.webp) |
| [![Маршрут и трафик на телефоне](media/orbita-dec26-69-vpn-phone-usage.webp)](media/orbita-dec26-69-vpn-phone-usage.webp) | [![После отключения на телефоне](media/orbita-dec26-69-vpn-phone-off.webp)](media/orbita-dec26-69-vpn-phone-off.webp) |

Гостевые системы 69vpn x86-64 test-kit в QEMU TCG. Программный рендер, масштаб 100%. На ПК GOP 1280×800, на телефоне VirtIO 2D 480×1040. В обоих случаях реальный клиент выбрал профиль `Local lab.conf` и выполнил обмен с локальным BoringTun через виртуальный Ethernet. На диске гостя проверен ответ команды `ping 10.83.0.2`. До отключения счётчики показывают по 56 байт внутри туннеля. После отключения остаётся доступен предварительный просмотр профиля. Четыре WebP совпадают с исходными PPM по каждому пикселю. [Сценарий и ограничения](vpn.md).

<a id="dec26-ble-hid"></a>

### Перенос окна виртуальной мышью Bluetooth LE

[![Исходное положение терминала](media/orbita-dec26-69-ble-before.webp)](media/orbita-dec26-69-ble-before.webp)

[![Терминал после 16 уведомлений BLE-мыши](media/orbita-dec26-69-ble-drag.webp)](media/orbita-dec26-69-ble-drag.webp)

Сборка 69ble test-kit, QEMU TCG, GOP 1920×1080, масштаб 100%.
Слева граница окна сместилась с x=520 на x=680.
На втором кадре синтетическая мышь ещё удерживает заголовок.
Кадры WebP без потерь из гостя. [Условия и границы стенда](bluetooth-hid.md).

<a id="dec26-pypi-history"></a>

### Реальная страница PyPI на телефоне и возврат к описанию

| Файлы выпуска | После возврата |
|---|---|
| [![Файлы Requests](media/orbita-dec26-69-pypi-files.webp)](media/orbita-dec26-69-pypi-files.webp) | [![Описание Requests](media/orbita-dec26-69-pypi-description.webp)](media/orbita-dec26-69-pypi-description.webp) |

Гостевая Orbita Phone 69net13, QEMU TCG, VirtIO 480×1040, программный
рендер, масштаб 100%. Использована настоящая [страница проекта](https://pypi.org/project/requests/)
по HTTPS через изолированный тестовый прокси. В госте загружено 13 из 23
ресурсов. Прокси не разрешил 10 обращений к серверам картинок, аналитики,
пожертвований и рекламы. При навигации количество блоков разметки менялось
306 → 271 → 306 на телефоне и 507 → 324 → 507 на ПК (GOP 1920×1080).
Проверены нажатие экранной кнопки на телефоне и клавиши Alt+← на ПК.
При одновременных сборках в TCG первый результат сценариев появился
через 36,98 с на телефоне и 27,47 с на ПК. Измерения относятся к этой
проверке и не оценивают время на физическом устройстве.

<a id="dec26-igb"></a>

### Intel 82576 после переподключения кабеля

[![Терминал с eth-igb после загрузки страницы](media/guest-ethernet-igb-2026-12-26.webp)](media/guest-ethernet-igb-2026-12-26.webp)

Desktop EFI, QEMU 10.0.13, Q35, TCG, UEFI GOP 1920 × 1080, масштаб 100%.
После повторного получения адреса браузер прочитал 786 593 байта HTML
и запросил таблицу стилей с одноразовым именем. На кадре `ifconfig`
показывает 561 принятый и 616 отправленных кадров. Значение
`speed_mbps=1000` сообщает согласованный режим виртуальной линии.
[Условия и воспроизведение](drivers/igb.md).

<a id="dec26-usb-diagnostics"></a>

### Диагностика интерфейсов составного приёмника

[![Рабочая клавиатура с мышью и отказ Boot Protocol](media/orbita-dec26-69-usb-diagnostics.webp)](media/orbita-dec26-69-usb-diagnostics.webp)

[![Неподдерживаемый USB-Serial до замены на мышь](media/orbita-dec26-69-usb-unbound.webp)](media/orbita-dec26-69-usb-unbound.webp)

Сборка 69usbdiag test-kit, QEMU TCG, GOP 1280×800, масштаб 100%.
На первом кадре виртуальный приёмник `1209:0069` передаёт данные
через интерфейс 1, при этом интерфейс 0 отклонил Boot Protocol.
На втором кадре после снятия ветви в поиске найден отдельный адаптер
`0403:6001` с неподдерживаемым классом. Оба снимка сохранены из гостя
без потерь. [Воспроизведение](usb-hid.md#диагностика-интерфейсов).

<a id="dec26-usb-combo"></a>

### Клавиатура и мышь на одном канале USB

[![Отчёты Mouse и Keyboard#13 через один интерфейс](media/orbita-dec26-69-usb-combo.webp)](media/orbita-dec26-69-usb-combo.webp)

Сборка 69combo test-kit, QEMU TCG, GOP 1920×1080, масштаб рабочего
стола 100%, терминала 80%. На порту 6.3.2 интерфейс 1 синтетического
приёмника 1209:0069 передаёт отчёты мыши и клавиатуры через один
Interrupt IN. Клавиатура на порту 6.1 проверяет ввод после снятия
приёмника. [Воспроизведение](usb-hid.md#один-канал-для-мыши-и-клавиатуры).
Снимок сохранён из гостя в WebP без потерь.

<a id="dec26-panel-trial"></a>

### Подбор пропорций для сверхширокого экрана

[![Пробное переключение, вид при растяжении на панели 32∶9](media/orbita-dec26-69-panel-trial.webp)](media/orbita-dec26-69-panel-signal.webp)

Кадр рабочего стола **Orbita test-kit**, QEMU TCG, OVMF, программный вывод
через один GOP, масштаб 100%. Сигнал 1920×1080, рабочее пространство
2560×720. На миниатюре смоделировано растяжение на физической панели 32∶9
изменением соотношения сторон. По клику открывается **исходный** кадр
виртуального разъёма без такого пересчёта. В терминале запущена команда
`display 1 aspect 32:9`, идёт обратный отсчёт. После 15 секунд без
подтверждения в журнале и новом снимке проверен возврат на прямой GOP.
[Как проверить режим экрана](displays.md#panel-shape).

<a id="dec26-usb-cascade"></a>

### Составной приёмник через пять хабов USB

[![Терминал Orbita показывает мышь на порту 6.3.3.3.3.2](media/orbita-dec26-69-usb-cascade.webp)](media/orbita-dec26-69-usb-cascade.webp)

Сборка 69hub2 test-kit, QEMU TCG, OVMF, GOP 1920×1080, масштаб рабочего
стола 100%, терминала 90%. Команда `usb devices` показывает пять
полноскоростных хабов, соседнюю клавиатуру на порту 6.1 и тестовый
приёмник 1209:0069 на ветви 6.3.3.3.3.2. На момент снимка окно перемещено
на 160 пикселей. Восьмибайтный отчёт с ID 11 содержит служебное поле
и знаковые оси Y и X по 12 бит. Состояние кнопок передаётся с ID 12.

[Сценарий проверки](usb-hid.md#проверка-каскада-хабов) затем отключил
и вернул ветвь, проверил порядок снятия устройств и ввод с оставшейся
клавиатуры. Сохранён исходный кадр в WebP без потерь. Это эмуляция
на `nec-usb-xhci` за PCIe, без физической USB-периферии.

<a id="dec26-web-controls"></a>

### Скрипты и стили на реальных страницах

| Поиск на crates.io | Раздел файлов PyPI |
| --- | --- |
| [![Ввод serde в поле поиска](media/orbita-dec26-69-browser-online-query.webp)](media/orbita-dec26-69-browser-online-query.webp) | [![Первое нажатие на Release files](media/orbita-dec26-69-browser-online-files.webp)](media/orbita-dec26-69-browser-online-files.webp) |

Гостевая ОС, QEMU TCG без аппаратного ускорения, 26 декабря. Тестовая
сборка получила страницы с публичных HTTPS-доменов через разрешённый
сетевой шлюз стенда. На ПК ввод и очистка поиска прошли. На телефоне
открылся раздел файлов, обратный переход в том прогоне не удался.
[Измерения и ограничения](browser-performance.md#dec26-script-controls).

| Отдельные углы и маски на ПК | Та же вёрстка на мобильной ширине |
| --- | --- |
| [![Сохранённая страница на ПК](media/orbita-dec26-69-browser-layout-desktop.webp)](media/orbita-dec26-69-browser-layout-desktop.webp) | [![Сохранённая страница на телефоне](media/orbita-dec26-69-browser-layout-phone.webp)](media/orbita-dec26-69-browser-layout-phone.webp) |

Нижняя пара кадров получена на хосте движком Orbita после следующей
правки радиусов. Источник — сохранённые ресурсы сайта, размеры области
страницы 1100 × 700 и 390 × 810. Состояние ленты новостей в этом наборе
нельзя использовать для проверки доступа в интернет.

<a id="dec26-vmkit"></a>

### Тестовая сборка в Orbita VM

| Запуск Linux ELF и Windows PE | Повторная загрузка с того же диска |
| --- | --- |
| [![Терминал с двумя результатами](media/orbita-dec26-69-vm-terminal.webp)](media/orbita-dec26-69-vm-terminal.webp) | [![Повторная загрузка Orbita VM](media/orbita-dec26-69-vm-boot.webp)](media/orbita-dec26-69-vm-boot.webp) |

[Сценарий](../scripts/test-kit-vm.py) запустил обе программы из
`/home/user/Lab/Apps`. В терминале видно их фактическое содержимое вывода.
Проверены и байты файлов после повторного запуска. Установочные примеры
сохранились, новых файлов во второй раз создано 0. Эти два кадра сняты
в локальной сборке Orbita VM с программной эмуляцией x86-64 и llvmpipe.
Для [готовых архивов](test-kit-vm.md) нужны KVM или WHP.

<a id="dec26-testkit"></a>

### Инструкция и примеры на рабочем столе

| Демо из установщика | Инструкция |
| --- | --- |
| [![Первый вход с USB](media/orbita-dec26-69-lab-demo.webp)](media/orbita-dec26-69-lab-demo.webp) | [![Старт.md](media/orbita-dec26-69-md-guide.webp)](media/orbita-dec26-69-md-guide.webp) |
| Диалог Windows | Установка APK |
| [![Результат диалога](media/orbita-dec26-69-lab-result.webp)](media/orbita-dec26-69-lab-result.webp) | [![Сведения о счётчике](media/orbita-dec26-69-lab-install.webp)](media/orbita-dec26-69-lab-install.webp) |
| Счётчик при открытии | После нажатия |
| [![Начальное значение](media/orbita-dec26-69-lab-counter.webp)](media/orbita-dec26-69-lab-counter.webp) | [![Добавлено семь](media/orbita-dec26-69-lab-plus.webp)](media/orbita-dec26-69-lab-plus.webp) |

[Состав и запуск](test-kit.md). Кадры от 26 декабря в QEMU TCG x86-64
с OVMF. Для демо выбран режим GOP 1920 × 1080, для [проверки рабочего
стола](../scripts/qemu-test-kit.py) 1280 × 800. Примеры взяты из репозитория.
Пользователь подтверждает установку APK и запуск программы Windows.

### «Устройства» в тестовой версии

| Сведения о системе | Подключённая USB-мышь |
| --- | --- |
| [![Устройства и RAM 1 GiB](media/orbita-dec26-69-hardware-devices.webp)](media/orbita-dec26-69-hardware-devices.webp) | [![После подключения мыши](media/orbita-dec26-69-hardware-connected.webp)](media/orbita-dec26-69-hardware-connected.webp) |
| После отключения | Повторный поиск |
| [![Поиск больше не находит мышь](media/orbita-dec26-69-hardware-detached.webp)](media/orbita-dec26-69-hardware-detached.webp) | [![Поиск PCI](media/orbita-dec26-69-hardware-pci.webp)](media/orbita-dec26-69-hardware-pci.webp) |

26 декабря 2026 года. QEMU TCG x86-64, 4 CPU, 1024 МиБ, OVMF, UEFI GOP
1280 × 800, масштаб 1. [Проверка](../scripts/qemu-hardware.py) с
`--auto-refresh` подключила и отключила QEMU USB Mouse через xHCI.
Поиск обновился без F5. На раскрытой карточке видны источник и полный
отчёт драйвера.

<a id="dec26-usb-receiver"></a>

### Диагностика ввода до запуска ОС

| Движение обычной USB-мыши | Нажатие с составного приёмника |
| --- | --- |
| [![USB HID 0627:0001](media/orbita-dec26-69-setup-input-usb.webp)](media/orbita-dec26-69-setup-input-usb.webp) | [![USB HID 1209:0069, интерфейс 1](media/orbita-dec26-69-setup-input-receiver.webp)](media/orbita-dec26-69-setup-input-receiver.webp) |

26 декабря 2026 года. В [мастере UEFI](setup.md) на QEMU TCG с OVMF,
GOP 1280 × 800, автомасштаб 1,28, F7 показал факт движения и номер
интерфейса нажатия. [Тест](../scripts/qemu-setup.py) использовал QEMU
USB Mouse и синтетический приёмник без доступа к USB-устройствам хоста.
Интерфейс 0 принадлежит клавиатуре, а интерфейс 1 передаёт отчёты мыши
с 16-битными осями. Это проверка общего формата HID. Физический приёмник
Razer здесь не подключался.

<a id="dec26-gop"></a>

### Два экрана UEFI

| Основной | Продолжение справа |
| --- | --- |
| [![3440×1440](media/orbita-dec26-69-gop-primary.webp)](media/orbita-dec26-69-gop-primary.webp) | [![Справа от ультраширокого](media/orbita-dec26-69-gop-secondary.webp)](media/orbita-dec26-69-gop-secondary.webp) |
| [![3840×2160](media/orbita-dec26-69-gop-4k-primary.webp)](media/orbita-dec26-69-gop-4k-primary.webp) | [![Справа от 4К](media/orbita-dec26-69-gop-4k-secondary.webp)](media/orbita-dec26-69-gop-4k-secondary.webp) |

QEMU TCG x86-64 с двумя независимыми видеоадаптерами, без VirtIO GPU.
Оба выхода используют GOP, масштаб 100%. Верхняя строка снята
с 1600 МиБ ОЗУ, нижняя с 3072 МиБ и файлом `orbita-mode.txt`.
Второй монитор в обоих случаях 1920×1080. [Как повторить](displays.md#выходы-uefi).

<a id="dec26-markdown"></a>

### Чтение Markdown на рабочем столе

| Стартовая инструкция | Правка по Ctrl+M | Прокрутка и команды |
| --- | --- | --- |
| [![Инструкция](media/orbita-dec26-69-md-guide.webp)](media/orbita-dec26-69-md-guide.webp) | [![Исходный текст](media/orbita-dec26-69-md-source.webp)](media/orbita-dec26-69-md-source.webp) | [![Блок команд](media/orbita-dec26-69-md-commands.webp)](media/orbita-dec26-69-md-commands.webp) |

QEMU TCG, x86-64, 4 vCPU, UEFI GOP, 1280×800 при масштабе 100%.
Двойной щелчок открывает локальный файл с рабочего стола тестовой сборки.
Ctrl+M переключает между чтением и правкой. Пробел листает страницу.
Файл открыт без сети. [Описание формата](editor.md#чтение-markdown).

<a id="dec26-hid"></a>

### Клавиатура и мышь через USB

| Два xHCI на ПК | Составной приёмник на ПК | Приёмник и загрузочная флешка Live |
| --- | --- | --- |
| [![Два контроллера USB](media/orbita-dec26-69-hid-desktop.webp)](media/orbita-dec26-69-hid-desktop.webp) | [![Составной USB HID за мостом PCIe](media/orbita-dec26-69-hid-receiver.webp)](media/orbita-dec26-69-hid-receiver.webp) | [![Live с клавиатурой и мышью на контроллере загрузочной флешки](media/orbita-dec26-69-hid-live.webp)](media/orbita-dec26-69-hid-live.webp) |

26 декабря 2026 года. QEMU TCG, 2 vCPU, 768 МиБ, GOP 1920 × 1080.
Сохранены полные кадры после сдвига окна мышью на 160 пикселей вправо.
Команда `usb devices` показывает для [составного приёмника](usb-hid.md#проверка-составного-usb-приёмника)
интерфейс 1, ID 7, длину 9 байтов и оси 16/16. После отключения мыши
тест сдвигает то же окно ещё на 72 пикселя клавиатурой и подключает
обычную USB-мышь. Live работает в памяти, образ USB доступен только
для чтения. Приёмник синтетический, физическая мышь Razer в проверке
не участвовала.

<a id="dec26-apk-https-release"></a>

### Загрузка, уведомление и запуск APK без сети

| Переход на GitHub | Получены байты APK | Уведомление в шторке |
| --- | --- | --- |
| [![Начало навигации](media/orbita-dec26-69-apk-net9-navigation.webp)](media/orbita-dec26-69-apk-net9-navigation.webp) | [![Карточка скачанного приложения](media/orbita-dec26-69-apk-net9-release-offer.webp)](media/orbita-dec26-69-apk-net9-release-offer.webp) | [![Открыть файл или его папку](media/orbita-dec26-69-apk-net9-download-notifications.webp)](media/orbita-dec26-69-apk-net9-download-notifications.webp) |

| Холодный запуск без сети | Долгое нажатие |
| --- | --- |
| [![Запущенный APK](media/orbita-dec26-69-apk-net9-release.webp)](media/orbita-dec26-69-apk-net9-release.webp) | [![Копирование в буфер приложения](media/orbita-dec26-69-apk-net9-long-press.webp)](media/orbita-dec26-69-apk-net9-long-press.webp) |

Телефон 69net9 в QEMU x86-64 сам открыл HTTPS-ссылку на GitHub и получил
пакет Hello World Self-Aware 1.1.0. На стенде использованы два разрешённых
узла и сертификат тестового прокси, как в 69rb. Контрольная загрузка
на хосте подтвердила переход 302, ответ 200 и SHA-256.

После явного сохранения шторка показала путь и действия **Открыть** и
**В папке**. Открытие и закрытие шторки оставили APK неустановленным.
После перехода в карточку и подтверждения установки все 120 512 байт
установленного файла совпали с релизом. Только после остановки гостя
и повторного запуска с тем же диском без сетевой карты тест открыл APK.
Проверены короткое и долгое нажатия, восстановление окна и повторное
сравнение файла. На экране видны версия Orbita 0.1.0 и уровень API 0.
Последний означает отсутствие заявленной полной совместимости с конкретной
версией Android. Итоговые маркеры `X86_64_APK_GITHUB_HTTPS_PASS` и
`X86_64_APK_GITHUB_OFFLINE_REOPEN_PASS`.

<a id="dec26-sview-wrap"></a>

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

<a id="dec26-copy-cold"></a>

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
Обе команды в разделе [повторной проверки](apk-share.md#повторная-проверка) используют
изолированную вторую загрузку. Содержимое исходного APK в репозиторий
не добавляется.

<a id="dec26-shortcut"></a>

### Поиск и запуск установленного загрузчика Windows

| Значок из EXE и метка WIN | Открыта карточка личной копии | Результат после нажатия OK |
| --- | --- | --- |
| [![Поиск windows w64devkit в меню](media/orbita-dec26-69-shortcut-search.webp)](media/orbita-dec26-69-shortcut-search.webp) | [![Для запуска нужно явное разрешение](media/orbita-dec26-69-shortcut-review.webp)](media/orbita-dec26-69-shortcut-review.webp) | [![Метка Windows и код 2](media/orbita-dec26-69-shortcut-result.webp)](media/orbita-dec26-69-shortcut-result.webp) |

26 декабря 2026 года. Сборка 69u с пакетом 69b. QEMU TCG, 2 vCPU,
768 МиБ, GOP 1920 × 1080, масштаб 1, без сети. [Проверка](compat.md#проверка-значка-w64devkit-и-запуска-из-поиска)
сверила SHA-256 оригинального `w64devkit.exe` 2.12.1 и байты личной копии.
**Enter** открывает карточку. После отдельного запуска загрузчик
показал диалог о недоступной оболочке и завершился с кодом 2.
Готовность всей цепочки инструментов W64DevKit этим не подтверждена.

<a id="dec26-apk-sview"></a>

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

<a id="dec26-webcam"></a>

### Камера на сайте HTTPS

[Как работает разрешение](browser-camera.md). Виртуальная камера
посылает оригинальную тестовую последовательность. Страница проверяет
JPEG, не отправляя его на сервер.

| Разрешение | Предпросмотр | Камера остановлена |
| --- | --- | --- |
| [![Разрешить камеру](media/orbita-dec26-69-webcam-ask.webp)](media/orbita-dec26-69-webcam-ask.webp) | [![Просмотр на телефоне](media/orbita-dec26-69-webcam-live.webp)](media/orbita-dec26-69-webcam-live.webp) | [![Остановка на телефоне](media/orbita-dec26-69-webcam-stopped.webp)](media/orbita-dec26-69-webcam-stopped.webp) |

| На ПК | После отзыва |
| --- | --- |
| [![Просмотр на ПК](media/orbita-dec26-69-webcam-desktop.webp)](media/orbita-dec26-69-webcam-desktop.webp) | [![Остановка на ПК](media/orbita-dec26-69-webcam-desktop-stop.webp)](media/orbita-dec26-69-webcam-desktop-stop.webp) |

<a id="dec26-apk-pin"></a>

### Обработчики на телефоне 69s

| Вспомнить | Второй экран | После снятия привязки |
| --- | --- | --- |
| [![Закреплённое значение «Север»](media/orbita-dec26-69-apk-pin-recalled.webp)](media/orbita-dec26-69-apk-pin-recalled.webp) | [![Вторая Activity «Юг»](media/orbita-dec26-69-apk-pin-detail.webp)](media/orbita-dec26-69-apk-pin-detail.webp) | [![Отключённая кнопка](media/orbita-dec26-69-apk-pin-detached.webp)](media/orbita-dec26-69-apk-pin-detached.webp) |

26 декабря 2026 года [проверка в QEMU x86-64](../scripts/qemu-apk-pin.py)
загрузила через браузер с локального HTTP-сервера и установила 12 624 байта
`Pin.apk`. После «Закрепить текст» и «Вспомнить» над полем появилось
слово «Север». «Подробнее» открыло второй экран, «Назад» восстановило
первый. После отмены закрепления повторное нажатие «Вспомнить»
не изменило текст. Обе копии APK на диске совпали с исходным файлом.
Получен `X86_64_APK_CLICK_LISTENERS_PASS`.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
python3 -B scripts/qemu-apk-pin.py --out target/apk-pin \
  --efi /path/to/phone/EFI/BOOT/BOOTX64.EFI
```

<a id="dec26-portable"></a>

### Программы Linux и Windows в одном профиле

| Перед установкой | Список программ | После перезагрузки | После удаления xxd |
| --- | --- | --- | --- |
| [![Подтверждение установки gunzip](media/orbita-dec26-69-portable-confirm.webp)](media/orbita-dec26-69-portable-confirm.webp) | [![Linux gunzip и Windows xxd](media/orbita-dec26-69-portable-both.webp)](media/orbita-dec26-69-portable-both.webp) | [![Обе программы завершились с кодом 0](media/orbita-dec26-69-portable-output.webp)](media/orbita-dec26-69-portable-output.webp) | [![Удалена только личная копия xxd](media/orbita-dec26-69-portable-removed.webp)](media/orbita-dec26-69-portable-removed.webp) |

26 декабря 2026 года. Сборка 69s с пакетом 69b, QEMU TCG,
2 vCPU, 768 МиБ, GOP 1920 × 1080, масштаб 1, без сети.
[Установка](compat.md#проверка-установки-и-удаления) сохраняет копию
для текущего пользователя. Запуск требует отдельной команды.
После перезагрузки `gunzip` из Debian распаковал gzip,
а `xxd.exe` из W64DevKit восстановил байты по шестнадцатеричному тексту.
[Проверка](../scripts/qemu-compat-portable.py) сравнила оба результата
с эталонами и подтвердила, что удаление копии `xxd.exe` сохранило
оба исходника и установленный `gunzip.elf`.

<a id="dec26-setup"></a>

### Демо и установка с загрузочной флешки

| Выбор режима | Размер разделов | Подтверждение диска |
| --- | --- | --- |
| [![Экран выбора режима](media/orbita-dec26-69-setup-welcome.webp)](media/orbita-dec26-69-setup-welcome.webp) | [![Расчёт разделов](media/orbita-dec26-69-setup-partitions.webp)](media/orbita-dec26-69-setup-partitions.webp) | [![Подтверждение перед записью](media/orbita-dec26-69-setup-confirm.webp)](media/orbita-dec26-69-setup-confirm.webp) |
| Проверка секторов | Вход после отключения USB | Терминал на установленной системе |
| [![Проверка диска](media/orbita-dec26-69-setup-scanning.webp)](media/orbita-dec26-69-setup-scanning.webp) | [![Вход](media/orbita-dec26-69-setup-login.webp)](media/orbita-dec26-69-setup-login.webp) | [![Запуск терминала](media/orbita-dec26-69-setup-terminal.webp)](media/orbita-dec26-69-setup-terminal.webp) |

| Демо с установочной флешки | Отказ на занятом диске |
| --- | --- |
| [![Демо в ОЗУ](media/orbita-dec26-69-setup-demo.webp)](media/orbita-dec26-69-setup-demo.webp) | [![Сектора с данными](media/orbita-dec26-69-setup-rejected.webp)](media/orbita-dec26-69-setup-rejected.webp) |

26 декабря 2026 года. QEMU TCG и OVMF, GOP 1280 × 800 для
[мастера](setup.md), 1920 × 1080 для рабочего стола, масштаб 1. Для [проверки](../scripts/qemu-setup.py) использовались четыре
виртуальных диска, два SATA, NVMe и virtio-blk. Демо оставило счётчики операций с внутренними
дисками без изменений. На занятом диске ни один сектор не был записан.
После установки на чистый диск Orbita загрузилась без флешки и с новым
хранилищем переменных UEFI. Проверены вход с PIN и запуск терминала.
Для проверки на физическом оборудовании понадобится отдельное испытание.

<a id="dec26-apk-archive"></a>

### Из «Загрузок» через «Обзор APK» к запуску без сети

| Выбор файла системой | Передача копии | ID и версия в приложении |
| --- | --- | --- |
| [![Выбор APK](media/orbita-dec26-69-apk-archive-choose.webp)](media/orbita-dec26-69-apk-archive-choose.webp) | [![Запрос на передачу копии](media/orbita-dec26-69-apk-archive-confirm.webp)](media/orbita-dec26-69-apk-archive-confirm.webp) | [![Метаданные в Activity](media/orbita-dec26-69-apk-archive-metadata.webp)](media/orbita-dec26-69-apk-archive-metadata.webp) |

| Проверка в установщике | После перезапуска без сети | Долгое нажатие |
| --- | --- | --- |
| [![Карточка установки](media/orbita-dec26-69-apk-archive-review.webp)](media/orbita-dec26-69-apk-archive-review.webp) | [![Оригинальный Hello World Self-Aware](media/orbita-dec26-69-apk-archive-open.webp)](media/orbita-dec26-69-apk-archive-open.webp) | [![Уведомление APK](media/orbita-dec26-69-apk-archive-toast.webp)](media/orbita-dec26-69-apk-archive-toast.webp) |

26 декабря 2026 года на 69r в QEMU x86-64 браузер телефона получил
с локального HTTP-сервера оригинал Hello World Self-Aware (120 512 байт)
и тестовое приложение «Обзор APK» (12 557 байт). Отмена первого запроса
оставила установщик закрытым. После второго запроса «Обзор APK»
показал ID и версию 1.1.0. Переход к системной карточке ничего не записал
до нажатия **Установить**.

После перезагрузки с тем же диском без сетевого адаптера первое нажатие
на ярлык открыло карточку приложения. Кнопка **Открыть** запустила
оригинальный код DEX. Приложение отличило короткое касание от удержания
и записало текст в свой частный буфер. После исчезновения уведомления
сценарий снова сравнил все байты APK с исходным релизом. Проверка
`X86_64_APK_ARCHIVE_LOCAL_HTTP_OFFLINE_OPEN_PASS` прошла.

<a id="dec26-github-apk"></a>

### Загрузка APK с GitHub по HTTPS

| Прежнее имя на 69ra | Имя из исходной ссылки на 69rb | Установленное приложение |
| --- | --- | --- |
| [![Идентификатор раздачи](media/orbita-dec26-69-apk-github-before.webp)](media/orbita-dec26-69-apk-github-before.webp) | [![Исходное имя файла](media/orbita-dec26-69-apk-github-name.webp)](media/orbita-dec26-69-apk-github-name.webp) | [![Установленный пакет](media/orbita-dec26-69-apk-github-installed.webp)](media/orbita-dec26-69-apk-github-installed.webp) |

26 декабря 2026 года браузер Orbita Phone самостоятельно скачал
[Hello World Self-Aware 1.1.0](apk-release.md) из публичного релиза.
После перенаправления с `github.com` на `release-assets.githubusercontent.com`
карточка сохранила имя `HelloWorldSelfAware-1.1.0-android.apk`.
На диске система выбрала своё имя `Загрузки/Orbita-1.apk`. Только после
проверки подписи v2 и нажатия **Установить** появился файл
`Android/com.appliberated.helloworldselfaware.apk`. Обе копии точно совпали
с контрольными 120 512 байтами релиза.

В QEMU x86-64 использовалась отдельная тестовая сборка 69rb с доверенным
сертификатом сетевого прокси стенда и списком из двух разрешённых узлов.
Этот сертификат не входит в обычную сборку. Приложение на сетевом образе
не запускалось. Проверка `X86_64_APK_GITHUB_HTTPS_PASS` завершилась на
карточке установленного пакета.

<a id="dec26-pe-wizard"></a>

### Диалог Windows меняет страницы по командам пользователя

| Список компонентов, макет 104 | Каталог, макет 103 | Выход после Cancel |
| --- | --- | --- |
| [![Шаблон со списком в NSIS](media/orbita-dec26-69-wizard-list.webp)](media/orbita-dec26-69-wizard-list.webp) | [![Шаблон поля и кнопки в NSIS](media/orbita-dec26-69-wizard-directory.webp)](media/orbita-dec26-69-wizard-directory.webp) | [![Код 0 за 662 шага](media/orbita-dec26-69-wizard-exit.webp)](media/orbita-dec26-69-wizard-exit.webp) |

26 декабря 2026 года, сборка 69qa. QEMU TCG, 2 vCPU, 768 МиБ,
GOP 1920 × 1080, масштаб 1, сеть выключена. [Программа просмотра
интерфейсов NSIS](compat.md#проверка-на-программе-nsis) собрана из
исходных файлов проекта с точкой входа на Rust. Её оконная процедура
получает нажатия Next, Back и Cancel и выбирает страницу. Содержимое
шаблонов доступно для просмотра. Установка через NSIS пока не
поддерживается. [Проверка](../scripts/qemu-compat-window.py) сравнивает
номер страницы, изменение области предпросмотра и результат выполнения.

<a id="dec26-pypi-context"></a>

### Контекстное меню на живой странице PyPI

| Действие | Меню открыто | После закрытия |
| --- | --- | --- |
| Правая кнопка, ПК | [![Меню ссылок, ПК](media/orbita-dec26-69-pypi-pc-menu.webp)](media/orbita-dec26-69-pypi-pc-menu.webp) | [![Страница на ПК](media/orbita-dec26-69-pypi-pc-new.webp)](media/orbita-dec26-69-pypi-pc-new.webp) |
| Удержание, телефон | [![Меню ссылок, телефон](media/orbita-dec26-69-pypi-phone-menu.webp)](media/orbita-dec26-69-pypi-phone-menu.webp) | [![Страница на телефоне](media/orbita-dec26-69-pypi-phone-new.webp)](media/orbita-dec26-69-pypi-phone-new.webp) |

[Измерения и условия теста](browser-performance.md#контроль-открытой-страницы-в-госте).
В каждом госте начальные сценарии завершились без ошибок. Прокси отклонил
10 из 23 запросов, в том числе сторонние изображения.

<a id="dec26-apk-adaptive"></a>

### Адаптивный значок DocumentsUI Shortcut

| Рабочий стол | Карточка приложения |
| --- | --- |
| [![Ярлык с папкой](media/orbita-dec26-69-apk-adaptive-launcher.webp)](media/orbita-dec26-69-apk-adaptive-launcher.webp) | [![Карточка с папкой](media/orbita-dec26-69-apk-adaptive-review.webp)](media/orbita-dec26-69-apk-adaptive-review.webp) |

В повторном прогоне на 69p в обоих местах видна синяя иконка из ресурсов
самого APK. Метка APK в правом нижнем углу отличает ярлык Android от
встроенного Проводника в доке. После запуска вторая проверка завершилась
`X86_64_APK_DOCUMENTS_CONTRACT_PASS`. При попиксельном сравнении кадров
Проводника все отличия остались внутри строки состояния, на высоте
от 16 до 33 пикселей включительно.

<a id="dec26-apk-documents"></a>

### DocumentsUI Shortcut 1.0.8 открывает Проводник

| Установленный APK | Подтверждение пользователя | Домашняя папка |
| --- | --- | --- |
| [![Проверенная подпись](media/orbita-dec26-69-apk-documents-review.webp)](media/orbita-dec26-69-apk-documents-review.webp) | [![Выбор пользователя](media/orbita-dec26-69-apk-documents-permission.webp)](media/orbita-dec26-69-apk-documents-permission.webp) | [![Проводник](media/orbita-dec26-69-apk-documents-files.webp)](media/orbita-dec26-69-apk-documents-files.webp) |

26 декабря 2026 года на телефоне 69o в QEMU x86-64 браузер получил
152 813 байт оригинального выпуска. Проверены подписи Android v2/v3
на хосте и v2 в самом госте. После установки виртуальный телефон
запустили повторно с тем же диском без сетевого адаптера. Код DEX
вызвал DocumentsContract. После отдельного нажатия **Открыть**
появился системный Проводник Orbita. Сравнение двух кадров 480 × 1040
с прямым запуском из дока выявило различия только в строке состояния
с часами и индикатором сети. Копии APK в загрузках и каталоге приложений
побайтно совпали с исходным файлом. Получены `DOCUMENTS_SIGNATURE_V2_V3_PASS`
и `X86_64_APK_DOCUMENTS_CONTRACT_PASS`.

<a id="dec26-pe-launcher"></a>

### Загрузчик W64DevKit обрабатывает отказ запуска оболочки

| Диалог оригинального загрузчика | Результат после нажатия OK |
| --- | --- |
| [![Сообщение W64DevKit об ошибке запуска оболочки](media/orbita-dec26-69-launcher.webp)](media/orbita-dec26-69-launcher.webp) | [![Выход с кодом 2 за 5136 шагов](media/orbita-dec26-69-launcher-exit.webp)](media/orbita-dec26-69-launcher-exit.webp) |

26 декабря 2026 года, сборка 69md. QEMU TCG, 2 vCPU, 768 МиБ, GOP
1920 × 1080, масштаб 1. Сам [загрузчик 2.12.1](compat.md#окно-исходного-загрузчика-w64devkit)
запрашивает диалог `USER32` после отказа `CreateProcessW`. Проверена
обработка ошибки, запуск `bin/sh.exe` ещё недоступен. [Сценарий](../scripts/qemu-compat-window.py)
работает без сети с проверкой SHA-256 входного файла.

<a id="dec26-apk-catalog"></a>

### Результат в гостевой системе

| Системный запрос | Собственная запись | Второй установленный APK |
| --- | --- | --- |
| [![Согласие](media/orbita-dec26-69-apk-catalog-permission.webp)](media/orbita-dec26-69-apk-catalog-permission.webp) | [![Catalog](media/orbita-dec26-69-apk-catalog-owner.webp)](media/orbita-dec26-69-apk-catalog-owner.webp) | [![Hello World Self-Aware](media/orbita-dec26-69-apk-catalog-other.webp)](media/orbita-dec26-69-apk-catalog-other.webp) |

26 декабря 2026 года на телефоне 69n в QEMU x86-64 после
подтверждения Catalog увидел две записи. Кнопка переключила
`dev.orbita.catalog` версии 1.0 на `com.appliberated.helloworldselfaware`
версии 1.1.0 и обратно. Для второго приложения в этом прогоне
вместо локализованного названия выведен ID. Сценарий сравнил байты
установленных APK с исходными файлами и проверил, что браузер
выполнил единственный запрос `/catalog.apk`. Получен
`X86_64_APK_PACKAGE_MANAGER_PASS`.

<a id="dec26-webm"></a>

### WebM по прямой ссылке в интернете

[Контрольный ролик WPT](browser-performance.md#воспроизведение-webm)
из десяти секунд белого поля без звука. На телефоне в трёх кадрах
видны начало, движение шкалы и возврат к кнопке воспроизведения.

| До нажатия | Воспроизведение | Конец |
| --- | --- | --- |
| [![Начало](media/orbita-dec26-69-webm-phone-start.webp)](media/orbita-dec26-69-webm-phone-start.webp) | [![Воспроизведение](media/orbita-dec26-69-webm-phone.webp)](media/orbita-dec26-69-webm-phone.webp) | [![Конец](media/orbita-dec26-69-webm-phone-end.webp)](media/orbita-dec26-69-webm-phone-end.webp) |

[![Воспроизведение той же ссылки на компьютере](media/orbita-dec26-69-webm-pc.webp)](media/orbita-dec26-69-webm-pc.webp)

<a id="dec26-pe-dialog"></a>

### Кнопки Orbita передают ответ программе Windows

| Окно программы | После нажатия OK |
| --- | --- |
| [![Запрос тестового PE32+](media/orbita-dec26-69-dialog.webp)](media/orbita-dec26-69-dialog.webp) | [![Возврат в приложение после OK](media/orbita-dec26-69-dialog-ok.webp)](media/orbita-dec26-69-dialog-ok.webp) |

Сборка 69m от 26 декабря 2026 года. QEMU TCG, 2 vCPU, 768 МиБ,
программный GOP 1920 × 1080, масштаб 1. Диалог создаёт вызов
[`MessageBoxW` в тестовой программе](../crates/orbita-compat/tests/examples/window.rs).
При нажатии OK программа завершилась с кодом 0 и вывела `6 x 7 = 42`.
Проверена и ветвь «Отмена» с кодом 2. Оба результата скопированы
в терминал и побайтно сверены с данными на временном диске.
[Сценарий](../scripts/qemu-compat-window.py) не подключает сеть.

<a id="jan02-pe-dialog"></a>

### 2 января 2027 · Два вопроса в одном процессе Windows

| Выбор полного отчёта | Решение о повторной проверке |
| --- | --- |
| [![Первый вопрос system.exe с кнопками Нет и Да](media/orbita-jan02-win-detail.webp)](media/orbita-jan02-win-detail.webp) | [![Повторить проверку памяти или отменить её](media/orbita-jan02-win-retry.webp)](media/orbita-jan02-win-retry.webp) |

Оба снимка получены в одном запуске [system.exe](../crates/orbita-compat/tests/examples/system.c)
из «Файлов». В первом окне программа вызывает `MessageBoxA`. Пользователь
выбирает «Да», и в следующем окне `MessageBoxW` программа сообщает,
что покажет полный отчёт. После «Повторить» она проверяет память ещё раз.
Для обеих пауз журнал ядра сохранил один PID и по 12 288 байт данных.

[Сценарий](../scripts/qemu-win-system.py) с `--cpus 1 --questions yes-retry`
получил из OrbitaFS 228 байт с ответами 6 и 4 и двумя проверками.
При новом запуске того же файла с `--questions no-cancel` программа
вернула ответы 7 и 2. Краткий отчёт занял 158 байт, проверка была одна.
Оба раза код завершения равен 0, байты программы не изменились.

Ядро `77d69992`, PE32+, QEMU q35 с TCG, один vCPU, 768 МиБ,
стандартный VGA, программный вывод через UEFI GOP 1920×1080,
масштаб интерфейса 100 %. Ввод через virtio-tablet, сеть отключена.
Кадры QMP сохранены в WebP без изменения размеров.

<a id="dec26-apk-preview"></a>

### Изображение в гостевой системе

| `ImageView.setImageURI` | `BitmapFactory.decodeStream` и `Bitmap.getPixel` |
| --- | --- |
| [![Фото из URI](media/orbita-dec26-69-apk-preview-uri.webp)](media/orbita-dec26-69-apk-preview-uri.webp) | [![Размер и канал R](media/orbita-dec26-69-apk-preview-bitmap.webp)](media/orbita-dec26-69-apk-preview-bitmap.webp) |

26 декабря 2026 года на телефоне 69m в QEMU x86-64 через браузер
установлен `Preview.apk`. Оба пути показали `Glacier.png` на экране
480 × 1040. Для каждого кадра сценарий сравнил с оригиналом
область фото 341 × 192 пикселя. Наибольшая из средних абсолютных
ошибок трёх цветовых каналов составила 0,35 по шкале 0–255.
Второй путь вывел в Activity исходное разрешение **960 × 540**
и красный канал **R 4**. Получены `X86_64_APK_BITMAP_FACTORY_PASS`
и `X86_64_APK_GET_CONTENT_PASS`.

<a id="dec26-web-download"></a>

### От веб-загрузки к сохранённому файлу

[Два гостя с доступом к сети](browser-performance.md#файл-из-публичного-репозитория)
скачали с `files.pythonhosted.org` одну и ту же сборку pip 25.3.
После проверки файла на диске тест нажал «Открыть папку».

| В браузере на ПК | Проводник на ПК |
| --- | --- |
| [![Завершённая загрузка и уведомление](media/orbita-dec26-69-download-pc.webp)](media/orbita-dec26-69-download-pc.webp) | [![Файл в папке загрузок ПК](media/orbita-dec26-69-download-pc-folder.webp)](media/orbita-dec26-69-download-pc-folder.webp) |

| В браузере на телефоне | Проводник на телефоне |
| --- | --- |
| [![Сохранённый файл на телефоне](media/orbita-dec26-69-download-phone.webp)](media/orbita-dec26-69-download-phone.webp) | [![Файл в загрузках телефона](media/orbita-dec26-69-download-phone-folder.webp)](media/orbita-dec26-69-download-phone-folder.webp) |

<a id="dec26-apk-content"></a>

### Фотография и видео в гостевой системе

| Выбор фото | Подтверждение | Чтение PNG | Чтение AVI |
| --- | --- | --- | --- |
| [![Фотографии](media/orbita-dec26-69-apk-content-picker.webp)](media/orbita-dec26-69-apk-content-picker.webp) | [![Имя файла и получатель](media/orbita-dec26-69-apk-content-confirm.webp)](media/orbita-dec26-69-apk-content-confirm.webp) | [![Первые байты PNG](media/orbita-dec26-69-apk-content-photo.webp)](media/orbita-dec26-69-apk-content-photo.webp) | [![Первые байты AVI](media/orbita-dec26-69-apk-content-movie.webp)](media/orbita-dec26-69-apk-content-movie.webp) |

26 декабря 2026 года на телефоне 69l в QEMU x86-64 проверена
установка `Attachment.apk` из браузера. Первая попытка вернула
[«Выбор отменён»](media/orbita-dec26-69-apk-content-cancelled.webp).
Затем пользовательские подтверждения позволили DEX прочитать
`Glacier.png` размером 170 438 байт и `Spiral.avi` размером
134 046 байт. Размеры и первые четыре байта в Activity совпали
с источниками. Проверка исходных файлов на диске после обоих
действий дала побайтовое совпадение. Получен `X86_64_APK_GET_CONTENT_PASS`.

<a id="dec26-apk-keys"></a>

### Проверка в гостевой системе

| Стрелка вправо | Стрелка вверх | Enter |
| --- | --- | --- |
| [![Первое нажатие, код 22](media/orbita-dec26-69-apk-pad-right.webp)](media/orbita-dec26-69-apk-pad-right.webp) | [![Второе нажатие, код 19](media/orbita-dec26-69-apk-pad-up.webp)](media/orbita-dec26-69-apk-pad-up.webp) | [![Третье нажатие, код 66](media/orbita-dec26-69-apk-pad-enter.webp)](media/orbita-dec26-69-apk-pad-enter.webp) |

26 декабря 2026 года телефон 69k в QEMU x86-64 скачал через
браузер и установил `Pad.apk` размером 8 396 байт. Между двумя
стрелками сценарий нажал `Q`. Область ответа осталась неизменной.
После отпускания Enter счётчик показал три нажатия. Получены
`X86_64_APK_WEB_PASS` и `X86_64_APK_KEYS_PASS`.

<a id="dec26-apk-camera"></a>

### Из видоискателя в Android Activity

| Запрос доступа | Проверка кадра | ImageView в APK |
| --- | --- | --- |
| [![Доступ к камере](media/orbita-dec26-69-apk-camera-permission.webp)](media/orbita-dec26-69-apk-camera-permission.webp) | [![Подтверждение одной миниатюры](media/orbita-dec26-69-apk-camera-confirm.webp)](media/orbita-dec26-69-apk-camera-confirm.webp) | [![Снимок в приложении](media/orbita-dec26-69-apk-camera-result.webp)](media/orbita-dec26-69-apk-camera-result.webp) |

26 декабря 2026 года, сборка 69j, QEMU x86-64, два vCPU, 480×1040.
В браузере гостя скачан и установлен тестовый APK размером 12 557 байт.
До выдачи согласия, в том числе [после отказа](media/orbita-dec26-69-apk-camera-denied.webp),
VirtIO-датчик не получил ни одного запроса. После разрешения и до
остановки видоискателя поступило 275 запросов. После нажатия «Снять»
новых запросов не было. Число запросов зависит от длительности просмотра.

Сценарий сравнил область фото с известным JPEG из Spiral. По каждому
цветовому каналу вычислена средняя абсолютная разница. Максимум из
трёх значений равен 0,40 при подтверждении и 0,65 в Activity по
шкале от 0 до 255. В журнале получен `X86_64_APK_CAMERA_PASS`.

<a id="dec26-pe64"></a>

### Две утилиты Windows в терминале Orbita

| Преобразование данных | Сведения о пакете |
| --- | --- |
| [![xxd.exe кодирует данные и восстанавливает строку](media/orbita-dec26-69-xxd.webp)](media/orbita-dec26-69-xxd.webp) | [![pkg-config.exe показывает свою версию и путь поиска](media/orbita-dec26-69-config.webp)](media/orbita-dec26-69-config.webp) |

Сборки 69id и 69jd от 26 декабря 2026 года. QEMU TCG x86-64, 2 vCPU,
768 МиБ, программный GOP 1920 × 1080, масштаб 1. В [сценарии
проверки](../scripts/qemu-compat-upstream.py) выполнены два исходных
PE32+ из W64DevKit 2.12.1. `xxd.exe` получил 27 байт через stdin,
выдал четыре строки шестнадцатеричных цифр и отдельно восстановил
`Orbita · Windows`. `pkg-config.exe` сообщил версию 0.35.0 и путь
поиска в виртуальном окружении. Результаты прочитаны с тестового
диска. Повторные интерактивные вызовы завершились с ожидаемыми
кодами. [Границы адаптера Windows](compat.md#abi-windows) включают
проверки исполнения, памяти и доступа к данным.

<a id="dec26-editor-share"></a>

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

<a id="dec26-apk-ec"></a>

### Проверка ECDSA на телефоне

| Сертификат P-256 | Выбор остановки |
| --- | --- |
| [![Проверка сертификата](media/orbita-dec26-69-apk-ec-review.webp)](media/orbita-dec26-69-apk-ec-review.webp) | [![Сохранённая остановка](media/orbita-dec26-69-apk-ec-choice.webp)](media/orbita-dec26-69-apk-ec-choice.webp) |

Сборка 69h от 26 декабря 2026 года, QEMU x86-64, 2 vCPU, 480×1040.
В прогоне `python3 scripts/qemu-apk-web.py --ecdsa` гостевой браузер
скачал `Transit-EC.apk` с локального HTTP-сервера. Обе копии по 12 557
байт совпали с подписанным оригиналом. После проверки подписи в самой
ОС и явной установки запущенная Activity сохранила выбор «Marina»
в своих настройках на диске OrbitaFS. Пройдены `X86_64_APK_WEB_PASS`
и `X86_64_APK_ECDSA_PASS`.

<a id="dec26-browser-css"></a>

## 26 декабря 2026 года · Резервная страница PyPI

| ПК | Телефон |
|---|---|
| ![Заголовок Requests и ссылки на ПК](media/orbita-dec26-desktop-browser-css.webp) | ![Пиктограммы и навигация на телефоне](media/orbita-dec26-phone-browser-css.webp) |

`scripts/qemu-web.py --pypi` загружает настоящие HTML и CSS страницы
Requests через временный HTTP-сервер. На втором снимке добавлен `--phone`.
В обоих гостях отключены скрипты и изображения. Жёлтое предупреждение
приходит из разметки `noscript` сайта.

<a id="dec26-apk-web"></a>

### Android WebView в госте

| QRMan, внешний адрес | Open Web, локальная страница | Ответ Android |
| --- | --- | --- |
| [![Адрес QRMan](media/orbita-dec26-69-apk-qrman.webp)](media/orbita-dec26-69-apk-qrman.webp) | [![Страница в мобильном приложении](media/orbita-dec26-69-apk-web-surface.webp)](media/orbita-dec26-69-apk-web-surface.webp) | [![Сообщение Activity](media/orbita-dec26-69-apk-web-callback.webp)](media/orbita-dec26-69-apk-web-callback.webp) |

Сборка 69g от 26 декабря 2026 года, QEMU x86-64, 2 vCPU, 480×1040.
[Два гостевых прогона](apk-webview.md). QRMan получил отказ при запросе
доступа к внешнему сайту. В Open Web JavaScript запросил ответ локального
сервера, после чего DEX добавил префикс «Android · » и показал Toast.

<a id="dec26-apk-share"></a>

<a id="copytext-arm-426"></a>
### CopyText и сохранение ответа на ARM64

Orbita Phone, QEMU virt aarch64, 384 МиБ, два процессора, VirtIO GPU
BGRA8888, 480×1040, один пиксель кадра на пиксель снимка. После перезапуска
без сетевого адаптера редактор отправил выделенную строку в CopyText 1.0.
После явного копирования ответа и вставки в пустой документ проверены
все девять байтов файла на системном томе.

[![Уведомление о сохранении документа и строка из буфера](media/arm64-copytext-426.png)](media/arm64-copytext-426.png)

[Команда повторной проверки ARM64](apk-share.md#copytext-arm64).

<a id="copytext-cold-422"></a>
### CopyText без отдельного ярлыка

Повторная проверка в Orbita Phone x86-64, QEMU TCG, два процессора,
VirtIO 2D 480×1040. Карточка указывает получателя `SEND · text/plain`.
После установки и выключения сети система перезагружена с тем же диском.
Текст из редактора прошёл через обработчик APK. Копирование в системный
буфер потребовало отдельного подтверждения, затем текст появился в
пустом документе.

| Карточка APK | Ответ получателя | Вставка в редактор |
| --- | --- | --- |
| ![Класс MainActivity, роль SEND](media/copytext-role-422.png) | ![Ответ до обмена с буфером](media/copytext-reply-422.png) | ![Текст из буфера в редакторе](media/copytext-pasted-422.png) |

В сборке 69f Orbita Phone проверено подлинное приложение
[CopyText 1.0](https://github.com/AbdurazaaqMohammed/CopyText/releases/tag/1.0).
Оно не объявляет экран для запуска из меню. После установки в карточке
доступна кнопка **Поделиться…**. Введите строку, нажмите **Отправить**.
Только тогда срабатывает Android `ACTION_SEND`. Результат можно отклонить
или перенести в системный буфер отдельной кнопкой **Скопировать**.

| Подпись и фильтр | Результат DEX | Проверка вставки |
| --- | --- | --- |
| [![CopyText в установщике](media/orbita-dec26-69-apk-copy-review.webp)](media/orbita-dec26-69-apk-copy-review.webp) | [![Ответ CopyText](media/orbita-dec26-69-apk-copy-reply.webp)](media/orbita-dec26-69-apk-copy-reply.webp) | [![Проверка через Ctrl+V](media/orbita-dec26-69-apk-copy-paste.webp)](media/orbita-dec26-69-apk-copy-paste.webp) |

Сборка 69f, 26 декабря 2026 года. QEMU x86-64, 2 vCPU, программная
отрисовка, virtio-2d, 480×1040. [Проверка](apk-share.md) сверяет байты
с оригиналом APK и повторную вставку текста в том же госте.

<a id="dec26-scope"></a>

## 26 декабря 2026 года · Инспектор JavaScript в точке остановки

| ПК | Телефон |
|---|---|
| ![Активная функция, аргументы и результат](media/orbita-dec26-desktop-browser-stack.webp) | ![Код и прокручиваемый стек под ним](media/orbita-dec26-phone-browser-stack.webp) |

Снимки QEMU x86_64 с 768 МиБ памяти. Оба гостя показывают вызов
`station` из `refresh`. На ПК видны все пять значений, в том числе
`metres = 6`. На телефоне список прокручивается. Шаги воспроизводит
`scripts/qemu-web.py --stack` с добавлением `--phone` для телефона.

<a id="dec26-pypi"></a>

## 26 декабря 2026 года · Страница Requests в браузере

| ПК | Телефон |
|---|---|
| ![Заголовок Requests в окне](media/orbita-dec26-desktop-browser-pypi.webp) | ![Страница с поиском и списком разделов](media/orbita-dec26-phone-browser-pypi.webp) |

Две сборки x86_64 в QEMU с 768 МиБ памяти. В каждом госте браузер
получил 338 492 байта HTML и 218 148 байт CSS от локального сервера
`scripts/qemu-web.py --pypi`. Для телефона добавлен `--phone`.
Сервер возвращает исходные файлы PyPI без переписывания вёрстки.
Отключён JavaScript, о чём сообщает сама страница. У встроенного
шрифта отсутствуют некоторые символы, видны лишние маркеры списка.

<a id="dec26-apk-update"></a>

### Подписанное обновление сохраняет заметку

| Jot 1.0 | Подтверждение 1 → 2 | Jot 2.0 |
| --- | --- | --- |
| [![Полный отпечаток сертификата](media/orbita-dec26-69-apk-verified.webp)](media/orbita-dec26-69-apk-verified.webp) | [![Тот же сертификат, новая версия](media/orbita-dec26-69-apk-upgrade.webp)](media/orbita-dec26-69-apk-upgrade.webp) | [![Сохранённая заметка в обновлённой программе](media/orbita-dec26-69-apk-restored.webp)](media/orbita-dec26-69-apk-restored.webp) |

Сборка 69e, 26 декабря 2026 года. Orbita Phone, QEMU x86-64, 2 vCPU,
программная отрисовка, virtio-2d, 480×1040, масштаб 100%.
Между установками был холодный старт с тем же временным томом.
[Сценарий](apk-signatures.md) сверил оба APK и привязку настроек
к новой версии, затем открыл заметку «12 345» в Activity.

<a id="dec26-sdk-js"></a>

## 26 декабря 2026 года · Гостевой процесс SDK Browser

![JavaScript новой страницы вычислил длину пути и обновил DOM](media/orbita-dec26-sdk-runtime.webp)

Кадр QMP с ПК в QEMU TCG, четыре vCPU, 768 МиБ и GOP 1920 × 1080.
Запущен пакет `browser.orbpkg`. Карточку обновляет сценарий второго
документа после перехода клавишами Tab и Enter. Сценарий также проверяет,
что изменения прототипа из предыдущей страницы не сохранились.

<a id="dec26-theatre"></a>

## 26 декабря 2026 года · Полноэкранное видео в браузере

| До нажатия | После нажатия |
|---|---|
| ![Страница с роликом в окне](media/orbita-dec26-desktop-theatre-inline.webp) | ![Источник и выход с ПК](media/orbita-dec26-desktop-theatre-fullscreen.webp) |
| ![Страница с роликом на телефоне](media/orbita-dec26-phone-theatre-inline.webp) | ![Выход движением вниз на телефоне](media/orbita-dec26-phone-theatre-fullscreen.webp) |

Снимки QMP с двух гостевых сборок x86_64 в QEMU TCG, четыре vCPU,
768 МиБ. На ПК используется GOP 1920 × 1080, на телефоне virtio-vga
480 × 1040. В кадре исходный ролик 192 × 108. Поля вокруг видео
сохраняют пропорции в портретном режиме. Для повтора используется
`scripts/qemu-web.py --theatre` с добавлением `--phone` для телефона.

<a id="dec26-sources"></a>

## 26 декабря 2026 года · Остановка программы страницы

| ПК, экран 1920 × 1080 | Телефон, экран 480 × 1040 |
|---|---|
| ![Точка останова в боковой панели](media/orbita-dec26-desktop-browser-debug.webp) | ![Выполнение приостановлено под страницей](media/orbita-dec26-phone-browser-debug.webp) |

На обоих снимках синий маркер отмечает четвёртую строку `gauge.js`.
Значение уровня воды ещё не вычислено. После продолжения на странице
появляется 6 м, а сервер получает `GET /reading/6`. Снимки получены
в QEMU TCG через QMP с двух гостевых сборок x86_64 на четырёх vCPU
и 768 МиБ памяти. На ПК использован GOP, в портретном профиле virtio-vga.
Для повтора к `scripts/qemu-web.py --sources` на телефоне добавьте `--phone`.

<a id="dec26-apk-links"></a>

## 26 декабря 2026 года · Android-приложение запрашивает загрузку другого APK

В Links пользователь отменяет переход по первой ссылке, вводит локальный
адрес и разрешает открыть его в браузере. Второй APK сохранён отдельно.
После подтверждения установки на новом рабочем столе появляются оба
ярлыка. Долгое нажатие во втором приложении вызывает сообщение DEX.

| Ссылка до подтверждения | Установка второго APK | После холодного старта | Долгое нажатие в приложении |
| --- | --- | --- | --- |
| [![Адрес и запрашивающий пакет](media/orbita-dec26-69-apk-intent.webp)](media/orbita-dec26-69-apk-intent.webp) | [![Карточка Hello World](media/orbita-dec26-69-apk-second.webp)](media/orbita-dec26-69-apk-second.webp) | [![Оба ярлыка](media/orbita-dec26-69-apk-shortcuts.webp)](media/orbita-dec26-69-apk-shortcuts.webp) | [![Копирование в буфер приложения](media/orbita-dec26-69-apk-dex.webp)](media/orbita-dec26-69-apk-dex.webp) |

[Проверка по касаниям](../scripts/qemu-apk-web.py) с `--links --link-frames`
прошла 26 декабря 2026 года в QEMU x86-64, 2 vCPU, образ телефона 69b,
программный рендеринг и virtio-2d, 480×1040 при масштабе 100%.
У второго запуска нет сетевого устройства. Оригинальный выпуск
[Hello World Self-Aware 1.1.0](apk-release.md) сверён на хосте по подписи
и SHA-256. Проверены сохранённые байты двух APK на временном диске.
[Данные 30 захватов QMP](apk-links.md#измерение-движения) описывают
движение карточки под нагрузкой эмулятора.

### Переход из запущенного APK к загрузке через TLS 1.3

| Явное разрешение в Links | Браузер перед сохранением |
| --- | --- |
| [![Проверенный адрес](media/orbita-dec26-69-apk-tls.webp)](media/orbita-dec26-69-apk-tls.webp) | [![Предложение загрузки](media/orbita-dec26-69-apk-tls-offer.webp)](media/orbita-dec26-69-apk-tls-offer.webp) |

QEMU x86-64, 2 vCPU, отдельный тестовый образ телефона 69b, virtio-2d
с программной отрисовкой, 480×1040, масштаб 100%.
[Тест](apk-links.md#загрузка-в-госте-через-tls-13) проверяет трафик
с одноразовым CA на loopback хоста. После установки второй APK
запускается в госте без сети.

### Что мешает установке двух магазинов Android

| Droid-ify 0.7.9 | Neo Store 1.3.3 |
| --- | --- |
| [![Карточка Droid-ify](media/orbita-dec26-69-apk-droidify.webp)](media/orbita-dec26-69-apk-droidify.webp) | [![Карточка Neo Store](media/orbita-dec26-69-apk-neostore.webp)](media/orbita-dec26-69-apk-neostore.webp) |

В двух [сценариях QEMU](apk-stores.md#тест-в-orbita-phone)
на телефоне 69c с временными дисками браузер загрузил оригиналы APK с
локального HTTP-сервера. Установщик распознал требования к нативным
библиотекам и заблокировал установку. Подписи на этом этапе сверялись
на хосте. Приложения не запускались. 26 декабря 2026 года, x86-64,
2 vCPU, программная отрисовка, virtio-2d, 480×1040, масштаб 100%.

<a id="dec26-network"></a>

## 26 декабря 2026 года · Сеть в инструментах разработчика

| ПК, экран 1920 × 1080 | Телефон, экран 480 × 1040 |
|---|---|
| ![Журнал рядом с сайтом](media/orbita-dec26-desktop-browser-network.webp) | ![Журнал под страницей](media/orbita-dec26-phone-browser-network.webp) |

Снимки получены через QMP с двух гостевых сборок x86_64 в QEMU TCG
на четырёх vCPU с 768 МиБ памяти. На ПК использован GOP, в портретном
профиле virtio-vga. Команда `scripts/qemu-web.py --journal` запускает
локальный HTTP-сервер. В телефоне добавлен флаг `--phone`. Прогноз ветра
на странице приходит из JSON, запрос приливов получает предусмотренный
сценарием ответ 404. В панели видны четыре обращения гостевого браузера.

<a id="vm-compute"></a>

## 24 декабря 2026 года · Интерфейс ПК и телефона через Vulkan в Orbita VM

| Телефон | Переход в браузер | Центр управления |
| --- | --- | --- |
| [![Домашний экран](media/orbita-dec24-68-vm-phone.webp)](media/orbita-dec24-68-vm-phone.webp) | [![Новая вкладка](media/orbita-dec24-68-vm-browser.webp)](media/orbita-dec24-68-vm-browser.webp) | [![Регуляторы звука и яркости](media/orbita-dec24-68-vm-controls.webp)](media/orbita-dec24-68-vm-controls.webp) |

[![Растягивание рабочего стола до 1217×723](media/orbita-dec24-68-vm-edge.webp)](media/orbita-dec24-68-vm-edge.webp)

[Оконная проверка](../scripts/vm-window.py) в Xvfb и xfwm4 на Linux,
масштаб 100 %, программный x86-64 и Mesa lavapipe. У телефона размер
содержимого 480×1040. В этом запуске батарея и SIM не подключались.
У рабочего стола после перетаскивания края ширина 1217 пикселей, шаг
строки Vulkan 5120 байт. Захваченные кадры окна сохранены без изменения
RGB. Хост принял четыре слоя начального рабочего стола и два слоя
телефона. Ядро подтвердило `vm-vulkan` в обоих запусках.

<a id="direct-vm-modes"></a>

## 24 декабря 2026 года · Заголовок и разрешение Orbita VM

| Исходное окно 1288×840 | Наведение на закрытие |
| --- | --- |
| [![Рабочий стол 1280×800](media/orbita-dec24-67-vm-native.webp)](media/orbita-dec24-67-vm-native.webp) | [![Подсветка закрытия](media/orbita-dec24-67-vm-hover.webp)](media/orbita-dec24-67-vm-hover.webp) |
| [![Развёрнуто, гость 1920×1044](media/orbita-dec24-67-vm-maximized.webp)](media/orbita-dec24-67-vm-maximized.webp) | [![Полный экран 1920×1080](media/orbita-dec24-67-vm-fullscreen.webp)](media/orbita-dec24-67-vm-fullscreen.webp) |

[Перетаскивание за угол](media/orbita-dec24-67-vm-corner.webp) уменьшило
клиентскую область до 1190×723. В тесте проверены сообщение ядра, размеры
новой текстуры и надпись в заголовке. В полном экране отрисовывается
только рабочий стол. В [сценарии X11](../scripts/vm-window.py) на Linux
использованы Xvfb, xfwm4, программный x86-64 и wgpu/Vulkan на Mesa
lavapipe, монитор 1920×1080, масштаб 100 %. Снимки окна в WebP
совпадают с RGB оригиналов. Быстродействие физического GPU не измерялось.

## 24 декабря 2026 года · Настройка скорости видео

[![Меню со скоростью 1,25× и сохранением высоты звука](media/orbita-dec24-67k-video-pitch.webp)](media/orbita-dec24-67k-video-pitch.webp)

Кадр гостя ПК в QEMU с разрешением 1920×1080. [Проверка видеоплеера](../scripts/qemu-media.py)
нажала `S` и `End` после выбора скорости 1,25×. Подпись последнего
пункта остаётся на месте при переключении галочки. Файл WebP без потерь
совпадает с исходным снимком по каждому пикселю.

## 24 декабря 2026 года · Загрузка сайта и диагностика DNS

### Браузер и сеть в QEMU

| До исправления | После исправления |
| --- | --- |
| [![Потеря пакета прерывает загрузку](media/orbita-dec24-dns-before.webp)](media/orbita-dec24-dns-before.webp) | [![Сайт lake.test после повтора и DNS по TCP](media/orbita-dec24-dns-after.webp)](media/orbita-dec24-dns-after.webp) |
| [![Без адаптера сообщалось об отсутствии DNS](media/orbita-dec24-dns-no-nic-before.webp)](media/orbita-dec24-dns-no-nic-before.webp) | [![Браузер обнаружил отсутствие сетевой карты](media/orbita-dec24-dns-no-nic-after.webp)](media/orbita-dec24-dns-no-nic-after.webp) |

В первой строке [тот же сценарий](browser-dns.md) с потерей первого
UDP-пакета, сменой регистра, CNAME, отказом EDNS и ответом по TCP.
После исправления гость загрузил страницу, выполнил скрипт и отправил
запрос по нажатию на «Save walk». Во второй строке сетевая карта
отключена при запуске. Снимки сделаны через QMP при 1920×1080.
Сравнение WebP с исходными PPM дало ноль отличающихся пикселей.

В [телефонном режиме](media/orbita-dec24-dns-phone.webp) та же страница
загрузилась по имени через адресную строку. В журнале HTTP подтверждены
обращения к странице, обработчику загрузки и обработчику кнопки.

### Видео Plyr поверх страницы

| ПК · UEFI GOP 1920×1080 | Телефон · virtio-2d 480×1040 |
| --- | --- |
| [![Мини-плеер в окне](media/orbita-dec24-67-pip-pc.webp)](media/orbita-dec24-67-pip-pc.webp) | [<img src="media/orbita-dec24-67-pip-phone.webp" width="216" alt="Мини-плеер над адресной строкой">](media/orbita-dec24-67-pip-phone.webp) |

Снимки гостей x86-64 в QEMU TCG, программный рендер, масштаб 100%.
[Проверка Plyr](../scripts/qemu-web-player.py) с ключом `--pip`
на локальной странице проверила выход контрольного кадра за исходную
область и возврат по Esc. На телефоне после включения звука датчик
повернул экран в 1040×480. Кадры 6 и 11 совпали с эталоном в пределах
допуска, последний кадр сохранился при возврате в портретный режим.
Оба WebP сохранены без потерь, отличие от исходных PPM равно нулю.

## 24 декабря 2026 года · Положение кнопок, иконки и управление связью

### Управление развёрнутым окном

| Дублирование до исправления | Один набор в верхней панели |
| --- | --- |
| [![Две группы кнопок](media/orbita-dec24-67-controls-before-max.webp)](media/orbita-dec24-67-controls-before-max.webp) | [![Одна группа кнопок](media/orbita-dec24-67-controls-after-dark-max.webp)](media/orbita-dec24-67-controls-after-dark-max.webp) |
| [![Наведение на закрытие](media/orbita-dec24-67-controls-after-light-hover.webp)](media/orbita-dec24-67-controls-after-light-hover.webp) | [![Панель внизу](media/orbita-dec24-67-controls-after-dark-bottom.webp)](media/orbita-dec24-67-controls-after-dark-bottom.webp) |

Внизу слева подсветка кнопки закрытия в светлой теме. Справа кнопки
остаются в окне при нижней панели. Все четыре изображения получены
на хосте через штатный `SoftRenderer` из
[примера](../crates/orbita-ui/examples/window_controls.rs) при 1280×800
и масштабе 100 %. Сравнение исходных PNG и WebP дало 0 отличающихся
пикселей. Правила размещения и переходов описаны в
[настройках оболочки](shell-design.md).

### Иконки телефона в двух темах

| Тёмная | Тёмная прозрачная | Светлая | Светлая прозрачная |
| --- | --- | --- | --- |
| [![Тёмный экран](media/orbita-dec24-67-dark-phone.webp)](media/orbita-dec24-67-dark-phone.webp) | [![Прозрачные иконки](media/orbita-dec24-67-dark-phone-clear.webp)](media/orbita-dec24-67-dark-phone-clear.webp) | [![Светлый экран](media/orbita-dec24-67-light-phone.webp)](media/orbita-dec24-67-light-phone.webp) | [![Светлые прозрачные иконки](media/orbita-dec24-67-light-phone-clear.webp)](media/orbita-dec24-67-light-phone-clear.webp) |

[Пример appearance](../crates/orbita-ui/examples/appearance.rs) отрисовал
тот же интерфейс на хосте через `SoftRenderer` при 480×1040 и масштабе 100%.
Входные данные одинаковы, профили модема и аккумулятора отключены.
Сохранено без потерь, сравнение WebP с PNG дало ноль расхождений.

### Переключатель авиарежима

| Сеть 4G | Авиарежим |
| --- | --- |
| [![Зарегистрирован модем](media/orbita-dec24-67-arm-devices.webp)](media/orbita-dec24-67-arm-devices.webp) | [![Отключена радиосвязь](media/orbita-dec24-67-arm-flight.webp)](media/orbita-dec24-67-arm-flight.webp) |

Оба кадра получены через QMP при проверке модема в QEMU ARM64 на
образе 66d. Разрешение VirtIO GPU 480×1040, масштаб 100 %, 384 МиБ
оперативной памяти, один vCPU. WebP сохранены без потери пикселей.

| Телефон повёрнут вправо | Авиарежим включён |
| --- | --- |
| [![Связь 4G в альбомном режиме](media/orbita-dec24-67-side-controls.webp)](media/orbita-dec24-67-side-controls.webp) | [![Авиарежим после поворота](media/orbita-dec24-67-side-flight.webp)](media/orbita-dec24-67-side-flight.webp) |

Вторая пара снята в QEMU ARM64 на том же образе с двумя vCPU.
Поворот в положение 1040×480 задан через виртуальный датчик.
Здесь пиксели QMP развернуты в ориентацию пользователя при масштабе
100 %. После обратного поворота RGB совпадает с исходным по байтам.

## 24 декабря 2026 года · Передача файла в приложение

### Передача PNG с телефона в открытое Android-приложение

В Проводнике удерживаем `Glacier.png` и выбираем Inspector.
Оболочка запрашивает согласие перед выдачей копии. Окно получателя
показывает результат проверки первых четырёх байт, длину и MIME.

| Выбор приложения | Разрешение на копию | Результат DEX |
| --- | --- | --- |
| [![Получатель](media/orbita-dec24-67-arm-recipient.webp)](media/orbita-dec24-67-arm-recipient.webp) | [![Подтверждение](media/orbita-dec24-67-arm-consent.webp)](media/orbita-dec24-67-arm-consent.webp) | [![Префикс PNG](media/orbita-dec24-67-arm-received.webp)](media/orbita-dec24-67-arm-received.webp) |

Три кадра QMP 480×1040 из ARM64-гостя с временным диском.
[Сценарий с OCR](../scripts/qemu-arm-share.py) использует
[Inspector из проекта](../crates/orbita-apk/tests/inspector/InspectorActivity.java).
[Доступ к каталогу остаётся закрытым](apk-drop.md#выбор-на-телефоне-и-пк).

### Перетащить PNG в работающее Android-приложение

В гостевой Orbita на x86-64 сначала открыты «Файлы» и Inspector.
Удержание подсвечивает область приёма. Отпускание открывает запрос.
После отмены приложение по-прежнему ожидает файл. Только повторная
передача с подтверждением возвращает в DEX тип, размер и префикс PNG.

[![Граница области приёма и файл под указателем](media/orbita-dec24-66-android-hover.webp)](media/orbita-dec24-66-android-hover.webp)
[![Проверка имени, типа, размера и получателя](media/orbita-dec24-66-android-approval.webp)](media/orbita-dec24-66-android-approval.webp)
[![Ответ Inspector после явного разрешения](media/orbita-dec24-66-android-received.webp)](media/orbita-dec24-66-android-received.webp)

Все три снимка получены через QMP с программной отрисовкой GOP
1920×1080. Тест использует временный диск, APK из исходников проекта
и штатные обои `Glacier.png`, без сетевого устройства. См.
[ограничения передачи](apk-drop.md) и [проверку](../scripts/qemu-android-drop.py).

<a id="native-vm-window"></a>

## 24 декабря 2026 года · Рабочий стол в собственном окне Orbita VM

| Рабочий стол | Терминал после `Ctrl+Alt+T` |
| --- | --- |
| [![Рабочий стол](media/native-vm-desktop.webp)](media/native-vm-desktop.webp) | [![Ответ на echo ok](media/native-vm-terminal.webp)](media/native-vm-terminal.webp) |

Оба снимка окна сделаны на X11 с нативным размером 1280×800.
В гостевую OS переданы нажатия клавиш и ввод `echo ok`. Здесь
использовались программный процессор и Vulkan llvmpipe.

<a id="native-vm-first"></a>

## 24 декабря 2026 года · Первая отрисовка в Orbita VM

![Заставка с логотипом Orbita в госте 800×600](media/orbita-vm-native-first.webp)

Снимок `--frame` [прямого запуска](vm.md) получен чтением текстуры Vulkan.
Сохранён в WebP без потерь, сравнение с PPM дало 0 отличающихся пикселей.

## 24 декабря 2026 года · Поиск, приложения и файлы

<a id="dec24-phone-search"></a>

### Как найти браузер на телефоне

| Открытие поиска | Ввод `brow` | Запуск из списка |
| --- | --- | --- |
| ![Список приложений и клавиатура](media/qemu-phone-search-open.webp) | ![Браузер по английскому запросу](media/qemu-phone-search-browser.webp) | ![Новая вкладка браузера](media/qemu-phone-search-launched.webp) |

Кадры сняты в QEMU x86-64 при 480×1040. [Сценарий](../scripts/qemu-mobile.py)
с ключом `--find` открывает поиск, вводит текст через экранную клавиатуру,
очищает поле, закрывает панель и запускает браузер после повторного
ввода. Окно сравнивается с запуском по значку на рабочем столе.
Поиск сопоставляет имена приложений и их ключи. Все три WebP сохранены
без потерь и сверены с исходными кадрами по пикселям.

<a id="dec24-audio-queue"></a>

### Аудиоплеер и очередь

| Запись с обложкой | Очередь | Перенос дорожки |
| --- | --- | --- |
| ![Плеер с подсветкой](media/qemu-phone-audio-playing.webp) | ![Семь записей](media/qemu-phone-audio-queue-ready.webp) | ![Текущая запись на второй строке](media/qemu-phone-audio-queue-moved.webp) |

| Режим правки | После удаления | Переход к Opus |
| --- | --- | --- |
| ![Кнопки удаления](media/qemu-phone-audio-queue-edit.webp) | ![Осталось шесть записей](media/qemu-phone-audio-queue-removed.webp) | ![Следующая дорожка](media/qemu-phone-audio-queue-next.webp) |

[Сценарий для телефона](../scripts/qemu-audio.py) с параметрами
`--phone --cover --flac --edit-queue` запущен в QEMU TCG x86-64
на дисплее VirtIO VGA 480×1040. Сравнение кадров проверяет перенос
и возврат записи, отключение автоперехода и удаление из очереди.
В потоке AC97 обнаружено 511 интервалов с тестовым сигналом MP3,
ноль на паузе, 532 после продолжения из медиатеки и 526 после
перехода к Opus.

<a id="dec24-web-components"></a>

### Веб-компоненты и медиапоток

[Тестовая страница с LitElement](../scripts/qemu-web.py) работает
в настольном и мобильном браузере. Переключение единиц и времени суток
меняет цвет, текст и элементы формы на месте.

| Днём | Вечером | Первый кадр WebM | Последний кадр |
| --- | --- | --- | --- |
| ![Прогноз и единицы](media/qemu-phone-web-day-c.webp) | ![Переключение после касания](media/qemu-phone-web-dusk-f.webp) | ![Первый кадр до последней части](media/qemu-phone-player-buffering.webp) | ![Конец ролика после поворота](media/qemu-phone-player-restored.webp) |

| Браузер на рабочем столе | Прокрутка видео после поворота |
| --- | --- |
| ![Веб-компонент на ПК](media/qemu-desktop-web-day-c.webp) | ![Телефон в альбомной ориентации](media/qemu-phone-player-seek-logical.webp) |

Локальный HTTP-сервер отдал модуль и четыре зависимости. Проверены
изолированные стили, ввод с экранной клавиатуры и заголовки запросов.
В тесте MSE с Plyr первый кадр появился до последнего запроса данных.
Для кадров 0, 6 и 11 средняя абсолютная ошибка канала RGB относительно
FFmpeg составила 1,5, 1,5 и 1,4 из 255. AC97 подтвердил 43 интервала по
20 мс. На поворот в 1040×480 и обратно плеер ответил без сброса позиции.

<a id="dec24-android-layout-events"></a>

### Передача данных между экранами Android и управление касанием

Кадры QMP сняты в Orbita Phone при 480×1040. Снимок слева в верхнем
ряду получен в QEMU x86-64 на сборке 64a. Остальные кадры получены в
QEMU virt с двумя Cortex-A72, 384 МиБ и VirtIO GPU. WebP без потерь
сверены по каждому каналу RGB с исходными PPM.

| Удержание, x86-64 | Заметка после перезапуска, ARM64 | Второй экран, ARM64 |
|---|---|---|
| [![Сообщение внутри исходного APK](media/orbita-dec24-65-apk-x86.webp)](media/orbita-dec24-65-apk-x86.webp) | [![Данные из двух DEX](media/orbita-dec24-65-apk-note.webp)](media/orbita-dec24-65-apk-note.webp) | [![Текст через Intent](media/orbita-dec24-65-apk-extras.webp)](media/orbita-dec24-65-apk-extras.webp) |

[Hello World Self-Aware](apk-release.md) 1.1.0 и [Jot](apk-multidex.md)
на сборке 64a загружены через браузер и открыты повторно после
перезапуска без сети. В первом случае использован APK из выпуска,
во втором код двух экранов собственной заметки разделён между двумя
DEX. На сборке 65p кнопка из XML [Intent Extras Demo](apk-execution.md)
передаёт строку второй Activity. Проверены возврат и повторный переход.

| Группа вариантов | Переключатель | Ползунок и число |
|---|---|---|
| [![В группе выбран Paper](media/orbita-dec24-65-apk-radio.webp)](media/orbita-dec24-65-apk-radio.webp) | [![Включённый ToggleButton](media/orbita-dec24-65-apk-toggle.webp)](media/orbita-dec24-65-apk-toggle.webp) | [![Ползунок достиг 50](media/orbita-dec24-65-apk-seek.webp)](media/orbita-dec24-65-apk-seek.webp) |

Для [приложений CommonsWare](apk-controls.md) взяты исходные Java и XML
из зафиксированной версии. Каждый пакет протестирован в госте с чистым
томом без сетевой карты. RadioButton и ToggleButton проверены на 64a,
SeekBar на 65p. Эти сборки не включены в дистрибутив.

<a id="dec24-modules"></a>

## 24 декабря 2026 года · Программы и мультимедиа телефона

### Горячая замена и прерывание жеста на ARM64

Гость `virt` в QEMU, программная отрисовка, VirtIO GPU, 480×1040,
масштаб 1. В первой проверке [сценарий редактора](../scripts/qemu-modules.py)
с параметрами `--arm --editor-actions` открывает пример из настроек,
запускает наблюдение за исходным кодом сочетанием Ctrl+Shift+Enter,
заменяет 32 на 35 и сохраняет. После ошибки сборки исходный текст
на диске содержит лишнюю букву, а последний рабочий модуль (107 байт)
сохранился. И до, и после холодного запуска команда `module eval thermo 20`
записала в файл `71 °F`.

| Редактор и действия | Ошибка при сборке | После перезапуска |
|---|---|---|
| [![Редактор](media/orbita-dec24-64-wat-editor.webp)](media/orbita-dec24-64-wat-editor.webp) | [![Ошибка сборки](media/orbita-dec24-64-wat-invalid.webp)](media/orbita-dec24-64-wat-invalid.webp) | [![Результат](media/orbita-dec24-64-wat-restored.webp)](media/orbita-dec24-64-wat-restored.webp) |

<a id="dec24-arm64-ring"></a>

Во второй проверке два виртуальных ядра и 384 МиБ памяти.
[Сценарий телефона](../scripts/qemu-arm-phone.py) с `--ring-during-pull`
удерживает палец посередине экрана при открытии Центра управления.
Виртуальный модем сообщает о входящем вызове. Оболочка прекращает
жест и игнорирует отпускание над кнопкой ответа. Сценарий сверяет
журнал команд модема. Только отдельное касание отвечает на звонок.
Проверено управление вызовами, голосового канала у стенда нет.

| Панель в движении | Входящий вызов | Ответ |
|---|---|---|
| [![Потянуть](media/orbita-dec24-64-ring-ring-pull.webp)](media/orbita-dec24-64-ring-ring-pull.webp) | [![Входящий](media/orbita-dec24-64-ring-interrupted.webp)](media/orbita-dec24-64-ring-interrupted.webp) | [![Ответ](media/orbita-dec24-64-ring-answer.webp)](media/orbita-dec24-64-ring-answer.webp) |

### Сборка модуля в редакторе

На телефоне x86-64 в QEMU [компилятор WAT](modules.md) работает в гостевой
ОС. Сценарий меняет константу в исходном коде, сохраняет и вносит ошибку.
При входе после перезагрузки выполняется последний корректный двоичный
файл. Редактор на этих кадрах ещё без новой панели действий.

| Первый вызов | После правки | Ошибка в тексте | Повторный вход |
|---|---|---|---|
| [![Первый вызов](media/orbita-dec24-64-module-compiled.webp)](media/orbita-dec24-64-module-compiled.webp) | [![После правки](media/orbita-dec24-64-module-published.webp)](media/orbita-dec24-64-module-published.webp) | [![Ошибка в тексте](media/orbita-dec24-64-module-invalid.webp)](media/orbita-dec24-64-module-invalid.webp) | [![Повторный вход](media/orbita-dec24-64-module-restored.webp)](media/orbita-dec24-64-module-restored.webp) |

Тот же [сценарий](../scripts/qemu-modules.py) на одном виртуальном
ядре AArch64. Файлы `thermo.wat` и `thermo.wasm` проверены независимо,
включая чтение после холодного старта. Для запуска использовался
`module eval thermo 20` с перенаправлением в обычный файл.

| 68 °F | Код в редакторе | 71 °F после ошибки | 71 °F после перезапуска |
|---|---|---|---|
| [![68 °F](media/orbita-dec24-64-arm-module-compiled.webp)](media/orbita-dec24-64-arm-module-compiled.webp) | [![Код в редакторе](media/orbita-dec24-64-arm-module-published.webp)](media/orbita-dec24-64-arm-module-published.webp) | [![71 °F после ошибки](media/orbita-dec24-64-arm-module-last-good.webp)](media/orbita-dec24-64-arm-module-last-good.webp) | [![71 °F после перезапуска](media/orbita-dec24-64-arm-module-restored.webp)](media/orbita-dec24-64-arm-module-restored.webp) |

<a id="dec24-media-range"></a>

### Браузер, кэш изображений и загрузка видео по частям

QEMU x86-64 UEFI, программная отрисовка, масштаб 1.
Портретные кадры 480×1040. В альбомном режиме изображение повёрнуто на
90° в координаты экрана 1040×480. На странице [Field notes в первой вкладке](media/orbita-dec24-64-web-web-catalog-1.webp)
девять операций
декодирования в каждой вкладке привели к пяти запросам SVG. Между
вкладками данные не переиспользовались. Сервер с локальным адресом
через e1000 моделирует промежуточный кэш с возрастом ответа 30 секунд.

В тесте Plyr 3.8.3 первый кадр H.264 виден после ответа HTTP 206 на
`Range: bytes=0-53496`. Для второй части страница получает
`Range: bytes=53497-`, принимает данные через `response.body` и
передаёт их в MediaSource. Кадры 0, 6 и 11 проверены по FFmpeg.
Ролик с тестовой таблицей 96×64 и двумя секундами AAC-LC запускается
после касания. Видеоплеер работает с загрузкой по HTTP на локальном
стенде. Публичные сервисы в этом сценарии не проверяются.

| Каталог во второй вкладке | Первый кадр до второго запроса | Завершение |
|---|---|---|
| [![Вторая вкладка каталога](media/orbita-dec24-64-web-web-catalog-2.webp)](media/orbita-dec24-64-web-web-catalog-2.webp) | [![Первая часть](media/orbita-dec24-64-web-player-buffering.webp)](media/orbita-dec24-64-web-player-buffering.webp) | [![Воспроизведение завершилось](media/orbita-dec24-64-web-player-restored.webp)](media/orbita-dec24-64-web-player-restored.webp) |

[![Перемотка к середине после поворота](media/orbita-dec24-64-web-player-seek-logical.webp)](media/orbita-dec24-64-web-player-seek-logical.webp)

<a id="dec24-arm64-android-shortcuts"></a>

### Кэш изображений и просмотр видео на ПК

Стенд UEFI x86‑64 с программной отрисовкой, GOP 1920×1080,
масштаб 1. Для сравнения с телефоном из кадров QMP вырезана область
948×648 в точке (460, 200). В двух вкладках одинаковые изображения
были показаны 18 раз, сервер получил 10 запросов. Локальная
страница с Plyr показывает первый кадр до запроса второй части
ролика. [Тест проигрывания](../scripts/qemu-web-player.py) проверяет
также звук, переход по шкале и сохранение закладки.

![Вторая вкладка каталога](media/orbita-dec24-64-pc-web-catalog-2.webp)
![Первый кадр при загрузке следующей части](media/orbita-dec24-64-pc-player-buffering.webp)
![Просмотр после перемотки](media/orbita-dec24-64-pc-player-seek.webp)

### Ярлыки Android, заметки и выбор из списка на телефоне

Кадры QMP получены на Orbita Phone ARM64 в QEMU virt, TCG, два Cortex-A72,
384 МиБ ОЗУ и VirtIO 480×1040. Каждый WebP без потерь сверен с исходным
PPM по всем каналам RGB.

| Ярлык из APK | Перед открытием | Предпросмотр заметки | После перезагрузки |
|---|---|---|---|
| [![Иконка исходного APK](media/orbita-dec24-64-apk-home.webp)](media/orbita-dec24-64-apk-home.webp) | [![Подтверждение](media/orbita-dec24-64-apk-home-review.webp)](media/orbita-dec24-64-apk-home-review.webp) | [![Второй экран](media/orbita-dec24-64-apk-jot-preview.webp)](media/orbita-dec24-64-apk-jot-preview.webp) | [![Заметка после холодного старта](media/orbita-dec24-64-apk-jot-restored.webp)](media/orbita-dec24-64-apk-jot-restored.webp) |

Для [опубликованного Hello World Self-Aware](apk-release.md) 1.1.0
сборка 64p показала исходный PNG и метку APK после холодного запуска
без сети. Карточка потребовала отдельного подтверждения. В
[приложении Jot](apk-state.md) на сборке 63a строка `12 345` прошла
через экранную клавиатуру, приватную Activity и сохранение в
`SharedPreferences`. Записка восстановлена после перезагрузки.

| Подсказка после трёх букв | Выбор в меню | Две отметки | Сетка |
|---|---|---|---|
| [![Подсказка lorem](media/orbita-dec24-64-apk-suggestion.webp)](media/orbita-dec24-64-apk-suggestion.webp) | [![Выбрано ipsum](media/orbita-dec24-64-apk-spinner.webp)](media/orbita-dec24-64-apk-spinner.webp) | [![Выбраны две строки](media/orbita-dec24-64-apk-checklist.webp)](media/orbita-dec24-64-apk-checklist.webp) | [![Нажата ячейка amet](media/orbita-dec24-64-apk-grid.webp)](media/orbita-dec24-64-apk-grid.webp) |

Четыре приложения [CommonsWare Selection](apk-controls.md) собраны из
неизменённых Java-файлов, разметок и ресурсов зафиксированной ревизии.
В [проверке](../scripts/qemu-apk-adapters.py) сборки 64p каждый APK получил
отдельный чистый том без сетевой карты. Заголовки обновляют обработчики
из DEX. Приложения собраны специально для проверки и не входят в образ.
Эти результаты охватывают лишь часть Android API.

<a id="dec24-codecs"></a>

### AV1 и VP9 в плеере ARM64

В [сценарии плеера](../scripts/qemu-arm-video.py) 384 МиБ ОЗУ,
одно виртуальное ядро для AV1 и два для VP9. В каждом режиме проверялись
[контейнеры MP4 и WebM](webm.md). Эталонную таблицу 96×64 декодировали
встроенным плеером и FFmpeg. Сравнивались RGB экспортированных оригиналов
в позициях 0 и 6, до увеличения изображения на экране. Число интервалов
указывает на вывод в VirtIO Sound и зависит от момента остановки.
Во всех четырёх прогонах пауза прекратила вывод сигнала.

| Видео | Контейнер | Звук | CRC кадра 0 | CRC кадра 6 | Интервалы PCM |
|---|---|---|---|---|---|
| AV1 | MP4 | AAC-LC | `27eacbbe` | `6a256ed0` | 8 |
| AV1 | WebM | Opus | `27eacbbe` | `6a256ed0` | 15 |
| VP9 | MP4 | AAC-LC | `cabef0f1` | `8198c6f9` | 18 |
| VP9 | WebM | Opus | `cabef0f1` | `8198c6f9` | 29 |

| AV1, первый кадр | AV1, перемотка | VP9, воспроизведение |
|---|---|---|
| [![AV1, первый кадр](media/orbita-dec24-64-av1-start.webp)](media/orbita-dec24-64-av1-start.webp) | [![AV1, перемотка](media/orbita-dec24-64-av1-seek.webp)](media/orbita-dec24-64-av1-seek.webp) | [![VP9, воспроизведение](media/orbita-dec24-64-vp9-webm.webp)](media/orbita-dec24-64-vp9-webm.webp) |

<a id="dec24-install"></a>

## 24 декабря 2026 года · От загрузки до запуска

<a id="dec24-63-lens"></a>

### Значки, стекло и цвет обоев

Домашний экран в гостевой Orbita Phone x86-64. [Сценарий](../scripts/qemu-personalize.py)
открывает оформление удержанием, включает режим «Стекло» и ведёт
ползунок от «Авто» к «Тёмным». Белый круг в третьем кадре показывает
место касания. Пипетка временно убирает сетку с экрана.

| До изменения | Чистое стекло | Перетягивание | Цвет с обоев |
|---|---|---|---|
| [![Тёмная тема](media/orbita-dec24-63-lens-home.webp)](media/orbita-dec24-63-lens-home.webp) | [![Прозрачные значки](media/orbita-dec24-63-lens-glass.webp)](media/orbita-dec24-63-lens-glass.webp) | [![Между режимами](media/orbita-dec24-63-lens-tone-contact.webp)](media/orbita-dec24-63-lens-tone-contact.webp) | [![Образец с увеличением](media/orbita-dec24-63-lens-loupe.webp)](media/orbita-dec24-63-lens-loupe.webp) |

Вторая часть проверки меняет тон на 311°, насыщенность на 71%,
стекло на 68% и масштаб на 86%. Виртуальная машина загружается
заново с тем же томом. Скрытые подписи и расположение значков
восстанавливаются. Кнопка `Aa` вновь показывает имена.

| Выбранный цвет | Холодный старт | После нажатия `Aa` |
|---|---|---|
| [![Без подписей](media/orbita-dec24-63-lens-selected.webp)](media/orbita-dec24-63-lens-selected.webp) | [![Цвет сохранился](media/orbita-dec24-63-lens-reboot.webp)](media/orbita-dec24-63-lens-reboot.webp) | [![Подписи восстановлены](media/orbita-dec24-63-lens-captions.webp)](media/orbita-dec24-63-lens-captions.webp) |

<a id="dec24-arm64-android-apps"></a>

### Установка APK, сохранение выбора и прокрутка на ARM64

Кадры QMP получены на Orbita Phone ARM64 в QEMU virt, TCG, два Cortex-A72,
384 МиБ ОЗУ и экран VirtIO 480×1040. Файлы WebP без потерь сверены по
каждому каналу RGB с исходными PPM. На первом кадре браузер уже записал
файл под локальным именем и предлагает открыть карточку приложения.
Для установки и запуска нужны два отдельных подтверждения.

| Загрузка через браузер | Выбор остановки | После перезагрузки | Сторонний список |
|---|---|---|---|
| [![Сохранённый APK](media/orbita-dec24-63-apk-download.webp)](media/orbita-dec24-63-apk-download.webp) | [![Маршрут. Выбор Marina](media/orbita-dec24-63-apk-transit.webp)](media/orbita-dec24-63-apk-transit.webp) | [![Восстановленный заголовок](media/orbita-dec24-63-apk-restored.webp)](media/orbita-dec24-63-apk-restored.webp) | [![Последний пункт ListViewDemo](media/orbita-dec24-63-apk-commons.webp)](media/orbita-dec24-63-apk-commons.webp) |

В [сценарии загрузки](../scripts/qemu-apk-web.py) локальный HTTP-сервер отдал
[Transit.apk](apk-state.md). Код DEX сохранил выбор «№ 1 · Marina».
После холодного старта без сети приложение прочитало его из SharedPreferences.
Второй [сценарий](../scripts/qemu-apk-commons.py) использует неизменённые
[исходники CommonsWare](apk-list.md) под Apache License 2.0. При прокрутке
заголовок сохранил `lorem`. Касание последней строки заменило его на `purus`.
Для этой проверки APK собран из исходников на хосте и выполнен только в госте.

| Перед установкой Transit | Готовый APK после установки из браузера |
| --- | --- |
| ![Идентификатор, версия и права](media/orbita-dec24-63-apk-install.webp) | ![Hello World Self-Aware и локальное сообщение приложения](media/orbita-dec24-63-apk-web-release.webp) |

В отдельном проходе с `--release` использован готовый APK Hello World
Self-Aware 1.1.0. На хосте до проверки сверены SHA-256 и подписи v1/v2.
Внутри гостя подпись не проверяется. Браузер скачал пакет через локальный
HTTP-сервер. После установки виртуальная машина загружена без сетевого
адаптера. Проверены байты APK, запуск кода DEX и обработка удержания.
Текст «copied clipboard» пришёл от приложения. Буфер в этом опыте
локален для приложения.

<a id="dec24-63-web"></a>

### Браузер на ПК и телефоне

Одна страница Northline загружена с локального сервера по HTTP через e1000.
При нажатии на кнопку шаблон lit-html 3.3.3 обновляет фон SVG, текст
и доступное действие. В компактном окне ПК страница использует
`@media (max-height: 600px)`. [Сценарий](../scripts/qemu-web.py) сравнивает
также журнал запросов к ресурсам.

| ПК, первая карточка | ПК, Plyr после перемотки |
|---|---|
| [![ПК, первая карточка](media/orbita-dec24-63-web-pc.webp)](media/orbita-dec24-63-web-pc.webp) | [![ПК, Plyr после перемотки](media/orbita-dec24-63-player-pc.webp)](media/orbita-dec24-63-player-pc.webp) |

| Pine Ridge | Shelter Cove | Старт ролика | Конец ролика |
|---|---|---|---|
| [![Pine Ridge](media/orbita-dec24-63-web-ridge.webp)](media/orbita-dec24-63-web-ridge.webp) | [![Shelter Cove](media/orbita-dec24-63-web-cove.webp)](media/orbita-dec24-63-web-cove.webp) | [![Старт ролика](media/orbita-dec24-63-player-ready.webp)](media/orbita-dec24-63-player-ready.webp) | [![Конец ролика](media/orbita-dec24-63-player-end.webp)](media/orbita-dec24-63-player-end.webp) |

[Страница с Plyr 3.8.3](browser.md#буферизация-через-mediasource)
подаёт фрагменты H.264 и AAC-LC через два отдельных `SourceBuffer`.
Тестовая таблица 96×64 позволяет проверить номер кадра и время.
При переходе к одной секунде виден кадр 6. На телефоне сохранены
кадры 480×1040 и 1040×480. В альбомном режиме скрипт повернул
вывод QMP на 90° без изменения размеров содержимого.

[![Позиция плеера в альбомном режиме](media/orbita-dec24-63-player-landscape.webp)](media/orbita-dec24-63-player-landscape.webp)

<a id="dec24-63-media"></a>

### Языки субтитров и очередь аудио

На паузе [плеер](video.md#субтитры-и-языки) меняет реплику без изменения
кадра. Для этой строки сохранена только область телефона 600×1024
внутри GOP 1920×1080, начало (660, 28).

| Русский WebVTT | Выбор языка | Английский WebVTT |
|---|---|---|
| [![Русский WebVTT](media/orbita-dec24-63-video-paused.webp)](media/orbita-dec24-63-video-paused.webp) | [![Выбор языка](media/orbita-dec24-63-video-languages.webp)](media/orbita-dec24-63-video-languages.webp) | [![Английский WebVTT](media/orbita-dec24-63-video-english.webp)](media/orbita-dec24-63-video-english.webp) |

При переходе между записями меняются подпись, оформление, формат
и [очередь](audio.md#очередь-воспроизведения). Центр управления
связан с текущим проигрывателем. На этих кадрах размер экрана
виртуальной машины 480×1040, батарея и SIM не подключены.

| MP3 | Следующие записи | Opus | Центр управления |
|---|---|---|---|
| [![MP3](media/orbita-dec24-63-audio-queue-start.webp)](media/orbita-dec24-63-audio-queue-start.webp) | [![Следующие записи](media/orbita-dec24-63-audio-queue.webp)](media/orbita-dec24-63-audio-queue.webp) | [![Opus](media/orbita-dec24-63-audio-queue-next.webp)](media/orbita-dec24-63-audio-queue-next.webp) | [![Центр управления](media/orbita-dec24-63-audio-controls.webp)](media/orbita-dec24-63-audio-controls.webp) |

<a id="dec24-63-vulkan"></a>

### Двойной щелчок и стекло на ПК

Слева двойной щелчок в точке (60, 90) открыл папку «Проекты»
в проводнике на программном рендере. Справа показана сетка после
переключения вида через ползунок. Это кадр вывода QEMU с VirtIO,
Venus и программным Vulkan Mesa. Во время запуска кэш шейдеров
Mesa отключён. Разные разрешения принадлежат двум виртуальным машинам.

| Проводник, 1920×1080 | Vulkan, 1280×800 |
|---|---|
| [![Проводник, 1920×1080](media/orbita-dec24-63-pc-double.webp)](media/orbita-dec24-63-pc-double.webp) | [![Vulkan, 1280×800](media/orbita-dec24-63-vulkan.webp)](media/orbita-dec24-63-vulkan.webp) |

<a id="dec24-handset-devices"></a>

## 24 декабря 2026 года · Устройства, пользователи и приложения

<a id="dec24-icon-positions"></a>

### Размер и подписи на домашнем экране

В меню «Оформление» нажата кнопка `Aa`. После закрытия панели
и перезапуска с тем же диском значки остались по центру своих ячеек.
На экране осталась кнопка поиска. `scripts/qemu-personalize.py`
вернул подписи и повторно прочитал настройки с диска. Цветовой тон
311°, насыщенность 71%, сила стекла 68%, размер 86%. QEMU, x86-64 UEFI,
экран 480×1040, масштаб 1. Кадры QMP сохранены целиком.

| Предпросмотр | После применения | После перезапуска |
| --- | --- | --- |
| ![Кнопка подписей рядом с пипеткой](media/orbita-dec24-62-style-no-names-preview.webp) | ![Домашний экран без подписей](media/orbita-dec24-62-style-selected.webp) | ![Размер и цвет сохранились после загрузки](media/orbita-dec24-62-style-reboot.webp) |

<a id="dec24-browser-sites"></a>

### Браузер на телефоне и ПК

Телефон загружен с отдельным дисплеем VirtIO 480×1040, ПК с экраном
GOP 1920×1080. Обе системы работали в QEMU q35, x86-64 UEFI, TCG,
четыре виртуальных процессора и 768 МиБ памяти. Кадры сохранены целиком
через QMP, без обрезки. У каждого WebP без потерь проверено совпадение
всех пикселей с исходным PPM.

| Начальная страница | Выбор рейса | После нажатия на прогноз | Две открытые вкладки |
| --- | --- | --- | --- |
| ![Поиск и быстрые действия](media/orbita-dec24-62-web-phone-home.webp) | ![Выбран Cedar Island](media/orbita-dec24-62-web-phone-selected.webp) | ![Прилив у Южной пристани](media/orbita-dec24-62-web-phone-flood.webp) | ![Обе вкладки с миниатюрами](media/orbita-dec24-62-web-phone-overview.webp) |

| Расписание на широком экране | Прогноз отлива |
| --- | --- |
| ![Рейсы на ПК](media/orbita-dec24-62-web-desktop-selected.webp) | ![Отлив на второй странице](media/orbita-dec24-62-web-desktop-ebb.webp) |

[Проверка двух страниц](../scripts/qemu-web.py) использует
`--sites --brotli`, на телефоне добавлен `--phone`. Обе страницы
отдаёт локальный HTTP-сервер через эмулируемый e1000.
Расписание использует Bootstrap 5.3.9. Скрипт страницы проверил узкую
и широкую раскладку после перенаправления и загрузки вложенных таблиц
стилей. Выбор Cedar Island изменил страницу. В закладках OrbitaFS
проверен адрес `/routes/cedar`.

Во второй вкладке компонент на Lit HTML 3.3.3 загрузил модуль в Brotli,
зависимость в gzip и двоичный прогноз. После нажатия вместо отлива
0,96 м появился прилив 5,01 м. Возврат через миниатюру восстановил
выбранный рейс без повторной загрузки. Это проверка встроенного браузера
на двух локальных сайтах с настоящими библиотеками.

<a id="dec24-audio-dash"></a>

### Фоновый звук на ARM64

Телефон QEMU `virt`, 384 МиБ, VirtIO GPU 480×1040, масштаб 1,
VirtIO Sound. После сворачивания плеера поток FLAC продолжает звучать.
Приостановка по кнопке в центре управления остановила передачу
исходного сигнала. Проверялись совпадения PCM по 20 мс. Эмулятор
под нагрузкой иногда сбрасывал темп подачи звука, поэтому проверка не
гарантирует непрерывного воспроизведения в реальном времени.

| Плеер | Управление из шторки | Пауза |
| --- | --- | --- |
| ![Воспроизведение FLAC](media/orbita-dec24-62-media-arm-playing.webp) | ![Активная запись](media/orbita-dec24-62-media-arm-control-center.webp) | ![Воспроизведение остановлено](media/orbita-dec24-62-media-arm-center-paused.webp) |

### Управление воспроизведением из медиатеки

Orbita Phone x86-64, QEMU, VirtIO GPU 480×1040, масштаб 1, AC97.
В [проверке аудио](../scripts/qemu-audio.py) нажатие в строке записи
останавливает проигрывание и возобновляет его в том же окне. Найдено
499 интервалов исходного сигнала в плеере, 538 в медиатеке, 0 на паузе,
537 после продолжения. Средняя абсолютная ошибка RGB обложки MP3 по
сравнению с вложением ID3 составила 0,10 в плеере и 0,66 в списке.

| Обложка MP3 | Пауза из списка | После повторного нажатия |
| --- | --- | --- |
| ![Открытый плеер](media/orbita-dec24-62-media-phone-audio-playing.webp) | ![Кнопка запуска в медиатеке](media/orbita-dec24-62-media-phone-audio-list-paused.webp) | ![Индикация воспроизведения](media/orbita-dec24-62-media-phone-audio-list-resumed.webp) |

### Потоковое видео в браузере

В `scripts/qemu-hls.py --dash --progressive` локальный HTTP-сервер
отправляет MPD и отдельные фрагменты H.264 и AAC-LC. Последний ответ
намеренно задержан до показа первого кадра. Проверены запуск, пауза
и переход к другой позиции. На обоих профилях x86-64 средняя абсолютная
ошибка цвета относительно FFmpeg составила 2,4, 2,4 и 2,3 для кадров
0, 6 и 11. На телефоне найдено 44 интервала оригинального сигнала,
на ПК 42. Использованы AC97 и GOP 1920×1080 при масштабе 1. Для телефона
из кадра QMP взята область 600×1024 с началом в (660, 28). Убран только
чёрный фон виртуального монитора. WebP сохранены без потерь.

| До окончания загрузки | После перемотки | Последний кадр |
| --- | --- | --- |
| ![Появился первый кадр](media/orbita-dec24-62-media-dash-hls-buffered.webp) | ![Начало второй секунды](media/orbita-dec24-62-media-dash-hls-seek.webp) | ![Финал клипа](media/orbita-dec24-62-media-dash-hls-played.webp) |

![Воспроизведение того же ролика на рабочем столе](media/orbita-dec24-62-media-pc-hls-seek.webp)

### Поворот экрана и камера

Телефон ARM64, QEMU `virt`, один Cortex-A72, 384 МиБ ОЗУ, VirtIO 2D,
программный вывод 480×1040 с масштабом 1. Одновременно подключены
эмуляторы связи, датчиков и камеры. В двух горизонтальных кадрах
изменена только ориентация исходного снимка QMP.

| Центр управления после поворота | Авиарежим |
| --- | --- |
| ![Горизонтальная шторка](media/orbita-dec24-62t-arm-side-controls.webp) | ![Модем выключен](media/orbita-dec24-62t-arm-side-flight.webp) |

| Домашний экран | Фотосъёмка | Запись клипа | Сохранённые кадры |
| --- | --- | --- | --- |
| ![Главный экран](media/orbita-dec24-62t-arm-camera-home.webp) | ![Камера](media/orbita-dec24-62t-arm-camera-live.webp) | ![Запись](media/orbita-dec24-62t-arm-camera-record.webp) | ![Фото и ролик в медиатеке](media/orbita-dec24-62t-arm-camera-library.webp) |

`scripts/qemu-arm-devices.py` отправил на телефон кадры локального
тестового клипа. После жеста «Домой» Камера прекратила приём кадров.
В AVI сохранены 18 исходных JPEG, ещё на трёх позициях кадр удержан.
Файл проверен через FFmpeg. В медиатеке появились обе миниатюры.
[Инструкции для повтора](arm-phone.md#повторяемые-проверки).

### Вход и запуск приложений

| Экран блокировки ARM64 | Выбор профиля и PIN | Управление пользователями |
| --- | --- | --- |
| ![Экран блокировки ARM64](media/orbita-dec24-arm64-locked.webp) | ![Ввод PIN и выбор пользователя ARM64](media/orbita-dec24-arm64-switch-pin.webp) | ![Настройки двух пользователей ARM64](media/orbita-dec24-arm64-two-users.webp) |

Orbita Phone ARM64 на QEMU `virt` с одним Cortex-A72, 384 МиБ ОЗУ и VirtIO GPU 480×1040. Масштаб интерфейса 1. Снимки сделаны в рамках [проверки входа](accounts.md#вход-на-arm64) с двумя тестовыми профилями. После блокировки временные права root отозваны. Смена профиля открыла рабочий стол пользователя, которому недоступна команда повышения прав. Кадры сохранены без изменения размера, RGB совпадает с выводом QEMU.

| ARM64 · Ввод с экранной клавиатуры | ARM64 · Результат подсчёта |
| --- | --- |
| ![Ввод в Words на ARM64](media/orbita-dec24-arm64-words-numeric.webp) | ![Подсчёт слов и символов на ARM64](media/orbita-dec24-arm64-words-result.webp) |

Orbita Phone ARM64, QEMU `virt`, одно ядро Cortex-A72, 384 МиБ памяти, VirtIO GPU 480×1040, масштаб 1. После подтверждения установки [пример Words](apk.md#на-телефоне-arm64) открыт из APK. Введено `12 345`. До нажатия на «Посчитать» оба счётчика остаются на нуле, затем обработчик DEX выводит два слова и шесть символов. Отключение «Пробелы» меняет результат на пять символов. Файлы сохранены из QEMU без масштабирования. Проверка `scripts/qemu-arm-apps.py --suite words` охватывает этот тестовый APK и доступные ему компоненты Android.

| JAR до подтверждения | Результат запуска JAR | Вывод ELF и PE | Результат запуска PE |
| --- | --- | --- | --- |
| ![Классы в order.jar](media/orbita-dec24-arm64-java-review.webp) | ![Вывод order.jar](media/orbita-dec24-arm64-java-run.webp) | ![Терминал ARM64 с примерами Linux и Windows](media/orbita-dec24-arm64-compat-transcripts.webp) | ![Окно с выводом hello.exe](media/orbita-dec24-arm64-compat-run.webp) |

Телефон ARM64 работает в QEMU `virt` на одном Cortex-A72 с 384 МиБ ОЗУ, VirtIO GPU 480×1040, масштаб 1. Примеры из репозитория исполняют гостевые интерпретаторы [Java](java.md#на-телефоне-arm64) и [x86-64](compat.md#запуск-x86-64-в-госте-aarch64). У `order.jar` три класса и пять методов. После нажатия «Запустить» получено `Items 3 = 447`. У примеров Linux и Windows намеренно разные коды завершения, 23 и 27. В обоих сценариях проверены точные байты перенаправленного вывода на временном диске.

### Готовый APK разработчика

Один [официальный выпуск](apk-release.md) Appliberated Hello World Self-Aware
1.1.0 под лицензией MIT. Оба телефона получили исходный файл без пересборки.
Виртуальные машины работали без сети с отдельными временными томами.
Разрешение 480×1040, масштаб 1, программная растеризация и VirtIO GPU.

| x86-64, UEFI, Q35, два процессора, 768 МиБ | ARM64, Virt, Cortex-A72, 384 МиБ |
| --- | --- |
| ![Android-приложение формирует приветствие по данным профиля Orbita](media/orbita-dec24-x86-hello.webp) | ![Сообщение из DEX после удержания внутри Activity](media/orbita-dec24-arm64-hello-message.webp) |

Приложение получает `unknown` вместо серийного номера и `0` вместо
уровня API Android. Во втором кадре оно скопировало текст в память этой
Activity. Системный буфер, сеть и учётные записи для DEX недоступны.

<a id="dec24-handset"></a>

## 24 декабря 2026 года · Телефон ARM64, стеклянные значки и браузер

Все снимки получены через QMP из работающих гостей QEMU. В первой группе — отдельное ядро [Orbita Phone для AArch64](arm-phone.md), плата virt, Cortex-A72, один vCPU и 384 МиБ ОЗУ. Экран VirtIO GPU 480×1040, программный рендер, масштаб 1.

| Главный экран без модема | Белый индикатор во время жеста | Прогноз с локального сервера |
| --- | --- | --- |
| ![Главный экран без модема](media/orbita-dec24-61-arm-home.webp) | ![Белый индикатор во время жеста](media/orbita-dec24-61-arm-indicator.webp) | ![Прогноз с локального сервера](media/orbita-dec24-61-arm-forecast.webp) |

| Центр управления | Раскрытие уведомлений | Светлая тема после перезапуска |
| --- | --- | --- |
| ![Центр управления](media/orbita-dec24-61-arm-controls.webp) | ![Раскрытие уведомлений](media/orbita-dec24-61-arm-notices.webp) | ![Светлая тема после перезапуска](media/orbita-dec24-61-arm-restored.webp) |

| Виртуальная сеть 4G | 3G и зарядка | Авиарежим |
| --- | --- | --- |
| ![Виртуальная сеть 4G](media/orbita-dec24-61-arm-status.webp) | ![3G и зарядка](media/orbita-dec24-61-arm-charging.webp) | ![Авиарежим](media/orbita-dec24-61-arm-flight.webp) |

В браузере код страницы выполнил `fetch` после загрузки HTML. Слева в верхнем ряду нет батареи, поскольку источник питания не задан. Последний ряд показывает эмуляцию модема в отдельном сеансе с `-icount shift=0,sleep=on`. Кадр подтверждает переход в авиарежим. Под параллельной сборкой на хосте иногда истекало время ожидания команд связи.

### Настройка значков на x86-64

Здесь телефон загружен через UEFI. Экран VirtIO GPU 480×1040, программный рендер, масштаб 1. В `scripts/qemu-personalize.py` сверяются значения цвета обоев, выбранного акцента, размера и прозрачности в профиле на диске.

| Прозрачные символы | Цвет с обоев | Предпросмотр цвета |
| --- | --- | --- |
| ![Прозрачные символы](media/orbita-dec24-61-style-glass.webp) | ![Цвет с обоев](media/orbita-dec24-61-style-loupe.webp) | ![Предпросмотр цвета](media/orbita-dec24-61-style-picked.webp) |

| Своя насыщенность и размер | Тот же профиль после входа |
| --- | --- |
| ![Своя насыщенность и размер](media/orbita-dec24-61-style-selected.webp) | ![Тот же профиль после входа](media/orbita-dec24-61-style-reboot.webp) |

### Воспроизведение и веб-страницы на x86-64

Два первых кадра получены на том же экране телефона с виртуальным AC97. Проверены обложка из MP3 и пауза в центре управления. В браузере проверялись локальные страницы и тестовый видеопоток HLS.

| Плеер и обложка | Управление после выхода из плеера |
| --- | --- |
| ![Плеер и обложка](media/orbita-dec24-61-audio-playing.webp) | ![Управление после выхода из плеера](media/orbita-dec24-61-audio-controls.webp) |

| Мобильная страница | Подсказки при вводе | Переход по ссылке | Обновляемый плейлист |
| --- | --- | --- | --- |
| ![Мобильная страница](media/orbita-dec24-61-web-harbor.webp) | ![Подсказки при вводе](media/orbita-dec24-61-web-choices.webp) | ![Переход по ссылке](media/orbita-dec24-61-web-cards-0.webp) | ![Обновляемый плейлист](media/orbita-dec24-61-hls-played.webp) |

Для четырёх кадров браузера показана область телефона 600×1024 из GOP 1920×1080, исходное смещение 660×28. Ниже виден весь рабочий стол. Программная отрисовка, масштаб 1.

| Меню приложений | Папка после двойного щелчка |
| --- | --- |
| ![Меню приложений](media/orbita-dec24-61-pc-launcher.webp) | ![Папка после двойного щелчка](media/orbita-dec24-61-pc-opened.webp) |

| Выбор остановки | Видео до завершения передачи | После перемотки |
| --- | --- | --- |
| ![Выбор остановки](media/orbita-dec24-61-pc-web-chosen.webp) | ![Видео до завершения передачи](media/orbita-dec24-61-pc-hls-buffered.webp) | ![После перемотки](media/orbita-dec24-61-pc-hls-seek.webp) |

Проверки сайтов воспроизводятся с помощью `scripts/qemu-web.py --layers`. Для видео используются `scripts/qemu-hls.py --adaptive --progressive` на ПК и вариант `--live` с телефонным образом. Эти тесты охватывают локальные примеры.

<a id="dec24-prism"></a>

## 24 декабря 2026 года · Интерактивное стекло, музыка и видео

| Рабочий стол | Меню и поиск | Список после жеста |
| --- | --- | --- |
| ![Рабочий стол](media/orbita-dec24-prism-venus-desktop.webp) | ![Меню и поиск](media/orbita-dec24-prism-venus-launcher.webp) | ![Список после жеста](media/orbita-dec24-prism-venus-list.webp) |

QEMU x86-64, 1280×800, масштаб 1. Снимки окна SDL на отдельном X-сервере. В `scripts/qemu-venus.py --cold --launcher` отключён дисковый кэш Mesa. Пока очередь Vulkan занята, VirGL выводит рабочий стол. В этом прогоне Mesa llvmpipe вернул 65 536 из 65 536 контрольных пикселей без расхождений. После прогрева работает Vulkan/Venus с выводом через VirtIO. В центральной выборке после жеста изменилось 56,1 % точек, при возврате в сетку расхождений не было. Проверка заканчивается сохранением `venus.txt` в OrbitaFS из терминала. Скорость аппаратных GPU здесь не измерялась.

| Индикатор скрыт | Захват жеста | Возврат из приложения | Отмена жеста |
| --- | --- | --- | --- |
| ![Индикатор скрыт](media/orbita-dec24-prism-home.webp) | ![Захват жеста](media/orbita-dec24-prism-handle.webp) | ![Возврат из приложения](media/orbita-dec24-prism-lift.webp) | ![Отмена жеста](media/orbita-dec24-prism-lift-reversed.webp) |

| Начало жеста | Продолжение жеста | Центр управления | Смена темы |
| --- | --- | --- | --- |
| ![Начало жеста](media/orbita-dec24-prism-pull-30.webp) | ![Продолжение жеста](media/orbita-dec24-prism-pull-65.webp) | ![Центр управления](media/orbita-dec24-prism-controls.webp) | ![Смена темы](media/orbita-dec24-prism-controls-light.webp) |

| Настройка кнопок | После перезагрузки | Терминал в режиме разработчика |
| --- | --- | --- |
| ![Настройка кнопок](media/orbita-dec24-prism-editor.webp) | ![После перезагрузки](media/orbita-dec24-prism-reboot-panel.webp) | ![Терминал в режиме разработчика](media/orbita-dec24-prism-terminal.webp) |

Телефон UEFI x86-64, 480×1040, VirtIO 2D, программный рендерер, масштаб 1. В `scripts/qemu-mobile.py` отсутствуют батарея и модем. Строка состояния в этом случае содержит часы и кнопку настроек. Сценарий удерживает шторку в двух положениях, меняет яркость и тему, тянет окно вверх и отменяет возврат домой. В `scripts/qemu-center.py` изменения применяются, сохраняются и сбрасываются.

| Поворот по датчику | Нагрузка |
| --- | --- |
| ![Поворот по датчику](media/orbita-dec24-prism-right.webp) | ![Нагрузка](media/orbita-dec24-prism-side-activity.webp) |

| Сотовая сеть | Авиарежим |
| --- | --- |
| ![Сотовая сеть](media/orbita-dec24-prism-side-controls.webp) | ![Авиарежим](media/orbita-dec24-prism-side-flight.webp) |

Для `scripts/qemu-sensors.py` включены виртуальные датчики, модем и батарея. Здесь кадры повёрнуты в логическую ориентацию 1040×480 без масштабирования. Уровень сигнала и оператор поступают с виртуального модема. Действия и доступность сети проверяются после поворота.

| Медиатека | Плеер на ПК |
| --- | --- |
| ![Медиатека](media/orbita-dec24-prism-pc-audio-library.webp) | ![Плеер на ПК](media/orbita-dec24-prism-pc-audio-playing.webp) |

| Музыкальные записи | Открытая запись | Управление воспроизведением | Другой трек |
| --- | --- | --- | --- |
| ![Музыкальные записи](media/orbita-dec24-prism-audio-library.webp) | ![Открытая запись](media/orbita-dec24-prism-audio-playing.webp) | ![Управление воспроизведением](media/orbita-dec24-prism-audio-controls.webp) | ![Другой трек](media/orbita-dec24-prism-audio-second.webp) |

В `scripts/qemu-audio.py` выход AC97 записывается в тестовый WAV. Сценарий измеряет активные интервалы, проверяет тишину при паузе и закрытии плеера и возобновление воспроизведения после возвращения на домашний экран. На ПК используется GOP 1920×1080, на телефоне VirtIO 2D 480×1040, масштаб 1.

| Plyr в настольном браузере | После перемотки |
| --- | --- |
| ![Plyr в настольном браузере](media/orbita-dec24-prism-pc-player-ready.webp) | ![После перемотки](media/orbita-dec24-prism-pc-player-seek.webp) |

| Plyr на телефоне | Возврат в портретный режим |
| --- | --- |
| ![Plyr на телефоне](media/orbita-dec24-prism-phone-player-ready.webp) | ![Возврат в портретный режим](media/orbita-dec24-prism-phone-player-restored.webp) |

| Переход к выбранному кадру | Завершение воспроизведения |
| --- | --- |
| ![Переход к выбранному кадру](media/orbita-dec24-prism-phone-player-seek-logical.webp) | ![Завершение воспроизведения](media/orbita-dec24-prism-phone-player-ended-logical.webp) |

В `scripts/qemu-web-player.py` версия Plyr 3.8.3 управляет воспроизведением из JavaScript. Локальный HTTP-стенд отдаёт страницу и файл. Кадры сверяются с декодированием FFmpeg. Растровые размеры и масштаб те же, горизонтальные мобильные кадры показаны в ориентации пользователя. Это проверка открытого веб-плеера на конкретном видео. Работу YouTube она не подтверждает.

| Состав APK | Вычисление 6 × 7 | Обработка деления на ноль |
| --- | --- | --- |
| ![Состав APK](media/orbita-dec24-prism-review.webp) | ![Вычисление 6 × 7](media/orbita-dec24-prism-integer-result.webp) | ![Обработка деления на ноль](media/orbita-dec24-prism-integer-division.webp) |

| W64DevKit | JSON из make2compdb.exe |
| --- | --- |
| ![W64DevKit](media/orbita-dec24-prism-windows-version.webp) | ![JSON из make2compdb.exe](media/orbita-dec24-prism-windows-output.webp) |

| Версия gunzip | Распакованный текст |
| --- | --- |
| ![Версия gunzip](media/orbita-dec24-prism-debian-version.webp) | ![Распакованный текст](media/orbita-dec24-prism-debian-output.webp) |

Сценарии `scripts/qemu-android.py` и `scripts/qemu-compat-upstream.py`. APK Integer использует небольшой набор Android API и DEX в режиме интерпретации. Подпись тестового APK проверяется на хосте. В гостевой ОС проверка подписи ещё не реализована. На ПК проверены две консольные утилиты в заданных режимах. Подробности и ограничения собраны в [описании APK](apk.md) и [отчёте совместимости](compatibility-progress.md).

<a id="dec24-prism-tools"></a>

## 24 декабря 2026 года · Настройка стекла и действия приложений

| Стеклянные значки | Жест переключения | Выбор оттенка | После перезагрузки |
| --- | --- | --- | --- |
| ![Стеклянные значки](media/orbita-dec24-prism-glass.webp) | ![Жест переключения](media/orbita-dec24-prism-tone-contact.webp) | ![Выбор оттенка](media/orbita-dec24-prism-violet.webp) | ![После перезагрузки](media/orbita-dec24-prism-reboot.webp) |

`scripts/qemu-personalize.py` проверяет управление прозрачностью, цветом и размером значков. После перезагрузки с тем же виртуальным диском считаны тёмный тон, оттенок 311°, насыщенность 71%, сила стекла 68% и размер 86%.

| USB-метрики включены | Отключён виртуальный кабель |
| --- | --- |
| ![USB-метрики включены](media/orbita-dec24-prism-usb-connected.webp) | ![Отключён виртуальный кабель](media/orbita-dec24-prism-usb-unplugged.webp) |

`scripts/qemu-usb-debug.py` проверяет включение режима разработчика, подключение и отключение виртуального порта, прекращение передачи после выключения отладки и новый сеанс после перезапуска. На телефоне x86-64 UEFI разрешение 480×1040, программный вывод через VirtIO 2D, масштаб 1.

| Открытие папки с рабочего стола | Калькулятор из APK на ПК |
| --- | --- |
| ![Открытие папки с рабочего стола](media/orbita-dec24-prism-pc-opened.webp) | ![Калькулятор из APK на ПК](media/orbita-dec24-prism-pc-integer-result.webp) |

На ПК x86-64 UEFI используется GOP 1920×1080, программная отрисовка, масштаб 1. В первой проверке выполнен двойной щелчок по «Документам». Пример APK на ПК развёрнут по F11, после нажатий 6, ×, 7, = получено 42.

<a id="dec24-sensors"></a>

## 24 декабря 2026 года · Свет, наклон и поворот телефона

| Телефон в покое | Смещение блика | Шторка без модема | Смена темы |
| --- | --- | --- | --- |
| ![Телефон в покое](media/orbita-dec24-sensors-home.webp) | ![Смещение блика](media/orbita-dec24-sensors-reflected.webp) | ![Шторка без модема](media/orbita-dec24-sensors-controls.webp) | ![Смена темы](media/orbita-dec24-sensors-controls-light.webp) |

| График кадров | Показания датчиков | Клавиша громкости | Входящий звонок | После приближения |
| --- | --- | --- | --- | --- |
| ![График кадров](media/orbita-dec24-sensors-activity.webp) | ![Показания датчиков](media/orbita-dec24-sensors-readings.webp) | ![Клавиша громкости](media/orbita-dec24-sensors-volume.webp) | ![Входящий звонок](media/orbita-dec24-sensors-incoming.webp) | ![После приближения](media/orbita-dec24-sensors-awake.webp) |

QEMU, x86-64 UEFI, программный рендерер, масштаб 1. Телефон использует VirtIO 2D 480×1040. В первом сценарии подключены батарея, виртуальный модем и [датчики](sensors.md). В сценарии с центром управления нет ни батареи, ни сотового модема. Условные индикаторы скрыты. Тестовые координаты, номер и оператор поступают из эмулятора.

Сценарий `scripts/qemu-sensors.py` подаёт наклон на 42° и 24°, сверяет смещение блика в доке и возвращает телефон в исходное положение. Затем проверяет реакцию на освещённость, сохранение настроек, повороты и попадания после них, блокировку экрана в разговоре и подавление уже нажатого указателя при пробуждении. `scripts/qemu-mobile.py` проверяет жесты шторки, обе темы и яркость.

| Камера после поворота направо | Медиатека |
| --- | --- |
| ![Камера после поворота направо](media/orbita-dec24-sensors-camera-right-logical.webp) | ![Медиатека](media/orbita-dec24-sensors-library-right-logical.webp) |

| Снимок при повороте налево | Видеоплеер |
| --- | --- |
| ![Снимок при повороте налево](media/orbita-dec24-sensors-viewer-left-logical.webp) | ![Видеоплеер](media/orbita-dec24-sensors-video-left-logical.webp) |

Гостевые кадры повёрнуты в логическую ориентацию 1040×480 без масштабирования. Сценарий `scripts/qemu-media-rotation.py` передаёт аппаратные координаты панели и проверяет действия в горизонтальной ориентации.

| Выбор SVG в picture | Перед нажатием | CSS-анимация после нажатия |
| --- | --- | --- |
| ![Выбор SVG в picture](media/orbita-dec24-sensors-picture-web-ready.webp) | ![Перед нажатием](media/orbita-dec24-sensors-motion-web-ready.webp) | ![CSS-анимация после нажатия](media/orbita-dec24-sensors-motion-web-changed.webp) |

Здесь [браузер](browser.md) работает в мобильном окне GOP 600×1024. Убраны только внешние поля вывода 1920×1080. `scripts/qemu-web.py` загружает страницы по HTTP, сверяет запросы и положение элементов. На странице парома проверены перемещение на 118 пикселей, обработчики наблюдателей, прокрутка и сохранение адреса.

| HLS до последнего ответа сервера | Проверка содержимого JAR |
| --- | --- |
| ![HLS до последнего ответа сервера](media/orbita-dec24-sensors-hls-buffered.webp) | ![Проверка содержимого JAR](media/orbita-dec24-sensors-java-review.webp) |

| Вызов между классами Java | Результат программы Windows |
| --- | --- |
| ![Вызов между классами Java](media/orbita-dec24-sensors-java-order.webp) | ![Результат программы Windows](media/orbita-dec24-sensors-compat-result.webp) |

| Вывод sbase echo для Linux и Windows |
| --- |
| ![Вывод sbase echo для Linux и Windows](media/orbita-dec24-sensors-sbase-output.webp) |

ПК использует GOP 1920×1080 в масштабе 1. Проверки выходных данных выполняются по журналу гостя и файлам на тестовом диске. Получение первого кадра [HLS](video.md) проверяется до передачи последнего сегмента. У [Java](java.md) и [интерпретатора x86-64](compat.md) ограниченный набор инструкций и системных вызовов. Запуск нескольких программ не доказывает общую совместимость.

<a id="dec24-motion"></a>

## 24 декабря 2026 года · Касание, съёмка и приложения

| Значок камеры и быстрые настройки | Плашка под пальцем | Выбор оттенка | Сохранённый вид |
| --- | --- | --- | --- |
| ![Значок камеры и быстрые настройки](media/orbita-dec24-motion-home.webp) | ![Плашка под пальцем](media/orbita-dec24-motion-tone-contact.webp) | ![Выбор оттенка](media/orbita-dec24-motion-violet.webp) | ![Сохранённый вид](media/orbita-dec24-motion-reboot.webp) |

| Камера в меню ПК | Переключатели и док |
| --- | --- |
| ![Камера в меню ПК](media/orbita-dec24-motion-launcher.webp) | ![Переключатели и док](media/orbita-dec24-motion-controls.webp) |

| Видоискатель | Запись клипа | Фото и видео в медиатеке | Ролик HLS в браузере |
| --- | --- | --- | --- |
| ![Видоискатель](media/orbita-dec24-motion-camera-live.webp) | ![Запись клипа](media/orbita-dec24-motion-camera-record.webp) | ![Фото и видео в медиатеке](media/orbita-dec24-motion-camera-library.webp) | ![Ролик HLS в браузере](media/orbita-dec24-motion-ts-hls-played.webp) |

| Vue 3 | Выбор маршрута | Назад | Вперёд |
| --- | --- | --- | --- |
| ![Vue 3](media/orbita-dec24-motion-vue-web-ready.webp) | ![Выбор маршрута](media/orbita-dec24-motion-vue-web-changed.webp) | ![Назад](media/orbita-dec24-motion-vue-web-back.webp) | ![Вперёд](media/orbita-dec24-motion-vue-web-result.webp) |

| Тот же маршрут на React 19 | Отправка формы |
| --- | --- |
| ![Тот же маршрут на React 19](media/orbita-dec24-motion-react-web-changed.webp) | ![Отправка формы](media/orbita-dec24-motion-post-web-result.webp) |

| Сведения об APK | Начальное значение | Нажатие +7 | Нажатие −3 |
| --- | --- | --- | --- |
| ![Сведения об APK](media/orbita-dec24-motion-review.webp) | ![Начальное значение](media/orbita-dec24-motion-counter-20.webp) | ![Нажатие +7](media/orbita-dec24-motion-counter-27.webp) | ![Нажатие −3](media/orbita-dec24-motion-counter-24.webp) |

| APK на ПК | Java и проверка вывода на ПК |
| --- | --- |
| ![APK на ПК](media/orbita-dec24-motion-desktop-counter-27.webp) | ![Java и проверка вывода на ПК](media/orbita-dec24-motion-java-redirect.webp) |

| Камера закрыта | Java на телефоне |
| --- | --- |
| ![Камера закрыта](media/orbita-dec24-motion-camera-hidden.webp) | ![Java на телефоне](media/orbita-dec24-motion-java-jar.webp) |

Все кадры получены через QMP в QEMU 10.0.13 с TCG. Масштаб интерфейса 1×.
На ПК используется программный рендер и GOP 1920×1080. Снимки страниц
и окно APK обрезаны до области приложения. Портретные снимки камеры,
оформления, Java и APK сделаны на VirtIO 2D с экраном 480×1040.
Мобильные страницы и HLS сняты в профиле 600×1024 внутри GOP 1920×1080.
Чёрные поля вокруг экрана удалены.

В `scripts/qemu-personalize.py` проверяются удержание, смещение,
отпускание и запись настроек в OrbitaFS до и после перезапуска.
`scripts/qemu-camera.py --portrait` проверяет съёмку и остановку
источника при выходе. Камера эмулируется. Локальный сервер
`scripts/qemu-web.py` регистрирует запросы и события навигации,
`scripts/qemu-hls.py --ts` сверяет кадры с FFmpeg и выдачу PCM.
Для Java и APK использованы [собственные примеры](java.md) и
[проверки установки, выполнения и удаления](apk.md).

<a id="dec24-glass"></a>

## 24 декабря 2026 года · Стекло, оформление и вход

| Цветные значки | Стекло в тёмном меню | Стекло в светлом меню |
| --- | --- | --- |
| ![Цветные значки](media/orbita-dec24-glass-launcher.webp) | ![Стекло в тёмном меню](media/orbita-dec24-glass-clear.webp) | ![Стекло в светлом меню](media/orbita-dec24-glass-clear-day.webp) |

| Оттенок и насыщенность | Настройка истории уведомлений на ПК |
| --- | --- |
| ![Оттенок и насыщенность](media/orbita-dec24-glass-appearance.webp) | ![Настройка истории уведомлений на ПК](media/orbita-dec24-glass-edit-notices.webp) |

| Телефон с 4G | Оформление | Стекло | Свой оттенок |
| --- | --- | --- | --- |
| ![Телефон с 4G](media/orbita-dec24-glass-status.webp) | ![Оформление](media/orbita-dec24-glass-customize.webp) | ![Стекло](media/orbita-dec24-glass-glass.webp) | ![Свой оттенок](media/orbita-dec24-glass-violet.webp) |

| Размер 86% | Сохранённый вид | Браузер в доке | Сброс порядка |
| --- | --- | --- | --- |
| ![Размер 86%](media/orbita-dec24-glass-selected.webp) | ![Сохранённый вид](media/orbita-dec24-glass-reboot.webp) | ![Браузер в доке](media/orbita-dec24-glass-arrange.webp) | ![Сброс порядка](media/orbita-dec24-glass-restored.webp) |

| Касание нижней кромки | После затухания | Возврат домой | Уведомления |
| --- | --- | --- | --- |
| ![Касание нижней кромки](media/orbita-dec24-glass-handle.webp) | ![После затухания](media/orbita-dec24-glass-faded.webp) | ![Возврат домой](media/orbita-dec24-glass-lift.webp) | ![Уведомления](media/orbita-dec24-glass-notifications.webp) |

| Быстрые настройки | Светлая тема | Изменение состава | Перетаскивание |
| --- | --- | --- | --- |
| ![Быстрые настройки](media/orbita-dec24-glass-controls.webp) | ![Светлая тема](media/orbita-dec24-glass-controls-light.webp) | ![Изменение состава](media/orbita-dec24-glass-editor.webp) | ![Перетаскивание](media/orbita-dec24-glass-draft.webp) |

| Сохранённый порядок | Штатные плитки | Передача статистики | Адаптер отключён |
| --- | --- | --- | --- |
| ![Сохранённый порядок](media/orbita-dec24-glass-reboot-panel.webp) | ![Штатные плитки](media/orbita-dec24-glass-reset.webp) | ![Передача статистики](media/orbita-dec24-glass-usb-connected.webp) | ![Адаптер отключён](media/orbita-dec24-glass-usb-unplugged.webp) |

| После Super+L | Выбор профиля | Пользователи после входа |
| --- | --- | --- |
| ![После Super+L](media/orbita-dec24-glass-first-lock.webp) | ![Выбор профиля](media/orbita-dec24-glass-first-choose.webp) | ![Пользователи после входа](media/orbita-dec24-glass-reboot-settings.webp) |

| Экран блокировки | Смена сети и зарядка | Ввод кода |
| --- | --- | --- |
| ![Экран блокировки](media/orbita-dec24-glass-mobile-lock.webp) | ![Смена сети и зарядка](media/orbita-dec24-glass-mobile-lock-charging.webp) | ![Ввод кода](media/orbita-dec24-glass-mobile-passcode.webp) |

### Страницы и медиатека

| Preact и два модуля | Событие и запрос JSON | Отправленная форма |
| --- | --- | --- |
| ![Preact и два модуля](media/orbita-dec24-glass-web-ready.webp) | ![Событие и запрос JSON](media/orbita-dec24-glass-web-changed.webp) | ![Отправленная форма](media/orbita-dec24-glass-web-result.webp) |

| Смешанный альбом | Создание альбома |
| --- | --- |
| ![Смешанный альбом](media/orbita-dec24-glass-photos-library.webp) | ![Создание альбома](media/orbita-dec24-glass-photos-new-album.webp) |

| Плеер и субтитры | Переход по времени MP4 | Ролик HLS в браузере |
| --- | --- | --- |
| ![Плеер и субтитры](media/orbita-dec24-glass-video-info.webp) | ![Переход по времени MP4](media/orbita-dec24-glass-avc-seek.webp) | ![Ролик HLS в браузере](media/orbita-dec24-glass-hls-played.webp) |

| Медиатека | Встроенное видео | Результат формы | Поиск по HLS |
| --- | --- | --- | --- |
| ![Медиатека](media/orbita-dec24-glass-phone-photos-library.webp) | ![Встроенное видео](media/orbita-dec24-glass-phone-web-ready.webp) | ![Результат формы](media/orbita-dec24-glass-phone-web-result.webp) | ![Поиск по HLS](media/orbita-dec24-glass-phone-hls-seek.webp) |

Кадры получены через QMP в QEMU/TCG x86-64 с OVMF и программным рендером
при масштабе 100%. Рабочий стол использует GOP 1920×1080. Для страницы
и медиатеки показана область окна. На телефоне с VirtIO 2D поверхность
имеет размер 480×1040. В тестах перемещения, браузера и медиатеки использован
также запасной вывод GOP, из которого вырезана область телефона 600×1024.
WebP созданы из PPM без изменения масштаба. На кадрах разных проверок
использованы фон «Прилив» или «Люмен» и текущие показания гостевых часов.

`qemu-mobile.py` проверяет жесты и клавиатуру, `qemu-phone.py` перенос в док
и сброс, `qemu-center.py` и `qemu-personalize.py` чтение настроек после
перезагрузки. Оттенок при контрольном касании составил 311°, насыщенность
71%, стекло 68%, размер 86%. Скрипт прочёл эти значения прямо на диске
до и после перезапуска. `qemu-usb-debug.py` проверяет поток метрик
отдельного FTDI. `qemu-accounts.py` использует только тестовые имена
и отдельные виртуальные диски.

Сценарии `qemu-web.py`, `qemu-photos.py`, `qemu-media.py --avc` и
`qemu-hls.py` работают с локально подготовленными файлами и сервером.
Факт открытия URL проверяется по запросам HTTP и закладке на диске,
а перемотка видео проверяется сравнением с эталонными кадрами FFmpeg.
[Браузер](browser.md) · [Форматы видео](video.md) · [Медиатека](photos.md).

<a id="dec24-line"></a>

## 24 декабря 2026 года · Управление звонками

| Входящий | Принят | Домой | Цифры | Журнал |
| --- | --- | --- | --- | --- |
| ![Кнопки ответа](media/orbita-dec24-line-incoming.webp) | ![Таймер](media/orbita-dec24-line-answer.webp) | ![Зелёные часы](media/orbita-dec24-line-on-call-home.webp) | ![Тональный набор](media/orbita-dec24-line-keypad.webp) | ![Пропущенный](media/orbita-dec24-line-missed.webp) |

| Проверка номера перед вызовом | Повторный вызов |
| --- | --- |
| ![Номер](media/orbita-dec24-line-review.webp) | ![Состояние линии](media/orbita-dec24-line-outgoing.webp) |

![Телефон на ПК без модема](media/orbita-dec24-line-phone-pc.webp)

QEMU 10.0.13, TCG, q35, 4 vCPU x86-64, масштаб 100%, программный
растр, полный кадр QMP в WebP. На телефоне VirtIO 2D 480×1040 и
`scripts/qemu-devices.py --calls`. Скрипт проверяет смену цвета и
положения кнопок, локальные AT-команды, ответы модема и отсутствие
номеров в журнале загрузки. На ПК GOP 1920×1080, команда `open phone`
без модема. [Как повторить проверку](mobile-devices.md).

<a id="dec24-devices"></a>

## 24 декабря 2026 года · Показания устройств

| Батарея и 4G | Зарядка и 3G | Без батареи и SIM | Исходящий |
| --- | --- | --- | --- |
| ![Дома](media/orbita-dec24-devices-status.webp) | ![Низкий заряд](media/orbita-dec24-devices-charging.webp) | ![Нет SIM](media/orbita-dec24-devices-empty-slot.webp) | ![Набор](media/orbita-dec24-devices-call-done.webp) |

| Рабочий стол с батареей | Уровень и контроллер |
| --- | --- |
| ![Индикатор](media/orbita-dec24-power-terminal.webp) | ![Сведения о питании](media/orbita-dec24-power-settings.webp) |

| Браузер | Центр управления | Режим полёта | Настройки |
| --- | --- | --- | --- |
| ![Приложение](media/orbita-dec24-devices-browser.webp) | ![В сети](media/orbita-dec24-devices-controls.webp) | ![Без радиосвязи](media/orbita-dec24-devices-flight-controls.webp) | ![Радиосеть](media/orbita-dec24-devices-network.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU x86-64. Телефон использует VirtIO 2D
480×1040, ПК использует GOP 1920×1080, программный растр с масштабом
100%. Полные кадры QMP преобразованы в WebP. Первые три получены
через `scripts/qemu-devices.py` без E1000, остальные с E1000. Все
показания батареи и модема получены от [виртуальных устройств](mobile-devices.md).
Вызов 5551 прошёл через состояния набора, ожидания, соединения и отбоя
в локальной модели, без передачи аудио.

<a id="dec24-panels"></a>

## 24 декабря 2026 года · Жесты и панели телефона

| Шторка на 30% | На 65% | Быстрые настройки | Смена темы | Возврат домой |
| --- | --- | --- | --- | --- |
| ![Касание](media/orbita-dec24-panel-pull-30.webp) | ![Продолжение](media/orbita-dec24-panel-pull-65.webp) | ![Быстрые настройки](media/orbita-dec24-panel-controls.webp) | ![День](media/orbita-dec24-panel-controls-light.webp) | ![Удержание](media/orbita-dec24-panel-lift.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU, x86-64, без сети. Программная отрисовка,
вывод через VirtIO 2D, 480×1040, масштаб 100%. Кадры получены через QMP,
затем преобразованы в WebP. Проверка `scripts/qemu-mobile.py` сопоставляет
пиксели при удержании шторки над Терминалом, изменении яркости и темы,
после закрытия центра и после отмены жеста «Домой». Светлая точка
показывает позицию пальца. [Сценарий и команды](vm.md#проверка-касаний-через-qmp).

| Сохранение и второе сообщение | «В папке» | После смахивания | «Открыть» |
| --- | --- | --- | --- |
| ![История](media/orbita-dec24-panel-alerts.webp) | ![Выделен Notes.txt](media/orbita-dec24-panel-in-files.webp) | ![Осталось одно](media/orbita-dec24-panel-swipe-done.webp) | ![Текст](media/orbita-dec24-panel-in-editor.webp) |

Во втором прогоне подключена E1000 с QEMU user networking. Остальные
параметры изображения те же. В Терминале выполнены `notify Orbita OS`
и `edit /home/user/Notes.txt`. В Редакторе введено `On the go`, затем
Ctrl+S. В левом центре нажатие «В папке» открыло домашний каталог с
выделенным файлом. Вновь открыли шторку, смахнули сообщение Терминала,
нажали «Открыть» у сохранённого файла и сверили текст.

<a id="dec24-portrait"></a>

## 24 декабря 2026 года · Домашний экран и два набора значков

| Без сети | С проводной сетью | Браузер | Терминал |
| --- | --- | --- | --- |
| ![Тёмная тема](media/orbita-dec24-portrait-home.webp) | ![Светлая тема](media/orbita-dec24-portrait-home-light.webp) | ![Браузер](media/orbita-dec24-portrait-browser.webp) | ![Терминал](media/orbita-dec24-portrait-terminal.webp) |

| Приложения в тёмной теме | Приложения в светлой теме |
| --- | --- |
| ![Тёмные значки](media/orbita-dec24-flat-launcher.webp) | ![Светлые значки](media/orbita-dec24-flat-launcher-day.webp) |

Все кадры получены в QEMU 10.0.13, q35, TCG, 4 vCPU, 768 МиБ, масштаб
100%, без кадрирования. Для телефона использован VirtIO 2D с одним
выходом 480×1040 и абсолютным планшетом, для рабочего стола GOP
1920×1080. Исходные PPM из QMP преобразованы в WebP. Команда
`theme light` меняла всю тему во время работы.

`scripts/qemu-mobile.py` проверяет в том числе размер поверхности,
контраст в области часов, правых индикаторов и зоны жестов, запуск
приложений и возврат к прежней сетке свайпом снизу. В первом прогоне
сетевого адаптера и батареи не было. Во втором подключён e1000,
поэтому справа виден глобус. Модем и аккумулятор в этих кадрах
не эмулировались.

<a id="dec24-displays"></a>

## 24 декабря 2026 года · Несколько экранов

| Расстановка на карте | Выбор роли второго монитора |
| --- | --- |
| ![Настройки](media/orbita-dec24-display-settings-1.webp) | ![Режим расширения](media/orbita-dec24-display-roles-1.webp) |

![Подтверждение на новом главном экране](media/orbita-dec24-display-confirm-2.webp)

| Повтор с сохранением пропорций | Главный экран |
| --- | --- |
| ![Зеркало 1280×800](media/orbita-dec24-display-mirrored-1.webp) | ![Оригинал 1024×768](media/orbita-dec24-display-mirrored-2.webp) |

QEMU 10.0.13, q35, TCG, 4 vCPU, 768 МиБ. Программный растр, вывод через
VirtIO 2D, для каждого экрана свой планшет, масштаб интерфейса и выходов
100%. Первый кадр вырезан из снимка QMP по области 914×624 от 155,76.
Остальные кадры показывают всю поверхность соответствующего выхода.

В [проверке с D-Bus](displays.md) `scripts/qemu-displays.py` переставил
экраны мышью, подтвердил главный со второго планшета, выбрал лимит
24 FPS и проверил на диске 74 байта профиля с CRC. Самый короткий интервал
из серии в 102 отправки составил 41 666 мкс с округлением вниз. Таймер вернул
1024×768 после пробы 1280×720. У зеркала поля чёрные, 16 873 из 17 176
точек при сравнении с ближайшим пикселем оригинала попали в допуск
(суммарная разность RGB до 58 при билинейном выводе). Откат по нажатию
на сдвинутой копии, при повороте на 90° и увеличении до 125% проверяет
обратное преобразование указателя. После отключения, подключения и
холодной загрузки сохранённые параметры восстановились.

При 1 vCPU прошёл тот же сценарий с синхронным рендером. Проверены
92 отправки с минимумом 41 666 мкс и 16 871 точка в допуске. Эти данные
характеризуют передачу буферов виртуальному устройству. Для измерения
задержки на физическом мониторе нужен отдельный стенд.

<a id="dec24-photos"></a>

## 24 декабря 2026 года · Фото

| Галерея после экспорта | Просмотр |
| --- | --- |
| ![Галерея](media/orbita-dec24-photos-library.webp) | ![Пейзаж](media/orbita-dec24-photos-lake.webp) |
| **Увеличение двойным щелчком** | **Сведения и гистограмма** |
| ![Деталь](media/orbita-dec24-photos-detail.webp) | ![Данные](media/orbita-dec24-photos-info.webp) |

| Телефон | Сведения | Поворот | Галерея |
| --- | --- | --- | --- |
| ![Снимок](media/orbita-dec24-phone-photos-lake.webp) | ![Сведения](media/orbita-dec24-phone-photos-info.webp) | ![Поворот](media/orbita-dec24-phone-photos-portrait.webp) | ![Новая копия](media/orbita-dec24-phone-photos-library.webp) |

QEMU 10.0.13, TCG, q35, 768 МиБ, Software/GOP 1920×1080, масштаб 100%.
Из кадров QMP взяты окно 914×624 от точки 474,219 и телефон 600×1024
от точки 660,28. Снимки сделаны при 4 vCPU. Повторная проверка на
1 vCPU использовала синхронный режим. На компьютере открытие файла
двойным кликом по значку проверено отдельно от просмотра папки `album`.
В обоих профилях проверены двойное нажатие, возврат к исходному виду,
переход к следующему снимку, изменение размера при открытии сведений
и запись избранного. Образец `alpine.png` сохранил 1 221 157 исходных
байт. У повёрнутой копии 720×1280 совпали все 921 600 пикселей RGB.

Тест использует Pillow, `target/orbita-pkg.img` и временный диск.
Команды запуска из корня проекта

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
python3 -B scripts/qemu-photos.py --out target/photos-desktop
python3 -B scripts/qemu-photos.py --out target/photos-single --single
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-photos.py --out target/photos-phone \
  --efi target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi
```

[Управление и форматы](photos.md) · [Параметры оформления](ui-customization.md#photos)

<a id="dec24-vulkan"></a>

## 24 декабря 2026 года · Vulkan в госте

| Рабочий стол | Меню приложений |
| --- | --- |
| ![Рабочий стол Vulkan](media/orbita-dec24-vulkan-shell.webp) | ![Приложения](media/orbita-dec24-vulkan-launcher.webp) |
| **Видео с субтитрами** | **После сброса виртуального адаптера** |
| ![Видео](media/orbita-dec24-vulkan-video.webp) | ![GOP](media/orbita-dec24-vulkan-reset-calc.webp) |

Кадры окна SDL в отдельном Xvfb на Linux. QEMU 10.0.13, q35, TCG,
4 vCPU, 768 МиБ, OVMF, virtio-tablet и AC’97. Первые три кадра сняты
при 1280×800, 1×, Vulkan через Venus, Mesa llvmpipe 1.3.305, вывод
через ресурс virtio-gpu. Последний кадр снят при 1920×1080, 1×,
CPU/GOP после штатного сброса в специальной сборке.

При перемещении курсора и закрытии меню на неизменившейся минуте
оригиналы RGB совпали по всей поверхности. В отдельном запуске
между двумя снимками сменилась минута и изменилась только зона часов.
После закрытия терминала также восстановился исходный фон.
[Повторяемая проверка команд и файлов](drivers/virtio-gpu-backends.md#проверка-в-qemu)
отдельно требует завершённых кадров, совпадения 65 536 значений и
записи файла с клавиатуры. Кадры перед сохранением в WebP получены
из окна гостя, сравнение выполнялось до кодирования.

<a id="dec24-video"></a>

## 24 декабря 2026 года · видео

| Пауза, субтитры, канал громкости | Контекстное меню |
| --- | --- |
| ![Кадр](media/orbita-dec24-video-paused.webp) | ![Панель](media/orbita-dec24-video-menu.webp) |
| **VirGL · исходный кадр окна** | **VirGL · полный экран** |
| ![Окно](media/orbita-dec24-gl-frame1.webp) | ![F11](media/orbita-dec24-gl-full.webp) |

| Телефон | Сведения | Весь рабочий стол после F11 в GOP |
| --- | --- | --- |
| ![Мобильный плеер](media/orbita-dec24-phone-video-first.webp) | ![Данные ролика](media/orbita-dec24-phone-video-info.webp) | ![Полный экран](media/orbita-dec24-video-full.webp) |

QEMU 10.0.13, TCG, q35, 4 vCPU, 768 МиБ, AC’97 с отключённым
выводом на хост, virtio-tablet, масштаб 100%. На GOP исходный экран
1920×1080. Из QMP PPM вырезаны окно 832×526 с позиции 516,265 и
телефон 600×1024 с позиции 660,28. После перемотки на секунду
проверялась смена изображения. Скрытие субтитров изменило область
текста при неизменном центре кадра. На компьютере программа проверила
F11, Esc и открытие меню, на телефоне тап по центральной кнопке.
В обеих системах после Ctrl+S, Ctrl+→ и ещё одного Ctrl+S прочитаны
два файла в OrbitaFS. Они совпали с JPEG №12 и №13, считая с нуля.
Повторное чтение первого файла дало прежние 1236 байт.

```sh
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
python3 -B scripts/qemu-media.py --out target/video-desktop
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-media.py --out target/video-phone \
  --efi target/orbita-vm-phone/x86_64-orbita-uefi/release/orbita-kernel.efi
```

Для отдельной проверки VirGL запущен такой же диск `seed-media`,
устройство `-vga none -device virtio-vga-gl -display sdl,gl=on`,
Xvfb и Mesa llvmpipe 25.0.7. Зафиксированы capset 1 и 2, запись
`gui first frame on GPU`, открытие `open video /home/user/light.avi`,
смена кадра и текста, F11 и восстановление окна. В этом режиме QMP
не предоставляет поверхность. Сохранено содержимое окна вывода SDL
1280×800 через X11. Замеров производительности физических GPU нет.

<a id="dec24-browser"></a>

## 24 декабря 2026 года · браузер

| Новая вкладка | Недавние страницы |
| --- | --- |
| ![Старт](media/orbita-dec24-browser-home.webp) | ![Локальный HTTP](media/orbita-dec24-browser-recent.webp) |
| **Документ после HTTP 302, 103 и распаковки gzip** | **Загрузки и переход в папку** |
| ![Обсерватория](media/orbita-dec24-browser-page.webp) | ![Загрузки](media/orbita-dec24-browser-downloads.webp) |
| **Переключение вкладок** | **Поиск, масштаб и приватность** |
| ![Обзор](media/orbita-dec24-browser-tabs.webp) | ![Параметры](media/orbita-dec24-browser-settings.webp) |

| Мобильная панель | Ввод адреса | Документ из OrbitaFS | Вкладки |
| --- | --- | --- | --- |
| ![Старт](media/orbita-dec24-phone-browser.webp) | ![Ввод](media/orbita-dec24-phone-browser-address.webp) | ![Документ](media/orbita-dec24-phone-browser-document.webp) | ![Вкладки](media/orbita-dec24-phone-browser-two-tabs.webp) |

Оба гостя используют QEMU TCG, Software/GOP, масштаб 100%, 1920×1080.
Кадры рабочего стола обрезаны до окна 936×656 с полями, телефона до
области 600×1024. Прямое преобразование QMP PPM в WebP.
На компьютере `scripts/qemu-browser.py` использует e1000 и локальный
HTTP-сервер на случайном порту. Проверяются адрес после перенаправления,
закладка, индекс загрузок и все 322 байта документа через повторное
монтирование временного образа в режиме чтения. Переход между вкладками
не вызвал дополнительного GET. В `scripts/qemu-phone.py` сеть отключена.
Путь `/home/user/readme.md` введён касаниями. Проверены обе рамки активной
карточки, текст и возврат к первой вкладке. Это отдельная проверка
мобильной оболочки x86-64 в QEMU, физический телефон не использовался.

```bash
cargo build --locked --release -p orbita-build --example gui_workflow_disk
cargo kernel --locked
cargo kernel --locked --features phone --target-dir target/orbita-vm-phone
python3 -B scripts/qemu-browser.py --out target/browser-review
python3 -B scripts/qemu-phone.py --out target/phone-review
```

Требуются `target/orbita-pkg.img` и OVMF. Скрипты ожидают новые каталоги
вывода. Параметры `--code`, `--vars` и `--qemu` принимают локальные пути.

<a id="dec24-terminal"></a>

## 24 декабря 2026 года · терминал и экранная клавиатура

QEMU q35 TCG, OVMF, 4 vCPU, 768 МиБ, Software/GOP 1920×1080,
100%. Рабочая область терминала показана с небольшим полем вокруг окна.

| Во второй вкладке `cd /etc`, `pwd` и `ls` | Поиск `etc` через Ctrl+Shift+F |
| --- | --- |
| ![Разные каталоги](media/orbita-dec24-term-tabs.webp) | ![Четыре вхождения](media/orbita-dec24-term-output.webp) |
| **После команды `theme light`** | **Скопировали двойным щелчком имя network.toml и Ctrl+Shift+C** |
| ![Светлое окно](media/orbita-dec24-term-light.webp) | ![Команда echo](media/orbita-dec24-term-copy.webp) |
| **Меню вкладок и команд** | **Два увеличения шрифта** |
| ![Меню](media/orbita-dec24-term-options.webp) | ![Масштаб](media/orbita-dec24-term-large.webp) |

В отдельном запуске телефонного профиля `scripts/qemu-phone.py` нажал
каждую букву команды `echo orbita`, пробел и клавишу возврата через
виртуальный планшет. Проверка сопоставила пиксели аргумента и ответа
в разных строках на экране 600×1024.

<img src="media/orbita-dec24-terminal-command.webp" width="366" alt="Над экранной клавиатурой ряд стрелок и модификаторов, в терминале показан результат echo">

<a id="dec24-editor"></a>

## 24 декабря 2026 года · редактор и уведомления на телефоне

QEMU q35 TCG, 4 vCPU, 768 МиБ, OVMF, AHCI, Software/GOP 1920×1080
при масштабе 100%. Кадры обрезаны вокруг окна и по границам
телефонной области 600×1024.

| Ctrl+H и поиск Orbit | Заменили оба вхождения на Orbita, увеличили до 120% |
| --- | --- |
| ![Поиск](media/orbita-dec24-editor-replace.webp) | ![После замены](media/orbita-dec24-editor-applied.webp) |
| **Вкладки с HTML и CSS своего окна** | **Меню «Вид» в светлой теме** |
| ![Подсветка CSS](media/orbita-dec24-editor-code.webp) | ![Выделили слово двойным щелчком](media/orbita-dec24-editor-menu.webp) |

В CSS изменили ширину вкладок с 192 до 156 пикселей.
Сохранение через Ctrl+S применило параметры в открытом окне.
На снимке остались доступны все три документа.

![После изменения параметра](media/orbita-dec24-editor-reload.webp)

С виртуального планшета открыли Редактор, набрали текст с физической
клавиатуры гостя и добавили `ok` экранными клавишами. Два отдельных
запуска с проверкой записи и поиска.

| После нажатия «Сохранить» | Совпадение в последней строке |
| --- | --- |
| ![Уведомление в строке состояния](media/orbita-dec24-editor-banner.webp) | ![Поиск на телефоне](media/orbita-dec24-editor-result.webp) |

| Повторное сохранение, Ctrl+T | Касание уведомления вернуло к документу |
| --- | --- |
| ![Новая вкладка](media/orbita-dec24-tap-before.webp) | ![Вкладка с заметкой](media/orbita-dec24-tap-after.webp) |

<a id="dec24-repeat"></a>

## 24 декабря 2026 года · повторная загрузка оформления

Два вызова `ui calculator reload` через историю Терминала с интервалом меньше полутора секунд.
Видна одна карточка, в истории одна запись об успешном применении и приветствие.
QEMU q35 TCG, OVMF, AHCI, 4 vCPU, 768 МиБ, Software/GOP 1920×1080, 100%.
Справа фрагмент следующего кадра с раскрытым центром управления.

| Терминал и результат | Уведомления |
| --- | --- |
| ![Дважды применён один дизайн](media/orbita-dec24-repeat.webp) | ![История](media/orbita-dec24-notice-history.webp) |

<a id="dec24-calc"></a>

## 24 декабря 2026 года · калькулятор и меню приложений

Кадры из двух загрузок QEMU q35 TCG, 4 vCPU, 768 МиБ, OVMF, AHCI,
Software/GOP 1920×1080 при 100%. Окна обрезаны по границам,
телефон занимает 600×1024 в центре того же буфера.

| Обычный режим | Инженерный режим | Записи разных режимов |
| --- | --- | --- |
| ![200 плюс 15 процентов](media/orbita-dec24-calc-percent.webp) | ![Расчёт в градусах](media/orbita-dec24-calc-degree.webp) | ![История](media/orbita-dec24-calc-log.webp) |

В первом окне сохранили 1375 в память, вернули через Ctrl+R,
набрали `200+15` и нажали %. Щелчок по названию режима открыл
инженерную клавиатуру. Из истории вернули расчёт в градусах.
Через «Правка» скопировали ответ и вставили в очищенное поле,
затем сменили тему.

| Светлая тема | Свой радиус кнопок | Сенсорный ввод |
| --- | --- | --- |
| ![После вставки](media/orbita-dec24-calc-light.webp) | ![Радиус 24 пикселя](media/orbita-dec24-calc-custom.webp) | ![Касания в госте](media/orbita-dec24-calc-touch.webp) |

В «Вид → Править HTML и CSS» сменили `--key-radius` с 7 на 24 px.
Ctrl+S применил дизайн, история осталась доступна и новый расчёт
`cos(60)+10` дал `10.5`. В телефонном профиле через virtio-tablet
нажали sin, 3, 0, ), +, 9, √x и =. Ответ `3.5` остался доступен
в истории. Проверка не охватывает физические устройства.

Дополнительно `scripts/qemu-workspace.sh` в госте с 512 МиБ и qemu64
проверил вложенную папку, CRLF после вырезания и вставки, запуск
скрипта, поиск команд, переход к черновику и обмен с калькулятором.
После двух вычислений и возврата к первой записи через стрелки
терминал записал в `/home/user/calc-proof.txt` точные байты
`calc:-13.676543210987654321098766`. Результат прочитан из образа AHCI.

![Изменение CSS прямо в гостевой ОС](media/orbita-dec24-calc-draft.webp)

<a id="dec24-files"></a>

## 24 декабря 2026 года · Проводник и рабочий стол

Кадры QMP из Orbita на QEMU q35 с TCG, 4 vCPU, 768 МиБ, OVMF,
виртуальным планшетом и AHCI. Вывод Software/GOP 1920×1080 при 100%.
Области окон и телефонного экрана обрезаны по границе без изменения масштаба.

| Выделение в сетке | Тот же файл после переключения на список |
| --- | --- |
| ![Фотография и сведения о ней](media/orbita-dec24-files-selected.webp) | ![Подписи списка и просмотр](media/orbita-dec24-files-list.webp) |
| **Картинка для калькулятора** | **Значок тега и ширина панели после загрузки с диска** |
| ![Alpine в настройках](media/orbita-dec24-icons-assigned.webp) | ![Сохранённые настройки Проводника](media/orbita-dec24-files-restored.webp) |

Через правый клик добавили `Alpine.png` в коллекцию. Из Настроек применили
картинку к калькулятору и выполнили `icon tag work @Alpine`. После
`ui files edit` поменяли в редакторе `--sidebar-width` с 212 на 252 px
и сохранили. После загрузки с копии того же диска панель и назначения
сохранились. Затем выполнили `icon calculator default`, `ui files reset`,
создали пустую папку `TestEmpty` и переименовали `MoveThis` в `Moved`.
При следующей загрузке проверили возвращение исходной ширины, отсутствие
старого файла и сохранение пользовательского значка у метки.

![Папка, созданная через меню рабочего стола и открытая двойным щелчком](media/orbita-dec24-double-folder.webp)

В портретном профиле 600×1024 удержали фотографию, установили PNG,
открыли «Обзор» и дважды провели вверх по списку значков «Рабочих».
Коснулись последнего варианта `Alpine`. Значок появился рядом с названием
метки, в журнале подтверждена запись в OrbitaFS.

| Длительное нажатие | Импорт | Назначение |
| --- | --- | --- |
| ![Действия с фото](media/orbita-dec24-hold-photo.webp) | ![Уведомление о добавлении](media/orbita-dec24-phone-import.webp) | ![Изменённый значок](media/orbita-dec24-mobile-tagged.webp) |

[Проводник](explorer.md) · [Сохранение файлов](fs-mirror.md) ·
[Настройка макетов](ui-customization.md)

<a id="dec24-region"></a>

## 24 декабря 2026 года · настройки и работа с диском

Два запуска QEMU q35, TCG, 4 vCPU, 768 МиБ, OVMF и Software/GOP.
Исходные кадры 1920×1080 при масштабе 100% взяты через QMP.
Для пар с настройками оставлена область окон в исходном масштабе.
Во втором запуске использована копия диска OrbitaFS после синхронизации.

| Данные адаптера e1000 | Вставка в Редактор через Ctrl+V |
| --- | --- |
| ![Проводное соединение](media/orbita-dec24-network.webp) | ![Содержимое буфера](media/orbita-dec24-pasted.webp) |
| **Разрешения баннеров** | **Ночной свет после перезапуска** |
| ![Уведомления](media/orbita-dec24-day-notice.webp) | ![Расписание](media/orbita-dec24-night-restored.webp) |

Проверили смену UTC на Токио, расписание 21:00–07:00 и шаблон
перевода `locale new de-DE`, затем `locale load de-DE`. Восстановлены
UTC+09:00, 45% и английские подписи шаблона из 26 ключей. Остальные
строки остались на русском. В поле поиска региона набрали `moscow`,
нажали Enter для открытия списка и ещё раз для подтверждения. На часах
в Токио было 09:48, в Москве 03:48. Фильтр автоматически включился.
Затем вернули встроенный перевод, выключили расписание через `night 0`
и сменили тему.

| Переключение региона с активным расписанием | Полный список в светлой теме |
| --- | --- |
| ![Москва и ночной свет](media/orbita-dec24-selected.webp) | ![Прокрутка к текущему городу](media/orbita-dec24-day-zones.webp) |
| **Настройка панели** | **Курсор и значки** |
| ![Режим панели](media/orbita-dec24-day-desk.webp) | ![Выбор приложения](media/orbita-dec24-day-ico.webp) |

В третьем чистом запуске проверили, что команда `theme light`
в открытом через Ctrl+Alt+T Терминале переключает тему и не попадает
в активный поиск города. После Alt+F4 первый запрос `tokyo` сохранился
и вернул один результат с UTC+09:00.

[Правила поясов и интервалов](desktop-design.md) ·
[Пакеты перевода](localization-packs.md)

<a id="dec24"></a>

## 24 декабря 2026 года · оформление, уведомления и навигация

Виртуальная машина QEMU q35 с TCG, OVMF, Software/GOP 1920×1080.
Масштаб интерфейса 100%. Все кадры получены через QMP `screendump`
и сжаты в WebP. На рабочем столе 4 vCPU, 768 МиБ памяти и
`virtio-tablet`. Микшер проверялся с виртуальным AC’97 без вывода
на физическое устройство.

| Рабочий стол | Меню приложений по Super |
| --- | --- |
| ![Ночной фон](media/orbita-dec24-desktop.webp) | ![Приложения](media/orbita-dec24-launcher.webp) |
| **После смены темы** | **Центр с уведомлениями** |
| ![Светлая панель](media/orbita-dec24-day-center.webp) | ![История](media/orbita-dec24-center-notice.webp) |
| **Настройки до правки** | **Кнопки окна после правки оболочки** |
| ![Штатное оформление](media/orbita-dec24-appearance.webp) | ![Вариант dots](media/orbita-dec24-dots.webp) |
| **Изменение ширины панели** | **Отказ при неверном значении** |
| ![Применённый CSS](media/orbita-dec24-edit-settings.webp) | ![Ошибка в CSS](media/orbita-dec24-bad-settings.webp) |
| **После перезапуска** | **Микшер после перезапуска** |
| ![Ширина восстановлена](media/orbita-dec24-restored.webp) | ![Общий уровень сохранён](media/orbita-dec24-sound.webp) |

[Дневной фон без открытых окон](media/orbita-dec24-day.webp)

В госте открыли `ui settings edit`. Изменили ширину панели с 232
до 274 px, затем вставили ошибку `274xpx` и снова сохранили файл.
После перезапуска с прежним диском остались панель 274 px, светлая
тема и уровень мастера 48%. Отдельно проверили стиль кнопок окна
`dots` через `ui shell edit`. [Описание схемы](ui-customization.md).

На отдельной машине без постоянного диска `scripts/qemu-notice-burst.py`
отправил пять событий. Разница с исходным фоном в четырёх первых
проверяемых полосах составила 100%, в пятой 0%. При включении
«Не беспокоить» и после выхода из него все пробы над фоном дали 0%.
Эти два кадра уменьшены до 960×540.

| Четыре последних события | После включения «Не беспокоить» |
| --- | --- |
| ![До включения](media/orbita-dec24-four.webp) | ![После](media/orbita-dec24-quiet.webp) |

### Портретная область гостя

Для телефонного профиля показана область 600×1024 с левого верхнего
угла (660, 28) без изменения масштаба. 2 vCPU и 512 МиБ. Тест
`scripts/qemu-phone.py` проверял загрузку таблиц страниц, запуск второго
ядра, переходы по касанию, выполнение `echo orbita` экранной клавиатурой,
перестановку значков удержанием и возврат в список разделов.

| Домой | Ввод команды | Смахивание сверху |
| --- | --- | --- |
| ![Сетка](media/orbita-dec24-phone-home.webp) | ![Терминал](media/orbita-dec24-phone-command.webp) | ![Плитки](media/orbita-dec24-phone-center.webp) |
| **Перенос Браузера в док** | **Поиск по настройкам** | **Оформление** |
| ![Редактирование](media/orbita-dec24-phone-arrange.webp) | ![Список](media/orbita-dec24-phone-settings.webp) | ![Палитра и обои](media/orbita-dec24-phone-appearance.webp) |

<a id="dec23"></a>

## 23 декабря 2026 года · рабочий стол и телефон

Кадры из гостя во время разработки [обновления](desktop-update.md).
QEMU q35, TCG, OVMF, программный вывод UEFI GOP 1920×1080.
Снимки получены через QMP screendump и перекодированы в WebP
в исходном разрешении. В настольном профиле 4 vCPU и 768 МиБ,
для сценария калькулятора 512 МиБ. Масштаб 100%, кроме отмеченных
кадров с масштабом 125%. Телефонный профиль работает с 2 vCPU
и 512 МиБ, портретная область 600×1024 по центру кадра. Клики
и жесты передавались виртуальным планшетом virtio-tablet.

| Меню приложений | Светлая тема и настройки дока, 125% |
| --- | --- |
| ![Поиск и сетка](media/orbita-dec23-launcher.webp) | ![Панель, курсор и док](media/orbita-dec23-desktop.webp) |
| **Подтверждение масштаба 125%** | **Звуковые каналы после перезапуска с AC’97** |
| ![Таймер отката](media/orbita-dec23-scale.webp) | ![Сохранённые уровни микшера](media/orbita-dec23-mixer.webp) |
| **Сведения о пакете до установки** | **Общий прогресс в терминале и уведомлении** |
| ![Подтверждение для images](media/orbita-dec23-review.webp) | ![Запись пакета](media/orbita-dec23-progress.webp) |
| **Отмена повторной установки через Ctrl+C** | **Запуск с диска после отмены и перезагрузки** |
| ![Сообщение об отмене](media/orbita-dec23-cancel.webp) | ![Фото после отключения диска доставки пакетов](media/orbita-dec23-reboot.webp) |
| **Браузер со вкладками** | **Уведомление о сохранении страницы** |
| ![Стартовая страница](media/orbita-dec23-browser.webp) | ![Файл и папка в центре уведомлений, кадр до добавления вкладок](media/orbita-dec23-notice.webp) |
| **Первый двойной щелчок по файлу** | **Второй двойной щелчок по фото** |
| ![Открытие Alpine из рабочего стола](media/orbita-dec23-photo.webp) | ![Увеличенный фрагмент](media/orbita-dec23-zoom.webp) |
| **Последний кадр AVI** | **Восстановление результата из истории** |
| ![Клип Spiral в проигрывателе](media/orbita-dec23-video.webp) | ![Калькулятор и окно терминала](media/orbita-dec23-calc.webp) |
| **Телефонная оболочка** | **Команда с экранной клавиатуры** |
| ![Домашний экран](media/orbita-dec23-phone.webp) | ![Команда echo и ответ в терминале](media/orbita-dec23-keyboard.webp) |

Снимок уведомления получен на промежуточной сборке до добавления
вкладок. Сценарий калькулятора дополнительно сверяет сохранённый
в файл результат побайтно. [Телефонный сценарий](vm.md) проверяет
смену экранов и вывод команды по пикселям гостя.

## Архив снимков рабочего стола

## Проверки пакетов SDK на ПК

В следующих кадрах [браузер SDK](sdk-browser.md) и [Servo](browser-servo.md)
запущены с указанными версиями пакетов и параметрами QEMU. Отдельные
сценарии для [встроенного браузера](browser.md) приведены выше.

## Servo в окне браузера, 23 декабря 2026

![HTML со стилями и результатом JS внутри Orbita](media/orbita-browser-servo.png)

QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, 17 пакетов, GOP 1920×1080,
масштаб 100%, тёмная тема. Кадр получен через QMP после трёх HTTP-ответов
200 на HTML, CSS и JS с локального сервера. Проверены сообщение JavaScript
`Orbita Servo JS 42`, цвета карточки и результата, одна загрузка без паники
и завершение браузера с кодом 0. [Как повторить тест](browser-servo.md).

[Выходное изображение самого Servo](media/orbita-servo-page.png) имеет размер
320×240. Это отдельная [проверка WebRender и Mesa](elf-graphics.md)
в WHPX на 2 vCPU и 2048 МиБ без масштабирования и оформления окна.

[Кадр example.com по HTTPS](media/orbita-servo-https.png) получен 23 декабря
2026 года в Servo 0.9.0, WHPX, 2 vCPU, 2048 МиБ, e1000, WebRender с Mesa
softpipe, 320×240 при 100%. Гость сам выполнил DNS, TCP и TLS.
[Условия и проверка PNG](elf-graphics.md#публичный-сайт-по-https).

## Поиск в интернете из Orbita, 23 декабря 2026

![Результаты поиска DuckDuckGo в Orbita](media/orbita-browser-search-results.png)

QEMU q35, WHPX, 4 vCPU, 1024 МиБ, e1000, 17 пакетов, GOP 1920×1080,
масштаб 100%, тёмная тема. Проверка проводилась на ядре с предыдущим
оформлением панели. Браузер получил по HTTPS страницу
`https://html.duckduckgo.com/html/?q=orbita`. Ответ HTTP 200,
33 391 байт за 2426 мс. Действовала политика CSP, поэтому использован
статический режим. Подписи All Regions и Any Time отображаются по одной
строке. Видны ссылки и описания результатов на русском и английском.

```sh
python scripts/qemu-browser-web.py --summary --capture --site search --site google-search --site youtube
```

Для запуска нужен также [стенд с QEMU и образом](../scripts/qemu-browser-web.py).
Кадр подтверждает отображение поисковой выдачи DuckDuckGo.

## Загрузка, меню и развёрнутое окно, 23 декабря 2026

| Этап загрузки пакетов | Меню на границе окна | Браузер после F11 |
| --- | --- | --- |
| ![Планета на орбите](media/orbita-boot-planet.png) | ![Меню рабочего стола](media/orbita-popup-contrast.png) | ![Светлая панель и адресная строка](media/orbita-panel-browser.png) |

Полные кадры QMP `screendump` в PNG. В обоих запусках QEMU q35,
WHPX, OVMF, 4 vCPU, 1 ГиБ, SSE2, Software/GOP 1920×1080, масштаб 1×,
17 пакетов, чистые виртуальные диски. В первом запуске снимки сделаны
по четырём маркерам загрузки. В таблице показан момент после
`esp fat mounted`. Положение планеты зависит от стадии запуска.

Во втором запуске приложение `browser` получило контрольную страницу
через HTTP из тестового сервера QEMU. Правая кнопка на рабочем столе
в точке (290, 405) открыла меню поверх границы окна. После Esc
и F11 снят кадр развёрнутого окна. Затем повторили действия после
`theme light` в терминале. При ширине 1920 px кнопки управления окном
остались в верхней полосе. Вместимость области страницы увеличилась.
Эта проверка охватывает поведение оболочки. Для контраста текста на
светлых и тёмных участках фона есть отдельный тест с проверкой пикселей.

## Видео, звук и просмотр фото, 23 декабря 2026

![Встроенный ролик на скорости 1,25×](media/orbita-video-speed.png)

QEMU q35 с WHPX, 4 vCPU, 512 МиБ, OVMF, Software/GOP 1920×1080,
масштаб 1×, AC’97 с записью в WAV. Это кадр QMP `video.ppm`
в формате PNG без обрезки. После закрытия Терминала продолжает
работать самостоятельный процесс `video`. В кадре демонстрационная
сцена 640×360, 30 кадров/с, H.264 с AAC-LC.

В этом прогоне использовались ядро SSE2 и 17 пакетов из `dm build`.
Копия FAT16 содержит дополнительное контрольное изображение, все
12 727 296 байт области пакетов совпадают с исходным образом.
[Сценарий](../scripts/qemu-media-ui.py) запущен с ключами
`--measure --audio --decoder --controls --detail`. До первого
снимка экрана в трёх интервалах при 1× замерено по 30,0 кадра/с,
при 1,25× ещё два интервала дали 37,8 и 37,5. За эти пять интервалов
приложение не пропустило ни одного кадра. Максимальный промежуток
между передачами составил 58 мс при 1× и 29 мс при 1,25×.
Счётчик отражает передачу кадров из плеера в SDK. Частота вывода
на монитор и стабильные 60 кадров/с в этой проверке не измерялись.

Проверены изменение скорости с клавиатуры, кнопкой и через меню,
пауза, шаг по кадру в обе стороны, громкость, отключение звука,
перемотка и возобновление по щелчку. Запись AC’97 разобрана отдельно
после прогона. В первых четырёх секундах WAV найден сигнал запуска
длительностью 436 мс с пиком 441 из 32767. На отрезке 53–55 с после
выхода из паузы пик составил 4019. Среди 192 000 отсчётов стерео
при 48 кГц не было участка тише пяти единиц длительностью от 1 мс.

![Центр Alpine.png после увеличения и меню Shift+F10](media/orbita-photo-zoom.png)

В той же ВМ открыт `Alpine.png` размером 1280×720. Пробел переключил
просмотр с целого снимка на область 640×360 из оригинала, в которой
одному пикселю файла соответствует один пиксель экрана. В кадре
QMP `images-menu.ppm` видно меню Shift+F10. Первая версия проверки
искала его внутри фотографии и остановилась. На этом кадре меню
расположено под фотографией. При сравнении с кадром до открытия меню
в правильной области изменились 123 227 цветовых компонентов.

В более раннем проходе [сценария](../scripts/qemu-media-ui.py) с
`--measure --audio --decoder --controls` и образом `pack-all --load-smoke`
до начала захвата кадров частота передачи в SDK составила 26,4–28,7
кадра/с при 1× и 33,0–37,4 при 1,25×. Сборка на хосте продолжалась.
Самый длинный интервал составил 123 мс. В консоли декодирование
240 кадров и 192 000 отсчётов заняло 2,936 с. Звук запуска длился
436 мс, пик 441 из 32767. После возобновления фильма пик составил
4019 из 32767. В этом прогоне проверены пауза, изменение скорости,
одиночные шаги, громкость, открытие и закрытие меню, перетаскивание
по шкале и возврат к воспроизведению по щелчку. Замер предшествует
группировке PCM и изменению отступов панели.

## Шесть приложений и обои Lagoon, 23 декабря 2026

![Шесть окон и фотография Alpine на рабочем столе](media/desktop-six-lagoon.png)

QEMU q35, WHPX, 4 vCPU, 512 МиБ, UEFI GOP, программная отрисовка,
1920×1080 и масштаб 100%. Кадр `stationary.png` получен через QMP.
Открыты Настройки, О системе, Изображения, Проводник, Монитор системы
и Калькулятор. Фоновую нагрузку создают два процесса чтения файлов.
Монитор и сведения о системе показывают 512 МиБ установленной памяти.
У Калькулятора есть кнопки сворачивания и закрытия.

В `scripts/qemu-parallel-ui.py` включены параметры `--load --wallpaper
lagoon --photo-fit --intervals 2 --pointer --drag-delay-ms 3`.
Для `Alpine.png` проверено соответствие фотографии по 97 точкам в каждой
из двух тем. Время вывода и задержки указаны в
[результатах замера](render-performance.md).

## Стили страниц и консоль браузера, 23 декабря 2026

Кадры QMP `screendump` на чистом виртуальном диске. QEMU WHPX, q35,
OVMF, 4 vCPU, 768 МиБ, e1000, Software/GOP 1920×1080, масштаб 1×.
Сценарий [qemu-sdk-browser.py](../scripts/qemu-sdk-browser.py) запускался с
`--styles --modules --video --react target/react-check/node_modules`.
HTTP-сервер хоста отдавал только файлы и данные. Весь разбор HTML,
вычисление CSS, запуск QuickJS и отрисовка выполнялись в госте.

| Кадр | Что проверил сценарий |
| --- | --- |
| [Путевой журнал](media/orbita-browser-styles.png) | Карточки получены из HTML с внешней таблицей стилей и `@import`. Сравнение пикселей двух колонок, переключение F9 без повторной загрузки, выбор видимой ссылки с клавиатуры и GET на `/style-ok`. |
| [Консоль](media/orbita-browser-console.png) | Тестовая страница намеренно вызвала исключение в первом скрипте. Второй загрузил модули, обновил прогноз по таймеру. Ctrl+Shift+J открыл журнал с ошибкой и двумя сообщениями. По ссылке браузер перешёл на `/measure-42`. |

Тот же прогон проверил ReactDOM 18, обновление состояния из ответа
`fetch` и переход на `/mounted-42`, передачу MP4 нативному плееру
и штатное закрытие обоих процессов.

Позднее повторный прогон с теми же параметрами проверил загрузку
трёх ресурсов через одно соединение HTTP/1.1. Импорт CSS использовал
Brotli. При открытии инспектора F12 изменилась высота документа.
Сценарий сверил цвет колонки и запрос `/compact?mode=narrow` из
`matchMedia`, затем закрыл панель и проверил восстановление цвета.

## Браузер, SDK и звук, 21–22 декабря 2026

QEMU WHPX, q35, OVMF, 4 vCPU, 512 МиБ, Software/GOP 1920×1080, масштаб
1×. Кадры получены через QMP `screendump` на отдельных чистых дисках.
Для внешнего HTTPS выбрана модель CPU max и включена сеть e1000.

| Кадр | Действия и наблюдения |
| --- | --- |
| [Браузер](media/orbita-browser.png) и [инспектор](media/orbita-devtools.png) | В [qemu-sdk-browser.py](../scripts/qemu-sdk-browser.py) HTTP-сервер отдаёт HTML и PNG. F12 открывает и закрывает панель, Tab и Enter переводят на маршрут. Проверены переход назад и закладки. |
| [React 18.3.1](media/orbita-react.png) | С флагом `--react` укажите каталог node_modules с production UMD React и ReactDOM 18. Страница создаёт ссылку с помощью `useState`. После нажатия Enter сервер зарегистрировал GET на `/mounted-42`. |
| [Google](media/orbita-google.png) | В адресной строке введён `https://www.google.com/`. Виден логотип, форма и русские подписи. Часть глифов отсутствует. На YouTube появились только служебные ссылки. |
| [Проверка версий](media/orbita-ports.png) | Сетевой запрос к пяти upstream-проектам. На кадре синхронная проверка из ранней сборки. Сейчас для того же режима доступен `ports --wait check all`. |
| [Два модуля Node.js](media/orbita-node-libs.png) | [qemu-web-ports.py](../scripts/qemu-web-ports.py) запрашивает сборку из терминала гостя. Журнал подтверждает выход фоновой задачи с кодом 0, повторный тест с диска и значение 42 при разборе строки. |
| [Меню Summit](media/orbita-menu.png) | Образ с hello, sysinfo, terminal и orbit-note из `sdk/ui-template`. После `bg orbit-note` клавиши Tab и Shift+F10 открыли меню на картинке. Enter изменил значение с 0 м на 100 м. |
| [Плеер MP4](media/orbita-mp4.png) | [qemu-media-ui.py](../scripts/qemu-media-ui.py) с `--audio` включает AC’97 и записывает WAV. Движение и пауза проверены по области видео, громкость по выходному сигналу. Флаг `--video` в тесте браузера проверяет передачу файла отдельному процессу. |

Для сетевых тестов хост только отдаёт файлы или предоставляет сетевое
подключение QEMU. Вёрстка страницы, исполнение JavaScript и декодирование
изображений выполняются пакетом browser внутри гостевой системы.

## Видео и фотографии, 21 декабря 2026

QEMU WHPX, q35, OVMF, четыре vCPU, 512 МиБ, Software/GOP, 1920×1080,
масштаб 1×. Обычное ядро и образ с 14 пакетами. Кадры получены
командой QMP `screendump` в одной загрузке на чистом диске.

| Плеер с демонстрацией | Просмотр файла с рабочего стола |
| --- | --- |
| ![Видеоплеер, позиция и шкала времени](media/orbita-video.png) | ![Окно фотографии с именем файла](media/orbita-images.png) |

[Сценарий](../scripts/qemu-media-ui.py) запускает оба процесса из
Терминала. Внутри изображения плеера изменились 60 298 компонент RGB.
После паузы кадр сохранился. Стрелки переместили воспроизведение вперёд
и вернули первый кадр с точностью до пикселя. Щелчок в середине шкалы
изменил кадр на паузе. После продолжения изменились 60 384 компоненты.
Просмотрщик получил фотографию 640×400 и сохранил картинку при повторном
снимке. Оба процесса закрылись по Ctrl+W с кодом 0.

## Шесть приложений SDK, 21 декабря 2026

QEMU на Windows с WHPX, q35, OVMF, 4 виртуальных CPU, 512 МиБ,
Software/GOP, 1920×1080, масштаб 1×. Сборка SSE2 с шестью
флагами автозапуска и обычным образом из 14 пакетов.
Снимки QMP сохранены в PNG с исходным разрешением.

| После вычисления 6 × 7 | После переключения темы |
| --- | --- |
| ![Калькулятор, Проводник, Монитор, Изображения, Настройки и О системе в тёмной теме](media/orbita-parallel-dark.png) | ![Те же окна и история вычислений в светлой теме](media/orbita-parallel-light.png) |

[Сценарий](../scripts/qemu-parallel-ui.py) разложил окна мышью через
QMP. Проверены шесть разных процессов в одной загрузке, работа таймера
Монитора, результат 42, смена темы в обе стороны и закрытие Настроек.
После ошибочной записи CSS область Калькулятора осталась побитово
прежней. Пустой допустимый CSS изменил её, а `ui reset calculator`
восстановил исходные пиксели. После `lang en`, `run hello` и нового
`bg settings` второе вычисление 8 − 3 дало 5 с двумя записями истории.
В отдельном прогоне Проводник перешёл на вторую страницу каталога,
открыл домашнюю папку и показал содержимое `hello-note.txt`.

После переключения языка Калькулятор скопировал результат 5 в буфер
обмена. Действия `e` в Проводнике и `i` в Настройках открыли полные
окна через `VIEW_OPEN`. Видны адрес корня, сведения о текущей папке,
раздел выбора языка и исправленные подписи графика Монитора. Часть
динамических строк пакетов остаётся на русском. Условия съёмки те же.

| Сведения о папке | Язык и ввод |
| --- | --- |
| ![Проводник и сведения о корневом каталоге](media/orbita-sdk-explorer.png) | ![Полные Настройки и выбор раскладки](media/orbita-sdk-settings.png) |

Сценарий `persistence` проверил обычную сборку без автозапуска окон.
Калькулятор открывался через поиск в лаунчере. После записи пустого
пользовательского CSS и второй загрузки с того же диска область
290×330 пикселей совпала с пользовательским вариантом, после
`ui reset calculator` со штатным. В обоих сравнениях отличий нет.
Проверка обнаружила зависимость от масштаба во время анимации открытия.
После исправления кэша шрифтов повторный прогон прошёл.

[Команды запуска](desktop-runtime.md) · [Время кадра и ввода](render-performance.md)

## Предыдущие снимки

Кадры из живого запуска, а не концепт интерфейса. Исходный профиль:
QEMU 10.0.13 (TCG), OVMF, q35/qemu64, 4 виртуальных CPU, 512 МиБ,
1920×1080, Software/UEFI GOP. Галерея обновлена в сборке
на базе [`da51f4f`](https://github.com/Nopass0/orbita/commit/da51f4f0d4bbbd8b1ea4663a47fd048b4f54e131)
с патчем счётчика обновлений гостя. Снимки из QMP screendump,
уменьшены до 1440×810 и перекодированы в WebP. VirGL, OpenGL-хост
и физическое железо не проверялись. «Обн/с» показывает обновления
гостя, а не частоту дисплея.

## 1. Рабочий стол

![Рабочий стол запущенной Orbita с верхней панелью и доком](media/qemu-desktop.webp)

## 2. Лаунчер

![Лаунчер Orbita после нажатия Super](media/qemu-launcher.webp)

## 3. Терминал

![Окно терминала Orbita, открытое клавишами Ctrl+Alt+T](media/qemu-terminal.webp)

## 4. Сохранение файла из вложенной папки

Снимок QMP на том же профиле Software/GOP, из сборки на базе
[`ec7252f`](https://github.com/Nopass0/orbita/commit/ec7252f1713b3b9b061622244d25df2d07922398)
с исправлением рабочего сценария; уменьшен до 1280×720.
За редактором видны Проводник и открытая подпапка. Тест дополнительно
сверяет содержимое файла на гостевом диске.

![Редактор с сохранённым a.txt во вложенной папке](media/qemu-workspace-editor.jpg)

## 5. Скрипт из той же папки

Этот кадр из [проверки main](https://github.com/Nopass0/orbita/actions/runs/47266072160)
`4877f6ab3edc70a89e6324eeb016621dbc995fdd`: QEMU q35/qemu64, 4 vCPU,
512 МиБ, Software/GOP, 1920×1080. Скриншот сохранён из QMP, уменьшен до
1280×720 и перекодирован в WebP. За терминалом остаются редактор и
Проводник. На кадре видно `sh run.sh` в подпапке с пробелом; правильность
пути, результатов скрипта и CRLF проверялась отдельно побайтно на диске.

![Терминал Orbita после запуска относительного скрипта во вложенной папке](media/qemu-workspace-script.webp)

## 6. История калькулятора

Кадр снят через QMP после двух нажатий стрелки вверх: калькулятор
восстановил `-(3+4)*2 = -14` после более нового расчёта `8+1`.
Исходное дерево съёмки `2ca102d8e1de907b42f0296e85b146a090729913`,
QEMU 10.0.13, q35/qemu64, 512 МиБ, Software/GOP, 1920×1080;
уменьшено до 1280×720. Гостевой результат проверен отдельно на диске.
[Что проверяет сценарий](base-apps.md#калькулятор-в-рабочем-столе).

![Предыдущий расчёт восстановлен из истории в калькуляторе Orbita](media/qemu-calculator-history.webp)

## 7. Возврат к черновику терминала

Кадр QMP из QEMU 10.0.13, q35/qemu64, 512 МиБ, Software/GOP,
1920×1080; уменьшен до 1280×720. Дерево сборки:
`e6a4904a3f3948a0f7c3b2b8548421300d5a527b`. После `sh run.sh`
терминал сохранил восстановленный черновик и скопированную команду
в два отдельных файла. [Побайтная проверка](base-apps.md#история-терминала).

![Терминал Orbita после возврата к черновику из истории](media/qemu-terminal-history.webp)

## 8. Поиск команды в терминале

Кадр QMP после повторного Ctrl+R: по запросу `run.sh` выбран более
старый результат `sh run.sh` во вложенном каталоге. QEMU 10.0.13,
q35/qemu64, 512 МиБ, Software/GOP; 1920×1080 уменьшено до 1280×720.
Дерево сборки до добавления этого кадра: `d84465a15b0834ea6d02d9ade74be91da3a10e2a`.
[Как проверяется поиск](base-apps.md#история-терминала).

![Поиск run.sh и найденная команда sh run.sh в терминале Orbita](media/qemu-terminal-search.webp)

## 9. Tab и буфер обмена в терминале

Кадр реального QEMU: в терминале уже выполнена вставленная команда
`echo payload > clip-run.txt`, а Tab дополнил ввод до `cat a.txt`.
Обе команды относятся к каталогу открытого файла. UI запущен на
Software/GOP, 1920×1080; снимок уменьшен до 1280×720.
[Что сверяется побайтно](base-apps.md#выделение-и-общий-текстовый-буфер).

![Tab дополнил команду и имя файла в оконном терминале Orbita](media/qemu-terminal-tab.webp)

## 10. Природные PNG-обои

Сгенерированные пейзажи, показанные **запущенной Orbita**, а не
наложенные на макет. Кадры из того же RAM-only Live-образа,
загруженного как USB в QEMU Software/GOP. Сценарий выбирает
оба варианта через настоящий гостевой ввод и статистически
сверяет необработанную область с независимым PNG-декодером.
[Профиль и порог сравнения](wallpaper-png.md).

![Альпийское озеро на рабочем столе Orbita](media/qemu-wallpaper-alpine.webp)
![Лесная река на рабочем столе Orbita](media/qemu-wallpaper-rainforest.webp)

## 11. Док

Кадры QEMU с настоящим виртуальным указателем (virtio-tablet):
незакреплённый калькулятор появляется в нижнем доке, при наведении
рисуется уменьшенное текущее содержимое окна. По ПКМ открывается
меню. Отдельная проверка подтверждает запись закрепления и закрытие
окна без удаления закреплённого значка.
[Ограничения миниатюр и состояние дока](dock.md).

![Миниатюра открытого калькулятора в доке Orbita](media/qemu-dock-preview.webp)
![Меню калькулятора по правой кнопке мыши](media/qemu-dock-menu.webp)

## 12. Скруглённые тени в VirGL

Гость QEMU действительно использует VirGL; OpenGL на хосте
обслуживал Mesa software renderer, а не физическая видеокарта.
Снимок получен чтением отрисованного framebuffer хоста при 1280×800.
У скруглённой карточки «Монитора» больше нет прямоугольной рамки;
мягкая тень сохраняется. [Что исправлено](graphics.md).

![Карточка Монитора Orbita после исправления тени, QEMU VirGL](media/qemu-virgl-monitor.webp)

## 13. Настройки и акцент

Кадр окна «Настройки» из рабочего VirGL-гостя (QEMU, Mesa software OpenGL,
1280×800), снят после изменения акцентного цвета. Совместимость и
задержки проверяются сценарием; на самом кадре их не измерить.
[Что измерялось](graphics.md#акцент-без-перестройки-обоев).

![Внешний вид системы после смены акцента в окне настроек Orbita](media/qemu-settings-appearance-virgl.webp)

## Повторить съёмку

Загрузи VM с профилем из CI, запиши serial в свежий файл и добавь
`-qmp unix:/tmp/orbita-qmp.sock,server=on,wait=off`.
Затем запусти из корня репозитория:

```bash
python3 scripts/gui-smoke.py --qmp /tmp/orbita-qmp.sock \
  --serial smoke.log --output target/gui-gallery --backend software \
  --capture-terminal
```

Без Unix-сокета сценарий можно запустить через `--qemu` и передать
после него команду QEMU с параметрами VM и serial, как описано
в [активных треках](quality-tracks.md#первый-сценарий). Флаг
`--capture-terminal` ставь перед `--qemu`. Тест проверяет смену кадра
после Super/Escape и после открытия терминала. Результаты и исходные
кадры: `result.json`, `desktop.ppm`, `launcher.ppm`, `closed.ppm`,
`terminal.ppm`.

## Десятичный калькулятор

Кадр QMP из QEMU 10.0.13 (q35/qemu64, UEFI GOP, 512 МиБ).
Исходный кадр 1920×1080 уменьшен до 1280×720 без дорисовки.
Сценарий `scripts/qemu-workspace.sh` с `ORBITA_GUI_CALCULATOR=1`
вводит выражение с точкой и запятой, возвращает результат
из истории и после копирования в терминал проверяет точные байты
`calc:-13.676543210987654321098766` на диске. База сборки — `2cf21e9`
с изменениями десятичного калькулятора.

![Реальный результат калькулятора Orbita с 24 дробными знаками в QEMU](media/qemu-calculator-decimal.webp)

## Переход по адресу в Проводнике

QMP-кадр из QEMU q35, qemu64, 4 vCPU, 512 МиБ, Software/GOP:
кадр сохранён в исходном размере 1920×1080. Переход сделан по
относительному адресу `./nested space` с клавиатуры. С этим исправлением
Проводник повторно использует результат первого чтения каталога.
Хостовый тест проверяет одно чтение каталога и один запрос статистики
тома вместо двух; время отклика на реальном ПК не измерялось.

![Проводник после перехода во вложенную папку с пробелом в имени](media/qemu-explorer-literal-address.webp)

## Настройки сети: подпись Wi-Fi

В госте QEMU q35/TCG, Software/GOP, 1920×1080, 4 vCPU, 512 МиБ,
открыты «Настройки → Сеть» в тёмной и светлой темах через virtio-tablet.
Подпись читается как `Wi-Fi` в обеих темах. Кадры обрезаны по границам
окна без перерисовки. Это проверка надписи, не работы адаптера Wi-Fi.

![Настройки сети, тёмная тема](media/qemu-settings-wifi-dark.webp)

![Настройки сети, светлая тема](media/qemu-settings-wifi-light.webp)

## Контраст кнопок в заголовке окна

Два запуска QEMU q35/TCG, 4 vCPU, 512 МиБ, Software/GOP, 1920×1080.
Слева исходная сборка, справа непрозрачные подложки. Сверху тёмная
тема на пёстрых обоях, снизу светлая на Alpine. На госте также
проверены цвета активного и неактивного окна, наведение и нажатие
кнопки закрытия через virtio-tablet. Геометрия целей не менялась,
дополнительное размытие не используется. Скорость не измерялась.

![Кнопки заголовка до и после в тёмной и светлой темах](media/qemu-title-buttons-contrast.webp)

## Выбор PNG-обоев в Software/GOP

Кадр после выбора «Альпийское озеро» в тестовом госте QEMU q35/TCG,
OVMF/GOP, 1920×1080 (уменьшен для документации). Снимок подтверждает
показываемую картинку, а не скорость кадра.
[Методика сравнения](graphics.md#softwaregop-тени-при-выборе-png-обоев).

![Альпийское озеро после выбора обоев в настройках Orbita](media/qemu-wallpaper-shadow-work.webp)


## Программные тени при выборе обоев

Гостевой QMP-кадр Software/GOP после выбора Alpine в тесте оптимизации
теней, QEMU/TCG 1920×1080, уменьшен для галереи.
[Результат и методика](graphics.md#softwaregop-общие-вычисления-тени-по-строке).

![Окно настроек с обоями Альпийское озеро](media/qemu-wallpaper-shadow-row-cache.webp)

## Подпись Wi-Fi в Центре управления

Четыре кадра QMP из QEMU q35/TCG, 4 vCPU, 512 МиБ, Software/GOP,
1920×1080. Сверху Центр управления, снизу «Настройки → Сеть»;
слева тёмная тема, справа светлая. Центр открыт кликом по часам,
тема переключена плиткой «Тема», а в Настройках мышью открыт раздел
«Сеть». В обоих местах одна подпись Wi-Fi, без знака вопроса.
Подключение к физическому Wi-Fi не проверялось.

![Wi-Fi в Центре управления и Настройках, обе темы](media/qemu-wifi-control-center.webp)

### Выбор PNG после ускорения центра скруглённых фигур

Настройки после выбора «Тропический лес»: реальный кадр QMP
software/GOP в QEMU при 1920×1080, 100%. На аналогичных снимках
до и после все пиксели ниже верхних 80 строк совпали. Измерение:
[профиль QEMU](graphics.md#cpu-центральная-область-скруглённого-прямоугольника).

![Настройки Orbita с PNG-обоями Тропический лес](media/qemu-wallpaper-rect-core.webp)

## Скруглённое стекло после выбора PNG

Настройки после выбора «Альпийское озеро», реальный кадр QMP в
Software/GOP 1920×1080, уменьшен для галереи. Сам кадр не измеряет
скорость; [сравнение двух сборок](graphics.md#cpu-центр-скруглённого-стекла-и-зерна)
проверяет полный RGB-кадр отдельно от замера времени.

![Стекло окна Настроек на фоне Альпийского озера](media/qemu-wallpaper-material-core.webp)

## Настройки с кэшем строк размытия

«Оформление» после клика по значку в доке. Системный фон не менялся.
Кадр QMP из дерева `25ba00ea`, QEMU Software/GOP, q35/TCG, 4 vCPU,
512 МиБ, 1920×1080; уменьшен до 1280×720. См.
[сценарий замера](graphics.md#softwaregop-строки-размытия-для-больших-панелей).

![Настройки оформления Orbita в QEMU Software/GOP](media/qemu-settings-backdrop-rows.webp)

## Первый выбор PNG после оптимизации блика

«Альпийское озеро» на первом подтверждённом кадре после клика в
Настройки → Оформление. QMP, Software/GOP, q35/TCG, 4 vCPU,
512 МиБ, 1920×1080, уменьшение до 1280×720. Снято на дереве
`d07901e3` (прогон B2 отчёта). Кадр показывает результат;
отклик измерен отдельно в [серии A/B/B/A](graphics.md#softwaregop-пропуск-невидимого-центра-блика).

![Настройки оформления Orbita после первого выбора Альпийского озера](media/qemu-wallpaper-highlight.webp)

## Выбор PNG с повторным использованием тени

Кадр четвёртого запуска обратной серии B/A/A/B после первого выбора
«Альпийского озера». Настоящий QMP-снимок гостя Software/GOP 1920×1080
уменьшен до 1280×720. Дерево сборки —
`3a87186b5d814aaef3659fe982c360c2727f403e`.
[Методика и обе серии](graphics.md#повторное-использование-горизонтальной-части-тени).

![Открытые Настройки оформления Orbita и альпийское озеро после первого выбора PNG](media/qemu-wallpaper-shadow-rows.webp)


### Рисованные обои: террасы и пиксельный замок

Гость x86-64 UEFI в QEMU q35, программный GOP, 1920×1080, масштаб 1×.
Снимки сохранены после выбора обоев на рабочем столе. В открытой области
100% отсчётов каждого кадра укладываются в порог теста при сравнении
с независимо декодированным PNG. Это не замер FPS.

![Рисовые террасы в Orbita](media/qemu-wallpaper-rice-terraces.webp)
![Пиксельный замок в Orbita](media/qemu-wallpaper-pixel-castle.webp)

### Раскладка в верхней панели

В QEMU (Software/GOP, 1920×1080) Alt+Shift меняет индикатор на RU,
а выбор в меню возвращает EN. Кадры RU и EN сняты в том же окне редактора;
язык меню в обоих случаях русский. [Проверка байтов](localization-packs.md#две-встроенные-раскладки-рабочего-стола).

![RU в верхней панели Orbita](media/qemu-keyboard-layout-ru.webp)
![EN в верхней панели Orbita](media/qemu-keyboard-layout-en.webp)

Меню раскладок с отметкой RU: фрагмент 480×245 из гостевого кадра
Software/GOP 1920×1080; редактор за меню сохраняет фокус.

![Меню выбора раскладки Orbita с отмеченной русской раскладкой](media/qemu-keyboard-layout-menu.webp)

### Замок над облаками

Программный вывод QEMU, 1920×1080: новый рисунок выбран в «Оформлении»,
рядом видна отдельная миниатюра.

![Настройки с замком над облаками](media/qemu-wallpaper-cloud-castle.webp)

### Восстановление обоев при другом разрешении

В QEMU q35/TCG, OVMF и Software/GOP на `5eeff4ad` выбрали
«Альпийское озеро» в 1920×1080, дождались сохранения 32-байтовой записи
и перезапустили гостя с тем же тестовым SATA-диском. Во втором запуске
виртуальная VGA с 2 МиБ не предлагала Full HD: GOP выбрал 832×624.
Без повторного ввода выбранный фон восстановился с новой обрезкой;
100% отсчётов в незакрытой области обоих кадров совпали с независимо
декодированным PNG в пределах порога проверки. Ни замер скорости,
ни проверка физического монитора сюда не входят.

Первый кадр уменьшен до 960×540; второй сохранён в исходном 832×624.
Воспроизведение: `python3 scripts/qemu-wallpaper-restart-resolutions.py EFI OVMF_CODE OVMF_VARS NEW_OUTPUT`
с обычной EFI из `cargo kernel --locked`, QEMU и ImageMagick на хосте.
Скрипт создаёт только новый одноразовый образ и сверяет хэши входов.

![Альпийское озеро после выбора в госте 1920×1080](media/qemu-wallpaper-restart-commit.webp)
![Тот же фон после загрузки гостя с GOP 832×624](media/qemu-wallpaper-restart-832.webp)

### Нативное окно приложения, запущенного через `bg`

QEMU q35/TCG, OVMF, Software/GOP 1920×1080, масштаб 1.0; ядро собрано с
`--features desktop-job-smoke` и автозапускает `bg /apps/orbit-note.orbpkg`
из образа `pack-all --ui-smoke`. Окно «Summit» строится по пакету `OV01`
(`layout.html`, `style.css`, `alpine.png`), которое приложение публикует
через `VIEW_SHOW`. QMP-клик по кнопке «+ 100 m» передаёт действие, и
`VIEW_TEXT` обновляет подпись с `0 m` на `100 m` без перезапуска. Кадр
снят QMP `screendump`, уменьшен до 1440×810 и сжат в JPEG.

![Нативное окно Summit с подписью 100 m](media/qemu-native-view.jpg)

### Нативный калькулятор в QEMU (`bg calculator`)

QEMU q35/TCG, OVMF, Software/GOP 1920×1080, `-device virtio-tablet-pci`,
`-fw_cfg opt/ovmf/XResolution/YResolution` 1920×1080; ядро собрано с
`--features desktop-calculator-smoke`, образ — `pack-all --ui-smoke`
(пакет `calculator.orbpkg`, Rust `std` + `orbita-sdk::view::View`).
Окно 360×420 строится по `apps/calculator/ui/layout.html` и
`style.css`: 28 узлов, 24 кнопки, строка описания, выражение, результат и
статус истории. Скрипт `scripts/qemu-native-calculator.py` кликами QMP
вводит `(3+4)*2=` (результат `14`), очищает, затем `0,1+0.2=`
(результат `0.3`) и нажимает «Копия»; в serial подтверждаются
`desktop: native window opened`,
`desktop: label updated result 14`,
`desktop: label updated result 0.3` и строка
`История 2/16 · скопировано: 0.3`. Кадр снят QMP `screendump`,
уменьшен до 1440×810 и сохранён в JPEG.

![Нативное окно калькулятора Orbita: 0,1+0.2 = 0.3 и статус скопировано](media/qemu-native-calculator.jpg)

### 16 декабря 2026 · Оформление, программы и часы

QEMU q35, WHPX, 4 vCPU, 512 МиБ, GOP 1920×1080, масштаб 1×,
программная растеризация на AP, virtio-tablet. Кадры целиком из QMP
`screendump`. В сборке `cargo kernel` с SSE2 проверены следующие действия.

- Ctrl+Space открывает [сетку](media/orb-launch.png). Кнопка справа от поля
  поиска переключает [список](media/orb-list.png).
- Из списка запущен пакет настроек, выбрана нижняя панель и несколько раз
  изменены обои. [Кадр с Alpine](media/orb-photowall.png) соответствует
  `wallpaper saved=alpine` в serial. При закрытии получен `settings exit=0`.
- После двух `help` четыре события wheel-up переместили терминал от
  приглашения к началу истории. В пакетном калькуляторе 7 × 6 дало 42.
  Пакеты about, files и monitor завершились с кодом 0. Монитор показал
  второе обновление без клика.
- На стандартной сборке UEFI тем же способом открыт
  [календарь над терминалом](media/orb-calendar.png). Перед этим через
  правую кнопку мыши запущен hello.sh, видны все три шага цикла.
  В отдельном прогоне выбрано открытие Alpine.png из меню рабочего стола.
  Программа «Изображения» показала размер 96×60 и завершилась с кодом 0.

Снимки не дают гарантии частоты кадров. В частности, на стандартном
soft-float таргете полный кадр с несколькими окнами занимал секунды.
На SSE2 в serial также были отдельные кадры дольше 100 мс.

## Перенос папки и фиксированное окно Калькулятора

Обычное ядро, чистый тестовый диск, QEMU q35 с WHPX, 4 vCPU и 512 МиБ
памяти. Экран 1920×1080, масштаб 1×, GOP, программная растеризация на
трёх AP, ввод через virtio-tablet. Оба PNG получены из полных кадров
QMP `screendump` в одном запуске
[`qemu-drag-drop.py`](../scripts/qemu-drag-drop.py).

[Проводник во время переноса](media/orbita-drag.png) показывает имя
захваченной папки и назначение у курсора. Уведомление справа относится
к предыдущему действию, когда `note.txt` перенесли в эту папку.
Сценарий сначала отменил перенос файла клавишей Esc, затем выполнил его,
перенёс папку на рабочий стол, вернул её в Проводник и снова перенёс на
стол. Перед запуском следующего приложения терминал проверил отсутствие
обоих прежних путей и прочитал `dragok` из `/home/user/box339e/note.txt`.

На [втором кадре](media/orbita-calculator-fixed.png) видны папка
`box339e` в точке сброса и результат 6 × 7 = 42. У окна Калькулятора
остались кнопки сворачивания и закрытия. После перетаскивания нижнего
правого угла и после двойного щелчка по заголовку проверенная область
302×330 пикселей осталась неизменной. Проводник, Калькулятор и Терминал
завершились с кодом 0, в журнале одна загрузка UEFI без паники.

## Изображения и галерея обоев · 22 декабря 2026

QEMU q35, WHPX, 4 vCPU, память 512 МиБ, Software/GOP с SSE2,
1920×1080, масштаб 100 %. Ввод мышью через virtio-tablet. Снимки получены
командой QMP `screendump`. При преобразовании PPM в PNG проверено
совпадение всех пикселей RGB всех семи кадров.

[Alpine.png](media/orbita-photo-hd.png) открыт двойным щелчком на рабочем
столе. В журнале есть `desktop: media image 1280x720`. Миниатюра на рабочем
столе остаётся маленькой. В папке «Изображения» Проводник показал
миниатюры [Globe.svg](media/orbita-image-svg.png) и
[Orbita.ico](media/orbita-image-ico.png). Двойной щелчок по ним открыл
просмотрщик с кадрами 720×720 и 64×64 соответственно. Все три процесса
`images` завершились с кодом 0.

В [Оформлении](media/orbita-wallpaper-gallery.png) три новых фона выбраны
мышью. Вне панелей и значков сверены 16 100 точек каждого рабочего стола
с исходными PNG. Для [Рассвета](media/orbita-wallpaper-dawn.png) точно
совпало 16 065 точек, для [Колец](media/orbita-wallpaper-orbit.png) и
[Лагуны](media/orbita-wallpaper-lagoon.png) по 16 063. В тестовом запуске
одна загрузка UEFI, ошибок процессов и паники ядра нет.

Между отпусканием кнопки на карточке и получением PPM с новым фоном
прошло 244, 254 и 214 мс при первом выборе соответственно. Немедленный
возврат к «Кольцам» и «Лагуне» занял 93 и 103 мс. Замер включает QMP,
запись и чтение полного кадра. Это отдельные наблюдения на хосте.

Итоговый кадр галереи получен в повторном прогоне с теми же параметрами
после исправления отсечения углов. В стандартном окне настроек 900×600
проверены все 16 карточек в тёмной и светлой темах. На сетке из 234 пикселей
внутри каждой угловой карточки обнаружено 195–220 различных цветов. Ранее
там отображалась однотонная заливка. После выбора «Лагуны» и светлой темы
в журнале появились `wallpaper saved=lagoon` и `appearance saved`.

## 22 декабря 2026 · приложения и Live

QEMU q35, WHPX, четыре виртуальных CPU, GOP 1920×1080, 1×. Для обычного
ядра использованы 512 МиБ, 16 пакетов и отдельный образ диска. Файлы PNG
получены из QMP screendump на этапе проверки интерфейса.

* [Браузер](media/orbita-browser-live.png) и [инспектор](media/orbita-inspector-live.png).
  В `scripts/qemu-sdk-browser.py --video --react` тестовый HTTP-сервер получил
  один запрос таблицы стилей за переход туда и обратно. После щелчка
  в ReactDOM 18 страница запросила `/counter` и открыла `/mounted-42`.
  Результат относится к контрольному сайту.
* [Плеер](media/orbita-player-live.png). В `scripts/qemu-media-ui.py --audio`
  сравнили кадры показа, паузы, перемотки и продолжения MP4 с H.264 и AAC.
  При возобновлении 132 024 из 137 216 отсчётов AC’97 превысили порог 64.
  Пик составил 2930. В первую секунду до открытия плеера пик был 441 из 32767.
  [Запись системного сигнала](media/orbita-startup.wav) содержит один канал
  стереовыхода, 48 кГц, без нормализации.
* [Компиляция в Live](media/orbita-live-compiler.png). У виртуальной машины
  768 МиБ, в Live работает один CPU. В `scripts/qemu-live-compiler.py`
  терминал запущен через Ctrl+Alt+T. Сверены три успешных выхода в ring 3
  и SHA-256 образов SATA, NVMe и USB до и после сеанса.

## 2026-12-22 · Терминал

[Поиск в выводе](media/orbita-terminal-find.png) в госте QEMU/WHPX
с четырьмя vCPU и 512 МиБ, Software/GOP, 1920×1080, масштаб 100%.
Снимок получен через QMP в `scripts/qemu-workspaces.py` и сохранён
в PNG без изменения пикселей.

В [Терминале](terminal.md) запрошены последние три команды.
Поиск `seed` находит два вхождения, Enter переносит выделение
к предыдущему. После Esc проверен возврат к незавершённой строке.
Комбинация Ctrl+U сохранила её на время выполнения `pwd`. После Ctrl+Y
стрелка → дополнила `se` до `seed`. После записи и правки в Редакторе
проверка `test` подтвердила точное содержимое `seedsaved`.
Терминал, Редактор, Проводник и Настройки получили разные PID,
все четыре процесса завершились с кодом 0.

## 22 декабря 2026 · USB, формы и видеоплеер

Кадры QEMU q35, GOP 1920×1080, масштаб 1×, четыре vCPU.

* [Ввод через хаб](media/orbita-usb-inventory.png) на TCG, 768 МиБ,
  i8042 выключен. `usb devices` показывает клавиатуру 6.1 и мышь 6.2.
  В прогонах TCG и WHPX мышь перетащила окно. После переподключения
  драйвер зарегистрировал новое событие движения.
* [Браузер](media/orbita-usb-forms.png) на WHPX, 512 МиБ, штатные пакеты.
  Сценарий `qemu-browser-forms.py` выбрал остановки, ночной поезд и дату
  с клавиатуры. Сервер получил `/plan?stops=yes&train=night&date=tomorrow&show=yes`.
  В `qemu-sdk-browser.py` также подтверждены ReactDOM, JSON через fetch, CSS
  и передача видео в плеер.
* [Видеоплеер](media/orbita-usb-player.png) на WHPX, 512 МиБ, AC’97.
  Обновлённый `qemu-media-ui.py --audio` проверил одиночный шаг в обе
  стороны, паузу по щелчку в области видео и перетаскивание ползунка.
  После возобновления 137 436 из 141 312 отсчётов превысили порог 64,
  пик составил 4230.
* [Повторная загрузка Live](media/orbita-usb-restart.png) на WHPX,
  768 МиБ. Проверяются переменные новой прошивки, единственная загрузка
  в каждом запуске, сохранённый файл и настройки, неизменность виртуальных
  дисков SATA и NVMe. Условия описаны в [инструкции](live-usb.md).

## Проверка исходников и сборка в QuickJS

22 декабря 2026 года, QEMU/WHPX, 4 vCPU, 512 МиБ, Software/GOP,
1920×1080, масштаб 1×. Оба кадра получены через QMP `screendump`
в одном запуске [qemu-web-ports.py](../scripts/qemu-web-ports.py) с `--sources`.

На [первом кадре](media/orbita-ports-sources.png) виден конец вывода
`ports verify all` с путями к закреплённым ревизиям. Перед проверкой
команда `ports source all` получила по HTTPS пять наборов из четырёх
файлов каждый. Они взяты из Node.js, Bun, Servo, V8 и Chromium.
В журнале гостя для загрузки и проверки совпадают
число файлов и суммарный объём — 20 файлов, 304 413 байт.

На [втором кадре](media/orbita-ports-node-libs.png) видны запуск
`ports build node-libs --offline` и результат `ports test node-libs`.
Из сохранённых исходников Node.js собраны три библиотеки для QuickJS —
`path`, `querystring` и `punycode`. Выражение
`require("querystring").parse("ok=42").ok` в `js --node-libs` вернуло
`42`. Все пять команд завершились с кодом 0. Нативные движки в этом
прогоне не собирались. [Состав наборов](ports-catalog.md) и
[границы сборки](web-ports.md).

## 23 декабря 2026 · Разметка поисковой страницы

Обычный выпуск Orbita с исправленным браузером, рендеринг Software/GOP
под QEMU WHPX, q35, 4 vCPU, 1024 МиБ, e1000, 1920×1080 при 100%.
В [контрольном примере](media/orbita-browser-fallback.png) HTML внутри
`noscript` даёт текст и ссылку. Enter открывает целевой адрес с двумя
параметрами. В [реальном ответе Google](media/orbita-browser-google-search.png)
видна русская ссылка для ручного продолжения. Получение результатов поиска
Google этот кадр не подтверждает. [Сценарии и проверенные переходы](sdk-browser.md#проверка-поисковых-страниц-23-декабря-2026-года).

## 23 декабря 2026 · Внешняя страница в окне Servo

[example.org](media/orbita-browser-servo-https.png) открыт по HTTPS из гостя.
QEMU WHPX, q35, 4 vCPU, 2560 МиБ, e1000, Software/GOP 1920×1080 при
100%, тёмная тема. В `scripts/qemu-browser-servo.py` использованы
`--servo-fixture --site example --site google --site youtube`.
После локальной страницы первое изменение кадра для example.org
зафиксировано спустя 8,1 с. Для ряда символов нет глифов. Google
и YouTube превысили срок исполнения. Ввод проверялся в отдельном
[интерактивном сценарии](browser-servo.md).

## 23 декабря 2026 · Перенос файлов и настройки подключения

Оба кадра получены через QMP из работающей Orbita, q35, WHPX, 4 vCPU,
1024 МиБ, e1000, Software/GOP 1920×1080 при 100%, тёмная тема.
Штатная поставка из 13 пакетов, чистый диск и отдельные переменные
OVMF для каждого запуска. В каждом журнале одна загрузка без паники.

- [Предпросмотр группы](media/orbita-drag-preview.png). Выбраны
  `readme.md` и `Alpine.png` с Ctrl. Захват сделан за изображение,
  указатель находится над папкой «Документы». После кадра перенос
  отменён клавишей Esc. Перенос с отпусканием проверяется отдельно.
- [Параметры сети](media/orbita-network-settings.png). Запущена
  `bg preferences network` из терминала. Вход в раздел показывает
  Ethernet, `eth-e1000`, `10.0.2.15/24` и шлюз `10.0.2.2`, сверенные
  с `dhcp bound ok` в serial. Терминал, Настройки и Браузер получили
  отдельные PID 8–10. Подключение Wi-Fi в этом прогоне недоступно.

### Панель браузера и стили значков

В следующей сессии WHPX с теми же параметрами `icons tinted` применён
до запуска [страницы оформления](media/orbita-icons-tinted.png).
Локальный HTTP-сервер получил GET. После F11 открыто меню
[«Вид»](media/orbita-panel-view.png) и указатель переведён на «Закладки».
Выделен только один пункт. Нажатие стрелки вверх при неподвижной
мыши переводит выбор к истории. Затем применены `theme light` и
`icons mono`. На [светлом рабочем столе](media/orbita-drag-light.png)
перед отпусканием кнопки показано перемещение `Alpine.png` в «Проекты».
Подтверждена загрузка всех 13 пакетов, вход UEFI один, паник нет.

### 23 декабря 2026 · Google в Servo из гостевой ОС

[Окно согласия Google](media/orbita-servo-google.png) отрисовано
неизменённым Servo 0.9.0 через WebRender и Mesa softpipe. Верхняя
часть окна помещается в область 320×240, масштаб 1×. Сохранены
байты PNG из `--output` через последовательный порт. Условия —
WHPX, 2 vCPU, 2048 МиБ ОЗУ, e1000, прямое обращение к
`https://www.google.com/` с проверкой TLS. На странице не выполняли
вход и не отправляли согласие. [Ход проверки и команда запуска](elf-graphics.md#экран-согласия-google).
### 23 декабря 2026 · размер окна и инспектор Servo

[Полное окно](media/orbita-browser-servo-max.png) и [инспектор DOM](media/orbita-browser-servo-inspector.png)
сняты в QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080,
масштаб 100%, тёмная тема. Тест `--servo-fixture --resize` открыл страницу,
развернул окно, открыл и закрыл F12, затем вернул исходное окно. За все
переходы по одному запросу HTML, CSS и JS. Размеры из пяти ответов
JavaScript совпали с пикселями на экране. Все 18 маркеров есть, одна
загрузка, паник нет. [Замеры времени](browser-servo.md#повторная-проверка-в-развёрнутом-окне).

### 24 декабря 2026 · управление параметрами из терминала

[Терминал и монохромные значки](media/orbita-prefs-terminal.png).
QEMU q35, WHPX, 4 vCPU, 1024 МиБ, GOP 1920×1080 при 100%, 13 приложений.
В новом сеансе через Ctrl+Alt+T выбраны светлая тема, монохромные
значки, 23% громкости, смещение UTC +300 минут, размер указателя 38,
скрытые уведомления и обои «Лагуна». Ввод `prefs volume 101` дал
код 1. Повторный запрос громкости показал 23. Параметры открылись
как отдельное приложение. В журнале один вход UEFI, паник нет.

### 23 декабря 2026 · Google в действующем окне Servo

[Диалог Google](media/orbita-browser-servo-google.png) снят через QMP.
QEMU q35, WHPX, 4 vCPU, 2560 МиБ, GOP 1920×1080 при 100%, тёмная тема,
e1000. После локальной проверки переходов, кликов, ввода, отправки формы
и прокрутки в том же окне загружены example.org и www.google.com.
Ответ Google показал немецкий диалог за 28 с, согласие не отправляли.
У YouTube запросы WebDriver завершились по тайм-ауту. [Ход проверки](browser-servo.md).

### 23 декабря 2026 · Canvas в штатном движке браузера

[Страница Canvas](media/orbita-browser-canvas.png) снята на том же стенде
с 1536 МиБ. Сценарий `qemu-sdk-browser.py --parallel --canvas --history --fallback --react`
с ReactDOM проверил цвет двух областей на экране и запрос `/canvas-ok`
после чтения пикселя из JavaScript. В этом же запуске проверены
параллельная загрузка CSS и JS, порядок применения, резервная разметка
и история. Оба прогона завершились с кодом 0, по одной загрузке без паник.

### 24 декабря 2026 · окно Servo на широком экране

[Развёрнутое окно браузера](media/orbita-browser-servo-wide.png),
QEMU q35, WHPX, 4 vCPU, 2560 МиБ, e1000, GOP 3440×1440, масштаб 150%,
тёмная тема. При F11 кадр 1920×733 заполнил область 3440×1314.
Ограничение источника сохраняется, поэтому мелкие надписи немного
мягче. В сценарии `--servo-fixture --resize --resolution 3440x1440`
проверены пять состояний окна и инспектора при одной загрузке страницы.
[Размеры, методика и время](browser-servo.md#экран-34401440-при-150).

### 24 декабря 2026 · Первый экран YouTube в гостевом Servo

![Логотип и значки на странице YouTube](media/orbita-servo-youtube.png)

WHPX, 2 vCPU, 2048 МиБ, e1000, профиль Servo 0.9.0, Mesa softpipe,
headless 320×240, масштаб 100%. Исходный PNG выдал движок в Orbita
после обращения к публичному HTTPS-адресу. Проверены загрузка и
отрисовка начала страницы. Видео и звук YouTube требуют отдельной
проверки. [Команда и данные измерения](elf-graphics.md#youtube-первый-кадр-публичной-страницы).

### 24 декабря 2026 · Выбор движка, сайты и ролик в окне

| Меню браузера | YouTube по HTTPS | WebM и звук |
| --- | --- | --- |
| ![Варианты движка](media/orbita-browser-engines.png) | ![Страница YouTube в госте](media/orbita-browser-servo-youtube.png) | ![Ролик в Servo](media/orbita-browser-servo-webm.png) |

WHPX, Q35, 4 vCPU, 2560 МиБ, e1000, GOP 1920×1080, 100%, тёмная тема,
русский язык. В первом запуске выбран Servo, затем проверены форма,
прокрутка и три перехода на внешние сайты. На кадре YouTube часть текста
диалога не появилась. Во втором запуске добавлена AC’97, для контрольного
ролика WebM с локального HTTP-сервера получены декодированный кадр,
продвижение времени с 539 до 2027 мс и пять контрольных частот на выходе
карты. Эти измерения относятся только к локальному ролику. [Подробности
и ограничения](browser-servo.md).

### Servo · два кадра WebM

![Кадр WebM из гостевого Servo](media/orbita-servo-webm.png)

24 декабря 2026 года, WHPX, 2 vCPU, 2048 МиБ. `servo-webm` открыл
локальную HTML-страницу в Servo с программным выводом Mesa.
Проигрыватель декодировал ролик VP8 160×90 и масштабировал его до 320×180
в области 320×240. Этот PNG получен через WebDriver на отметке 1014 мс
и сохранён в исходном размере. Первый PNG на 505 мс отличается.
Кадры проверены в госте и скриптом на хосте. Звук в этом тесте выключен.

### 24 декабря 2026 · Статья до получения отложенного JavaScript

![Текст и стили в первом кадре](media/orbita-first-article.png)

WHPX, Q35, 4 vCPU, 1536 МиБ, e1000, UEFI GOP 1920×1080,
100%, тёмная тема и русский язык. Первый запрос локальной страницы
в `scripts/qemu-browser-paint.py --require-early`. На снимке уже
различимы текст и фон. После загрузки скрипта карточка меняет цвет,
ссылка получает новый адрес. [Проверка и время](sdk-browser.md#первое-отображение-статьи).

### 26 декабря 2026 · Windows PE32+ в Orbita

![Результат запуска hello.exe](media/qemu-compat-windows-result.png)

QEMU q35, TCG, 4 vCPU, 768 МиБ, UEFI GOP 1920×1080, масштаб 100%.
Сценарий `scripts/qemu-compat.py` выполнил `hello.elf` и `hello.exe` из
проверенного набора. На кадре показана итоговая карточка Windows PE32+
с кодом 27 и выводом `Hello from Windows`. В том же запуске Linux ELF
вернул `Hello from Linux`, маркер проверки — `COMPAT_ELF_PE_CONSOLE_PASS`.
