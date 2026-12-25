# Contributing to ZAPRET UI / Как помочь проекту

[English](#english) · [Русский](#русский)

## Русский

Привет! Мы рады сообщениям об ошибках, идеям, улучшениям документации, переводам и изменениям кода. Перед участием ознакомьтесь с [кодексом поведения](CODE_OF_CONDUCT.md).

### Сообщения об ошибках и предложения

1. Проверьте [последний стабильный релиз](https://github.com/larrriiin/zapret-ui/releases/latest) и поищите похожие открытые или закрытые обращения.
2. Выберите подходящий [шаблон Issue](https://github.com/larrriiin/zapret-ui/issues/new/choose): ошибка, проблема подключения, улучшение или вопрос.
3. Укажите версии ZAPRET UI и затронутого компонента, Windows, режим запуска, ожидаемое и фактическое поведение, шаги воспроизведения. Для сетевых проблем укажите стратегию и результаты диагностических проверок, если применимо.
4. Удалите из логов и скриншотов личные данные, приватные IP-адреса и домены, локальные пути, токены и пароли.

Об уязвимостях сообщайте согласно [политике безопасности](SECURITY.md), не через публичные отчёты об ошибках. ZAPRET UI использует сторонние компоненты; если проблема относится непосредственно к ядру или стратегиям Flowseal, а не к интеграции в интерфейсе, её может быть правильнее обсудить в соответствующем upstream-проекте.

### Разработка

Основная платформа — Windows 10/11 x64. Понадобятся Node.js (20.19+ в ветке 20 или 22.12+), npm, Rust stable (MSVC), MSVC Build Tools, Windows SDK и WebView2. См. также [требования Tauri](https://v2.tauri.app/start/prerequisites/).

Создайте fork репозитория, клонируйте его, затем выполните в PowerShell:

```powershell
git switch -c feature/my-change
npm ci
npm run tauri dev
```

Для крупных изменений сначала обсудите предложение в Issue. Держите PR небольшим и тематически цельным. Для UI следуйте [DESIGN.md](DESIGN.md) и [AGENTS.md](AGENTS.md): переиспользуйте общие компоненты, добавляйте переводы на русский и английский, учитывайте темы и доступность. Не меняйте версии приложения, манифесты стабильного ядра или настройки релизов без отдельного согласования.

### Проверки перед PR

Из корня репозитория:

```powershell
npm run build
npm run check-versions
node --test (Get-ChildItem scripts -Filter '*.test.mjs' -File | Select-Object -ExpandProperty FullName)
```

Для изменений Rust дополнительно, из каталога `src-tauri`:

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets --no-deps -- -D warnings
```

Для UI проверьте затронутые сценарии вручную, в светлой, тёмной и графитовой темах, в том числе при минимальном размере окна. Для сетевых, установочных и системных функций проверьте затронутые режимы работы в Windows в контролируемом окружении. Не отключайте защитные механизмы системы для прохождения тестов.

Откройте Pull Request в `main`, опишите причину и результат изменений, укажите связанные Issues, результаты проверок и приложите скриншоты для визуальных изменений. Если проверка не выполнялась или не прошла, укажите причину. Не включайте секреты, личные данные, временные файлы и несвязанные изменения.

Отправляя изменения, вы подтверждаете право на их распространение на условиях [MIT License](LICENSE) проекта; сторонние материалы должны сохранять свои лицензии. Решение о принятии изменений принимает сопровождающий проекта.

## English

Bug reports, feature ideas, documentation, translations, and code improvements are welcome. Please read the [Code of Conduct](CODE_OF_CONDUCT.md) first.

### Reporting bugs and suggesting improvements

1. Check the [latest stable release](https://github.com/larrriiin/zapret-ui/releases/latest) and search existing open and closed issues.
2. Choose the appropriate [issue template](https://github.com/larrriiin/zapret-ui/issues/new/choose): bug, connection issue, feature request, or question.
3. Include the ZAPRET UI and affected component versions, Windows version, run mode, expected and actual behavior, and reproduction steps. For connection issues, include the selected strategy and diagnostic results where applicable.
4. Remove personal information, private IP addresses and domains, local paths, tokens, and passwords from logs and screenshots.

Report vulnerabilities according to the [Security Policy](SECURITY.md), not through public bug reports. ZAPRET UI integrates third-party components; issues specific to the Flowseal core or strategies rather than their UI integration may be better reported upstream.

### Development

The primary platform is Windows 10/11 x64. Install Node.js (20.19+ on the 20.x line or 22.12+), npm, Rust stable (MSVC), MSVC Build Tools, Windows SDK, and WebView2. See the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

Fork and clone the repository, then run in PowerShell:

```powershell
git switch -c feature/my-change
npm ci
npm run tauri dev
```

Discuss substantial changes in an issue first. Keep PRs focused. For UI work, follow [DESIGN.md](DESIGN.md) and [AGENTS.md](AGENTS.md): reuse shared controls, provide Russian and English translations, and consider themes and accessibility. Do not change application versions, stable core manifests, or release configuration without prior agreement.

### Checks before submitting a PR

From the repository root:

```powershell
npm run build
npm run check-versions
node --test (Get-ChildItem scripts -Filter '*.test.mjs' -File | Select-Object -ExpandProperty FullName)
```

For Rust changes, additionally run from `src-tauri`:

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets --no-deps -- -D warnings
```

For UI changes, manually check affected workflows in light, dark, and graphite themes, including the minimum window size. For networking, installer, and system-level changes, test affected Windows run modes in a controlled environment. Do not disable system security protections to pass tests.

Open a Pull Request targeting `main`. Explain the motivation and result, link related issues, report verification results, and include screenshots for visible changes. Explain skipped or failed checks. Keep secrets, personal data, temporary files, and unrelated changes out of the PR.

By submitting changes, you confirm that you have the right to distribute them under the project's [MIT License](LICENSE); third-party material must retain its applicable licenses. The project maintainer decides whether a contribution is accepted.
