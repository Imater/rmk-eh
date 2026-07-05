Дополнение к `k04-personal-fixes-description.md` (относительно `main`):

Новое / настройки:

- Text mode axis lock — sticky-удержание доминирующей оси трекбола в text mode (ratio 8, сброс lock после 30 с без движения); смена оси только по накопленному движению по противоположной оси (600 raw units)
- Lang LED — индикатор языка на левой (central) половине: RU красный, EN синий; гаснет после 5 мин бездействия на BLE, 30 мин при USB
- Lang LED — если цвет активного слоя в Vial чёрный (в т.ч. слой 0), на левой половине показывается язык, а не «пустой» слой; цветной слой по-прежнему важнее lang

Технически затронутые файлы:

- keyboards/k04/src/layer_led.rs, keyboards/k04/src/vial_settings.rs
- keyboards/k04/src/touchpad.rs (axis lock)
- common/rmk-0.8.2-k04/src/event.rs, split/
