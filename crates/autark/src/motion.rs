//! Motion tokens for Autark's compact UI.
//!
//! Animations are built on GPUI's `AnimationElement`, which automatically
//! respects the platform's reduced-motion preference (one-shot animations
//! render their end state, looping indicators render their start state).

use std::f32::consts::PI;
use std::time::Duration;

use gpui::Animation;

/// Enter animation for a whole tool screen.
pub const SCREEN: Duration = Duration::from_millis(180);
/// Backdrop fade behind the unified menu.
pub const MENU_BACKDROP: Duration = Duration::from_millis(160);
/// Menu panel enter animation.
pub const MENU_PANEL: Duration = Duration::from_millis(200);
/// Menu panel/backdrop exit animation (backdrop tap / Escape).
pub const MENU_EXIT: Duration = Duration::from_millis(140);
/// Backdrop fade behind modal dialogs.
pub const MODAL_BACKDROP: Duration = Duration::from_millis(150);
/// Modal panel enter animation.
pub const MODAL_PANEL: Duration = Duration::from_millis(190);
/// Toast enter animation.
pub const TOAST_ENTER: Duration = Duration::from_millis(200);
/// Toast exit animation.
pub const TOAST_EXIT: Duration = Duration::from_millis(150);
/// Time a toast stays fully visible before fading out.
pub const TOAST_LIFETIME: Duration = Duration::from_millis(3000);
/// On-screen keyboard entrance.
pub const KEYBOARD: Duration = Duration::from_millis(180);
/// Package detail panel / selection transition.
pub const DETAIL: Duration = Duration::from_millis(170);
/// Tab content switch transition.
pub const TAB: Duration = Duration::from_millis(150);
/// Period of the package download sweep line.
pub const BUSY_SWEEP: Duration = Duration::from_millis(1150);
/// Period of the loading pulse.
pub const LOADING_PULSE: Duration = Duration::from_millis(1300);
/// Width of the moving busy-bar indicator.
pub const BUSY_INDICATOR: f32 = 96.0;

/// Vertical travel used by screen/dialog enter animations (logical pixels).
pub const LIFT: f32 = 10.0;

/// Quintic ease-out: fast start, gentle settle.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(5)
}

/// Quadratic ease-in used for exits.
pub fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t
}

/// Symmetric ease-in-out for looping sweeps.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

/// Smooth cosine pulse between `min` and `max` (t=0 -> min, t=0.5 -> max).
pub fn pulse(min: f32, max: f32) -> impl Fn(f32) -> f32 + Clone + 'static {
    move |t| {
        let wave = 0.5 - 0.5 * (t.clamp(0.0, 1.0) * 2.0 * PI).cos();
        min + (max - min) * wave
    }
}

/// One-shot enter animation.
pub fn enter(duration: Duration) -> Animation {
    Animation::new(duration).with_easing(ease_out)
}

/// One-shot exit animation.
pub fn exit(duration: Duration) -> Animation {
    Animation::new(duration).with_easing(ease_in)
}

/// Looping sweep for an indeterminate progress indicator.
pub fn sweep() -> Animation {
    Animation::new(BUSY_SWEEP).repeat().with_easing(ease_in_out)
}

/// Looping gentle opacity pulse for loading labels.
pub fn loading_pulse() -> Animation {
    Animation::new(LOADING_PULSE)
        .repeat()
        .with_easing(pulse(0.5, 1.0))
        .with_max_fps(30.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_hit_their_endpoints() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert!(ease_out(0.5) > 0.9);
        assert_eq!(ease_in(0.0), 0.0);
        assert_eq!(ease_in(1.0), 1.0);
        assert!((ease_in(0.5) - 0.25).abs() < 1e-6);
        assert_eq!(ease_in_out(0.0), 0.0);
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(ease_in_out(1.0), 1.0);
    }

    #[test]
    fn pulse_oscillates_between_bounds() {
        let f = pulse(0.5, 1.0);
        assert!((f(0.0) - 0.5).abs() < 1e-5);
        assert!((f(0.5) - 1.0).abs() < 1e-5);
        assert!((f(1.0) - 0.5).abs() < 1e-5);
        assert!(f(0.25) > 0.5 && f(0.25) < 1.0);
    }

    #[test]
    fn durations_are_short_and_ordered() {
        assert!(SCREEN >= Duration::from_millis(120) && SCREEN <= Duration::from_millis(260));
        assert!(MENU_PANEL > MENU_EXIT);
        assert!(TOAST_LIFETIME >= Duration::from_secs(2));
        assert!(BUSY_INDICATOR > 0.0 && LIFT > 0.0);
    }
}
