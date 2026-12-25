# Security Policy / Политика безопасности

[English](#english) · [Русский](#русский)

## Русский

### Поддерживаемые версии

При проверке уязвимостей приоритет отдаётся [последнему стабильному релизу ZAPRET UI](https://github.com/larrriiin/zapret-ui/releases/latest) и текущей версии стабильного канала ядра. Для старых версий отдельные исправления не гарантируются; по возможности проверьте проблему на актуальной версии.

### Как сообщить об уязвимости

Используйте [приватное сообщение об уязвимости в GitHub Security](https://github.com/larrriiin/zapret-ui/security/advisories/new), если функция доступна. Если она недоступна, запросите приватный канал связи у сопровождающего [larrriiin](https://github.com/larrriiin). В публичном Issue можно лишь попросить указать такой канал, без описания уязвимости или чувствительных данных.

В приватном отчёте желательно указать:

- затронутую версию приложения, ядра или другого компонента, версию Windows;
- описание уязвимости, условия её возникновения и потенциальный ущерб;
- минимальные безопасные шаги воспроизведения, очищенные логи или скриншоты;
- возможные меры устранения, если они известны.

Не публикуйте действующие секреты, персональные данные, рабочие ключи подписи и подробности неисправленной уязвимости в Issues или PR. Не тестируйте на чужих системах без разрешения. Предпочтительно согласовать сроки раскрытия с сопровождающим. Отчёт будет рассмотрен с учётом его воспроизводимости и риска; фиксированного SLA и программы денежных вознаграждений нет.

### Что относится к безопасности проекта

Сообщайте об ошибках, которые могут приводить к несанкционированному выполнению кода, повышению привилегий, подмене обновлений, утечке данных или другим нарушениям безопасности в ZAPRET UI и его интеграциях. Уязвимости непосредственно в сторонних компонентах следует сообщать их разработчикам; если затронута интеграция или распространение в ZAPRET UI, сообщите и нам.

Сетевые сбои, неработающие стратегии, вопросы настройки и обычные ошибки направляйте в [Issues](https://github.com/larrriiin/zapret-ui/issues/new/choose). Антивирусное срабатывание само по себе не доказывает уязвимость или безвредность файла; указывайте версию, SHA-256 и ссылку на отчёт, а при подозрении на компрометацию используйте приватный канал.

Информацию о подписи установщиков, проверке обновлений и обработке данных см. в [CODE_SIGNING.md](CODE_SIGNING.md). Загружайте установщики из [официальных релизов](https://github.com/larrriiin/zapret-ui/releases).

## English

### Supported versions

Vulnerability investigation prioritizes the [latest stable ZAPRET UI release](https://github.com/larrriiin/zapret-ui/releases/latest) and the current stable core channel. Security backports for older versions are not guaranteed; please reproduce on the latest version where possible.

### Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/larrriiin/zapret-ui/security/advisories/new) when available. Otherwise, request a private contact channel from the maintainer, [larrriiin](https://github.com/larrriiin). A public issue may request a contact channel only, without vulnerability details or sensitive information.

Please include the following in a private report:

- affected application, core or component version, and Windows version;
- description, triggering conditions, and potential impact;
- minimal safe reproduction steps and sanitized logs or screenshots;
- possible mitigations, if known.

Do not post live secrets, personal information, signing keys, or details of an unfixed vulnerability in public Issues or PRs. Do not test systems you are not authorized to access. Please coordinate disclosure with the maintainer. Reports will be assessed based on reproducibility and risk; there is no fixed response SLA or paid bug bounty program.

### Scope

Report vulnerabilities that may cause unauthorized code execution, privilege escalation, update tampering, data exposure, or other security issues in ZAPRET UI and its integrations. Vulnerabilities specific to third-party components should be reported to their maintainers; also notify us if ZAPRET UI's integration or distribution is affected.

Connectivity failures, strategy issues, configuration questions, and ordinary bugs belong in [Issues](https://github.com/larrriiin/zapret-ui/issues/new/choose). Antivirus detections alone establish neither a vulnerability nor a file's safety; include the version, SHA-256, and report link, and use private reporting if compromise is suspected.

See [CODE_SIGNING.md](CODE_SIGNING.md) for installer signing, update verification, and data handling information. Download installers from the [official releases](https://github.com/larrriiin/zapret-ui/releases).
