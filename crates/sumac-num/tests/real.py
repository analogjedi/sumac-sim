#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Judge the functions of sumac_num::real in exact arithmetic.

    cargo build --release -p sumac-num --example real
    real.py target/release/examples/real [--count N] [--jobs N] [function ...]

For each function this makes N arguments (a million by default), the hard ones among them:
next to multiples of pi/2, next to 1, subnormal, huge, and with results near the largest
and the smallest number. It has the program compute them and compares each result with the
true value, which it finds in whole numbers with at least 200 bits. It prints the largest
error in units in the last place, with the argument, and ends with status 1 if one reaches
0.51 or a rule for zeros, infinities and exact results is broken.

A unit in the last place is the distance of the numbers around the true value.
"""

import argparse
import functools
import math
import multiprocessing
import random
import struct
import subprocess
import sys
from fractions import Fraction
from math import inf, isqrt, nan

LIMIT = 0.51
LARGEST = sys.float_info.max
SMALLEST = 5e-324
ORDINARY = sys.float_info.min

# Whole numbers stand for multiples of 2^-P.
P = 320
ONE = 1 << P
# Digits of 2/pi for the largest arguments.
LONG = 1600


def series_pi(p):
    """pi 2^p, by Machin's formula."""
    one = 1 << (p + 32)

    def atan_inverse(n):
        total, term, k = 0, one // n, 0
        while term:
            total += -(term // (2 * k + 1)) if k % 2 else term // (2 * k + 1)
            term //= n * n
            k += 1
        return total

    return (16 * atan_inverse(5) - 4 * atan_inverse(239)) >> 32


def series_ln2(p):
    """ln 2 = 2 artanh(1/3)"""
    one = 1 << (p + 32)
    total, term, k = 0, one // 3, 0
    while term:
        total += term // (2 * k + 1)
        term //= 9
        k += 1
    return 2 * total >> 32


PI = series_pi(P)
LN2 = series_ln2(P)
LN2_LONG = series_ln2(P + 64)
TWO_PER_PI = (2 << (2 * LONG)) // series_pi(LONG)


def exp_series(r):
    """e^r for |r| below 2^-8."""
    total, term, k = ONE + r, r, 2
    while term:
        term = (term * r >> P) // k
        total += term
        k += 1
        if term == -1:
            break
    return total


STEPS = [exp_series((1 << (P - 8)) // 32)]
for _ in range(5):
    STEPS[0] = STEPS[0] * STEPS[0] >> P  # e^(1/256)
EXP_TABLE = [ONE]
for _ in range(178):
    EXP_TABLE.append(EXP_TABLE[-1] * STEPS[0] >> P)


def exp_of(x):
    """e^x as (m, k) with m 2^k, m from 1 to 2, for x in units of 2^-P. Beyond 3000 all
    results are infinite or zero, so that is as good as any larger number."""
    x = max(-3000 * ONE, min(3000 * ONE, x))
    k = x // LN2
    r = x - ((k * LN2_LONG) >> 64)
    if r < 0:
        k, r = k - 1, r + LN2
    i = r >> (P - 8)
    return EXP_TABLE[i] * exp_series(r - (i << (P - 8))) >> P, k


def ln_of(m, k):
    """ln(m 2^k) for a whole m of any size, in units of 2^-P, with P bits behind the first
    digit of the result as long as that is above 2^-64."""
    # m 2^k = f 2^j with f from 3/4 to 3/2
    j = m.bit_length()
    f = m << (P - j) if j <= P else m >> (j - P)
    j += k
    if f < 3 * ONE // 4:
        f, j = 2 * f, j - 1
    # Newton's method from the logarithm in double precision.
    y = int(math.log(f / ONE) * 2.0**60) << (P - 60)
    e, n = exp_of(-y)
    t = (f * e >> (P - n)) - ONE
    # ln(1 + t) with |t| below 2^-45
    square = t * t >> P
    cube = square * t >> P
    fourth = square * square >> P
    fifth = fourth * t >> P
    sixth = cube * cube >> P
    return y + t - square // 2 + cube // 3 - fourth // 4 + fifth // 5 - sixth // 6 + j * LN2


def sin_cos(r):
    """Sine and cosine for r up to pi/4 or so, in units of 2^-P."""
    square = r * r >> P
    s, c = r, ONE
    term, k = ONE, 1
    while term:
        term = (term * square >> P) // (2 * k * (2 * k - 1))
        c += -term if k % 2 else term
        k += 1
    term, k = r, 1
    while term and term != -1:
        term = (term * square >> P) // (2 * k * (2 * k + 1))
        s += -term if k % 2 else term
        k += 1
    return s, c


def parts(x):
    """|x| as a whole number times a power of two."""
    m, e = math.frexp(abs(x))
    return int(m * 2.0**53), e - 53


def fixed(x):
    """x in units of 2^-P, rounded if it has digits below."""
    m, e = parts(max(-1e6, min(1e6, x)))
    m = m << (P + e) if P + e >= 0 else m >> -(P + e)
    return -m if x < 0 else m


def wave(x):
    """Sine and cosine of a number of any size."""
    m, e = parts(x)
    # In quarter turns, and their part from -1/2 to 1/2.
    turns = m * TWO_PER_PI
    turns = turns << e if e >= 0 else turns >> -e
    n = (turns + (1 << (LONG - 1))) >> LONG
    r = (turns - (n << LONG)) >> (LONG - P)
    s, c = sin_cos(r * PI >> (P + 1))
    s, c = [(s, c), (c, -s), (-s, -c), (-c, s)][n % 4]
    return (-s if x < 0 else s), c


def angle_of(y, x):
    """The angle of the point (x, y), both in units of any size, neither negative."""
    guess = int(math.atan2(y / (x + y), x / (x + y)) * 2.0**60) << (P - 60)
    s, c = sin_cos(guess) if guess < 6 * ONE // 7 else sin_cos((PI >> 1) - guess)[::-1]
    t = ((y * c - x * s) << P) // (x * c + y * s)
    square = t * t >> P
    return guess + t - (t * square >> P) // 3 + ((t * square >> P) * square >> P) // 5


# Each function here returns the true value as (v, p): v / 2^p. Small results of a small
# argument x are x times a series in x^2, with at least 200 bits.


def small(x, *factors):
    """x (1 + f1 x^2 + f2 x^4 ...) for |x| below 2^-60, where the factors are fractions."""
    m, e = parts(x)
    p = 200 - 2 * e
    square = m * m
    total = 1 << p
    term = 1 << p
    for f in factors:
        term = term * square >> -2 * e
        total += term * f.numerator // f.denominator
    return (-m if x < 0 else m) * total, p - e


def is_small(x):
    return abs(x) < 2.0**-60


def true_sin(x):
    return small(x, Fraction(-1, 6)) if is_small(x) else (wave(x)[0], P)


def true_cos(x):
    return ONE - (fixed(x) ** 2 >> (P + 1)) if is_small(x) else wave(x)[1], P


def true_tan(x):
    if is_small(x):
        return small(x, Fraction(1, 3))
    s, c = wave(x)
    return (s << P) // c, P


def true_asin(x):
    if is_small(x):
        return small(x, Fraction(1, 6))
    y = fixed(abs(x))
    v = angle_of(y, isqrt(ONE * ONE - y * y))
    return -v if x < 0 else v, P


def true_acos(x):
    y = fixed(abs(x))
    v = angle_of(isqrt(ONE * ONE - y * y), y)
    return PI - v if x < 0 else v, P


def true_atan(x):
    if is_small(x):
        return small(x, Fraction(-1, 3))
    return true_atan2(x, 1.0)


def true_atan2(y, x):
    (m, e), (n, f) = parts(y), parts(x)
    if x > 0 and (m == 0 or m.bit_length() + e - n.bit_length() - f < -60):
        # The quotient t less t^3 / 3
        up = 260 + max(0, f + n.bit_length() - e - m.bit_length())
        t = (m << (up + e - f)) // n if up + e - f >= 0 else (m >> (f - e - up)) // n
        v, p = t - (t * t * t >> 2 * up) // 3, up
    else:
        low = min(e, f)
        a, b = m << min(e - low, 4000), n << min(f - low, 4000)
        v, p = angle_of(a, b), P
        if x < 0:
            v = PI - v
    return -v if y < 0 else v, p


def true_sinh(x):
    if is_small(x):
        return small(x, Fraction(1, 6))
    m, k = exp_of(fixed(abs(x)))
    v = (m << k) - ((ONE << P) // m >> k)
    return -v if x < 0 else v, P + 1


def true_cosh(x):
    m, k = exp_of(fixed(abs(x)))
    return (m << k) + ((ONE << P) // m >> k), P + 1


def true_tanh(x):
    if is_small(x):
        return small(x, Fraction(-1, 3))
    (a, p), (b, q) = true_sinh(x), true_cosh(x)
    return (a << P) // b, P


def true_exp(x):
    m, k = exp_of(fixed(x))
    return m, P - k


def true_exp_m1(x):
    if is_small(x):
        # x (1 + x/2 + x^2/6)
        m, e = parts(x)
        p = 200 - e
        m = -m if x < 0 else m
        return m * ((1 << p) + (m << (p + e)) // 2 + (m * m << (p + e) >> -e) // 6), p - e
    m, k = exp_of(fixed(x))
    return (m << k if k >= 0 else m >> -k) - ONE, P


def true_ln(x):
    return ln_of(*parts(x)), P


def true_ln_1p(x):
    if is_small(x):
        m, e = parts(x)
        p = 200 - e
        m = -m if x < 0 else m
        return m * ((1 << p) - (m << (p + e)) // 2 + (m * m << (p + e) >> -e) // 3), p - e
    m, e = parts(x)
    m = -m if x < 0 else m
    low = min(e, 0)
    return ln_of((1 << -low) + (m << (e - low)), low), P


LN10 = ln_of(10, 0)


def true_log10(x):
    return (ln_of(*parts(x)) << P) // LN10, P


def true_log2(x):
    return (ln_of(*parts(x)) << P) // LN2, P


def true_asinh(x):
    if is_small(x):
        return small(x, Fraction(-1, 6))
    m, e = parts(x)
    # x + sqrt(x^2 + 1) with 1000 bits, or as many as x has
    p = max(1000, -e)
    a = m << (p + e) if p + e >= 0 else 0
    v = ln_of(a + isqrt(a * a + (1 << 2 * p)), -p)
    return -v if x < 0 else v, P


def true_acosh(x):
    m, e = parts(x)
    p = 1000
    a = m << (p + e)
    return ln_of(a + isqrt(a * a - (1 << 2 * p)), -p), P


def true_atanh(x):
    if is_small(x):
        return small(x, Fraction(1, 3))
    m, e = parts(x)
    v = ln_of(((1 << -e) + m << 1000) // ((1 << -e) - m), -1000)
    return -v if x < 0 else v, P + 1


def true_pow(x, y):
    m, e = parts(y)
    v = ln_of(*parts(x)) * m
    v = v << e if e >= 0 else v >> -e
    a, k = exp_of(-v if y < 0 else v)
    odd = x < 0 and y == math.floor(y) and int(y) % 2
    return -a if odd else a, P - k


def root(v, n):
    """The whole part of the n-th root."""
    r = 1 << (v.bit_length() // n + 1)
    while True:
        s = ((n - 1) * r + v // r ** (n - 1)) // n
        if s >= r:
            return r
        r = s


def true_cbrt(x):
    m, e = parts(x)
    m, e = m << (e % 3), e - e % 3
    v = root(m << 3 * 200, 3)
    return -v if x < 0 else v, 200 - e // 3


def true_hypot(x, y):
    (m, e), (n, f) = parts(x), parts(y)
    low = min(e, f)
    a, b = m << (e - low), n << (f - low)
    return isqrt((a * a + b * b) << 400), 200 - low


# ---------------------------------------------------------------- arguments


def any_size(r, low=-1074, high=1024):
    """A number with every exponent as likely as any other."""
    x = math.ldexp(1 + r.random(), r.randrange(low, high))
    return -x if r.random() < 0.5 else x


def near(r, x):
    """x, or one of the numbers around it."""
    for _ in range(r.choice([0, 0, 1, 1, 2, 5])):
        x = math.nextafter(x, r.choice([-inf, inf]))
    return x


def near_one(r):
    """1 plus something of any size down to the last bit."""
    return 1 + r.choice([-0.5, 1]) * math.ldexp(1 + r.random(), r.randrange(-53, -1))


@functools.cache
def closest_to_quarter_turns(e):
    """Whole numbers m up to 2^53 for which m 2^e comes closest to multiples of pi/2: the
    denominators of the convergents of 2^e 2/pi."""
    a, b = TWO_PER_PI << max(e, 0), 1 << (LONG - min(e, 0))
    found, before, last = [], 1, 0
    while True:
        before, last = last, a // b * last + before
        if last >= 1 << 53:
            return found
        a, b = b, a % b
        found.append(last)


def near_quarter_turn(r):
    """The number nearest to a multiple of pi/2, at any distance from zero."""
    if r.random() < 0.3:
        # One that is closer than others of its size. 6381956970095103 2^797 is the closest
        # of all, relative to the distance of its neighbours.
        e = r.randrange(-52, 971)
        m = r.choice(closest_to_quarter_turns(e)[-8:])
        return math.ldexp(m * r.randrange(1, min(4, (1 << 53) // m + 1)), e)
    bits = r.randrange(1, 1023)
    n = r.getrandbits(min(bits, 60)) << max(0, bits - 60) | r.getrandbits(1) | r.getrandbits(1) << 1
    x = Fraction(n * PI, 2 * ONE)
    return near(r, float(x) if x < LARGEST else 1.0)


def few_digits(r):
    """A number that a person would write."""
    return float("%de%d" % (r.randrange(1, 1000), r.randrange(-12, 12)))


def mixed(*kinds):
    """One of several makers of arguments, each as likely as the others."""
    return lambda r: r.choice(kinds)(r)


def uniform(a, b):
    return lambda r: r.uniform(a, b)


def positive(f):
    return lambda r: abs(f(r))


def up_to_one(r):
    size = r.choice([r.random(), near(r, 1 - math.ldexp(1 + r.random(), r.randrange(-54, -1))), near(r, 0.5)])
    return r.choice([-1, 1]) * size


def pair(f, g):
    return lambda r: (f(r), g(r))


def power_arguments(r):
    """A base and an exponent for a result that is a number, more often than not."""
    kind = r.randrange(8)
    if kind == 0:
        x = abs(any_size(r))
        return x, r.uniform(-760, 760) / (math.log(x) or 1.0)
    if kind == 1:
        x = near_one(r)
        return x, r.uniform(-760, 760) / (math.log(x) or 1.0)
    if kind == 2:
        # Whole powers
        return r.choice([-1, 1]) * r.uniform(0.01, 100), float(r.randrange(-140, 140))
    if kind == 3:
        return abs(few_digits(r)), r.choice([0.5, 1.5, -0.5, 0.25, 1 / 3, 2.0, 3.0, -1.0, 0.1, 1.3])
    if kind == 4:
        # Results near the largest and the smallest number
        x = r.uniform(1.0001, 1000)
        return x, near(r, r.choice([1024, -1022, -1074, -1075]) * math.log(2) / math.log(x))
    if kind == 5:
        # Digits enough for a result halfway between two numbers
        n = r.randrange(2, 7)
        return float(r.getrandbits(max(2, 54 // n)) | 1), float(n)
    if kind == 6:
        return r.uniform(0, 10), r.uniform(-10, 10)
    return abs(any_size(r, -1074, -1022)), r.uniform(-1, 1.01)


ANGLES = mixed(any_size, near_quarter_turn, near_quarter_turn, uniform(-10, 10), uniform(-1e6, 1e6))
SMALL_TOO = mixed(any_size, uniform(-1, 1), uniform(-25, 25))
SUBNORMAL = positive(lambda r: any_size(r, -1074, -1022))
LOGARITHMS = mixed(positive(any_size), near_one, near_one, uniform(0, 10), positive(few_digits), SUBNORMAL)
FAR = mixed(uniform(-746, 710.5), uniform(709.7, 710.5), uniform(-746, -708), uniform(-1, 1), uniform(-50, 50), any_size)

ARGUMENTS = {
    "sin": ANGLES,
    "cos": ANGLES,
    "tan": ANGLES,
    "asin": mixed(up_to_one, uniform(-1, 1), lambda r: any_size(r, -1074, 0)),
    "acos": mixed(up_to_one, uniform(-1, 1), lambda r: any_size(r, -1074, 0)),
    "atan": mixed(any_size, uniform(-4, 4), lambda r: any_size(r, -30, 60)),
    "sinh": mixed(FAR, SMALL_TOO, lambda r: -FAR(r)),
    "cosh": mixed(FAR, SMALL_TOO, lambda r: -FAR(r)),
    "tanh": mixed(SMALL_TOO, uniform(-1, 1), uniform(-2, 2)),
    "asinh": mixed(any_size, uniform(-1, 1), lambda r: any_size(r, -30, 60)),
    "acosh": mixed(lambda r: 1 + abs(near_one(r) - 1), positive(lambda r: any_size(r, 0, 1024)), uniform(1, 10)),
    "atanh": mixed(up_to_one, uniform(-1, 1), lambda r: any_size(r, -1074, 0)),
    "exp": FAR,
    "exp_m1": mixed(FAR, SMALL_TOO),
    "ln": LOGARITHMS,
    "ln_1p": mixed(
        positive(any_size),
        lambda r: near_one(r) - 1,
        lambda r: any_size(r, -1074, 0) / 2,
        uniform(-1, 1),
        lambda r: math.ldexp(1 + r.random(), r.randrange(-53, -1)) - 1,
    ),
    "log10": LOGARITHMS,
    "log2": LOGARITHMS,
    "cbrt": mixed(any_size, uniform(-10, 10), lambda r: float(r.randrange(200000)) ** 3),
    "atan2": mixed(
        pair(any_size, any_size),
        pair(uniform(-1, 1), uniform(-1, 1)),
        lambda r: (lambda x: (x * r.uniform(-1.1, 1.1), x))(any_size(r, -1022, 1022)),
        lambda r: (lambda x: (any_size(r, -70, -40) * x, x))(any_size(r, -960, 1022)),
    ),
    "pow": power_arguments,
    "hypot": mixed(
        pair(any_size, any_size),
        pair(uniform(-1, 1), uniform(-1, 1)),
        lambda r: (lambda x: (x * r.uniform(-1.1, 1.1), x))(any_size(r, -1074, 1023)),
        lambda r: (lambda x: (any_size(r, -70, -20) * x, x))(any_size(r, -960, 1022)),
    ),
}


# ---------------------------------------------------------------- rules


def exact_cases():
    """What must come out to the last bit, zeros with their sign. After annex F of the C
    standard, and results that can be written exactly."""
    pi = PI / ONE
    odd = ["sin", "tan", "asin", "atan", "sinh", "tanh", "asinh", "atanh", "exp_m1", "ln_1p", "cbrt"]
    for f in odd:
        yield f, (0.0,), 0.0
        yield f, (-0.0,), -0.0
        if f != "cbrt":
            yield f, (SMALLEST,), SMALLEST
            yield f, (-SMALLEST,), -SMALLEST
        if f not in ("sinh", "asinh", "cbrt", "exp_m1", "ln_1p"):
            continue
        yield f, (inf,), inf
    for f in ("sinh", "asinh", "cbrt"):
        yield f, (-inf,), -inf
    for f in ARGUMENTS:
        if f not in ("atan2", "pow", "hypot"):
            yield f, (nan,), nan
    yield from [
        ("sin", (inf,), nan), ("sin", (-inf,), nan), ("cos", (inf,), nan), ("cos", (-inf,), nan),
        ("tan", (inf,), nan), ("tan", (-inf,), nan), ("cos", (0.0,), 1.0), ("cos", (-0.0,), 1.0),
        ("asin", (1.0,), pi / 2), ("asin", (-1.0,), -pi / 2), ("asin", (1.0000000000000002,), nan),
        ("asin", (-2.0,), nan), ("asin", (inf,), nan),
        ("acos", (1.0,), 0.0), ("acos", (-1.0,), pi), ("acos", (0.0,), pi / 2), ("acos", (-0.0,), pi / 2),
        ("acos", (1.5,), nan), ("acos", (-inf,), nan),
        ("atan", (inf,), pi / 2), ("atan", (-inf,), -pi / 2), ("atan", (1.0,), pi / 4),
        ("tanh", (inf,), 1.0), ("tanh", (-inf,), -1.0), ("tanh", (1e300,), 1.0),
        ("cosh", (0.0,), 1.0), ("cosh", (-0.0,), 1.0), ("cosh", (inf,), inf), ("cosh", (-inf,), inf),
        ("sinh", (711.0,), inf), ("sinh", (-1e300,), -inf), ("cosh", (-711.0,), inf),
        ("acosh", (1.0,), 0.0), ("acosh", (0.9999999999999999,), nan), ("acosh", (-inf,), nan),
        ("acosh", (inf,), inf),
        ("atanh", (1.0,), inf), ("atanh", (-1.0,), -inf), ("atanh", (1.0000000000000002,), nan),
        ("atanh", (-inf,), nan),
        ("exp", (0.0,), 1.0), ("exp", (-0.0,), 1.0), ("exp", (inf,), inf), ("exp", (-inf,), 0.0),
        ("exp", (709.782712893384,), math.exp(709.782712893384)), ("exp", (709.7827128933841,), inf),
        ("exp", (-745.1332191019411,), SMALLEST), ("exp", (-745.1332191019412,), 0.0), ("exp", (1e300,), inf),
        ("exp", (-1e300,), 0.0),
        ("exp_m1", (-inf,), -1.0), ("exp_m1", (1e300,), inf), ("exp_m1", (-1e300,), -1.0),
        ("ln_1p", (-1.0,), -inf), ("ln_1p", (-1.0000000000000002,), nan), ("ln_1p", (-inf,), nan),
    ]
    for f in ("ln", "log10", "log2"):
        yield from [(f, (1.0,), 0.0), (f, (0.0,), -inf), (f, (-0.0,), -inf), (f, (inf,), inf)]
        yield from [(f, (-SMALLEST,), nan), (f, (-inf,), nan)]
    # The numbers that a power of ten is, up to 10^22.
    yield from (("log10", (10.0**k,), float(k)) for k in range(23))
    yield from (("log2", (math.ldexp(1.0, k),), float(k)) for k in range(-1074, 1024))
    yield from (("cbrt", (float(k**3),), float(k)) for k in range(-3000, 208063, 7))
    yield from (("cbrt", (math.ldexp(1.0, 3 * k),), math.ldexp(1.0, k)) for k in range(-358, 341))

    for y in (0.0, 1.0):
        yield from [("atan2", (y, -inf), pi), ("atan2", (-y, -inf), -pi), ("atan2", (y, inf), 0.0), ("atan2", (-y, inf), -0.0)]
    yield from [
        ("atan2", (0.0, -0.0), pi), ("atan2", (-0.0, -0.0), -pi), ("atan2", (0.0, 0.0), 0.0), ("atan2", (-0.0, 0.0), -0.0),
        ("atan2", (0.0, -2.0), pi), ("atan2", (-0.0, -2.0), -pi), ("atan2", (0.0, 2.0), 0.0), ("atan2", (-0.0, 2.0), -0.0),
        ("atan2", (3.0, 0.0), pi / 2), ("atan2", (3.0, -0.0), pi / 2), ("atan2", (-3.0, 0.0), -pi / 2),
        ("atan2", (inf, 3.0), pi / 2), ("atan2", (-inf, -3.0), -pi / 2), ("atan2", (inf, inf), pi / 4),
        ("atan2", (-inf, inf), -pi / 4), ("atan2", (inf, -inf), 3 * PI / (4 * ONE)), ("atan2", (-inf, -inf), -(3 * PI / (4 * ONE))),
        ("atan2", (nan, 1.0), nan), ("atan2", (1.0, nan), nan), ("atan2", (nan, nan), nan),
        ("atan2", (SMALLEST, 1.0), SMALLEST), ("atan2", (SMALLEST, LARGEST), 0.0), ("atan2", (SMALLEST, SMALLEST), pi / 4),
        ("atan2", (LARGEST, LARGEST), pi / 4), ("atan2", (LARGEST, SMALLEST), pi / 2), ("atan2", (SMALLEST, -LARGEST), pi),
        ("hypot", (inf, nan), inf), ("hypot", (nan, -inf), inf), ("hypot", (nan, 1.0), nan), ("hypot", (0.0, nan), nan),
        ("hypot", (0.0, -0.0), 0.0), ("hypot", (-3.0, 0.0), 3.0), ("hypot", (3.0, -4.0), 5.0), ("hypot", (5.0, 12.0), 13.0),
        ("hypot", (3 * SMALLEST, 4 * SMALLEST), 5 * SMALLEST), ("hypot", (LARGEST, LARGEST), inf),
        ("hypot", (LARGEST, 1.0), LARGEST), ("hypot", (3e300, 4e300), 5e300),
    ]
    for y in (3.0, 1.0, 9007199254740991.0):
        yield from [("pow", (0.0, -y), inf), ("pow", (-0.0, -y), -inf), ("pow", (0.0, y), 0.0), ("pow", (-0.0, y), -0.0)]
        yield from [("pow", (inf, y), inf), ("pow", (-inf, y), -inf), ("pow", (inf, -y), 0.0), ("pow", (-inf, -y), -0.0)]
    for y in (2.0, 0.5, 2.5, 1e300, 9007199254740992.0, inf):
        yield from [("pow", (0.0, -y), inf), ("pow", (-0.0, -y), inf), ("pow", (0.0, y), 0.0), ("pow", (-0.0, y), 0.0)]
        yield from [("pow", (inf, y), inf), ("pow", (-inf, y), inf), ("pow", (inf, -y), 0.0), ("pow", (-inf, -y), 0.0)]
    for x in (0.0, -0.0, 1.0, -3.0, inf, -inf, nan):
        yield from [("pow", (x, 0.0), 1.0), ("pow", (x, -0.0), 1.0), ("pow", (1.0, x), 1.0)]
    yield from [
        ("pow", (-1.0, inf), 1.0), ("pow", (-1.0, -inf), 1.0), ("pow", (-1.0, 3.0), -1.0), ("pow", (-1.0, 4.0), 1.0),
        ("pow", (0.5, inf), 0.0), ("pow", (-0.5, inf), 0.0), ("pow", (2.0, inf), inf), ("pow", (-2.0, inf), inf),
        ("pow", (0.5, -inf), inf), ("pow", (-0.5, -inf), inf), ("pow", (2.0, -inf), 0.0), ("pow", (-2.0, -inf), 0.0),
        ("pow", (-2.0, 0.5), nan), ("pow", (-2.0, 1e-300), nan), ("pow", (nan, 2.0), nan), ("pow", (2.0, nan), nan),
        ("pow", (-1.0, 0.5), nan), ("pow", (2.0, 1024.0), inf), ("pow", (-2.0, 1025.0), -inf), ("pow", (2.0, -1074.0), SMALLEST),
        ("pow", (2.0, -1075.0), 0.0), ("pow", (-2.0, -1075.0), -0.0), ("pow", (0.9999999999999999, 1e300), 0.0),
        ("pow", (1.0000000000000002, -1e300), 0.0), ("pow", (1.0000000000000002, 1e300), inf), ("pow", (3.0, SMALLEST), 1.0),
        ("pow", (SMALLEST, 1.0), SMALLEST), ("pow", (9.0, 0.5), 3.0), ("pow", (32.0, 0.2), 2.0000000000000000), ("pow", (4.0, -0.5), 0.5),
        ("pow", (LARGEST, 1.0), LARGEST), ("pow", (-LARGEST, 1.0), -LARGEST), ("pow", (LARGEST, -1.0), 1 / LARGEST),
    ]
    yield from (("pow", (10.0, float(k)), 10.0**k) for k in range(23))
    r = random.Random(3)
    for _ in range(100000):
        # Powers with room for all digits, and squares, which the processor rounds.
        n = r.randrange(1, 18)
        x = float(r.getrandbits(53 // n))
        yield "pow", (x, float(n)), x and float(int(x) ** n)
        x = any_size(r, -500, 500)
        yield "pow", (x, 2.0), x * x
        x = float(r.randrange(94906267, 134217728) | 1)
        yield "pow", (x, 2.0), x * x
        a, b = r.getrandbits(24) + 1, r.getrandbits(24) + 1
        k = math.ldexp(1.0, r.randrange(-500, 500))
        yield "hypot", (k * abs(a * a - b * b), 2 * k * a * b), k * (a * a + b * b)


def evaluate(program, name, arguments):
    """The results of the program for a list of tuples of arguments."""
    data = b"".join(struct.pack("<%dd" % len(a), *a) for a in arguments)
    out = subprocess.run([program, name], input=data, stdout=subprocess.PIPE, check=True).stdout
    assert len(out) == 8 * len(arguments), "%s: %d bytes for %d results" % (name, len(out), len(arguments))
    return struct.unpack("<%dd" % len(arguments), out)


def error(result, v, p):
    """Distance of a result from v / 2^p in units in the last place there."""
    if v == 0:
        return 0.0 if result == 0 else inf
    e = abs(v).bit_length() - 1 - p
    if math.isinf(result):
        # Right from halfway between the largest number and the next, if there were one.
        most = ((1 << 54) - 1) << 970
        return 0.0 if (abs(v) >= most << p if p >= 0 else abs(v) << -p >= most) and (v > 0) == (result > 0) else inf
    unit = max(e, -1022) - 52
    m, k = result.as_integer_ratio()
    # |m / k - v / 2^p| / 2^unit
    k = k.bit_length() - 1
    low = max(p, k, -unit)
    off = abs((m << (low - k)) - (v << (low - p)))
    return off / (1 << (low + unit))


def outside(name, x):
    """Whether the rules, and not this program, say what the result is."""
    if name in ("asin", "acos"):
        return abs(x) > 1
    if name == "atanh":
        return abs(x) >= 1
    return x == 0 or math.isinf(x)


def judge(task):
    """The largest error of one function over some arguments."""
    program, name, count, seed = task
    r = random.Random("%s %d" % (name, seed))
    make, true = ARGUMENTS[name], globals()["true_" + name]
    arguments = []
    while len(arguments) < count:
        a = make(r)
        a = a if isinstance(a, tuple) else (a,)
        if not outside(name, a[0]):
            arguments.append(a)
    worst, at, wrong = 0.0, None, 0
    for a, y in zip(arguments, evaluate(program, name, arguments)):
        off = error(y, *true(*a)) if y == y else inf
        if not off < worst:
            worst, at = off, a
        wrong += off > 0.5
    return name, count, worst, at, wrong


def symmetric(program):
    """Odd functions are odd to the bit, and even ones even."""
    r = random.Random(5)
    bad = []
    for name in ARGUMENTS:
        sign = {"cos": 1, "cosh": 1, "sin": -1, "tan": -1, "asin": -1, "atan": -1, "sinh": -1, "tanh": -1}
        sign.update({"asinh": -1, "atanh": -1, "cbrt": -1})
        if name not in sign:
            continue
        x = [(ARGUMENTS[name](r),) for _ in range(50000)]
        for (a,), y, z in zip(x, evaluate(program, name, x), evaluate(program, name, [(-a,) for (a,) in x])):
            if struct.pack("<d", y) != struct.pack("<d", sign[name] * z) and y == y:
                bad.append("%s(%r) = %r, but %r for the opposite argument" % (name, a, y, z))
    return bad


def rules(program):
    """The cases that break a rule."""
    cases = {}
    for name, a, want in exact_cases():
        cases.setdefault(name, []).append((a, want))
    bad, count = [], 0
    for name, some in cases.items():
        for (a, want), y in zip(some, evaluate(program, name, [a for a, _ in some])):
            count += 1
            # NaN has the bits that Rust gives it, on every platform.
            bits = 0x7FF8 << 48 if want != want else struct.unpack("<Q", struct.pack("<d", want))[0]
            if struct.unpack("<Q", struct.pack("<d", y))[0] != bits:
                bad.append("%s%r = %r instead of %r" % (name, a, y, want))
    return bad, count


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("program")
    parser.add_argument("functions", nargs="*")
    parser.add_argument("--count", type=int, default=1_000_000)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--seed", type=int, default=0)
    o = parser.parse_args()
    unknown = [f for f in o.functions if f not in ARGUMENTS]
    if unknown:
        parser.error("unknown functions: %s" % " ".join(unknown))
    failed = False
    bad, count = rules(o.program)
    bad += symmetric(o.program)
    for line in bad[:50]:
        print(line)
    print("rules: %d cases, %d broken" % (count, len(bad)))
    failed |= bool(bad)
    piece = 20000
    tasks = [
        (o.program, f, min(piece, o.count - done), o.seed + done)
        for f in o.functions or ARGUMENTS
        for done in range(0, o.count, piece)
    ]
    found = {}
    with multiprocessing.Pool(o.jobs) as pool:
        for name, count, worst, at, wrong in pool.imap(judge, tasks):
            n, w, a, x = found.get(name, (0, 0.0, None, 0))
            found[name] = (n + count, *((worst, at) if worst >= w else (w, a)), x + wrong)
            if found[name][0] == o.count:
                n, w, a, x = found.pop(name)
                where = ", ".join("%r" % v for v in a or ())
                print("%-7s %9d arguments, largest error %.6f at %s, %d not the nearest" % (name, n, w, where, x), flush=True)
                failed |= not w < LIMIT
    sys.exit(failed)


if __name__ == "__main__":
    main()
