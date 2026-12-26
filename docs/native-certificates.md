# Доверенные сертификаты браузера

Основной сетевой стек и SDK-браузер используют одну
[политику X.509](../crates/orbita-net/certs/policy.rs). В штатной сборке
к корням Mozilla из `webpki-roots` добавлен **Russian Trusted Root CA**.
Это системное доверие для всех имён, которые может удостоверять этот
корень. Проверка не ограничена доменами `.ru`. Такое расширение означает,
что выданный этим центром действующий сертификат может подтвердить и
иностранный домен. Изолированный профиль проверки HTTPS использует
своё отдельное тестовое хранилище.

Клиент согласует TLS 1.3 или TLS 1.2. Ранние версии SSL и TLS,
алгоритмы ГОСТ и произвольные самоподписанные сертификаты не включены.
Проверку имени, назначения, времени, подписей и цепочки выполняет
Rustls/WebPKI. При отказе из-за неизвестного издателя и полном отсутствии
промежуточных сертификатов клиент повторяет ту же проверку с двумя
известными промежуточными сертификатами. Это не даёт им доверие корня.
При ошибке имени или даты клиент завершает запрос. Загрузка страниц не
изменяет состав доверенных корней. В тестах используются фиксированные
даты, а в системе время берётся из часов UTC.

## Две цепочки российского Национального удостоверяющего центра

Сверка 26 декабря 2026 г. охватывает две цепочки X.509 с RSA и SHA-256.
Единственный корень для их проверки — `Russian Trusted Root CA`. Оба
`Russian Trusted Sub CA` служат промежуточными сертификатами. Имя у них
одно, открытые ключи и серийные номера разные. Копии сертификатов
конечных серверов используются только в тестах.

