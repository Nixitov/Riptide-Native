//! The title's trace-registration path.
//!
//! ADR 0023 records the `int3` bridge at
//! `game_scarlett_master.exe+0x5c8f990` as a temporary deviation. The bridge is
//! opt-in: by default the title executes its own registration and the loader
//! installs no trap there. `RIPTIDE_TRACE_BRIDGE=1` restores the old path for
//! A/B evidence until the live title proves the native registration and the
//! mapping callback.

/// The title function that registers the deferred trace filter.
pub const TRACE_REGISTER_RVA: usize = 0x5c8f990;
/// The deferred trace callback registered through [`TRACE_REGISTER_RVA`].
pub const TRACE_CALLBACK_RVA: usize = 0x56a2a60;

/// How the loader treats the title's trace registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TraceRegistration {
    /// The title runs its own registration. The loader installs no `int3`.
    Native,
    /// The temporary ADR 0023 bridge intercepts the registration.
    Bridge,
}

/// Decides the registration path from the gate value. Unset, `0`, `off` and
/// `native` leave the bridge out; `1`, `on` and `bridge` restore it. An
/// unknown value is native: a typo must not install a trap.
pub fn registration_from(value: Option<&str>) -> TraceRegistration {
    match value {
        Some(value)
            if value.eq_ignore_ascii_case("1")
                || value.eq_ignore_ascii_case("on")
                || value.eq_ignore_ascii_case("bridge") =>
        {
            TraceRegistration::Bridge
        }
        _ => TraceRegistration::Native,
    }
}

/// The registration path this process selected.
pub fn selected_registration() -> TraceRegistration {
    registration_from(std::env::var("RIPTIDE_TRACE_BRIDGE").ok().as_deref())
}

/// Whether this path installs the `0x5c8f990` bridge.
pub fn installs_bridge(registration: TraceRegistration) -> bool {
    registration == TraceRegistration::Bridge
}

/// Whether `callback` is the title's own deferred trace filter. The bridge
/// dispatches only this callback, never an arbitrary register value.
pub fn is_title_trace_callback(callback: usize, title_base: usize) -> bool {
    title_base != 0 && callback == title_base.wrapping_add(TRACE_CALLBACK_RVA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_registration_path_leaves_the_int3_out() {
        let registration = registration_from(None);
        assert_eq!(registration, TraceRegistration::Native);
        assert!(!installs_bridge(registration));
    }

    #[test]
    fn the_bridge_is_opt_in() {
        for value in ["1", "on", "bridge", "BRIDGE"] {
            assert_eq!(
                registration_from(Some(value)),
                TraceRegistration::Bridge,
                "{value}"
            );
        }
    }

    #[test]
    fn an_explicit_native_value_is_native() {
        for value in ["0", "off", "native", "NATIVE"] {
            assert_eq!(
                registration_from(Some(value)),
                TraceRegistration::Native,
                "{value}"
            );
        }
    }

    #[test]
    fn an_unknown_value_falls_back_to_native() {
        assert_eq!(
            registration_from(Some("yes-please")),
            TraceRegistration::Native
        );
    }

    #[test]
    fn only_the_title_trace_callback_is_bridged() {
        let title_base = 0x7ff8_c9ba_4000usize;
        assert!(is_title_trace_callback(
            title_base + TRACE_CALLBACK_RVA,
            title_base
        ));
        assert!(!is_title_trace_callback(
            title_base + TRACE_CALLBACK_RVA + 1,
            title_base
        ));
        assert!(!is_title_trace_callback(TRACE_CALLBACK_RVA, 0));
    }

    #[test]
    fn the_registration_rvas_are_the_measured_ones() {
        assert_eq!(TRACE_REGISTER_RVA, 0x5c8f990);
        assert_eq!(TRACE_CALLBACK_RVA, 0x56a2a60);
    }
}
