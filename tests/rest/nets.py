#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""nets.py KIND COUNT SEED OUT: random small networks with their natural frequencies in exact arithmetic.

KIND: active (R, C, L and controlled sources), passive (R, C, L only), sharp (active, with resonators of high quality),
tanks (coupled resonators of similar frequency); followed by :LO-HI for the number of nodes,
and by +large for one to three more capacitors of 1 uF to 10 kF, as beside a supply.
Writes OUT.decks (decks separated by lines '#### name') and OUT.truth: name, number of natural frequencies with a
positive real part and a size above 1e-3 rad/s, where the engine begins to count, the least |re|/|s| of any, the number of them, the count by Routh's array (or -1 if it is singular).

The judge: det(G + s C) as a polynomial with rational coefficients (elimination in fractions at integer s, then
interpolation), its zeros by Aberth's iteration with 80 digits, and Routh's array in fractions as a second opinion.
"""
import random, sys
from decimal import Decimal as D, getcontext
from fractions import Fraction as F

getcontext().prec = 80


def value(rng, lo, hi):
    """Two digits, log-uniform, as text and as an exact fraction."""
    import math
    e = rng.uniform(math.log10(lo), math.log10(hi))
    k = math.floor(e)
    m = round(10 ** (e - k), 1)
    text = f"{m:.1f}e{k}"
    return text, F(text.split('e')[0]) * F(10) ** k


def network(rng, kind, lo=3, hi=7, large=False):
    n = rng.randint(lo, hi)
    lines, R, C, L, G = [], [], [], [], []       # R: (a, b, value) ... G: (a, b, ca, cb, gm): current gm*(v(ca)-v(cb)) from a to b
    k = 0
    for a in range(1, n + 1):                      # every node has a resistor to an earlier node or to ground
        b = rng.randint(0, a - 1)
        t, v = value(rng, 1e2, 1e6)
        R.append((a, b, v)); lines.append(f"r{k} {a} {b} {t}"); k += 1
    for _ in range(rng.randint(0, n)):
        a, b = rng.sample(range(0, n + 1), 2)
        t, v = value(rng, 1e2, 1e6)
        R.append((a, b, v)); lines.append(f"r{k} {a} {b} {t}"); k += 1
    for a in range(1, n + 1):
        if rng.random() < 0.8:
            t, v = value(rng, 1e-13, 1e-9)
            C.append((a, 0, v)); lines.append(f"c{k} {a} 0 {t}"); k += 1
    for _ in range(rng.randint(0, n)):
        a, b = rng.sample(range(0, n + 1), 2)
        t, v = value(rng, 1e-13, 1e-9)
        C.append((a, b, v)); lines.append(f"c{k} {a} {b} {t}"); k += 1
    pairs = set()
    for _ in range(rng.randint(0, 2)):
        a, b = rng.sample(range(0, n + 1), 2)
        if (min(a, b), max(a, b)) in pairs:
            continue
        pairs.add((min(a, b), max(a, b)))
        t, v = value(rng, 1e-6, 1e-2)
        L.append((a, b, v)); lines.append(f"l{k} {a} {b} {t}"); k += 1
    if kind != 'passive':
        for _ in range(rng.randint(1, 3)):
            a, b = rng.sample(range(0, n + 1), 2)
            ca, cb = rng.sample(range(0, n + 1), 2)
            t, v = value(rng, 1e-5, 1e-2) if kind == 'active' else value(rng, 1e-7, 1e-3)
            if rng.random() < 0.5:
                t, v = '-' + t, -v
            G.append((a, b, ca, cb, v)); lines.append(f"g{k} {a} {b} {ca} {cb} {t}"); k += 1
    if large:
        for _ in range(rng.randint(1, 3)):
            a, b = rng.sample(range(0, n + 1), 2)
            t, v = value(rng, 1e-6, 1e4)
            C.append((a, b, v)); lines.append(f"c{k} {a} {b} {t}"); k += 1
    if kind == 'tanks':
        # two to four resonant nodes of similar frequency and fair quality, tied together by transconductances
        import math
        f0 = 10 ** rng.uniform(5, 8)
        first = n + 1
        m = rng.randint(2, 4)
        for j in range(m):
            a = n + 1
            n += 1
            w = 2 * math.pi * f0 * rng.uniform(0.7, 1.4)
            z0 = 10 ** rng.uniform(1.5, 3)
            q = 10 ** rng.uniform(0.5, 2.5)
            for text_value, kindc in ((z0 / w, 'l'), (1 / (z0 * w), 'c'), (z0 * q, 'r')):
                e = math.floor(math.log10(text_value)); mm = round(text_value / 10 ** e, 2)
                t = f"{mm:.2f}e{e}"; v = F(t.split('e')[0]) * F(10) ** e
                if kindc == 'l': L.append((a, 0, v))
                elif kindc == 'c': C.append((a, 0, v))
                else: R.append((a, 0, v))
                lines.append(f"{kindc}{k} {a} 0 {t}"); k += 1
        for _ in range(rng.randint(m, 2 * m)):
            a, ca = rng.sample(range(first, n + 1), 2) if rng.random() < 0.7 else (rng.randint(first, n), rng.randint(1, n))
            if a == ca and rng.random() < 0.5:
                continue
            t, v = value(rng, 1e-5, 1e-2)
            if rng.random() < 0.5:
                t, v = '-' + t, -v
            G.append((a, 0, ca, 0, v)); lines.append(f"g{k} {a} 0 {ca} 0 {t}"); k += 1
    if kind == 'sharp':
        # one or two branches like a crystal: a coil, a small capacitor and a small resistor in series, a capacitor across
        for _ in range(rng.randint(1, 2)):
            a, b = rng.sample(range(0, n + 1), 2)
            x, y = n + 1, n + 2
            n += 2
            t, v = value(rng, 1e-3, 1e-1)
            L.append((a, x, v)); lines.append(f"l{k} {a} {x} {t}"); k += 1
            t, v = value(rng, 1e-15, 1e-13)
            C.append((x, y, v)); lines.append(f"c{k} {x} {y} {t}"); k += 1
            t, v = value(rng, 1e0, 1e2)
            R.append((y, b, v)); lines.append(f"r{k} {y} {b} {t}"); k += 1
            t, v = value(rng, 1e-12, 1e-11)
            C.append((a, b, v)); lines.append(f"c{k} {a} {b} {t}"); k += 1
    return n, lines, R, C, L, G


def matrices(n, R, C, L, G):
    m = n + len(L)
    Gm = [[F(0)] * m for _ in range(m)]
    Cm = [[F(0)] * m for _ in range(m)]

    def stamp(M, a, b, c, d, v):                   # current v*(x_c - x_d) leaves a and enters b
        for row, sr in ((a, 1), (b, -1)):
            for col, sc in ((c, 1), (d, -1)):
                if row and col:
                    M[row - 1][col - 1] += sr * sc * v
    for a, b, v in R:
        stamp(Gm, a, b, a, b, 1 / v)
    for a, b, v in C:
        stamp(Cm, a, b, a, b, v)
    for a, b, ca, cb, v in G:
        stamp(Gm, a, b, ca, cb, v)
    for j, (a, b, v) in enumerate(L):
        col = n + j
        if a:
            Gm[a - 1][col] += 1; Gm[col][a - 1] += 1
        if b:
            Gm[b - 1][col] -= 1; Gm[col][b - 1] -= 1
        Cm[col][col] -= v                          # v(a) - v(b) - s L i = 0
    return Gm, Cm


def det(M):
    M = [r[:] for r in M]
    n, d = len(M), F(1)
    for k in range(n):
        p = next((i for i in range(k, n) if M[i][k] != 0), None)
        if p is None:
            return F(0)
        if p != k:
            M[k], M[p] = M[p], M[k]; d = -d
        d *= M[k][k]
        for i in range(k + 1, n):
            if M[i][k] != 0:
                f = M[i][k] / M[k][k]
                M[i] = [x - f * y for x, y in zip(M[i], M[k])]
    return d


def polynomial(Gm, Cm, scale):
    """Coefficients of det(G + z*scale*C) in z, lowest first."""
    m = len(Gm)
    xs = list(range(m + 1))
    ys = [det([[Gm[i][j] + x * scale * Cm[i][j] for j in range(m)] for i in range(m)]) for x in xs]
    coef = [F(0)] * (m + 1)
    for i, xi in enumerate(xs):                    # Lagrange
        num = [F(1)]
        den = F(1)
        for j, xj in enumerate(xs):
            if j != i:
                num = [F(0)] + num
                for k in range(len(num) - 1):
                    num[k] -= xj * num[k + 1]
                den *= xi - xj
        for k, c in enumerate(num):
            coef[k] += ys[i] * c / den
    while coef and coef[-1] == 0:
        coef.pop()
    return coef


def routh(coef):
    """Zeros with a positive real part by Routh's array, or -1 where a row begins with 0."""
    a = coef[::-1]
    n = len(a) - 1
    if n < 1:
        return 0
    width = n // 2 + 1
    r0 = a[0::2] + [F(0)] * (width - len(a[0::2]))
    r1 = a[1::2] + [F(0)] * (width - len(a[1::2]))
    first = [r0[0]]
    for _ in range(n):
        if r1[0] == 0:
            return -1
        first.append(r1[0])
        nxt = [r0[k + 1] - r0[0] * r1[k + 1] / r1[0] for k in range(width - 1)] + [F(0)]
        r0, r1 = r1, nxt
    signs = [1 if x > 0 else -1 for x in first]
    return sum(1 for x, y in zip(signs, signs[1:]) if x != y)


