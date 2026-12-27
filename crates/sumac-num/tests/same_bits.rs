/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the functions of this crate give, to the last bit.
//!
//! Sumac promises the same results on every platform, and all of them rest on these
//! functions. So the hashes below are the same everywhere and for all time. They are not
//! to be adapted: a machine, an emulator or a compiler for which one of them comes out
//! differently computes something else than all others do.

use sumac_num::{math, real, F64s, Lane, SimdLane};

/// SplitMix64: whole numbers only, so the arguments are the same everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let x = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }
    /// From -`size` to `size`.
    fn within(&mut self, size: f64) -> f64 {
        size * ((self.next() >> 11) as f64 / (1u64 << 52) as f64 - 1.0)
    }
}

/// Where the rules of the standards apply, and next to it.
const EDGES: [f64; 24] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    2.0,
    -2.0,
    3.0,
    0.5,
    10.0,
    1000.0,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
    f64::MAX,
    -f64::MAX,
    f64::MIN_POSITIVE,
    -f64::MIN_POSITIVE,
    5e-324,
    -5e-324,
    1.0 + f64::EPSILON,
    1.0 - f64::EPSILON,
    709.782712893384,
    -745.1332191019411,
    std::f64::consts::PI,
];

fn arguments(count: usize) -> Vec<f64> {
    let mut r = Random(1);
    let mut all = EDGES.to_vec();
    while all.len() < count {
        // Any number that is one, then the sizes at which the functions do something.
        let any = f64::from_bits(r.next());
        all.push(if any.is_nan() { 1.5 } else { any });
        all.extend([r.within(1.0), r.within(4.0), r.within(50.0), r.within(750.0), r.within(1e9)]);
        // Next to 1, at any distance from it.
        let distance = f64::from_bits((r.next() % 52 + 970) << 52 | r.next() >> 12);
        all.extend([1.0 + distance, 1.0 - 0.5 * distance]);
    }
    all
}

