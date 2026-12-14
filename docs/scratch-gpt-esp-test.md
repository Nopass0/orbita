# Проверка загрузки с временного GPT-диска

Тест относится к [#209](https://github.com/Nopass0/orbita/issues/209).
Он создаёт только новые файлы во временном каталоге: диск 128 МиБ,
защитный MBR, основную и резервную GPT с CRC32, FAT32 ESP и соседний диск.
Проверка считывает EFI обратно через смещение раздела, а после остановки
QEMU сверяет оба диска и исходные файлы по SHA-256. Первый кадр Software/GOP
и строка OVMF о загрузке с SATA 0 подтверждают только загрузку с ESP.
Это не установщик, не проверка монтирования ESP ядром и не запись на флешку.

Быстрые проверки границ записи и CRC без виртуальной машины:

```sh
python3 -m unittest discover -s scripts -p 'test_scratch_esp*.py' -v
```

Для проверки загрузки нужны `mkfs.fat`, `fsck.fat`, `mmd`, `mcopy`,
QEMU x86-64 и совместимые файлы OVMF. Укажите абсолютные пути к уже
собранному EFI и инструментам; тест не подключает сеть и не принимает
путь к целевому накопителю:

```sh
ORBITA_SCRATCH_ESP_BOOT=1 \
QEMU_BIN=/path/to/qemu-system-x86_64 QEMU_DATA=/path/to/qemu-data \
OVMF_CODE=/path/to/OVMF_CODE_4M.fd OVMF_VARS=/path/to/OVMF_VARS_4M.fd \
ORBITA_EFI=/path/to/orbita-kernel.efi \
python3 -m unittest discover -s scripts -p 'test_scratch_esp*.py' -v
```