def cmul(a, b):
    return (a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0])


def cdiv(a, b):
    d = b[0] * b[0] + b[1] * b[1]
    return ((a[0] * b[0] + a[1] * b[1]) / d, (a[1] * b[0] - a[0] * b[1]) / d)


def roots(coef):
    """All zeros, by Aberth's iteration with 80 digits."""
    import cmath, math
    n = len(coef) - 1
    if n < 1:
        return []
    c = [D(x.numerator) / D(x.denominator) for x in coef]
    lead = c[-1]
    c = [x / lead for x in c]
    # where to begin: on circles between the bounds of the magnitudes
    fl = [float(x) for x in c]
    hi = 2 * max(abs(fl[k]) ** (1.0 / (n - k)) for k in range(n) if fl[k] != 0)
    lo = 0.5 * min((abs(fl[0] / fl[k])) ** (1.0 / k) for k in range(1, n + 1) if fl[k] != 0) if fl[0] != 0 else 1e-6 * hi
    z = []
    for k in range(n):
        r = lo * (hi / lo) ** ((k + 0.5) / n)
        w = cmath.rect(r, 2 * math.pi * k * 0.6180339887 + 0.4)
        z.append((D(w.real), D(w.imag)))
    zero, one = D(0), D(1)

    def horner(x):
        p, dp = (one, zero), (zero, zero)
        for k in range(n - 1, -1, -1):
            dp = cmul(dp, x); dp = (dp[0] + p[0], dp[1] + p[1])
            p = cmul(p, x); p = (p[0] + c[k], p[1])
        return p, dp
    tiny = D(10) ** -60
    for it in range(400):
        moved = zero
        for k in range(n):
            p, dp = horner(z[k])
            if p[0] == 0 and p[1] == 0:
                continue
            if dp[0] == 0 and dp[1] == 0:
                dp = (tiny, zero)
            ratio = cdiv(p, dp)
            s = (zero, zero)
            for j in range(n):
                if j != k:
                    d = (z[k][0] - z[j][0], z[k][1] - z[j][1])
                    if d[0] == 0 and d[1] == 0:
                        d = (tiny, tiny)
                    q = cdiv((one, zero), d)
                    s = (s[0] + q[0], s[1] + q[1])
            den = cmul(ratio, s)
            den = (one - den[0], -den[1])
            step = cdiv(ratio, den)
            z[k] = (z[k][0] - step[0], z[k][1] - step[1])
            size = abs(z[k][0]) + abs(z[k][1])
            if size != 0:
                moved = max(moved, (abs(step[0]) + abs(step[1])) / size)
        if moved < D(10) ** -50:
            break
    else:
        return None
    return z