/// FNV-1a over the bits.
fn hash(values: impl Iterator<Item = f64>) -> u64 {
    let bytes = values.flat_map(|v| v.to_bits().to_le_bytes());
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn compare(found: Vec<(String, u64)>, pinned: &[(&str, u64)]) {
    let names: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, pinned.iter().map(|p| p.0).collect::<Vec<_>>(), "the functions that are pinned");
    let wrong: Vec<String> = found
        .iter()
        .zip(pinned)
        .filter(|(f, p)| f.1 != p.1)
        .map(|((name, hash), p)| format!("{name}: {hash:#018x} instead of {:#018x}", p.1))
        .collect();
    assert!(
        wrong.is_empty(),
        "This machine, or the compiler that made this program, does not compute what all others do. Results of \
         Sumac would differ here from those everywhere else, and may be wrong. Unless one of these functions \
         has been changed on purpose, do not adapt the hashes, but find out what computes differently:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn functions_of_a_number_give_the_same_bits_everywhere() {
    let x = arguments(40_000);
    let one = real::ONE_ARGUMENT.iter().map(|(name, f)| (name.to_string(), hash(x.iter().map(|&x| f(x)))));
    let two = real::TWO_ARGUMENTS.iter().map(|(name, f)| {
        // Every edge with every edge, then arguments that have nothing to do with each other.
        let edges = EDGES.iter().flat_map(|&a| EDGES.iter().map(move |&b| (a, b)));
        let others = x.iter().zip(x.iter().skip(1)).map(|(&a, &b)| (a, b));
        (name.to_string(), hash(edges.chain(others).map(|(a, b)| f(a, b))))
    });
    let pinned = [
        ("sin", 0xb6ab208800914bb0),
        ("cos", 0x13ef5ce767c1d584),
        ("tan", 0xe89d090be9f56b78),
        ("asin", 0x54071258427d7788),
        ("acos", 0xc953ffe0a3aaec1d),
        ("atan", 0xb74855c8816183a7),
        ("sinh", 0xbc43d98457bd4563),
        ("cosh", 0xba2b900da7f6f1c5),
        ("tanh", 0x272fdad6d6cd4ba6),
        ("asinh", 0x92a1fe73a682ad8a),
        ("acosh", 0xa085bb4a18c0bc61),
        ("atanh", 0x32e1b739bc1c56e9),
        ("exp", 0x0b5191b9b1884db8),
        ("exp_m1", 0xe41f1aac9e483db7),
        ("ln", 0x41e5ccf04f387596),
        ("ln_1p", 0x4f85e4726d127938),
        ("log10", 0x06aa79295f5f9936),
        ("log2", 0xf176d3072674b8ad),
        ("cbrt", 0xb6f3eac6a93045d3),
        ("atan2", 0xdb952cec3ee2443b),
        ("pow", 0x259b995f4dd7dda0),
        ("hypot", 0x7b8d78b4fd5ad1a9),
    ];
    compare(one.chain(two).collect(), &pinned);
}

/// What IEEE 754 fixes, and every function is made of. An emulator may get it wrong.
#[test]
fn operations_give_the_same_bits_everywhere() {
    type Operation = fn(f64, f64, f64) -> f64;
    let all: [(&str, Operation); 17] = [
        ("add", |a, b, _| a + b),
        ("subtract", |a, b, _| a - b),
        ("multiply", |a, b, _| a * b),
        ("divide", |a, b, _| a / b),
        ("remainder", |a, b, _| a % b),
        ("square root", |a, _, _| a.sqrt()),
        ("multiply and add", |a, b, c| math::fma(a, b, c)),
        ("max", |a, b, _| math::max(a, b)),
        ("min", |a, b, _| math::min(a, b)),
        ("floor", |a, _, _| a.floor()),
        ("trunc", |a, _, _| a.trunc()),
        ("round", |a, _, _| a.round()),
        ("round, ties to even", |a, _, _| a.round_ties_even()),
        ("to a whole number", |a, b, _| ((a as i32) ^ (b as u32 as i32)) as f64),
        ("to a long one", |a, b, _| ((a as i64) ^ (b as u64 as i64)) as f64),
        ("to single precision", |a, b, _| (a as f32) as f64 - (b as f32) as f64),
        // The sum of nothing is -0 since Rust 1.83, and was 0.
        ("sum", |a, b, c| [a, b, c][..a.to_bits() as usize % 4].iter().sum()),
    ];
    let x = arguments(40_000);
    // In turn next to each other and of about the same size.
    let near = |a: f64, k: usize| if k % 2 == 0 { a } else { x[k - 1] * (1.0 + a * 1e-10) };
    let x: Vec<f64> = x.iter().enumerate().map(|(k, &a)| near(a, k)).collect();
    let found = all.map(|(name, f)| {
        let edges = EDGES.iter().flat_map(|&a| EDGES.iter().map(move |&b| [a, b, -a * b]));
        let others = x.windows(2).map(|w| [w[0], w[1], -w[0] * w[1]]);
        (name.to_string(), hash(edges.chain(others).map(|[a, b, c]| number(f(a, b, c)))))
    });
    let pinned = [
        ("add", 0xde013d653f7c2199),
        ("subtract", 0xf6e34f26acd5429b),
        ("multiply", 0x5fe80a2d6e21fea9),
        ("divide", 0xeb9286bb981d9016),
        ("remainder", 0xe4aec017edbea16e),
        ("square root", 0x1cd08fe76b8f1ea3),
        ("multiply and add", 0xf5f87dfd2c9aba99),
        ("max", 0xde5e47052b626077),
        ("min", 0xa97c3a0395343362),
        ("floor", 0xff69727e7dea411e),
        ("trunc", 0x98325e57a51301df),
        ("round", 0xb5073cae07df35ca),
        ("round, ties to even", 0x5576531123dedbf8),
        ("to a whole number", 0x03fd14b5df03de9d),
        ("to a long one", 0x9715f443a789ffe2),
        ("to single precision", 0x0ea1c1e738bc2084),
        ("sum", 0x632779f815a077fd),
    ];
    compare(found.to_vec(), &pinned);
}

/// A netlist is read and a table is written with these.
#[test]
fn numbers_are_read_and_written_the_same_everywhere() {
    let x = arguments(40_000);
    let text = |write: fn(f64) -> String| {
        let bytes = x.iter().flat_map(|&x| write(x).into_bytes().into_iter().chain([b'\n']));
        hash(bytes.map(f64::from))
    };
    let mut r = Random(2);
    // Up to 25 digits, of which a number can keep 17.
    let read = (0..40_000).map(|_| {
        let (a, b, size) = (r.next() % 10u64.pow(1 + r.0 as u32 % 18), r.next() % 10_000_000, r.next() % 640);
        format!("{a}.{b}e{}", size as i64 - 330).parse::<f64>().unwrap()
    });
    let read = hash(read);
    let found = vec![
        ("read".into(), read),
        ("write".into(), text(|x| format!("{x} {x:e}"))),
        ("write a few digits".into(), text(|x| format!("{x:.6e}"))),
    ];
    let pinned =
        [("read", 0xf8129c9d6da7bfa8), ("write", 0xd5ce27bdf8c0d791), ("write a few digits", 0xae0d0b67d15ac4a5)];
    compare(found, &pinned);
    assert!(x.iter().all(|x| x.is_nan() || format!("{x:e}").parse::<f64>().unwrap().to_bits() == x.to_bits()));
}

/// What is not a number has no fixed sign, except as the result of `real`.
fn number(x: f64) -> f64 {
    if x.is_nan() {
        math::NAN
    } else {
        x
    }
}

/// These are what BSIM4 and the other models compute with, and lanes of every width
/// must agree.
#[test]
fn functions_of_lanes_give_the_same_bits_everywhere() {
    fn values<L: SimdLane>(x: &[f64], f: fn(L) -> L) -> u64 {
        let lanes = x.chunks_exact(L::W).map(|x| f(L::from_fn(|k| x[k])));
        hash(lanes.flat_map(|y| (0..L::W).map(move |k| number(y.get(k)))))
    }
    fn both<L: SimdLane>(x: &[f64]) -> [u64; 4] {
        let logarithm = |x: L| L::ln_1p((-x.abs()).exp());
        [values::<L>(x, L::exp), values::<L>(x, L::ln), values::<L>(x, L::atan), values::<L>(x, logarithm)]
    }
    let x = arguments(100_000);
    let x = &x[..100_000];
    let [exp, ln, atan, ln_1p] = both::<f64>(x);
    for other in [both::<F64s<2>>(x), both::<F64s<4>>(x), both::<F64s<8>>(x)] {
        assert_eq!([exp, ln, atan, ln_1p], other, "lanes of another width");
    }
    let power = |p: &[f64]| Lane::powf(p[0], p[1]);
    let powers = x.windows(2).map(power).map(number);
    let pinned = [("exp", 0x7e39df0f8169ea0d), ("ln", 0x1addc02315b769bf), ("powf", 0x2734557d2288980a), ("atan", 0x2da6b8a4bc73f762), ("ln_1p", 0xbabb3a8bc31ab4da)];
    let found = [("exp", exp), ("ln", ln), ("powf", hash(powers)), ("atan", atan), ("ln_1p", ln_1p)];
    compare(found.map(|(name, h)| (name.to_string(), h)).to_vec(), &pinned);
}
