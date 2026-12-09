//! Refusals of a change of a level clock's rate.

/// The highest rate `level_set_clock_rate` accepts: `/time rate`'s own bound
/// (`TimeCommand`, `FloatArgumentType.floatArg(1.0E-5F, 1000.0F)`).
pub const MAX_CLOCK_RATE: f32 = 1000.0;

/// Why `level_set_clock_rate` changed nothing. Case order is part of the wasm link contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum ClockRateError {
    /// The handle's level is gone or has been reopened.
    Stale,
    /// Not on a server: a client follows the rate its server sends, or there is no game backend.
    Unavailable,
    /// The level has no clock of its own (its dimension type names no `default_clock`, as the
    /// Nether's).
    NoClock,
    /// The rate is NaN, infinite, negative or above [`MAX_CLOCK_RATE`].
    OutOfRange,
}

impl std::fmt::Display for ClockRateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("the level handle is stale"),
            Self::Unavailable => f.write_str("a clock rate is set on a server only"),
            Self::NoClock => f.write_str("the level has no clock of its own"),
            // MAX_CLOCK_RATE.
            Self::OutOfRange => f.write_str("a clock rate must be a number from 0 to 1000"),
        }
    }
}

impl std::error::Error for ClockRateError {}

impl crate::NoBackend for ClockRateError {
    fn no_backend() -> Self {
        Self::Unavailable
    }
}

impl ClockRateError {
    /// Why `rate` is no clock rate, if it isn't: the host's own check, shared so a mod can test
    /// a rate before it sends it. 0 (a stopped clock) and [`MAX_CLOCK_RATE`] are accepted;
    /// -0.0 is 0.
    pub fn check(rate: f32) -> Result<f32, Self> {
        if rate == 0.0 {
            Ok(0.0)
        } else if (0.0..=MAX_CLOCK_RATE).contains(&rate) {
            Ok(rate)
        } else {
            Err(Self::OutOfRange)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ClockRateError, MAX_CLOCK_RATE};

    #[test]
    fn rates_from_stopped_to_the_bound_pass_and_the_rest_are_refused() {
        for rate in [0.0, 1.0e-5, 0.5, 1.0, 1.25, MAX_CLOCK_RATE] {
            assert_eq!(ClockRateError::check(rate), Ok(rate), "{rate}");
        }
        let zero = ClockRateError::check(-0.0).unwrap();
        assert!(zero == 0.0 && zero.is_sign_positive());
        for rate in [
            f32::NAN,
            -f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0e-5,
            -1.0,
            MAX_CLOCK_RATE + 1.0,
            f32::MAX,
        ] {
            assert_eq!(
                ClockRateError::check(rate),
                Err(ClockRateError::OutOfRange),
                "{rate}"
            );
        }
    }

    #[test]
    fn every_case_survives_the_wire() {
        use crate::wire::{Reader, Writer};
        for case in [
            ClockRateError::Stale,
            ClockRateError::Unavailable,
            ClockRateError::NoClock,
            ClockRateError::OutOfRange,
        ] {
            let mut out = Writer::new();
            out.put(&case);
            assert_eq!(Reader::decode::<ClockRateError>(out.bytes()).unwrap(), case);
            assert!(!case.to_string().is_empty());
        }
    }
}