def main():
    kind, count, seed, out = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    lo, hi, large = 3, 7, kind.endswith('+large')
    kind = kind.removesuffix('+large')
    if ':' in kind:
        kind, span = kind.split(':')
        lo, hi = (int(v) for v in span.split('-'))
    rng = random.Random(seed)
    decks, truth = open(out + '.decks', 'w'), open(out + '.truth', 'w')
    done = 0
    while done < count:
        n, lines, R, C, L, G = network(rng, kind, lo, hi, large)
        Gm, Cm = matrices(n, R, C, L, G)
        coef = polynomial(Gm, Cm, F(10) ** 6)
        if len(coef) < 2 or coef[0] == 0:
            continue                                # no natural frequency, or one at 0: not what is asked here
        z = roots(coef)
        if z is None:
            continue
        right = sum(1 for x in z if x[0] > 0 and x[0] ** 2 + x[1] ** 2 > D(10) ** -18)
        near = min(abs(x[0]) / (abs(x[0]) + abs(x[1])) for x in z)
        small = min(float(abs(x[0]) + abs(x[1])) for x in z) * 1e6
        large = max(float(abs(x[0]) + abs(x[1])) for x in z) * 1e6
        name = f"{kind}{seed}_{done}"
        decks.write(f"#### {name}\n* random network\n" + "\n".join(lines) + "\n.op\n.end\n")
        truth.write(f"{name} {right} {float(near):.3e} {len(z)} {routh(coef)} {small:.3e} {large:.3e}\n")
        done += 1


if __name__ == '__main__':
    main()
