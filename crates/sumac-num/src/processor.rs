/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Whether this processor has the instructions that these crates were compiled to, and
//! whether what stands in for one computes them rightly.
//!
//! What asks that must not use those instructions itself, and the compiler may use them
//! anywhere, in the start-up code of Rust too. Hence the assembly and `check_or_exit`.

use std::ffi::CStr;

/// Fail, with the reason, if this program would sooner or later die of an instruction
/// that the processor does not know, or get wrong numbers from an emulator.
///
/// A library calls this before anything else, and does everything else in a function
/// that is not inlined. A program has [`check_or_exit`].
#[inline(never)]
pub fn check() -> Result<(), &'static CStr> {
    if !suffices() {
        Err(if cfg!(target_feature = "fma") {
            c"this build of Sumac needs an x86-64 processor with fused multiply-add and AVX2 (the level x86-64-v3, made since 2013 to 2015), and this one lacks them or the system has not enabled them. \"Processors\" in docs/manual.md says how to build for one that has AVX only"
        } else {
            c"this build of Sumac needs an x86-64 processor with AVX (made since 2011), and this one lacks it or the system has not enabled it"
        })
    } else if !computes() {
        Err(c"this build of Sumac is for x86-64 processors, and what runs it here in place of one computes wrong numbers. Rosetta does, on a Mac with Apple silicon: use a build for arm64 there, in a container too")
    } else {
        Ok(())
    }
}

/// End the program with that reason and status 1 if [`check`] fails. To be named in the
/// list of functions that the system calls before `main` (see `sumac-cli`).
#[cfg(unix)]
pub extern "C" fn check_or_exit() {
    use std::ffi::{c_int, c_void};
    extern "C" {
        fn write(file: c_int, bytes: *const c_void, count: usize) -> isize;
        fn _exit(status: c_int) -> !;
    }
    if let Err(why) = check() {
        for text in [c"error: ", why, c"\n"] {
            // SAFETY: the bytes are there. If they cannot be written nothing helps.
            unsafe { write(2, text.as_ptr().cast(), text.count_bytes()) };
        }
        // SAFETY: ends the program without running anything else of it.
        unsafe { _exit(1) }
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn suffices() -> bool {
    true
}

/// `is_x86_feature_detected` is no help. It does not ask the processor about features
/// that the compiler was told to use, but says yes.
#[cfg(target_arch = "x86_64")]
fn suffices() -> bool {
    const fn bit(asked: bool, bit: u32) -> u32 {
        (asked as u32) << bit
    }
    // Always asked for: OSXSAVE and AVX, which `computes` needs. FMA and AVX2 are not in a
    // build for older processors.
    const BASIC: u32 = bit(cfg!(target_feature = "fma"), 12)
        | bit(true, 27)
        | bit(true, 28)
        | bit(cfg!(target_feature = "movbe"), 22)
        | bit(cfg!(target_feature = "f16c"), 29);
    const MORE: u32 = bit(cfg!(target_feature = "avx2"), 5)
        | bit(cfg!(target_feature = "bmi1"), 3)
        | bit(cfg!(target_feature = "bmi2"), 8);
    const EXTENDED: u32 = bit(cfg!(target_feature = "lzcnt"), 5);
    let mut enough = 0u32;
    // SAFETY: every x86-64 processor has CPUID, and OSXSAVE says that XGETBV exists,
    // whose two bits say that the system keeps the wide registers when it switches
    // between programs. RBX, which the compiler may need for itself, is put back.
    unsafe {
        std::arch::asm!(
            "mov r9, rbx",
            "xor eax, eax",
            "cpuid",
            "cmp eax, 7",
            "jb 2f",
            "mov eax, 0x80000000",
            "cpuid",
            "cmp eax, 0x80000001",
            "jb 2f",
            "mov eax, 0x80000001",
            "cpuid",
            "and ecx, {extended}",
            "cmp ecx, {extended}",
            "jne 2f",
            "mov eax, 7",
            "xor ecx, ecx",
            "cpuid",
            "and ebx, {more}",
            "cmp ebx, {more}",
            "jne 2f",
            "mov eax, 1",
            "cpuid",
            "and ecx, {basic}",
            "cmp ecx, {basic}",
            "jne 2f",
            "xor ecx, ecx",
            "xgetbv",
            "and eax, 6",
            "cmp eax, 6",
            "jne 2f",
            "mov r8d, 1",
            "2:",
            "mov rbx, r9",
            basic = const BASIC,
            more = const MORE,
            extended = const EXTENDED,
            inout("r8d") enough,
            out("r9") _,
            out("eax") _,
            out("ecx") _,
            out("edx") _,
            options(nomem, nostack),
        );
    }
    enough == 1
}

#[cfg(not(target_arch = "x86_64"))]
fn computes() -> bool {
    true
}

/// Whether the largest of three numbers comes out right.
///
/// These are the instructions to which `f64::max` is compiled, twice in a row: the
/// maximum, a mask that says whether the new number is NaN, and the choice between the
/// maximum and the old one. Where the mask takes the register of the new number, as
/// compilers like it, Rosetta 2 loses the second new number (macOS 26.0; `f64::min` too).
/// Under it a transient analysis took its events to be found before they were, and wrote
/// a wrong waveform with exit status 0. The compiler may use this anywhere, so nothing
/// but not running helps. To be called only if [`suffices`] is true.
#[cfg(target_arch = "x86_64")]
fn computes() -> bool {
    #[repr(align(16))]
    struct Numbers([f64; 6]);
    static NUMBERS: Numbers = Numbers([0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let most: u64;
    // SAFETY: reads those numbers and changes nothing but the registers named.
    unsafe {
        std::arch::asm!(
            "vmovapd xmm0, [{numbers}]",
            "vmovapd xmm2, [{numbers} + 16]",
            "vmaxsd xmm1, xmm0, xmm2",
            "vcmpunordsd xmm2, xmm2, xmm2",
            "vblendvpd xmm0, xmm1, xmm0, xmm2",
            "vmovapd xmm2, [{numbers} + 32]",
            "vmaxsd xmm1, xmm0, xmm2",
            "vcmpunordsd xmm2, xmm2, xmm2",
            "vblendvpd xmm0, xmm1, xmm0, xmm2",
            "vmovq {most}, xmm0",
            numbers = in(reg) NUMBERS.0.as_ptr(),
            most = out(reg) most,
            out("xmm0") _,
            out("xmm1") _,
            out("xmm2") _,
            options(nostack, readonly, preserves_flags),
        );
    }
    most == NUMBERS.0[4].to_bits()
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_processor_suffices() {
        assert_eq!(super::check(), Ok(()));
    }
}
