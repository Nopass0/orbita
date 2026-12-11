# Обои из PNG

В **Настройки → Оформление → Фон рабочего стола** теперь есть
«Альпийское озеро · PNG», «Туманный лес · PNG», «Рисовые террасы · PNG»,
«Пиксельный замок · PNG» и «Замок над облаками · PNG». Старые номера
0–8 не изменились.

| Фон | Команда | Номер |
|---|---|---:|
| Альпийское озеро | `wallpaper alpine` | 7 |
| Туманный лес | `wallpaper rainforest` | 8 |
| Рисовые террасы | `wallpaper rice-terraces` | 9 |
| Пиксельный замок | `wallpaper pixel-castle` | 10 |
| Замок над облаками | `wallpaper cloud-castle` | 11 |

Выбор обоев
не скрывает окна и не рисует шум поверх фотографии.

Файлы `assets/wallpapers/alpine.png` и `rainforest.png` — оригинальные
1280 × 720 RGB8 изображения, созданные для Orbita. Террасы и замок
встроены как RGB8-версии 960 × 540. Ядро получает
сжатые PNG; гостевой декодер действительно читает IDAT, распаковывает
zlib, восстанавливает пять фильтров строк и получает непрозрачные
BGRA-пиксели. При ошибке в комплектном PNG прежние обои и выбранный
пункт сохраняются. Если повреждённый PNG был первым выбором в сессии,
рабочий стол оставляет стандартный фон. Повторный выбор повреждённого
комплектного файла в той же сессии не заставляет кадр декодировать его снова.

Декодер принимает только RGB8 (не чересстрочный) из уже прочитанного
буфера до 8 МиБ, в пределах 1920 × 1080. Он сверяет CRC чанков,
точную длину потока и распакованных строк, и отбрасывает прозрачность,
APNG и неизвестные критические чанки. [Формат PNG](https://www.w3.org/TR/png-3/)
и [miniz_oxide](https://docs.rs/miniz_oxide/0.8.9/miniz_oxide/) для zlib.
Произвольный импорт пользовательских файлов, JPEG, ICC и 16-битные
изображения пока не поддержаны.

Между кадрами хранится один декодированный фон: 3,52 МиБ для комплектного
1280 × 720. При смене PNG старый фон удерживается до успешного декодирования
нового; в этот момент оба могут быть в памяти. Смена всё ещё синхронная.
Только при смене выбора или размера экрана новый фон
центрируется, масштабируется с билинейной выборкой и попадает в
существующий статичный кэш. В программном рендерере этот кэш
используется и для стекла; VirGL получает один раз готовую текстуру
обоев. Это не новый GPU-декодер и не подтверждение вывода в VirGL
на реальном железе. Номер выбора стабилен для команд. Эти проверки не подтверждают
сохранение выбранных обоев после выключения.

```mermaid
flowchart LR
  A[Комплект PNG в образе] --> B[PNG CRC, zlib и фильтры в госте]
  B --> C[Один декодированный фон BGRA]
  C --> D[Статичный масштабированный кэш]
  D --> E[Software / UEFI GOP]
  D --> F[Подготовка текстуры VirGL]
```

Проверки хоста: `cargo test --locked -p orbita-ui --lib bitmap` и
`cargo test --locked -p orbita-ui --lib builtin_pngs`. Они проверяют пять
фильтров, пиксели, отказы на повреждённых и слишком больших данных,
масштабирование с обрезкой, переключение и переиспользование кэша.
Отдельный QMP-сценарий `scripts/qemu-wallpaper.py` выбирает все пять PNG
клавиатурой и сравнивает реальные снимки экрана с исходными PNG.

## Кадры из гостя Orbita

QEMU q35, x86-64 UEFI, программный GOP 1920 × 1080. Все четыре фона
выбраны реальным клавиатурным вводом через QMP. В контрольной
области каждого снимка 100% отсчётов совпали с независимо
декодированным PNG в пределах порога теста (сумма отклонений RGB
не более 30). Ниже уменьшенные копии снимков, а не исходные фоны.

![Orbita с PNG-обоями «Альпийское озеро»](media/qemu-wallpaper-alpine.webp)

![Orbita с PNG-обоями «Туманный лес»](media/qemu-wallpaper-rainforest.webp)

![Orbita с PNG-обоями «Рисовые террасы»](media/qemu-wallpaper-rice-terraces.webp)

![Orbita с PNG-обоями «Пиксельный замок»](media/qemu-wallpaper-pixel-castle.webp)

В том же профиле мышью выбраны оба новых пункта в окне «Настройки →
Оформление». Проверка увидела смену реального фона с закрытием меню;
оба кадра совпали с эталоном в контрольной области. Это одиночный
функциональный прогон, не сравнение производительности с прошлой версией.

![Пиксельный замок после выбора мышью в Настройках](media/qemu-wallpaper-catalog-settings.webp)

### Ресурсы миниатюр

Пять встроенных PNG имеют независимые непрозрачные миниатюры 96×60
в `assets/wallpapers/previews/`. Они кадрированы по центру без
растяжения; для пиксельного замка сохранён резкий край. Команда
`python3 scripts/make-wallpaper-previews.py --check` проверяет совпадение
с результатом генератора Pillow без записи. Выбор миниатюры не требует
декодировать весь фон: ресурс можно получить отдельно. Пилот отрисовки выбранной миниатюры описан ниже.
Внутренний `PreviewCache` декодирует каждую из пяти картинок не более
одного раза; общая память самих декодированных пикселей не превышает
112,5 КиБ (пять поверхностей 96×60 BGRA). Повторный запрос возвращает тот
же объект и не меняет полноразмерный фон. Это гарантия проверенного
кэша, а не замер скорости открытия «Настроек».

Пробная операция BGRA рисует только видимую часть миниатюры в области
перерисовки. Две непересекающиеся области дают те же пиксели, что и
полное масштабирование; соседние пиксели и дополнение строки не
трогаются. Временная поверхность не выделяется. Операция пока не
включена в UI: порядок слоёв и скруглённое отсечение проверяются позже
отдельно от формирования кэша.

### Selected picture preview

On the software renderer, Appearance can show the selected photo beside
the existing selector when the window has enough space. A fixed, embedded
96 × 60 thumbnail is decoded on demand and cached per Settings window;
this does not decode or replace the full wallpaper. The preview draws in
normal UI order and damage tracking invalidates it when the selected image
changes. Backends without the preview path, or clipped/fading cards, use
the existing rounded-rectangle drawing path instead.

The reference QEMU/GOP guest was captured at 1920 × 1080 after selecting
Alpine with the mouse. `scripts/check-wallpaper-preview.py` compared the
thumbnail interior with an independent decoder before and after the
selection; this is an appearance test, not a benchmark.

![Selected wallpaper preview in Orbita Settings under QEMU](media/qemu-wallpaper-selected-preview.webp)

The additional drawn `cloud-castle` preset is appended at stable index
11, keeping the prior indices 0–10 intact. Its embedded 1152×648 RGB
asset and independently generated 96×60 thumbnail are separate from the
pixel-art castle. The desktop selection still uses the same full-image
cache; adding a theme does not predecode its full-size pixels.

В Software/GOP QEMU при 1920×1080 новый пункт выбран мышью из
«Настройки → Оформление»: контрольная область рабочего стола и
внутренние пиксели встроенной миниатюры совпали с эталонами.
Это функциональная проверка, не замер производительности или тест
сохранения после перезагрузки.

![Замок над облаками выбран в настройках настоящего гостя Orbita](media/qemu-wallpaper-cloud-castle.webp)
