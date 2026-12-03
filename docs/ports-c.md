# Freestanding C на Orbita

Это первый backend, а не libc: один исходник C11 и рантайм SDK,
статический x86-64 SysV ELF, ASCII stdout и код завершения. На хосте
нужны x86-64 Linux, GCC (или совместимый ELF-компилятор через
`CC`) и Rust для сборщика. Проверено с GCC 14.2 и GNU ld 2.44;
сборка внутри Orbita, libc, потоки, файлы и сеть для C пока не проверены.

```sh
cargo run --release --locked -p orbita-build -- pack-c c-hello tests/ports/c/hello.c
```

На выходе `target/orbita-pkg/c-hello.orbpkg`, автозапуск выключен.
Приложение реализует `int orb_app_main(void)`, использует
[`orbita.h`](../sdk/c/include/orbita.h); SDK передаёт возвращённый
код ядру. Собирай только доверенные исходники в изолированной среде.

## Повторить тест в QEMU

```sh
cargo run --release --locked -p orbita-build -- pack-all --c-smoke
```

Это явно включает только известный тестовый C-исходник из репозитория
и пишет отдельный `target/orbita-c-smoke-pkg.img`, не меняя
обычный образ. Подмени им FAT-диск доставки на втором порту по
[сценарию QEMU](../.github/workflows/ci.yml). В тестовом логе ожидаются
`pkg delivery staged 4`, `c-sdk smoke: native freestanding C` и
`autorun3 c-hello exit=23 ring3`. Автозапуск проверяет также
доверенный legacy-режим; для недоверенных пакетов его не применять.
Обычная сборка содержит только штатные приложения.

Проверка пакета без автозапуска и серийного лога отдельного
гостевого прогона:

```sh
python3 scripts/check-c-port-smoke.py target/orbita-pkg/c-hello.orbpkg --serial smoke.log
```

Проверку статического ELF можно выполнить отдельно, без `--serial`.
