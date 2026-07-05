Исправления:

- Text mode + модификаторы — при вращении трекбола в текстовом режиме Shift/Ctrl/Alt/Cmd больше не «отпускаются»; выделение текста с зажатым Shift работает
- RuEn после сна — режим переключения языка Macro 1/Macro 2 включён по умолчанию при boot/wake; не нужно каждый раз нажимать LG_SET_M1M2
- Home row mods (HRM) — добавлены профили tap-hold (HRM, FH, MRZ) и разметка рук L/R в matrix_map (ветка fqkd)
- Tap-hold по умолчанию на K04 — глобальный morse default переведён на permissive_hold (как профиль HRM), чтобы mod-tap из Vial вёл себя предсказуемее

Новое / настройки:

- Sleep timeout — таймаут засыпания central-половины увеличен с 120 до 240 секунд
- Modifier cache — фоновая задача подписывается на ControllerEvent::Modifier и передаёт удерживаемые модификаторы в HID-отчёты стрелок text mode
- HRM для других клавиатур — те же morse-профили и matrix_map L/R добавлены в k03, op36, velvet, velvet_ui, imperial44 (merge fqkd)

Технически затронутые файлы:

- keyboards/k04/src/touchpad.rs, keyboards/k04/src/central.rs
- common/rmk-0.8.2-k04/src/keyboard.rs
- keyboards/k04/keyboard.toml (+ keyboard.toml других моделей из HRM-merge)
