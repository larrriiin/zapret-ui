# Accessibility / Доступность

[English](#english) · [Русский](#русский)

## Русский

ZAPRET UI стремится сделать управление сетевыми инструментами доступным для пользователей с разными потребностями. Основная поддерживаемая среда — Windows 10 и 11 (x64), интерфейс построен на Tauri и WebView2. Доступны русский и английский языки.

### Цели и подход

[Правила дизайна проекта](DESIGN.md) предусматривают:

- управление с клавиатуры, видимый фокус и понятные состояния элементов управления;
- доступные имена у кнопок с иконками и семантические элементы управления;
- светлую, тёмную и графитовую темы;
- учёт системного предпочтения уменьшенного движения;
- согласованное поведение компонентов при разных размерах окна.

При разработке мы стремимся не полагаться исключительно на цвет для передачи важной информации и учитывать контрастность, масштабирование и работу вспомогательных технологий.

### Ограничения

- Минимальный размер окна приложения — 900 × 750 в логических пикселях. При меньшей доступной области или повышенном масштабировании Windows возможны затруднения.
- Результаты полного аудита WCAG и комплексной проверки с экранными дикторами не опубликованы; соответствие конкретному уровню WCAG не заявляется.
- Внешние клиенты, системные диалоги Windows и сторонние компоненты могут иметь собственные ограничения доступности.

### Обратная связь

Если вы столкнулись с барьером, создайте [Issue](https://github.com/larrriiin/zapret-ui/issues/new/choose) через шаблон ошибки или улучшения и укажите в заголовке `Accessibility`. По возможности сообщите версию приложения и Windows, тему, масштаб экрана, используемую вспомогательную технологию, затронутый раздел и ожидаемое поведение. Не публикуйте личные данные. Обращения помогают определять приоритеты улучшений.

## English

ZAPRET UI aims to make network tool management accessible to users with different needs. Its primary supported environment is Windows 10 and 11 (x64), using Tauri and WebView2. Russian and English interfaces are available.

### Goals and approach

The [project design guidelines](DESIGN.md) call for:

- keyboard operation, visible focus, and clear control states;
- accessible names for icon buttons and semantic controls;
- light, dark, and graphite themes;
- respecting reduced-motion preferences;
- consistent component behavior at different window sizes.

We aim to avoid relying on color alone for important information and to consider contrast, scaling, and assistive technologies during development.

### Limitations

- The application has a minimum window size of 900 × 750 logical pixels. Smaller available screen areas or increased Windows display scaling may present difficulties.
- Results of a full WCAG audit and comprehensive screen-reader testing have not been published; no specific WCAG conformance level is claimed.
- External clients, Windows system dialogs, and third-party components may have their own accessibility limitations.

### Feedback

If you encounter an accessibility barrier, open an [issue](https://github.com/larrriiin/zapret-ui/issues/new/choose) using the bug or feature template and include `Accessibility` in the title. Where possible, provide the application and Windows versions, theme, display scaling, assistive technology, affected section, and expected behavior. Do not share personal information. Reports help prioritize improvements.