**Ограничение проверки.** Из среды сборки прямой доступ по HTTPS к
[порталу Госуслуг](https://www.gosuslugi.ru/crt), хранилищу `gu-st.ru`
и сайту Минцифры закрыт. Прокси вернул HTTP 403 до получения файлов.
Проверка опирается на опубликованный отпечаток, независимые копии и
подписи цепочек. Сверить их с текущей публикацией Минцифры напрямую
не удалось. Статус отзыва и доступность серверов не проверялись.
Команды ниже не меняют доверенные корни на компьютере сборки.

## Происхождение файлов

- [GigaChat, опубликованный отпечаток и источник](https://github.com/ai-forever/gpt2giga/blob/692c46beec1069bd8c50815a0da73c714d9b520a/src/gpt2giga/providers/gigachat/certs/README.md)
  указывает дату загрузки 05.11.2026 и адрес
  [сертификата на портале](https://gu-st.ru/content/Other/doc/russian_trusted_root_ca.cer).
  После преобразования PEM в DER копии корня из
  [GigaChat](https://github.com/ai-forever/gpt2giga/blob/692c46beec1069bd8c50815a0da73c714d9b520a/src/gpt2giga/providers/gigachat/certs/russian_trusted_root_ca.pem),
  [MOEX Algo](https://github.com/moexalgo/moexalgo/blob/5a232b6b07e4ac224468909e6c43038b3b148eef/moexalgo/certs/russian_trusted_root_ca.crt),
  [AppMetrica](https://github.com/appmetrica/appmetrica-gradle-plugin/blob/011893a0705b4e3faa16c2011ef57c0ee642d6d5/common/src/main/resources/io/appmetrica/analytics/gradle/common/tls/nuc_cert.crt) и
  [архива 2022 года](https://github.com/koenrh/russian-trusted-root-ca/blob/2432a9a6a98990765ecd920eb3ed9c5f109f4ce4/root-ca_rsa-2022.pem)
  одинаковы побайтно. SHA-256 DER совпадает с опубликованным отпечатком.
- [Архив сертификатов НУЦ](https://github.com/koenrh/russian-trusted-root-ca/blob/2432a9a6a98990765ecd920eb3ed9c5f109f4ce4/README.md) содержит
  [промежуточный сертификат 2022 года](https://github.com/koenrh/russian-trusted-root-ca/blob/2432a9a6a98990765ecd920eb3ed9c5f109f4ce4/sub-ca_rsa-2022.pem)
  и [сертификат Банка России](https://github.com/koenrh/russian-trusted-root-ca/blob/2432a9a6a98990765ecd920eb3ed9c5f109f4ce4/certificates/1118217.pem).
  У последнего истёк срок действия.
- Из тестов Яндекса взяты
  [промежуточный сертификат 2024 года](https://github.com/appmetrica/appmetrica-gradle-plugin/blob/011893a0705b4e3faa16c2011ef57c0ee642d6d5/common/src/test/resources/io/appmetrica/analytics/gradle/common/tls/nuc_chain_intermediate.pem) и
  [сертификат rt-nuc.sec.yandex.net](https://github.com/appmetrica/appmetrica-gradle-plugin/blob/011893a0705b4e3faa16c2011ef57c0ee642d6d5/common/src/test/resources/io/appmetrica/analytics/gradle/common/tls/nuc_chain_leaf.pem).
  Отпечатки корня и обоих промежуточных сертификатов также совпали
  с [публичной таблицей сверки](https://github.com/belokmaster/ALPHA_HACK/blob/f90cf0bc88403c1806459168d61802a2e19fe6ae/config/certs/README.md).
- [Спецификация ALT Linux 1.4-alt1](https://github.com/altlinux/specs/blob/da2330758610d09b47986d6a161902b7ceb3c998/c/ca-certificates-digital.gov.ru/ca-certificates-digital.gov.ru.spec) перечисляет
  `russian_trusted_root_ca_pem.crt`, `russian_trusted_sub_ca_pem.crt` и
  `russian_trusted_sub_ca_2024_pem.crt`, указывает источник Госуслуг и
  лицензию пакета `Distributable`. В спецификации нет самих отпечатков.
  Сертификаты ГОСТ из этого пакета в проверку RSA не входят.

## Идентификация

Дата и время приведены в UTC. Серийные номера записаны в шестнадцатеричной
системе. Все файлы лежат в [crates/orbita-net/certs](../crates/orbita-net/certs/).

| Файл | Серийный номер | RSA, бит | Действует с | Действует до |
| --- | --- | ---: | --- | --- |
| `ru-root.der` | `1000` | 4096 | 01.03.2022 21:04:15 | 27.02.2032 21:04:15 |
| `ru-sub-2022.der` | `1002` | 4096 | 02.03.2022 11:25:19 | 06.03.2027 11:25:19 |
| `ru-sub-2024.der` | `1005` | 4096 | 15.07.2024 12:50:41 | 19.07.2029 12:50:41 |
| `tests/cbr-2022.der` | `111009` | 2048 | 05.03.2022 09:47:09 | 05.03.2023 09:47:09 |
| `tests/yandex-2026.der` | `0CEFBF106DAD4836B4374BA903C0FFD7` | 2048 | 30.09.2026 13:28:08 | 29.12.2026 13:28:08 |

## Воспроизведение без сети

Выполните в Bash из корня репозитория с OpenSSL 3 и GNU coreutils.
Сначала сверяются полные файлы DER. Дальше OpenSSL получает только
указанный корень и соответствующий промежуточный сертификат.
Даты 31.12.2022 и 01.11.2026 в 00:00 UTC зафиксированы для воспроизводимых
тестов. В сеансе браузера срок действия проверяется на момент соединения.

```bash
set -euo pipefail
cd crates/orbita-net/certs
sha256sum --check - <<'SHA256'
d26d2d0231b7c39f92cc738512ba54103519e4405d68b5bd703e9788ca8ecf31  ru-root.der
bbbde2103e790b999ec62bd03cf625a5a2e7c316e10afe6a490eedead8b3fd9b  ru-sub-2022.der
2155785036c900dbb5f1bb2a1569c80c55595bd6bf94867a29bbddbc7d88a3f2  ru-sub-2024.der
00bfeb7c6ba0c882c157132948d2b0dbdfabc035e2dc98d46c2f39295830cb8c  tests/cbr-2022.der
d7b5df4474b8297f66c0a74156b5a75083f703cd9d3f8c386f3cc138275b7133  tests/yandex-2026.der
SHA256

certificate_pem() {
    openssl x509 -inform DER -in "$1" -outform PEM
}
verify_server_chain() {
    openssl verify -no-CAfile -no-CApath -no-CAstore \
        -trusted <(certificate_pem ru-root.der) \
        -untrusted <(certificate_pem "$1") \
        -check_ss_sig -x509_strict -purpose sslserver \
        -attime "$2" -verify_hostname "$3" <(certificate_pem "$4")
}
verify_server_chain ru-sub-2022.der 1672444800 www.cbr.ru tests/cbr-2022.der
verify_server_chain ru-sub-2024.der 1793491200 rt-nuc.sec.yandex.net tests/yandex-2026.der

if verify_server_chain ru-sub-2024.der 1793491200 example.org tests/yandex-2026.der
then
    exit 1
fi
if verify_server_chain ru-sub-2022.der 1793491200 www.cbr.ru tests/cbr-2022.der
then
    exit 1
fi
echo CERTIFICATES_PASS
```

Ожидаются два успешных результата проверки цепочки, затем отказы
`hostname mismatch` для чужого домена и `certificate has expired`
для устаревшего сертификата. Последняя строка — `CERTIFICATES_PASS`.
