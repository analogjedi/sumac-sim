//! Restricting how far Newton's method may move a voltage in one step, by the
//! rules that SPICE simulators have in common.
//!
//! [`gate`], [`drain`] and [`junction`] restate `DEVfetlim`, `DEVlimvds` and
//! `DEVpnjlim` of ngspice 47 (`src/spicelib/devices/devsup.c`: copyright 1990
//! Regents of the University of California, author 1985 Thomas L. Quarles).
//! The notice of that file and its terms are in the file `NOTICE` of this crate.

use crate::setup::{BOLTZMANN, CHARGE};
use sumac_num::math::ln;
use sumac_num::{Lane, MaskOps};

/// Room temperature thermal voltage and the critical junction voltage that all
/// SPICE models limit with, whatever the device temperature.
pub const VT: f64 = BOLTZMANN * 300.15 / CHARGE;

pub fn vcrit() -> f64 {
    VT * ln(VT / (std::f64::consts::SQRT_2 * 1e-14))
}

/// While no voltage between two nodes changes by more than this, none of the
/// rules for channel and junctions acts. The first to do so is the one for
/// junctions, at a change of 2 `VT`.
pub const SMALL_STEP: f64 = 0.05;

/// Keep a gate voltage within the region around threshold `vto` that the old
/// value belongs to, so that no step jumps across the turn-on.
#[inline(always)]
pub fn gate<L: Lane>(new: L, old: L, vto: L) -> L {
    let k = L::splat;
    let over = old - vto;
    let far = over.abs() * 2.0 + 2.0;
    let near = over.abs() + 1.0;
    let step = new - old;
    let falling = step.is_le(k(0.0));

    // Well above threshold: large steps, but stop just above it on the way down.
    let clearly_on = vto + 3.5;
    let on_down = L::select(
        new.is_ge(clearly_on),
        L::select((-step).is_gt(near), old - near, new),
        new.max(vto + 2.0),
    );
    let on_up = L::select(step.is_ge(far), old + far, new);
    let on = L::select(falling, on_down, on_up);
    // Near threshold.
    let middle = L::select(falling, new.max(vto - 0.5), new.min(vto + 4.0));
    // Off.
    let off_down = L::select((-step).is_gt(far), old - far, new);
    let off_up = L::select(new.is_le(vto + 0.5), L::select(step.is_gt(near), old + near, new), vto + 0.5);
    let off = L::select(falling, off_down, off_up);

    L::select(old.is_ge(clearly_on), on, L::select(old.is_ge(vto), middle, off))
}

/// Keep a drain-source voltage from jumping between linear region and
/// saturation.
#[inline(always)]
pub fn drain<L: Lane>(new: L, old: L) -> L {
    let k = L::splat;
    let rising = new.is_gt(old);
    let high = L::select(
        rising,
        new.min(old * 3.0 + 2.0),
        L::select(new.is_lt(k(3.5)), new.max(k(2.0)), new),
    );
    let low = L::select(rising, new.min(k(4.0)), new.max(k(-0.5)));
    L::select(old.is_ge(k(3.5)), high, low)
}

/// [`drain`] for a voltage that is normally negative.
#[inline(always)]
pub fn drain_reversed<L: Lane>(new: L, old: L) -> L {
    -drain(-new, -old)
}

/// Keep a junction voltage from running up its exponential: beyond `vcrit` a
/// step in voltage is turned into the step in current it stands for.
#[inline(always)]
pub fn junction<L: Lane>(new: L, old: L, vt: f64, vcrit: f64) -> L {
    junction_at(new, old, L::splat(vt), L::splat(vcrit))
}

/// [`junction`], where every transistor has its own temperature and saturation current.
#[inline(always)]
pub fn junction_at<L: Lane>(new: L, old: L, vt: L, vcrit: L) -> L {
    let k = L::splat;
    let step = new - old;
    let up = new.is_gt(vcrit).and(step.abs().is_gt(vt + vt));
    let forward = || {
        let a = step / vt;
        // `a` exceeds 2, but only just when it has been rounded.
        let rise = old + (((a - 2.0).max(k(1e-30)).ln() + 2.0) * vt);
        let fall = old - (((k(2.0) - a).ln() + 2.0) * vt);
        let from_reverse = (new / vt).ln() * vt;
        L::select(old.is_gt(k(0.0)), L::select(a.is_gt(k(0.0)), rise, fall), from_reverse)
    };
    let floor = L::select(old.is_gt(k(0.0)), -old - 1.0, old * 2.0 - 1.0);
    L::cond(up, forward, || L::select(new.is_lt(k(0.0)), new.max(floor), new))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same rules, written as the usual nested decisions.
    fn gate_plain(new: f64, old: f64, vto: f64) -> f64 {
        let (hi, lo) = ((2.0 * (old - vto)).abs() + 2.0, (old - vto).abs() + 1.0);
        let d = new - old;
        if old >= vto {
            if old >= vto + 3.5 {
                if d <= 0.0 {
                    if new >= vto + 3.5 {
                        if -d > lo { old - lo } else { new }
                    } else {
                        new.max(vto + 2.0)
                    }
                } else if d >= hi {
                    old + hi
                } else {
                    new
                }
            } else if d <= 0.0 {
                new.max(vto - 0.5)
            } else {
                new.min(vto + 4.0)
            }
        } else if d <= 0.0 {
            if -d > hi { old - hi } else { new }
        } else if new <= vto + 0.5 {
            if d > lo { old + lo } else { new }
        } else {
            vto + 0.5
        }
    }

    #[test]
    fn gate_limit_covers_every_region() {
        for vto in [-0.4, 0.5] {
            for i in -60..60 {
                for n in -60..60 {
                    let (old, new) = (i as f64 * 0.17, n as f64 * 0.23);
                    assert_eq!(gate(new, old, vto), gate_plain(new, old, vto), "{new} {old} {vto}");
                }
            }
        }
    }

    #[test]
    fn small_steps_pass_unchanged() {
        for i in -2000..2000 {
            let old = i as f64 * 0.005;
            for new in [old + SMALL_STEP, old + 0.01, old - 0.01, old - SMALL_STEP] {
                for vth in [-0.4, 0.0, 0.5] {
                    assert_eq!(gate(new, old, vth), new, "from {old}, threshold {vth}");
                }
                assert_eq!(junction(new, old, VT, vcrit()), new, "from {old}");
                // The acting drain is never below the acting source.
                if old >= 0.0 {
                    assert_eq!(drain(new, old), new, "from {old}");
                    assert_eq!(drain_reversed(-new, -old), -new, "from {old}");
                }
            }
        }
    }

    #[test]
    fn junction_steps_shrink_to_logarithms() {
        let (vt, vcrit) = (0.0259, 0.6);
        assert!((junction(5.0, 0.7, vt, vcrit) - (0.7 + vt * (2.0 + (4.3 / vt - 2.0).ln()))).abs() < 1e-12);
        assert!((junction(5.0, -1.0, vt, vcrit) - vt * (5.0 / vt).ln()).abs() < 1e-12);
        assert_eq!(junction(-9.0, 0.5, vt, vcrit), -1.5);
        assert_eq!(junction(-9.0, -0.5, vt, vcrit), -2.0);
        assert_eq!(drain(9.0, 1.0), 4.0);
        assert_eq!(drain(-9.0, 1.0), -0.5);
        assert_eq!(drain(30.0, 4.0), 14.0);
        assert_eq!(drain(1.0, 5.0), 2.0);
    }
}
