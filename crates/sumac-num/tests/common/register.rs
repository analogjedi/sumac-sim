/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The register that says how a thread rounds, for tests of this crate and of others.

use std::arch::asm;

/// What a library in the same process may have done to it: to take very small numbers for
/// zero, as results and as operands, and to round down, up and towards zero.
#[cfg(target_arch = "aarch64")]
pub const CHANGES: &[u64] = &[1 << 24, 2 << 22, 1 << 22, 3 << 22];
#[cfg(target_arch = "x86_64")]
pub const CHANGES: &[u64] = &[1 << 15, 1 << 6, 1 << 13, 2 << 13, 3 << 13];

fn read() -> u64 {
    let mut now = 0u64;
    // SAFETY: copies that register.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        asm!("mrs {}, fpcr", out(reg) now);
        #[cfg(target_arch = "x86_64")]
        asm!("stmxcsr [{}]", in(reg) &mut now);
    }
    now
}

fn write(to: u64) {
    // SAFETY: compilers assume that this does not happen. What runs until it is taken back
    // may compute other numbers, but it does nothing else than before.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        asm!("msr fpcr, {}", in(reg) to);
        #[cfg(target_arch = "x86_64")]
        asm!("ldmxcsr [{}]", in(reg) &to);
    }
}

/// As long as this exists, its thread rounds in another way.
pub struct Changed(u64);

impl Changed {
    pub fn by(change: u64) -> Changed {
        let usual = read();
        write(usual | change);
        Changed(usual)
    }
}
impl Drop for Changed {
    fn drop(&mut self) {
        write(self.0);
    }
}
