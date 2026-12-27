# HappRS

Разрабатываемый клиент для Windows 10 22H2 / 11 x64. Доступно автономное окно. Импорт, подключение и изменение системного прокси пока отсутствуют.

## Сборка из корня проекта в PowerShell

Нужны Rust stable MSVC ≥1.95 с rustfmt и Clippy, Visual Studio с компонентами C++ x64, Windows SDK и графический драйвер с OpenGL. Первое получение зависимостей требует доступа к crates.io.

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
cargo build --locked
cargo run --locked
```

После сборки можно открыть `target\debug\happrs.exe` без сети и прав администратора. Сообщения запуска и закрытия идут в stderr. Установщика пока нет.

[Проверки и структура](agent.md) · [Решения](docs/decisions/001-stack.md) · [План](plan.md)

## Стенд P0

Windows 11 x64 10.0.26300, rustc 1.97.1 stable, Cargo 1.97.1, MSVC 14.51.36231, SDK 10.0.26100.0, Git 2.55.0.windows.3. Windows 10 отдельно не проверена.
