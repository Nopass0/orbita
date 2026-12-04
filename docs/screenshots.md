# Галерея Orbita OS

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
