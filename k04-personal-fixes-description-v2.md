Исправления (ветка johnwec/k04-personal-fixes, накопительно):

- Text mode + модификаторы — при вращении трекбола в текстовом режиме Shift/Ctrl/Alt/Cmd больше не «отпускаются»; выделение текста с зажатым Shift работает
- RuEn после сна — режим переключения языка Macro 1/Macro 2 включён по умолчанию при boot/wake; не нужно каждый раз нажимать LG_SET_M1M2
- Home row mods (HRM) — добавлены профили tap-hold (HRM, FH, MRZ) и разметка рук L/R в matrix_map (ветка fqkd)
- Tap-hold по умолчанию на K04 — глобальный morse default переведён на permissive_hold (как профиль HRM), чтобы mod-tap из Vial вёл себя предсказуемее

Новое / настройки (ранее):

- Sleep timeout — таймаут засыпания central-половины увеличен с 120 до 240 секунд
- Modifier cache — фоновая задача подписывается на ControllerEvent::Modifier и передаёт удерживаемые модификаторы в HID-отчёты стрелок text mode
- HRM для других клавиатур — те же morse-профили и matrix_map L/R добавлены в k03, op36, velvet, velvet_ui, imperial44 (merge fqkd)

Новое в этой версии (v2):

Исправления:

- Lang LED — индикатор языка только на левой (central) половине: RU красный, EN синий; правая половина lang не показывает
- Lang LED — fade заменён на idle-таймаут: 5 мин на BLE, 30 мин при USB (через ConnectionType)
- Lang LED — чёрный цвет слоя в Vial (в т.ч. слой 0 для экономии батареи) не перекрывает lang; при чёрном слое горит индикатор языка
- Lang LED — починена регрессия: левый LED не гас навсегда после смены языка; слои снова видны на обеих половинах
- Lang LED — смена слоя всегда шлёт цвет на LED (без блокировки connection overlay); убрано затирание LED на каждое нажатие клавиши
- Modifier LED — индикация удерживаемых модификаторов убрана (по решению пользователя)

Text mode axis lock:

- Жёстче удержание оси — ratio 8 (~7°), idle 30 с до сброса lock
- Разблокировка оси — только по накопленному расстоянию по противоположной оси (600 raw units), без мгновенного diagonal unlock
- Подавление minor-оси при активном lock — вертикальный скролл/стрелки не сбиваются случайным горизонтальным движением

Технически затронутые файлы (v2):

- keyboards/k04/src/layer_led.rs
- keyboards/k04/src/touchpad.rs, keyboards/k04/src/vial_settings.rs
- common/rmk-0.8.2-k04/src/keyboard.rs, split (InputLang, ConnectionType) — в предыдущих коммитах ветки
