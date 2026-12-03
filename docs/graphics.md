# Графика: подменяемый бэкенд

По умолчанию — программный рендер в линейный framebuffer (UEFI GOP).
Любой другой движок (virtio-gpu, Vulkan, DRM-scanout) подключается
модулем-драйвером без изменения потребителей.

## Архитектура

```
orbita-desktop (сцены, dirty-rect scopes)
        │ рисует в
        ▼
FrameCompositor (swapchain BackBuffer'ов)      orbita-video/src/backend.rs
        │ present_region(dirty) через
        ▼
Box<dyn PresentBackend>  ◄── реестр бэкендов ── register_backend("vulkan", factory)
        │
        ├── SoftwareFramebuffer (дефолт: копирование строк в GOP)
        └── <ваш бэкенд>
```

## Точки расширения

- `PresentBackend` (`orbita-video::PresentBackend`):
  - `info() -> BackendInfo` — имя, API, present-режим, глубина swapchain;
  - `present_region(pixels: &[Color], stride, region)` — публикация
    готового региона (dirty-rect контракт сохраняется). Пустой или полностью
    невидимый регион не отправляется бэкенду и не меняет активный back buffer
    или счётчик отправок. Частично видимый регион обрезается по границе буфера.
- Реестр: `orbita_video::register_backend(BackendInfo, factory)` —
  фабрика получает `FramebufferInfo` (scanout-параметры).
- Выбор: `/etc/orbita.conf`, ключ `gfx=<имя>` (неизвестное имя →
  fallback на software).

## Свой бэкенд — пример скелета

```rust
struct VulkanBackend { /* device, queues, swapchain */ }

impl orbita_video::PresentBackend for VulkanBackend {
    fn info(&self) -> orbita_video::BackendInfo {
        BackendInfo { name: "vulkan", api: "vulkan-1.3",
                      present_mode: "mailbox", swapchain_len: 3,
                      accelerated: true }
    }
    fn present_region(&mut self, pixels: &[Color], stride: usize, region: Rect) {
        // загрузить `region` буфера и поставить present
    }
}

// регистрация на старте модуля-драйвера:
orbita_video::register_backend(
    BackendInfo { name: "vulkan", .. },
    |fb| Box::new(VulkanBackend::new(fb)),
);
```

## Пользовательский переключатель

Настройки (`g`) циклически меняют предпочтение; ядро пересоздаёт
композитор через `create_backend(preference.label(), framebuffer.info)`.

## Дальше (roadmap)

- virtio-gpu: 2D host blits (QEMU) — первый ускоренный бэкенд;
- композитор per-window surfaces + vsync-презент;
- GPU memory manager и загрузка пикселей без CPU-копий.

## Выбор бэкенда (runtime)

```mermaid
stateDiagram-v2
    [*] --> Boot: UEFI GOP framebuffer
    Boot --> Registry: register_backend(name, factory)<br/>(по умолчанию: software-framebuffer)
    Registry --> Selected: чтение /etc/orbita.conf<br/>gfx=<имя>
    Selected --> Software: имя неизвестно → fallback
    Selected --> Custom: имя найдено в реестре
    Software --> Present: present_region(dirty)
    Custom --> Present
    Present --> [*]: каждый кадр, только изменённые строки
```


## Несколько мониторов

Целевой режим, не текущая гарантия. Сначала добавить живое обнаружение
выходов с идентификаторами, списком режимов, EDID при наличии и событиями
подключения. Одноэкранный GOP оставить как рабочий запасной вариант.

1. **Композитор:** отдельная поверхность вывода, область повреждений и
   время показа кадра на выход. Учитывать разные частоты и масштаб;
   окно и указатель должны пересекать границы экранов без скачков.
2. **Настройки:** перетаскивание расположения экранов, главный экран,
   расширение и зеркалирование, разрешение, частота, поворот и масштаб.
   Откатить пробный режим по таймеру, если пользователь не подтвердил.
   Сохранять профиль; при отключении возвращать окна на доступный экран.
3. **Проверка:** автоматический тест двух виртуальных выходов с разными
   режимами, перестановкой, зеркалированием, переподключением, откатом и
   восстановлением после перезапуска. Физические выходы отмечать в
   [аппаратной матрице](hardware-matrix.md) только после проверки.


## Метрики гостя и очереди VirGL

- `updates_per_s`: успешные обновления в госте. Software/GOP считает
  кадры с изменившейся областью, VirGL — успешное завершение отправки.
  Пустые циклы интерфейса не считаются. Это не частота дисплея.
- `guest_render_ms`: CPU-время программного растра и копирования либо
  построения и отправки потока VirGL. `guest_encode_ms` измеряет
  упаковку вершин и команд. `guest_submit_ms` отдельно измеряет
  submit/flush, включая возможное ожидание дескрипторов,
  `guest_finish_ms` — финальный kick либо ожидание очереди.
- Строка `virgl queue` даёт счётчики за интервал журнала:
  постановку команд, kick без ожидания, завершения кадра и причины
  ожидания (загрузка backing, лимит кадров, нехватка дескрипторов и
  синхронная команда). Это действия гостя, а не аппаратные таймстемпы.
  Счётчики попыток могут превышать число успешных ожиданий при ошибке.
- Проверка фаз времени проходит на заглушке с детерминированными часами.
  Software/GOP проверяется отдельно. Без VirGL-хоста не оцениваем
  скорость GPU, задержку вывода или число реально показанных кадров.
