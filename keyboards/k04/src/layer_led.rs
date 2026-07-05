// k04-vial-settings-v0.0.61: layer RGB colors/brightness come from synced Vial settings.

use embassy_nrf::pwm::{SequenceConfig, SequencePwm, SingleSequenceMode, SingleSequencer};
use embassy_time::{Duration, Instant, Timer};
use rmk::channel::CONTROLLER_CHANNEL;
use rmk::event::ControllerEvent;
use rmk::types::modifier::ModifierCombination;

use crate::vial_settings::{
    apply_settings_sync_packet, bt_profile_color, layer_color, led_brightness, led_timeout_sec,
    LANG_LED_FADE_MS, LANG_LED_FADE_STEP_MS, Rgb,
};

const LED_COUNT: usize = 1;
const LOW_BATTERY_MAX: u8 = 20;
const LOW_BATTERY_BLINK_INTERVAL_MS: u64 = 2_000;
const LOW_BATTERY_BLINK_ON_MS: u64 = 120;
const SYSTEM_OFF_PURPLE_MS: u64 = 120;
const SPLIT_CONNECTED_PULSE_MS: u64 = 520;
const CONNECTION_LED_MAX_MS: u64 = 15_000;
const BLE_LED_ADVERTISING: u8 = 0;
const BLE_LED_RECONNECTING: u8 = 1;
const BLE_LED_PAIRING: u8 = 2;
const BLE_LED_CONNECTED: u8 = 3;
const BLE_LED_NONE: u8 = 4;

const K04_LANG_EN: u8 = 0;
const K04_LANG_RU: u8 = 1;

