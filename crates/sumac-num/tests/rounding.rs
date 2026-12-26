/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A thread that rounds in another way than every program does at its start is found out.

#![cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]

#[path = "common/register.rs"]
mod register;

use sumac_num::math::usual_rounding;
use register::{Changed, CHANGES};

#[test]
fn another_rounding_is_seen() {
    assert_eq!(usual_rounding(), Ok(()));
    for &change in CHANGES {
        let other = Changed::by(change);
        let seen = usual_rounding();
        drop(other);
        assert!(seen.is_err(), "{change:#x}");
        assert_eq!(usual_rounding(), Ok(()), "after {change:#x}");
    }
}

/// It belongs to a thread: another one is not disturbed.
#[test]
fn another_thread_goes_on() {
    let other = Changed::by(CHANGES[0]);
    let here = usual_rounding();
    drop(other);
    assert!(here.is_err());
    assert_eq!(std::thread::spawn(usual_rounding).join().unwrap(), Ok(()));
}
