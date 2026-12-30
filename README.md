<p align="center">
  <img src="assets/logo.png" width="104" alt="Arizona Fork">
</p>

<h1 align="center">Arizona Fork</h1>
<p align="center">Независимый лаунчер Arizona RP для Windows x64</p>
<p align="center">
  <a href="https://github.com/faldiko/ArizonaFork/releases/latest/download/ArizonaFork.exe"><img alt="Скачать EXE" src="https://img.shields.io/badge/Скачать-ArizonaFork.exe-78dc42?style=for-the-badge"></a>
  <a href="https://github.com/faldiko/ArizonaFork/releases"><img alt="Релизы" src="https://img.shields.io/github/v/release/faldiko/ArizonaFork?style=for-the-badge&color=539bff&label=Release"></a>
</p>
<p align="center"><a href="#своя-сборка">Своя сборка</a> · <a href="#как-всё-устроено">Устройство</a> · <a href="#сборка-и-запуск">Сборка и запуск</a></p>

**Arizona Fork** запускает игру из выбранной папки. Выбери сервер, подставь сохранённый ник и нажми **Играть**. Лаунчер передаст параметры подключения прямо в `gta_sa.exe`. Текстуры, скрипты и настройки твоей сборки останутся на месте.

## Когда удобнее пользоваться форком

Если часто меняешь моды или держишь несколько сборок, главное отличие от Arizona Games Launcher — контроль над тем, когда проверять и заменять файлы. В официальном клиенте обновление лаунчера и проверка игры входят в стандартный процесс обслуживания. [Инструкция поддержки Arizona RP](https://chatwoot.arizona-rp.com/hc/arizona-rp/articles/1738692659-)

| Что хочется сделать | Как это работает в Arizona Fork |
| --- | --- |
| Запустить свою сборку | Достаточно указать папку с `gta_sa.exe`. При запуске форк пропускает сверку с сервером и очистку папки. |
| Разделить несколько сборок | У каждой копии лаунчера свой каталог `config`. Можно хранить разные ники, избранные серверы и параметры графики. |
| Сменить персонажа | Нажми на ник в шапке и выбери другой из сохранённых. |
| Докачать игру после перерыва | Лаунчер сохраняет части файлов и использует до 24 параллельных загрузок. Лимит задаётся в Мбит/с, `0` снимает ограничение. |
| Вернуться в лаунчер | Открой его из трея или повторно запусти EXE. Кнопка **Закрыть** относится к игре из выбранной папки. |

> Если сервер требует свежий клиент, открой **Настройки → Починить игру → Проверить и исправить**. Восстановление может заменить изменённые вручную файлы. Перед ним сохрани копию своих правок.

## Своя сборка

При первом открытии лаунчер создаёт рядом с собой две папки.

```text
Arizona Fork/
├── ArizonaFork.exe
├── config/          настройки, ники, кэш и профиль WebView2
└── arizona/         папка игры по умолчанию
    └── gta_sa.exe
```

Если игра уже на диске, открой **Настройки → Файлы игры → Изменить** и выбери папку, в которой лежит `gta_sa.exe`. Переносить файлы в `arizona` необязательно.

## Как всё устроено

- **Rust** управляет загрузкой, установкой и запуском игры. **Tao** создаёт окно, а **Wry** отображает встроенный интерфейс на HTML, CSS и JavaScript через WebView2.
- **Серверы и файлы игры** поступают через публичные API и CDN проекта. Во время скачивания лаунчер сравнивает контрольные суммы с манифестом, после установки проверяет размеры файлов.
- **Моды и соцсети** задаются в [launcher.json](1.%20MLS/launcher.json). Лаунчер запрашивает каталог при открытии и каждые 10 минут. Если GitHub недоступен, интерфейс показывает последнюю сохранённую копию.
- **GitHub Actions** запускает тесты и собирает Windows-версию. При повышении версии в `Cargo.toml` публикуется отдельный EXE. Изменения только в `1. MLS` пропускают сборку.

Исходный код форка распространяется по [лицензии MIT](LICENSE). Arizona Fork — независимый проект сообщества.

## Сборка и запуск

**Готовая версия.** [Скачай ArizonaFork.exe](https://github.com/faldiko/ArizonaFork/releases/latest/download/ArizonaFork.exe), положи в отдельную папку с правом записи и запусти. Для новой установки нажми **Установить**. Для интерфейса нужен [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

**Из исходников.** На Windows x64 установи [Git](https://git-scm.com/download/win), [Rust через rustup](https://rustup.rs/) и [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) с компонентами C++ для настольных приложений и Windows SDK. В PowerShell выполни команды по порядку.

```powershell
git clone https://github.com/faldiko/ArizonaFork.git
Set-Location ArizonaFork
rustup toolchain install stable-x86_64-pc-windows-msvc
rustup override set stable-x86_64-pc-windows-msvc
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build.ps1
& ".\dist\Arizona Fork.exe"
```