// 16 MHz PWM clock, COUNTERTOP=20 => 1.25 us WS2812 bit period.
const PWM_TOP: u16 = 20;
const PWM_POLARITY_INVERTED: u16 = 0x8000;
const PWM_T0H: u16 = PWM_POLARITY_INVERTED | 6; // ~0.375 us high
const PWM_T1H: u16 = PWM_POLARITY_INVERTED | 13; // ~0.812 us high
const RESET_SLOTS: usize = 80; // 80 * 1.25 us = 100 us low reset gap
const FRAME_WORDS: usize = LED_COUNT * 24 + RESET_SLOTS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KeyboardHalf {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectionLedMode {
    None,
    Advertising,
    Reconnecting,
    Pairing,
    HostConnectedPulse,
    SplitMissing,
    SplitUnpaired,
    SplitConnectedPulse,
    SystemOff,
}

struct LedState {
    half: KeyboardHalf,
    current_layer: Option<u8>,
    displayed_layer: Option<u8>,
    latest_battery: Option<u8>,
    pending_battery_display: bool,
    last_change: Instant,
    last_low_battery_blink: Instant,
    low_battery_blinking: bool,
    low_battery_blink_started: Instant,
    connection_mode: ConnectionLedMode,
    connection_mode_started: Instant,
    last_connection_color: Option<Rgb>,
    connection_led_enabled: bool,
    connection_led_wake_pending: bool,
    split_connected: bool,
    split_unpaired: bool,
    input_lang: u8,
    lang_fade_step: u8,
    lang_fade_next: Instant,
    held_modifiers: ModifierCombination,
}

#[embassy_executor::task]
pub async fn layer_led_task(mut led: SequencePwm<'static>, half: KeyboardHalf) {
    let mut sub = defmt::unwrap!(CONTROLLER_CHANNEL.subscriber());
    let mut state = LedState {
        half,
        current_layer: None,
        displayed_layer: None,
        latest_battery: None,
        pending_battery_display: false,
        last_change: Instant::now(),
        last_low_battery_blink: Instant::now(),
        low_battery_blinking: false,
        low_battery_blink_started: Instant::now(),
        connection_mode: ConnectionLedMode::None,
        connection_mode_started: Instant::now(),
        last_connection_color: None,
        connection_led_enabled: true,
        connection_led_wake_pending: false,
        split_connected: true,
        split_unpaired: false,
        input_lang: K04_LANG_EN,
        lang_fade_step: lang_fade_steps(),
        lang_fade_next: Instant::now(),
        held_modifiers: ModifierCombination::default(),
    };

    // Send a few off frames on boot to clear any latched color from bootloader
    // or previous firmware. PWM timing is hardware-generated, not code-layout dependent.
    for _ in 0..3 {
        send_color(&mut led, color_off()).await;
    }

    loop {
        if let Some(event) = sub.try_next_message_pure() {
            if let Some(state_code) = event.ble_led_state_code() {
                let refresh_baseline = state_code == BLE_LED_NONE;
                handle_ble_led_state(&mut state, state_code);
                if refresh_baseline && !overlay_blocks_baseline(&state) {
                    apply_baseline_display(&mut led, &state).await;
                }
            }

            match event {
                ControllerEvent::Key(event, _) => {
                    if event.pressed() {
                        if connection_mode_times_out(state.connection_mode) {
                            state.connection_led_enabled = true;
                            state.connection_mode_started = Instant::now();
                            state.last_connection_color = None;
                        } else if !state.connection_led_enabled
                            && state.connection_mode == ConnectionLedMode::None
                        {
                            state.connection_led_wake_pending = true;
                        }
                        restart_lang_fade(&mut state);
                    }
                    continue;
                }
                ControllerEvent::Layer(layer) => {
                    let layer_changed = state.current_layer != Some(layer);
                    state.current_layer = Some(layer);

                    if matches!(state.displayed_layer, Some(current) if is_temporary(current)) {
                        // Keep BT profile indication visible, but still let the timeout below run.
                    } else if layer_changed {
                        if !modifiers_held(state.held_modifiers) {
                            send_color(&mut led, color_for_layer(layer)).await;
                        }
                        state.displayed_layer = Some(layer);
                        state.last_change = Instant::now();
                        continue;
                    }
                }
                ControllerEvent::InputLang(lang) => {
                    state.input_lang = lang;
                    if lang_indicator_applies(state.half, lang) {
                        restart_lang_fade(&mut state);
                        if !overlay_blocks_baseline(&state) {
                            apply_baseline_display(&mut led, &state).await;
                        }
                    } else if !overlay_blocks_baseline(&state) {
                        apply_baseline_display(&mut led, &state).await;
                    }
                    continue;
                }
                ControllerEvent::Modifier(mods) => {
                    state.held_modifiers = mods;
                    if overlay_blocks_baseline(&state) {
                        continue;
                    }
                    if modifiers_held(mods) {
                        if let Some(color) = modifier_led_color(mods) {
                            send_color(&mut led, color).await;
                        }
                    } else {
                        restart_lang_fade(&mut state);
                        apply_baseline_display(&mut led, &state).await;
                    }
                    continue;
                }
                ControllerEvent::BleProfile(profile) => {
                    send_color(&mut led, color_for_bt_profile(profile)).await;
                    state.displayed_layer = Some(temporary_bt_profile(profile));
                    state.last_change = Instant::now();
                    continue;
                }
                ControllerEvent::Battery(level) => {
                    state.latest_battery = Some(level);
                    if level > LOW_BATTERY_MAX {
                        state.low_battery_blinking = false;
                    }
                    if state.pending_battery_display {
                        state.pending_battery_display = false;
                        send_color(&mut led, color_for_battery(level)).await;
                        state.displayed_layer = Some(TEMPORARY_BATTERY);
                        state.last_change = Instant::now();
                    }
                    continue;
                }
                ControllerEvent::BatteryLevelRequest => {
                    if let Some(level) = state.latest_battery {
                        send_color(&mut led, color_for_battery(level)).await;
                        state.displayed_layer = Some(TEMPORARY_BATTERY);
                        state.last_change = Instant::now();
                    } else {
                        state.pending_battery_display = true;
                    }
                    continue;
                }
                ControllerEvent::DeviceSettings(settings) => {
                    apply_settings_sync_packet(&settings);
                    state.last_connection_color = None;
                    if let Some(layer) = state.displayed_layer {
                        if is_temporary_bt(layer) {
                            send_color(&mut led, color_for_bt_profile(layer & 0x7f)).await;
                        } else if is_temporary_battery(layer) {
                            if let Some(level) = state.latest_battery {
                                send_color(&mut led, color_for_battery(level)).await;
                            }
                        } else if !modifiers_held(state.held_modifiers) {
                            send_color(&mut led, color_for_layer(layer)).await;
                        }
                    } else if !overlay_blocks_baseline(&state) {
                        apply_baseline_display(&mut led, &state).await;
                    }
                    continue;
                }
                ControllerEvent::SplitPeripheral(_, connected)
                | ControllerEvent::SplitCentral(connected) => {
                    state.split_connected = connected;
                    state.split_unpaired = false;
                    if !connected {
                        set_connection_mode(
                            &mut state.connection_mode,
                            &mut state.connection_mode_started,
                            &mut state.last_connection_color,
                            &mut state.connection_led_enabled,
                            true,
                            ConnectionLedMode::SplitMissing,
                        );
                    } else {
                        set_connection_mode(
                            &mut state.connection_mode,
                            &mut state.connection_mode_started,
                            &mut state.last_connection_color,
                            &mut state.connection_led_enabled,
                            true,
                            ConnectionLedMode::SplitConnectedPulse,
                        );
                    }
                    continue;
                }
                ControllerEvent::SplitPeripheralUnpaired(_)
                | ControllerEvent::SplitCentralUnpaired => {
                    state.split_connected = false;
                    state.split_unpaired = true;
                    set_connection_mode(
                        &mut state.connection_mode,
                        &mut state.connection_mode_started,
                        &mut state.last_connection_color,
                        &mut state.connection_led_enabled,
                        true,
                        ConnectionLedMode::SplitUnpaired,
                    );
                    continue;
                }
                ControllerEvent::SystemOff => {
                    set_connection_mode(
                        &mut state.connection_mode,
                        &mut state.connection_mode_started,
                        &mut state.last_connection_color,
                        &mut state.connection_led_enabled,
                        false,
                        ConnectionLedMode::SystemOff,
                    );
                    continue;
                }
                _ => {}
            }
        }

        let temporary_display_active = state.displayed_layer.is_some_and(is_temporary);
        if state.connection_led_enabled
            && connection_mode_timed_out(state.connection_mode, state.connection_mode_started)
        {
            state.connection_led_enabled = false;
            state.last_connection_color = None;
            if temporary_display_active {
                state.displayed_layer = None;
            }
            apply_baseline_display(&mut led, &state).await;
        }

        if !temporary_display_active && state.connection_led_enabled {
            if let Some(color) =
                connection_led_color(state.connection_mode, state.connection_mode_started)
            {
                if state.last_connection_color != Some(color) {
                    send_color(&mut led, color).await;
                    state.last_connection_color = Some(color);
                }
                Timer::after(Duration::from_millis(20)).await;
                continue;
            } else if state.last_connection_color.is_some() {
                apply_baseline_display(&mut led, &state).await;
                state.last_connection_color = None;
                if matches!(
                    state.connection_mode,
                    ConnectionLedMode::HostConnectedPulse | ConnectionLedMode::SplitConnectedPulse
                ) {
                    state.connection_mode = ConnectionLedMode::None;
                }
            }
        }

        let timeout_ms = u64::from(led_timeout_sec()) * 1_000;
        if timeout_ms != 0
            && state.displayed_layer.is_some()
            && Instant::now().duration_since(state.last_change).as_millis() >= timeout_ms
        {
            state.displayed_layer = None;
            restart_lang_fade(&mut state);
            if !overlay_blocks_baseline(&state) {
                apply_baseline_display(&mut led, &state).await;
            }
        }

        if state.latest_battery.is_some_and(|level| level <= LOW_BATTERY_MAX) {
            let now = Instant::now();
            if state.low_battery_blinking {
                if now
                    .duration_since(state.low_battery_blink_started)
                    .as_millis()
                    >= LOW_BATTERY_BLINK_ON_MS
                {
                    apply_baseline_display(&mut led, &state).await;
                    state.low_battery_blinking = false;
                    state.last_low_battery_blink = now;
                }
            } else if now.duration_since(state.last_low_battery_blink).as_millis()
                >= LOW_BATTERY_BLINK_INTERVAL_MS
            {
                send_color(&mut led, color_for_low_battery_blink()).await;
                state.low_battery_blinking = true;
                state.low_battery_blink_started = now;
            }
        }

        if needs_fast_poll(&state) {
            Timer::after(Duration::from_millis(20)).await;
        } else {
            tick_lang_fade(&mut led, &mut state).await;
        }
    }
}

fn handle_ble_led_state(state: &mut LedState, state_code: u8) {
    match state_code {
        BLE_LED_ADVERTISING => {
            let restart_when_disabled = state.connection_led_wake_pending;
            state.connection_led_wake_pending = false;
            let mode = if state.split_unpaired {
                ConnectionLedMode::SplitUnpaired
            } else if !state.split_connected {
                ConnectionLedMode::SplitMissing
            } else {
                ConnectionLedMode::Advertising
            };
            set_connection_mode(
                &mut state.connection_mode,
                &mut state.connection_mode_started,
                &mut state.last_connection_color,
                &mut state.connection_led_enabled,
                restart_when_disabled,
                mode,
            );
        }
        BLE_LED_RECONNECTING => {
            let restart_when_disabled = state.connection_led_wake_pending;
            state.connection_led_wake_pending = false;
            let mode = if state.split_unpaired {
                ConnectionLedMode::SplitUnpaired
            } else if !state.split_connected {
                ConnectionLedMode::SplitMissing
            } else {
                ConnectionLedMode::Reconnecting
            };
            set_connection_mode(
                &mut state.connection_mode,
                &mut state.connection_mode_started,
                &mut state.last_connection_color,
                &mut state.connection_led_enabled,
                restart_when_disabled,
                mode,
            );
        }
        BLE_LED_PAIRING => {
            let restart_when_disabled = state.connection_led_wake_pending;
            state.connection_led_wake_pending = false;
            let mode = if state.split_unpaired {
                ConnectionLedMode::SplitUnpaired
            } else if !state.split_connected {
                ConnectionLedMode::SplitMissing
            } else {
                ConnectionLedMode::Pairing
            };
            set_connection_mode(
                &mut state.connection_mode,
                &mut state.connection_mode_started,
                &mut state.last_connection_color,
                &mut state.connection_led_enabled,
                restart_when_disabled,
                mode,
            );
        }
        BLE_LED_CONNECTED => {
            let mode = if state.split_connected {
                ConnectionLedMode::HostConnectedPulse
            } else if state.split_unpaired {
                ConnectionLedMode::SplitUnpaired
            } else {
                ConnectionLedMode::SplitMissing
            };
            set_connection_mode(
                &mut state.connection_mode,
                &mut state.connection_mode_started,
                &mut state.last_connection_color,
                &mut state.connection_led_enabled,
                false,
                mode,
            );
        }
        BLE_LED_NONE => {
            set_connection_mode(
                &mut state.connection_mode,
                &mut state.connection_mode_started,
                &mut state.last_connection_color,
                &mut state.connection_led_enabled,
                false,
                ConnectionLedMode::None,
            );
            state.connection_led_enabled = false;
            state.last_connection_color = None;
            if state.displayed_layer.is_some_and(is_temporary) {
                state.displayed_layer = None;
            }
        }
        _ => {}
    }
}

fn lang_fade_steps() -> u8 {
    (LANG_LED_FADE_MS / LANG_LED_FADE_STEP_MS) as u8
}

fn lang_indicator_applies(half: KeyboardHalf, lang: u8) -> bool {
    matches!(
        (half, lang),
        (KeyboardHalf::Left, K04_LANG_RU) | (KeyboardHalf::Right, K04_LANG_EN)
    )
}

fn restart_lang_fade(state: &mut LedState) {
    if !lang_indicator_applies(state.half, state.input_lang) {
        return;
    }
    state.lang_fade_step = 0;
    state.lang_fade_next =
        Instant::now() + Duration::from_millis(u64::from(LANG_LED_FADE_STEP_MS));
}

fn modifiers_held(mods: ModifierCombination) -> bool {
    mods.into_bits() != 0
}

fn overlay_blocks_baseline(state: &LedState) -> bool {
    if state.displayed_layer.is_some_and(is_temporary) {
        return true;
    }
    if state.low_battery_blinking {
        return true;
    }
    state.connection_led_enabled
        && connection_led_color(state.connection_mode, state.connection_mode_started).is_some()
}

fn baseline_color(state: &LedState) -> Rgb {
    if modifiers_held(state.held_modifiers) {
        return modifier_led_color(state.held_modifiers).unwrap_or(color_off());
    }
    let steps = lang_fade_steps();
    if lang_indicator_applies(state.half, state.input_lang) && state.lang_fade_step < steps {
        return lang_led_color_for_step(lang_base_color(state.input_lang), state.lang_fade_step);
    }
    if let Some(layer) = state.displayed_layer {
        if !is_temporary(layer) {
            return color_for_layer(layer);
        }
    }
    color_off()
}

async fn apply_baseline_display(led: &mut SequencePwm<'static>, state: &LedState) {
    if overlay_blocks_baseline(state) {
        return;
    }
    send_color(led, baseline_color(state)).await;
}

fn needs_fast_poll(state: &LedState) -> bool {
    if state.connection_led_enabled
        && connection_led_color(state.connection_mode, state.connection_mode_started).is_some()
    {
        return true;
    }
    if state.low_battery_blinking {
        return true;
    }
    if state.displayed_layer.is_some_and(is_temporary) {
        return true;
    }
    state.latest_battery.is_some_and(|level| level <= LOW_BATTERY_MAX)
}

async fn tick_lang_fade(led: &mut SequencePwm<'static>, state: &mut LedState) {
    let steps = lang_fade_steps();
    if !lang_indicator_applies(state.half, state.input_lang)
        || state.lang_fade_step >= steps
        || modifiers_held(state.held_modifiers)
        || overlay_blocks_baseline(state)
    {
        Timer::after(Duration::from_millis(20)).await;
        return;
    }

    let now = Instant::now();
    if now >= state.lang_fade_next {
        state.lang_fade_step = state.lang_fade_step.saturating_add(1);
        state.lang_fade_next = now + Duration::from_millis(u64::from(LANG_LED_FADE_STEP_MS));
        apply_baseline_display(led, state).await;
        Timer::after(Duration::from_millis(20)).await;
        return;
    }

    let wait = state.lang_fade_next.duration_since(now);
    Timer::after(wait).await;
}

fn lang_base_color(lang: u8) -> Rgb {
    if lang == K04_LANG_RU {
        color_lang_ru()
    } else {
        color_lang_en()
    }
}

fn lang_led_color_for_step(base: Rgb, step: u8) -> Rgb {
    let steps = lang_fade_steps();
    if step >= steps {
        return color_off();
    }
    let scaled = scale_color(base);
    let fade = u16::from(steps - step);
    let div = u16::from(steps);
    Rgb {
        r: (u16::from(scaled.r) * fade / div) as u8,
        g: (u16::from(scaled.g) * fade / div) as u8,
        b: (u16::from(scaled.b) * fade / div) as u8,
    }
}

fn color_lang_ru() -> Rgb {
    Rgb {
        r: 180,
        g: 0,
        b: 0,
    }
}

fn color_lang_en() -> Rgb {
    Rgb {
        r: 0,
        g: 0,
        b: 200,
    }
}

fn mod_color_ctrl() -> Rgb {
    Rgb {
        r: 160,
        g: 0,
        b: 255,
    }
}

fn mod_color_shift() -> Rgb {
    Rgb {
        r: 255,
        g: 180,
        b: 0,
    }
}

fn mod_color_alt() -> Rgb {
    Rgb {
        r: 0,
        g: 255,
        b: 0,
    }
}

fn mod_color_gui() -> Rgb {
    Rgb {
        r: 255,
        g: 0,
        b: 255,
    }
}

// Average CMY channels to blend modifier colors like mixing paint.
fn mix_paint_colors(colors: &[Rgb]) -> Rgb {
    if colors.is_empty() {
        return color_off();
    }
    if colors.len() == 1 {
        return colors[0];
    }
    let count = colors.len() as u32;
    let mut cyan = 0u32;
    let mut magenta = 0u32;
    let mut yellow = 0u32;
    for color in colors {
        cyan += u32::from(255 - color.r);
        magenta += u32::from(255 - color.g);
        yellow += u32::from(255 - color.b);
    }
    Rgb {
        r: (255 - (cyan / count).min(255)) as u8,
        g: (255 - (magenta / count).min(255)) as u8,
        b: (255 - (yellow / count).min(255)) as u8,
    }
}

fn modifier_led_color(mods: ModifierCombination) -> Option<Rgb> {
    let mut colors = [Rgb { r: 0, g: 0, b: 0 }; 4];
    let mut count = 0usize;
    if mods.left_ctrl() || mods.right_ctrl() {
        colors[count] = mod_color_ctrl();
        count += 1;
    }
    if mods.left_shift() || mods.right_shift() {
        colors[count] = mod_color_shift();
        count += 1;
    }
    if mods.left_alt() || mods.right_alt() {
        colors[count] = mod_color_alt();
        count += 1;
    }
    if mods.left_gui() || mods.right_gui() {
        colors[count] = mod_color_gui();
        count += 1;
    }
    if count == 0 {
        None
    } else {
        Some(scale_color(mix_paint_colors(&colors[..count])))
    }
}

fn set_connection_mode(
    mode: &mut ConnectionLedMode,
    mode_started: &mut Instant,
    last_color: &mut Option<Rgb>,
    led_enabled: &mut bool,
    restart_when_disabled: bool,
    next: ConnectionLedMode,
) {
    let timed_connection_mode = connection_mode_times_out(next);
    if *mode != next {
        let keep_started = same_host_attempt_transition(*mode, next);
        *mode = next;
        if !keep_started {
            *mode_started = Instant::now();
        }
        *last_color = None;
        if *led_enabled || !timed_connection_mode || restart_when_disabled {
            *led_enabled = true;
        }
    } else if restart_when_disabled && !*led_enabled && connection_mode_restarts_on_same_event(next)
    {
        *mode_started = Instant::now();
        *last_color = None;
        *led_enabled = true;
    }
}

fn connection_led_color(mode: ConnectionLedMode, started: Instant) -> Option<Rgb> {
    let elapsed_ms = Instant::now().duration_since(started).as_millis() as u64;
    if connection_mode_times_out(mode) && elapsed_ms >= CONNECTION_LED_MAX_MS {
        return None;
    }

    let color = match mode {
        ConnectionLedMode::None => return None,
        ConnectionLedMode::Advertising => blink_color(color_blue(), elapsed_ms, 1_000, 500),
        ConnectionLedMode::Reconnecting => blink_color(color_blue(), elapsed_ms, 250, 125),
        ConnectionLedMode::Pairing => pairing_blink_color(elapsed_ms),
        ConnectionLedMode::HostConnectedPulse => return host_connected_pulse_color(elapsed_ms),
        ConnectionLedMode::SplitMissing => blink_color(color_yellow(), elapsed_ms, 1_500, 150),
        ConnectionLedMode::SplitUnpaired => blink_color(color_orange(), elapsed_ms, 900, 180),
        ConnectionLedMode::SplitConnectedPulse => return split_connected_pulse_color(elapsed_ms),
        ConnectionLedMode::SystemOff => {
            if elapsed_ms < SYSTEM_OFF_PURPLE_MS {
                color_purple()
            } else {
                color_off()
            }
        }
    };
    Some(color)
}

fn connection_mode_times_out(mode: ConnectionLedMode) -> bool {
    matches!(
        mode,
        ConnectionLedMode::Advertising
            | ConnectionLedMode::Reconnecting
            | ConnectionLedMode::Pairing
            | ConnectionLedMode::SplitMissing
            | ConnectionLedMode::SplitUnpaired
    )
}

fn connection_mode_timed_out(mode: ConnectionLedMode, started: Instant) -> bool {
    connection_mode_times_out(mode)
        && Instant::now().duration_since(started).as_millis() as u64 >= CONNECTION_LED_MAX_MS
}

fn connection_mode_restarts_on_same_event(mode: ConnectionLedMode) -> bool {
    matches!(
        mode,
        ConnectionLedMode::SplitMissing | ConnectionLedMode::SplitUnpaired
    )
}

fn same_host_attempt_transition(current: ConnectionLedMode, next: ConnectionLedMode) -> bool {
    matches!(
        (current, next),
        (
            ConnectionLedMode::Reconnecting,
            ConnectionLedMode::Advertising
        ) | (
            ConnectionLedMode::Advertising,
            ConnectionLedMode::Reconnecting
        )
    )
}

fn host_connected_pulse_color(elapsed_ms: u64) -> Option<Rgb> {
    if elapsed_ms >= SPLIT_CONNECTED_PULSE_MS {
        return None;
    }
    Some(match elapsed_ms {
        0..=100 | 180..=280 => color_green(),
        _ => color_off(),
    })
}

fn split_connected_pulse_color(elapsed_ms: u64) -> Option<Rgb> {
    if elapsed_ms >= SPLIT_CONNECTED_PULSE_MS {
        return None;
    }
    Some(match elapsed_ms {
        0..=100 | 180..=280 => color_yellow(),
        _ => color_off(),
    })
}

fn blink_color(color: Rgb, elapsed_ms: u64, period_ms: u64, on_ms: u64) -> Rgb {
    if elapsed_ms % period_ms < on_ms {
        color
    } else {
        color_off()
    }
}

fn pairing_blink_color(elapsed_ms: u64) -> Rgb {
    match elapsed_ms % 1_200 {
        0..=120 | 240..=360 => color_cyan(),
        _ => color_off(),
    }
}

fn color_blue() -> Rgb {
    scale_color(Rgb { r: 0, g: 0, b: 255 })
}

fn color_green() -> Rgb {
    scale_color(Rgb { r: 0, g: 255, b: 0 })
}

fn color_cyan() -> Rgb {
    scale_color(Rgb {
        r: 0,
        g: 180,
        b: 255,
    })
}

fn color_yellow() -> Rgb {
    scale_color(Rgb {
        r: 255,
        g: 180,
        b: 0,
    })
}

fn color_orange() -> Rgb {
    scale_color(Rgb {
        r: 255,
        g: 70,
        b: 0,
    })
}

fn color_purple() -> Rgb {
    scale_color(Rgb {
        r: 160,
        g: 0,
        b: 255,
    })
}

fn color_off() -> Rgb {
    Rgb { r: 0, g: 0, b: 0 }
}

fn temporary_bt_profile(profile: u8) -> u8 {
    0x80 | profile.min(4)
}

const TEMPORARY_BATTERY: u8 = 0x90;

fn is_temporary(value: u8) -> bool {
    is_temporary_bt(value) || is_temporary_battery(value)
}

fn is_temporary_bt(value: u8) -> bool {
    (0x80..=0x84).contains(&value)
}

fn is_temporary_battery(value: u8) -> bool {
    value == TEMPORARY_BATTERY
}

fn color_for_layer(layer: u8) -> Rgb {
    let color = layer_color(layer);
    scale_color(color)
}

fn color_for_bt_profile(profile: u8) -> Rgb {
    let color = bt_profile_color(profile);
    scale_color(color)
}

fn color_for_battery(level: u8) -> Rgb {
    let color = match level {
        0..=20 => Rgb { r: 255, g: 0, b: 0 },
        21..=40 => Rgb {
            r: 255,
            g: 80,
            b: 0,
        },
        41..=74 => Rgb {
            r: 255,
            g: 220,
            b: 0,
        },
        _ => Rgb { r: 0, g: 255, b: 0 },
    };
    scale_color(color)
}

fn color_for_low_battery_blink() -> Rgb {
    scale_color(Rgb { r: 255, g: 0, b: 0 })
}

async fn send_color(led: &mut SequencePwm<'static>, color: Rgb) {
    let mut words = [0u16; FRAME_WORDS];
    let mut i = 0usize;

    // K04 module LED uses GRB byte order.
    for byte in [color.g, color.r, color.b] {
        for bit in (0..8).rev() {
            words[i] = if (byte & (1 << bit)) != 0 {
                PWM_T1H
            } else {
                PWM_T0H
            };
            i += 1;
        }
    }
    // Remaining RESET_SLOTS words stay 0 => low reset/latch gap.

    {
        let sequencer = SingleSequencer::new(led, &words, SequenceConfig::default());
        let _ = sequencer.start(SingleSequenceMode::Times(1));
        // Wait longer than the frame duration before reusing the stack buffer.
        Timer::after(Duration::from_micros(200)).await;
        sequencer.stop();
    }
}

fn scale_color(color: Rgb) -> Rgb {
    let brightness = u16::from(led_brightness());
    Rgb {
        r: scale(color.r, brightness),
        g: scale(color.g, brightness),
        b: scale(color.b, brightness),
    }
}

fn scale(value: u8, brightness: u16) -> u8 {
    ((u16::from(value) * brightness) / 255).min(255) as u8
}
