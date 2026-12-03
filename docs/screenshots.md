# Галерея Orbita OS

Три кадра из живого запуска, а не концепт интерфейса. Исходный профиль:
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
