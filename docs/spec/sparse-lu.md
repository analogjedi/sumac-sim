# Sumac sparse LU: state of the art and solver design

Status: design study of 2026-12-22, brought up to date where the solver was built (`crates/sumac-sparse`): 4.0 to 4.9 and 6.1. The ordering is our own approximate minimum degree. Not built: threads inside one matrix (5), partial refactorisation (7), batched solves (8) and anything on a GPU (9); 13 is the plan as it was. The contract that the solver keeps is stated in 4.9 and at the head of `crates/sumac-sparse/src/lib.rs`.
Target machine: Apple M3 Max (12 P + 4 E cores, 128 GB, 128-byte cache line, 128 KB P-core L1d, 16 MB L2 per 6-core P cluster; `sysctl`, checked). Linux with Nvidia/AMD GPUs later.

## 0. How to read this

Evidence tags:

| Tag | Meaning |
|---|---|
| [V] | Verified for this document: file, header, command output, or my own experiment. |
| [P] | Published claim; I read the paper or page. Not reproduced. |
| [S] | Seen only in a search-result summary. Treat as a lead, not a fact. |
| [M] | Standard literature cited from memory, not re-read. Check before relying on a constant. |
| [E] | My estimate or design judgement. Must be measured. |

Licence rule: KLU and BTF are LGPL-2.1+ [V: SuiteSparse `KLU/README.txt`]. Sumac is written from the papers. Do not open KLU/BTF/NICSLU source while implementing this. AMD is BSD-3 [V: `AMD/Doc/License.txt`]; the kernel uses no crates from outside, so it has its own, written from the paper. CKTSO, CKTSO-GPU and HYLU ship as x86-64 binary libraries [V: READMEs], so they can be baselines on Linux x86 but cannot run natively on the Mac.

## 1. Summary of the design

1. Left-looking Gilbert-Peierls LU on a block triangular form (BTF), column-compressed, no supernodes in the first version.
2. Refactorisation with frozen pivots and a pivot check on every column; on failure, resume pivoting from the failed column, keeping the prefix.
3. Two candidate pre-pivot strategies (weighted matching, and diagonal-preferred), chosen by predicted flop count. Rows and columns are always scaled (4.1).
4. Residual-form Newton in the simulator so that LU inaccuracy costs iterations, not accuracy.
5. Every solution is put back into the equations. It satisfies each to a stated multiple of rounding, or the solver says that it does not (4.9).
6. Speed, in order: ordering quality, partial refactorisation, compiled update streams for small blocks, batched instances for Monte Carlo/corners, then threads inside one matrix, then supernodes, then GPU.

## 2. Circuit matrices

### 2.1 Structure

- Modified nodal analysis (MNA): one unknown per node voltage plus branch currents for voltage sources, inductors, some controlled sources.
- A voltage source branch row is `v+ - v- = V`: its diagonal is structurally zero. Nonzero diagonals must be created by a row permutation.
- Pattern is nearly symmetric, values are not. Entries span many decades (gmin 1e-12 S to switch on-conductances and the +/-1 of branch equations).
- Supply, ground-referenced source and bias nodes create near-dense rows/columns. BTF removes most of them: a node fixed by a grounded source becomes a 1x1 block, and its column moves to the off-diagonal part, which is never factorised. KLU's author observes the same [P: Palamadai Natarajan, "KLU", MS thesis, U. Florida, section 3].
- Pattern is fixed for a whole analysis; values change every Newton iteration. So analysis is amortised over thousands to millions of refactorisations.

### 2.2 Fill and flop statistics

Fill density `|L+U| / |A|` measured with KLU [P: Basker paper, Table I, arXiv:1601.05725]:

| Matrix | n | nnz(A) | KLU nnz(L+U) | density | % rows in small BTF blocks | BTF blocks |
|---|---|---|---|---|---|---|
| Power0 | 9.8e4 | 4.8e5 | 6.4e5 | 1.3 | 100 | 7.7e3 |
| rajat21 | 4.1e5 | 1.9e6 | 2.8e6 | 1.5 | 2 | 5.9e3 |
| circuit_4 | 8.0e4 | 3.1e5 | 5.0e5 | 1.6 | 34.8 | 2.8e4 |
| asic_680ks | 6.8e5 | 1.7e6 | 4.5e6 | 2.6 | 86 | 5.8e5 |
| scircuit | 1.7e5 | 9.6e5 | 2.7e6 | 2.8 | 0.3 | 48 |
| hcircuit | 1.1e5 | 5.1e5 | 7.3e5 | 6.9 | 13 | 1.4e3 |
| Xyce3 | 1.9e6 | 9.5e6 | 7.6e7 | 9.2 | 20 | 4.0e5 |
| G2_circuit (mesh) | 1.5e5 | 7.3e5 | 2.0e7 | 27.7 | 0 | 1 |

(The "% rows" and block columns are the paper's "BTF %" and "BTF blocks".)

Factorisation flops with AMD ordering, 111 circuit and power-network matrices, n > 1000 [V: computed from the per-matrix table in CKTSO `doc/ordering(version20231101).pdf`]: minimum 1.4e4, quartiles 3.5e5 / **1.1e7 median** / 8.9e8, maximum 1.8e12. 34 of 111 are below 1e6, 55 below 1e7, 67 below 1e8. Our pre-layout AMS blocks will sit at the low end [E]; post-layout extracted netlists and power grids at the high end.

Selected AMD flop counts (same source): add20 1.3e5, circuit_1 9.1e5, meg1 5.4e6, circuit_4 5.5e6, scircuit 4.9e7, onetone2 2.3e8, ASIC_680k 1.0e9, Freescale1 1.2e10, fullchip 1.8e12.

### 2.3 Why supernodal solvers do poorly here

Supernodal/multifrontal solvers win by turning groups of columns with identical structure into dense BLAS-3 blocks. Circuit factors have few such groups.

Own measurement [V] (section 12, mean fundamental supernode width over BTF blocks, weighted-matching run): 1.04 to 1.85 on 17 matrices with n up to 12k; typically 0 to 10 % of columns lie in supernodes of width >= 8 (meg1: 29 %). Flops per factor nonzero: 1.4 to 47. A dense kernel has nothing to work on.

Published:
- CKTSO [P: arXiv:2411.14082, 56 circuit matrices, Xeon Gold 6130]: PARDISO produces on average 62 % more fill and 188 % more flops than CKTSO; NICSLU 8.8 % / 40 %. Even given CKTSO's ordering, PARDISO is about 4x slower than CKTSO.
- Basker [P]: on low fill-density circuit matrices a supernodal solver (PMKL) is inefficient against Gilbert-Peierls; on high fill-density ones PMKL wins.
- The exception is large post-layout/mesh problems, where a dense trailing corner of several hundred to several thousand rows forms [P: CKTSO section V], and a hybrid row/supernode kernel set pays off [P: HYLU, arXiv:2509.07690; its 37 test matrices are all n >= 525,825, so its 2.36x-over-PARDISO figure says nothing about our sizes].

## 3. Pipeline overview

```
analyze(pattern, first values):
  0  structural checks (empty row/column)
  1  matching (+ scaling)                  -> row permutation, R, S
  2  BTF (Tarjan SCC)                      -> symmetric block permutation
  3  fill-reducing ordering per block      -> symmetric permutation
factor(values):    Gilbert-Peierls + threshold pivoting + symmetric pruning, per block
refactor(values):  frozen pivots, frozen pattern, check every pivot
solve / solve_transpose, refine, condest
```

Combined form. With `p` (row), `q` (column) and diagonal scalings `R`, `S`:

```
M = (R A S)[p, q]          M[k,l] = R[p[k]] * A[p[k], q[l]] * S[q[l]]
M is block upper triangular; block K = columns bptr[K] .. bptr[K+1]
```

Only diagonal blocks are factorised: `P_K M_KK = L_K U_K`. Entries above the block diagonal (`F`) are used as they are in the solve.

### 3.1 Data layout

```rust
type Idx = u32;                       // n, nnz < 2^32
struct Pattern { n: usize, col_ptr: Vec<Idx>, row_idx: Vec<Idx> }   // sorted, no duplicates
// Simulator stamps into `values: [T]` by precomputed slot index; duplicates are summed at stamp time.

struct Symbolic {
  match_row: Vec<Idx>,                // match_row[j] = original row on the diagonal of column j
  q: Vec<Idx>,                        // q[k] = original column at position k
  p: Vec<Idx>,                        // p[k] = match_row[q[k]]
  bptr: Vec<Idx>,
  r: Vec<f64>, s: Vec<f64>,           // powers of two
  // M's pattern split per column: in-block entries and off-block (F) entries,
  // each with `src` = index into A's value array, so scatter needs no search.
}
struct BlockLu<T> {
  l_ptr, l_row: Vec<Idx>, l_val: Vec<T>,   // unit lower, no diagonal stored; pivotal numbering
  u_ptr, u_col: Vec<Idx>, u_val: Vec<T>,   // strictly upper, per column, ascending
  diag: Vec<T>,
  pinv: Vec<Idx>, prow: Vec<Idx>,          // preordered row <-> pivotal position
}
```

`T` is a trait implemented for `f64`, `Complex64` (AC, noise), and `f32` (experiments). Pivot magnitude for complex: use `|re|+|im|` consistently [E].

**The L and U patterns must never depend on values.** Keep entries that are numerically zero. Keep every entry any analysis mode can stamp (capacitor entries are zero at DC but must be in the pattern), and every node diagonal (for gmin).

## 4. Stage by stage

### 4.0 Structural checks

O(nnz). Any empty row or column in the **pattern** means structurally singular: report the unknown by name (node or branch), do not continue. Empty row = equation with no unknowns; empty column = unknown in no equation.

### 4.1 Matching and scaling

Goal: permutation putting large nonzeros on the diagonal, so that the diagonal-preferred pivoting rarely leaves it.

**Strategy W (maximum product matching, Duff-Koster 2001).** Costs and dual properties [P: as restated in Portase & Ucar, INRIA RR-8977]:

```
a_j  = max_i |a_ij|
c_ij = ln a_j - ln |a_ij|   (>= 0), +inf where a_ij == 0
find perfect matching sigma minimising sum c_{sigma(j), j}, with duals u (rows), v (cols):
  u_i + v_j  = c_ij for matched (i,j);   u_i + v_j <= c_ij otherwise
scaling: R_i = exp(u_i),  S_j = exp(v_j) / a_j
  => matched entries have |R a S| = 1, all others <= 1
```

Algorithm (sparse Dijkstra shortest augmenting path). This exact version was run; it produced max scaled entry 1.000000 and min matched entry 1.000000 on all 17 test matrices [V], which certifies optimality.

```
init: u[i] = min_j c_ij (0 if row has none); v[j] = min_i (c_ij - u[i])
      cheap pass: for each j, take a free row i with c_ij - u[i] - v[j] <= 1e-12, trying i==j first
for each unmatched column j0:
  dist = {}; pred = {}; final = {}; heap = empty        // sparse; reset only touched entries
  j = j0; lsp = 0; best = +inf; end = none
  loop:
    for (i, c) in col j, i not in final:
      d = lsp + max(c - u[i] - v[j], 0)                 // clamp round-off negatives
      if d < dist[i] and d < best:
        dist[i] = d; pred[i] = j
        if row i is free: best = d; end = i
        else heap.push(d, i)
    drop stale heap heads (finalised row, or key > dist)
    if heap empty or heap.top.key >= best: break
    (lsp, i) = heap.pop(); final[i] = lsp; j = column_matched_to(i)
  if end is none: record j0 as unmatched; continue
  for i in final: u[i] += final[i] - best
  augment: i = end; repeat { j = pred[i]; next = row_of[j]; match (i,j); if j==j0 break; i = next }
  v[j0] = 0; for i in final ∪ {end}: j = column_of[i]; v[j] = c_ij - u[i]
```

Edge cases:
- Exact zeros are excluded from W. If W fails on values but a pattern-only maximum transversal (below) succeeds, the matrix is numerically singular at this operating point (or gmin was not loaded): fall back to strategy D and let factorisation name the column. If the pattern transversal also fails, it is structurally singular: report the unmatched columns and the rows not matched to anything.
- Compute W from the values of the first real Newton iteration with gmin loaded, not from an all-zero or initial-guess matrix.
- Non-finite values: reject before matching.

**Strategy D (diagonal-preferred transversal).** Start with `sigma(j) = j` wherever `a_jj != 0`, then match the remaining columns in two stages. Preserves pattern symmetry where the diagonal is already good.

1. *Ends first* (Karp and Sipser, FOCS 1981 [M]). An unknown `i` without a diagonal and an unknown `k` with nonzero `a_ik` and `a_ki` can take each other's row. Pair those with a single choice left, until none has. Voltage sources that form no loop are the branches of a forest, and on a forest this alone finds everything, in time O(nnz log(column length)).
2. *Hopcroft-Karp* (SIAM J. Comput. 2, 1973 [M]) for what remains, O(nnz sqrt(n)) at worst.

The depth-first search from one column after another that was here before walks along a chain of sources from each source anew: O(n^2). Hopcroft-Karp alone cures ordered chains, but needs about sqrt(n) rounds when the chain is numbered at random (197 rounds for 100,000 sources) [V]. Time of the whole analysis for chains of voltage sources with a load at each node, pattern only (`examples/chains.rs`, M3 Max, load average 12 to 17) [V]:

| Sources, ground at the first node | before | now |
|---|---|---|
| 1,000, nodes numbered first | 3.2 ms | 0.08 ms |
| 10,000 | 367 ms | 0.82 ms |
| 40,000 | 5,934 ms | 3.2 ms |
| 100,000 | not measured | 8.0 ms |
| 40,000, numbered at random | 25 ms | 8.3 ms |
| 100,000, numbered at random | not measured | 22 ms |

With values, a chain numbered at random takes 0.4 ms at 1,000 sources, 6.3 ms at 10,000 and 92 ms at 100,000. The entries that the weighted matching looks at grow like n log n (4.2, 6.5 and 8.4 per unknown in one such chain); the time grows somewhat faster, because the accesses are random and the data no longer fit into the cache. The number of entries that strategy D looks at is held to four times those of the matrix by a test.

**Choose by result, not by faith.** Run both, order both (4.3), compare predicted flops, keep the smaller; tie-break to W. Measured (same elimination-graph minimum-degree ordering, threshold 1e-3) [V]:

| Matrix | flops D | flops W | off-diagonal pivots D / W |
|---|---|---|---|
| circuit204 | 627k | 127k | 267 / 19 |
| circuit_1 | 1.57M | 468k | 167 / 0 |
| circuit_2 | 914k | 262k | 241 / 0 |
| circuit_3 | 604k | 151k | 1380 / 44 |
| adder_trans_01 | 139k | 73k | 240 / 0 |
| rajat03 | 10.2M | 8.1M | 150 / 0 |
| meg1 | 851k | **1.32M** | 814 / 0 |

(Flops here count the threshold-pivoted result, so they include what off-diagonal pivots cost.) W is usually much better and occasionally worse, hence the comparison.

**Scaling as built.** Rows and columns are multiplied by powers of two, so no digit changes and the only effect is on which pivots are chosen and what counts as growth. The column factors are the prices of strategy W's matching for the sample values (rounded), whichever strategy the ordering uses. Without a sample they come from the first matrix factored: with factors of 1 instead, good diagonal pivots fell below the threshold and scircuit needed 25 times the operations [V]. Then each row is divided by its largest entry, and each column by its largest entry after that. `factor` fits rows and columns to its values, `refactor` keeps the factors, because changing them would change what the frozen pivots were judged by. It keeps them only while they leave every entry within the range of numbers: if an entry would become infinite, or smaller than 2^-1022, where digits are lost, the matrix is scaled and factored from scratch. A scaled matrix that has lost an entry is another matrix, and the check of 4.9 is made in the scaled matrix: in random systems whose rows and columns were multiplied by other factors between 1e-100 and 1e100 for each factorisation, 4 of 1200 solutions passed it and missed their given equations by up to 0.43, and with factors up to 1e150, 32 of 1200 by up to 0.99 [V]. For the same reason column factors that do this to the very values they are used with are replaced by those of the present values' matching.

Other choices were tried on random circuits graded in rows, columns and both, and on all files of section 11 that are present [V]. Averages of exponents (Curtis and Reid, IMA J. Appl. Math. 10, 1972) are the best on artificially graded matrices, but of 40 real files 5 to 6 could not be solved to rounding with them, because entries that are nearly zero and mean nothing count as much as any other. They are therefore kept for the last resort of 4.9.

A circuit-aware refinement worth doing later [E]: the simulator knows which entries are constants (+/-1 branch entries) and which come from nonlinear devices. Prefer constants when matching, because a pivot that cannot drift never triggers a re-pivot.

### 4.2 Block triangular form

Let `B` be A with rows permuted by the matching (`B[j,:] = A[sigma(j),:]`, zero-free diagonal). Take the directed graph with edge `j -> i` for every `B[i,j]` in the pattern (i.e. exactly the CSC adjacency). Strongly connected components are the diagonal blocks.

With this edge direction, **Tarjan's emission order is already the block upper triangular order** (no reversal). [V: asserted in the test run.] Use Tarjan 1972 with an explicit stack; recursion will overflow on long RC chains.

```
tarjan: index[], low[], onstack[], S (node stack), work = stack of (node, edge cursor)
for s in 0..n unvisited:
  push s
  while work:
    (v, cur) = top
    advance cur: w = next neighbour
      if w unvisited: visit w, push; break
      else if onstack[w]: low[v] = min(low[v], index[w])
    if exhausted:
      pop; parent low = min(parent low, low[v])
      if low[v] == index[v]: pop S down to v -> one block, append in emission order
```

1x1 blocks need no factorisation: just a pivot (check it in refactor like any other). Common in circuits (table above; in my runs up to 3,248 of 3,249 blocks of circuit_2 are singletons [V]).

### 4.3 Fill-reducing ordering

Per block with more than a few columns (skip for size <= 3 [E]), order the pattern of `M_KK + M_KK^T` without the diagonal and apply the permutation symmetrically (keeps the matched diagonal).

Built: AMD (Amestoy, Davis, Duff 1996), our own code in `crates/sumac-sparse/src/ordering.rs`. Outline [M]:

```
quotient graph: variables i (adjacent variables A_i, adjacent elements E_i), elements e (variables L_e)
repeat: pick variable p of minimum approximate degree
  L_p = (A_p ∪ ⋃_{e∈E_p} L_e) \ {p}; p becomes an element; elements in E_p are absorbed
  for i in L_p: drop from A_i what L_p covers; E_i = (E_i \ E_p) ∪ {p}
    d_i = min(n - k, d_i + |L_p \ i|, |A_i \ i| + |L_p \ i| + Σ_{e∈E_i\{p}} |L_e \ L_p|)
  merge indistinguishable variables (supervariables, found by hashing); mass-eliminate
```
Dense rows (degree > about 10*sqrt(n)) are set aside and ordered last [M].

Ordering matters more than any kernel trick. CKTSO [P: ordering report, 111 matrices] gets 32 % fewer flops (geometric mean) than AMD by running several minimum-degree variants (including approximate minimum deficiency) and nested dissection and keeping the best, and 49 % fewer than METIS alone. Per-matrix wins reach 2x to 25x on large ones (memchip 3.6e11 AMD vs 1.4e10 dissection). NICSLU's authors report 30-40 % fewer flops from their variants [S]. Nested dissection loses badly on some (asic_680k: 2.6e11 vs AMD 1.0e9), so it is only ever a candidate.

Design, of which only AMD is built: an `Ordering` trait; candidates AMD and AMF (minimum fill) from the start, nested dissection later (own code or METIS, Apache-2.0 [M]); compare by symbolic flop count. Symbolic count for comparison: column elimination tree on the symmetrised pattern (exact if no off-diagonal pivoting).

Constrained ordering hook (section 7): order columns that change every Newton iteration (nonlinear device terminals) late within a block.

### 4.4 Factorisation: Gilbert-Peierls with threshold pivoting

Gilbert & Peierls 1988 [M]: left-looking, work proportional to flops. Per block, column `k` (block-local, preordered numbering, so "diagonal row" of column k is row k):

```
workspace: x[0..nb] dense, mark[0..nb] (stamp = k)
for k in start .. nb-1:
  // 1. symbolic: reach of pattern(M(:,k)) in the graph of L
  topo = []
  for s in rows of M(:,k):  iterative DFS from s
       children(i) = if pinv[i] == NONE { none } else { L(:,pinv[i])[0 .. plen(pinv[i])] }
       on finishing a node, append it to topo
  reverse topo                                   // now a topological order
  // 2. numeric
  x[topo] = 0; x[rows of M(:,k)] = values        // scaled
  for i in topo with pinv[i] != NONE:
      t = pinv[i]; u = x[i]
      for (r, l) in L(:,t) (ALL entries, not just the pruned prefix): x[r] -= l * u
  // 3. pivot
  (amax, imax) = max |x[i]| over i in topo with pinv[i] == NONE
  if no candidate or amax == 0 or not finite(amax): return Singular { block, k, q[..] }
  d = k
  piv = if pinv[d] == NONE && d in topo && x[d] != 0 && |x[d]| >= tau * amax { d } else { imax }
  // 4. store
  U(:,k) = sorted [(pinv[i], x[i]) for i in topo if pinv[i] != NONE]   // ascending is topological
  diag[k] = x[piv]; pinv[piv] = k; prow[k] = piv
  L(:,k) = [(i, x[i]/x[piv]) for i in topo if pinv[i] == NONE]          // keep zeros
  // 5. symmetric pruning (Eisenstat & Liu 1992)
  for t in U(:,k) pattern, t not yet pruned:
      if row piv occurs in L(:,t):
          stably partition L(:,t) (indices AND values) so rows with pinv != NONE come first
          plen[t] = count of those; pruned_by[t] = k
after the loop: renumber all L row indices r -> pinv[r]
```

Constants:
- `tau` (relative pivot threshold) = **1e-3**, diagonal preferred. Same as KLU [P: KLU User Guide], SPICE `pivrel` [V: ngspice `spicelib/analysis/cktntask.c:124`], CKTSO [V: `ug.pdf`, iparm[1]=1000 millionths]. Expose it; retry with 0.1 then 1.0 when refinement fails.
- Absolute threshold: SPICE `pivtol` = 1e-13 [V: `cktntask.c:123`]. After scaling, an absolute number means something else. Fail only on exact zero/non-finite; warn below `1e-13 * max|M(:,k)|` [E].

Symmetric pruning changes no pattern, only the DFS cost. Measured DFS edge visits, unpruned vs pruned, identical L/U pattern asserted [V]: rajat03 5.03M vs 180k (28x), circuit_1 776k vs 67k (12x), meg1 414k vs 55k (7.6x).

Memory: grow L/U in chunked arenas; initial estimate `4*nnz(M_block) + nb` [E]. Never fail for memory without retrying larger.

Parallel first factorisation: independent BTF blocks can be factorised concurrently (trivial). Within a block, factorisation with pivoting scales badly (about 2x at 8 to 16 threads for NICSLU [P: CKTSO section II citing its ref. 18]); do not bother.

### 4.5 Singular matrices and zero diagonals: decision table

| Situation | Example | Detected where | Action |
|---|---|---|---|
| Empty row/column in pattern | floating, unconnected unknown | 4.0 | error with names |
| No perfect matching on pattern | two ideal voltage sources in parallel (both rows contain only the same node) | 4.1 | structurally singular; error lists unmatched unknowns |
| Zero diagonal, structurally fine | voltage source, inductor at DC | 4.1 matching | permuted away; not an error |
| Numerically singular | loop of V sources/inductors at DC; node with only capacitors at DC and no gmin | 4.4 (no nonzero pivot) | report `q[k]`; simulator may add gmin / step and retry |
| Zero pivot in refactor | device switched off | 4.6 | re-pivot (resume) |
| NaN/Inf in values | model evaluation failure | scatter / pivot check | error distinct from "singular"; simulator cuts the step |

Pivot checks must be written so NaN fails: `if !(a.abs() >= thresh && a.abs() > 0.0 && a.is_finite())`.

Do **not** silently perturb tiny pivots in the default path (static pivoting with perturbation is what HYLU/PARDISO do; they need refinement to recover, and CKTSO's authors report wrong answers from supernode-restricted pivoting on some circuits [P: CKTSO results document]).

### 4.6 Refactorisation (frozen pivots)

The hot path. No DFS, no allocation.

```
for each block, k in 0..nb:
  for (slot, src, f) in scatter(k): x[slot] += values[src] * f      // slot = pinv[row], f = R*S
  for q, t in U(:,k) (ascending):
      u = x[t]; x[t] = 0; u_val[q] = u
      for (r, l) in L(:,t): x[r] -= l * u
  d = x[k]; x[k] = 0
  lmax = 0; for r in L(:,k): lmax = max(lmax, |x[r]|)
  if !(finite(d) && d != 0 && |d| >= tau_r * max(lmax, |d|)): return PivotFailed { block, k }   // zero x first
  diag[k] = d
  for q, r in L(:,k): l_val[q] = x[r] / d; x[r] = 0
also copy the off-block entries F into their (scaled) value array
```

Invariant: `x` is all zero between columns (assert in debug builds [V: held in the test run]).

**The check is not optional.** ngspice with KLU refactorises and only falls back when KLU reports singular [V: `maths/ni/niiter.c` around line 173, `maths/KLU/klusmp.c` around line 591]; no growth check is called. In my test, random ±10 % perturbation of all entries followed by frozen-pivot refactorisation gave a largest multiplier of 7e13 on oscil_dcop_01 and 7e29 to 7e33 on fpga_dcop_01 [V]. (Perturbing constant entries independently is harsher than real Newton iterates, but it shows the failure mode.)

**Hysteresis.** `tau_r` must be looser than `tau`. In the same test the post-perturbation multipliers on many matrices sat just around 1e3 = 1/tau (3.3e3, 4.0e3, 8.1e3, 1.7e4) [V]; with `tau_r = tau` these would re-pivot constantly. Start with `tau_r = 1e-5` for "re-pivot now" and count multipliers above 1e3 as a quality warning that enables refinement [E: tune on real transient runs].

**Resume instead of restart.** Left-looking column `k` depends only on columns `< k`, so on failure at `k`:
1. keep `L, U, diag, prow` for columns `< k` of that block, and all earlier blocks;
2. clear `pinv` for `prow[t], t >= k`; reset `plen` for every column with `pruned_by >= k`;
3. convert kept L indices back to preordered row numbers;
4. run 4.4 from column `k` (new patterns from here on), then rebuild schedules/compiled streams.

This is the column analogue of CKTSO's fast factorisation, which re-pivots only the affected tail and loses only about 20 % of its speedup even with 10 % of runs re-pivoting [P].

**What the check does not promise.** It bounds growth, not error: a refactorisation may still be less accurate than a fresh one. That is noticed when a solution is checked (4.9), and leads to new pivots.

### 4.7 Pivot growth and condition

```
reciprocal pivot growth  rg = min_k ( max_i |M_KK(i,k)| / max_i |U(i,k)| ),  U including diag     // KLU guide definition [P]
cheap rcond              rc = min_k |diag[k]| / max_k |diag[k]|                                    // [P: KLU guide], very crude
```

1-norm condition estimate (Hager 1984, Higham 1988 [M]); costs a few solves and transposed solves:

```
x = [1/n; n]; est = 0
repeat at most 5 times:
  y = solve(x); g = ||y||_1; if g <= est: break; est = g
  z = solve_transpose(sign(y))                     // sign(0) = +1
  j = argmax |z_j|;  if |z_j| <= z·x: break
  x = e_j
kappa1 ≈ ||A||_1 * est
```
For complex use `y_i/|y_i|` and the conjugate transpose.

Use: `rg` is computed during refactor at negligible cost if the column maxima are tracked. If `rg < 1e-10` [E] re-factorise with pivoting. `rc`/`kappa1` only for diagnostics and on Newton failure.

### 4.8 Solve and transposed solve

```
solve A x = b:
  c[k] = R[p[k]] * b[p[k]]                                  // preordered row numbering
  for K = last block down to first:
     w[i] = c[start_K + prow[i]]                            // pivot permutation
     forward with L_K (unit), then backward with U_K, column-oriented
     y[start_K + ..] = w
     for k in block K: for (i, f) in F(:,k): c[i] -= f * y[k]     // i is in an earlier block
  x[q[k]] = S[q[k]] * y[k]

solve A^T x = b   (needed for noise, sensitivity, condest):
  d[k] = S[q[k]] * b[q[k]]
  for K = first block to last:
     for k in block K: d[k] -= Σ_(i,f)∈F(:,k) f * w[i]     // w from earlier blocks
     solve U_K^T z = d_K (forward, dot products), then L_K^T t = z (backward)
     w[start_K + prow[i]] = t[i]
  x[p[k]] = R[p[k]] * w[k]
```
F row indices stay in preordered numbering, so a pivot change never relabels F.

Multiple right-hand sides: interleave `nrhs` values per row, unrolled for 2 and 4.

### 4.9 The accuracy of solutions

**Contract.** `solve` and `solve_transpose` return either an `x` with

```
omega = max_i |b - A x|_i / (|A| |x| + |b|)_i  <=  256 * 2^-53  (2.8e-14)
```

or `Accuracy::Poor` with the row where the ratio is largest, and something that is not a number in `x`. This is the same after a fresh factorisation and after a refactorisation. `omega` is the componentwise backward error (Oettli and Prager, Numer. Math. 6, 1964 [M]; Skeel, Math. Comp. 35, 1980 [M]). It does not change when rows or columns are multiplied by anything. For complex numbers `|z|` is `|re| + |im|`; measured with moduli the limit is 512 * 2^-53, and 256 would be false [V: good equations at 466].

A good solution is also finite. One with an unknown that leaves the range when its scaling is taken back is refused, without a factorisation, since no pivots would help; so is one with an equation whose terms add up, after scaling, to more than the largest number.

The limit is weaker only where the numbers end, and nowhere is an equation exempt from the check:

- An equation whose terms and right-hand side add up, after scaling, to less than 2^-960 (1e-289) is computed again with everything 2^600 times larger. It may miss by a further 129 smallest numbers (2^-1074, 4.9e-324) for each unit of the sum of its scaled entries, which is what the unknowns, being multiples of that number, cannot resolve, and by half of one if the scaling has rounded its right-hand side.
- An unknown below 2^-1022 (2.2e-308) once its scaling is taken back is off by up to half the smallest number, the whole of it if complex, and every equation with that unknown sees it.

[V: right-hand sides of rajat19 and circuit204 multiplied by 2^-960 and 2^-1000 used to come back as good with an `omega` of 1550 and 674 units of 2^-53; now they are refined like any other and are at 0.7 and 0.9. A system of 5 unknowns that had shrunk under its kept scaling was called good with two unknowns off by 11 % and 9 %; now it is factored anew and is at 4. A ring oscillator beside a part that nothing drives, which decays into numbers below 1e-308, takes 25137 solves and no factorisation from scratch.]

In random systems made to sit at the ends of the range, judged in exact arithmetic, none of the solutions called good breaks this; with the rules before, of 365428 called good 3127 did, and 10635 more were not finite [V: 60000 systems of 2 to 9 unknowns, half of them complex].

**Entries that the scaling rounds.** A scaled entry below 2^-1022 has lost digits, and the scaled matrix is then another one than that given. While the scaling does that to any entry, the values are kept as they were given, for new factors to start from; and what the rounded entries can hide, one smallest number (8 if complex) for each times the largest scaled unknown, counts as missing from every equation. If that is too much for an equation, the solution is not good, and the steps below find another scaling or refuse it.

**Why 256.** The check has rounding errors itself, and the limit is what it can prove. In units of 2^-53 of the size of an equation:

| what | real | complex |
|---|---|---|
| error of the quick sum of an equation, in pieces of 32 terms, at most | 32 | 64 |
| the quick test passes up to | 220 | 180 |
| an equation that fails it is summed again with twice the digits and passes up to | 253 | 246 |
| limit | 256 | 256 |

A piece is a chain of fused operations, one per term, two for each part of a complex one. The sums of the pieces are added together with the rounding error of each addition, so that the length of an equation does not matter: a supply rail with a million devices is measured correctly. (With pieces of 256 terms, as before, a long equation could miss by about 500 and pass.) The few units between the last two rows are for rounding in the test itself and in entries rounded up to 2^-1022. A smaller limit would refine solutions that cannot be told from good ones; a larger one gives digits away. These constants hold for fused multiply-add only, which is why every processor must have it ("Processors" in `docs/manual.md`).

**Means**, each tried only if the one before was not enough:

1. Solve, and check every equation of the scaled system: the quick test, and for the equations that fail it the residual with twice the digits. Nearly every solution ends here.
2. Refine: `x += solve(b - A x)`, at most 10 times, until `omega` is within the limit or no longer halves. The residual is computed as if with twice the digits (Ogita, Rump and Oishi, SIAM J. Sci. Comput. 26, 2005 [M]). With an ordinary residual some solutions stalled at 1e-13 to 1e-12 although a good one existed [V].
3. Set to zero the unknowns smaller than the limit times the largest unknown: first all of them at once; if that solution is not good, because one of them is a small number that an equation needs, only those in the equations still violated, then the same in the equations that this upsets, at most 10 times. An unknown that is zero in the exact solution is computed as a rounding error, and an equation that holds only such unknowns is then missed by about as much as its terms, however small they are; refinement leaves smaller errors of the same kind (1e-33 instead of 1e-17, and `omega` still 0.33 in a system of three unknowns). The result has to pass the check of step 1 like any other solution, which it does not if one of those unknowns was a small number that an equation needs. Without this step 0.3 to 3 % of random systems of whole numbers with mostly zero solutions were refused; in the engine 10 of 600 AC analyses of random networks of transconductors failed with "a number ... is too large or undefined", and 12 of 600 operating points took 16 evaluations instead of 2 because a healthy matrix was reported as singular [V]. If the solution is still not good, one more correction is made as in step 2, whatever it does to `omega`, and its result has to pass step 1 as it is or after this step, and to be finite when the scaling is taken back; otherwise the solution before it stands. A correction can be right and still raise `omega`: it shrinks what is left of the zero unknowns, an equation that holds nothing else is then missed by as large a part of its smaller terms as before, and step 2 undoes it. What the solution before it leaves of those unknowns can be more than the limit times the largest unknown, which is not taken for zero. Without this correction, 28 of 400 solutions with one unknown 1 and all others zero in networks of resistors over twelve decades were refused after 68 factorisations from scratch, and none with it; on the 45 files, 41 of 2340 solutions were refused, all for right-hand sides that are a column of the matrix, the sums of its columns or one to three entries, and 4 are with it; 23 factorisations from scratch were made for a poor solution instead of 77 [V]. Open point 14 is about those 4.
4. Factor from scratch as `factor` does.
5. Factor from scratch scaled by averages (4.1), always taking the largest pivot.
6. The same scaled by a weighted matching of the present values.

A right-hand side that is not a number is refused after step 2: no pivots make a solution of it.

**Back to the usual pivots.** Pivots of steps 5 and 6 can be much dearer than those of `factor`: 317 times the operations on scircuit [V]. They stay in use while solutions need them, but `refactor` adds up the operations they cost beyond the usual ones, and when that reaches the price of a factorisation from scratch, taken as 32 refactorisations with the usual pivots [V: 7.8 to 44.7 on the 45 files, 30.8 in the geometric mean], it chooses the usual ones again. Pivots that have cost nothing beyond the usual ones are kept, however long they are in use. If a solution then calls for a rescue again, the next return waits twice as long, so that a circuit that needs the dear pivots pays ever more rarely for finding out [V: scircuit returns at the first refactorisation; in a system where the usual pivots take 1261 operations and the others 1278, after 2374 refactorisations, then 4780, 9591, 19214].

**What is reported.** `Lu::corrections` counts the solutions refined and the factorisations made because a solution was poor. `Lu::work` counts everything: factorisations from scratch by cause (asked for, scaling outgrown, pivots worn out, poor solution, return to the usual pivots), refactorisations with all pivots kept and with some replaced, solutions checked, refined and refused, and the returns that have lasted so far. `Lu::stats` has the entries of the present factors and the operations of a refactorisation. The statistics of an analysis have two of these counts: `refined`, the solutions refined, and `renewed`, the factorisations made because a solution was poor.

**Measured** [V]. All 45 matrix files present are solved, with and without a sample, within the limit with at most one refinement and no new factorisation; circuit_4, circuit204, meg1, rajat19 and transient need the refinement; without a sample, circuit_3, rajat27 and the oscil_dcop files do as well. Of 360 solves, plain and transposed, 66 are refined, and the largest exact `omega` is 173 units of 2^-53. In the test families (`tests/fuzz.rs`, `tests/sequences.rs`, `tests/scaling.rs`) every refused matrix has a condition number above 1e15 after scaling, so it cannot be told from a singular one. Before, the largest `omega` in the same tests was above 1e-5 without a word.

**Cost** [V]. The check adds about one pass over the matrix to each solve. That makes a solve alone take about twice as long, and a refactorisation together with one solve 30 to 70 % longer for matrices with few operations per entry, 7 % for `transient`. Shortest times of 5 interleaved runs of the benchmark, one thread, load average 10 to 13: transients of more than 10 ms lose 0.6 to 3.7 %, adder_10000 1.4 % (2.6 % by the median), transients of 2 to 5 ms 2.9 to 4.7 %, and operating points and AC analyses of about 1 ms up to 14 %, which is 0.13 ms. `solve_unchecked` skips the check, for callers that measure the residual themselves. The transient analysis is such a caller, because it accepts a point only when the devices, evaluated there, balance. An experiment that used it there cut the loss to at most 1.2 % in 8 of 9 cases (medians of 7 runs). The present form of the check costs what the one before did: over the 45 files a solve takes 1.0 % longer in the geometric mean (files between -4.5 and +5.7 %) and a refactorisation with a solve 0.3 %, and the 16 runs of the benchmark take 0.5 % longer, from -1.0 to +4.2 %, the latter for an operating point of 0.5 ms (shortest of 7 to 9 alternating runs, load average 6 to 10).

What others do, from memory of their documentation: KLU scales rows by default (sum or largest entry), offers condition and growth estimates, and does not refine [M: KLU User Guide]. UMFPACK scales rows by their sums and refines up to two steps, guided by the same componentwise error [M: UMFPACK User Guide]. SuperLU equilibrates rows and columns and refines on the same measure in its expert driver [M: SuperLU Users' Guide].

**Simulator contract (important).** Newton should solve `J dx = -f(x)` with `f` the true f64 device residual. Then an inexact factor affects the convergence rate only, never the converged solution (inexact Newton, Dembo-Eisenstat-Steihaug 1982 [M]). That permits skipping refinement inside Newton, reusing stale factors (chord iterations), and lower-precision factors. SPICE's traditional form `J x_new = J x - f` loses this.

## 5. Parallelism inside one matrix

### 5.1 What has been published

| Solver | Idea | Result (all [P] unless tagged) |
|---|---|---|
| NICSLU (Chen, Wang, Yang, TCAD 32(2) 2013) | left-looking columns on a dependency graph; levels near the leaves in "cluster" (bulk) mode, narrow tail in "pipeline" mode; re-factor scheduled by the exact graph from U, factor-with-pivoting by the elimination tree | sequential about 2-3x KLU, parallel about 10x KLU [S, project page claim]; factor with pivoting only about 2x at 8-16 threads; chooses serial vs parallel by flops/nnz(L+U-I) [S] |
| Basker (Booth et al., IPDPS 2016; Parallel Computing 68, 2017) | BTF, then nested dissection 2-D blocks, parallel Gilbert-Peierls | geomean 5.91x over KLU on 16 cores, 7.4x on 32-core Xeon Phi; up to 30x over PMKL on low fill; poor on high fill. Replacing fork-join barriers with point-to-point flags cut sync from 11 % to 2.3 % of runtime (G2_circuit, 8 cores) |
| CKTSO (Chen, TCAD 44(5) 2025; arXiv:2411.14082) | row-wise; pivot-checked "fast factorisation"; cluster mode while a level has >= 2*threads rows, then pipeline; best-of orderings | fast factorisation speedup 1.27x / 2.23x / 3.5x / 4.86x at 2/4/8/16 threads (mean of 56); 5.9x over NICSLU and 11.9x over PARDISO at 16 threads; triangular solve only 1.2x / 1.63x / 2.04x / 2.3x; in a SPICE simulator, OP analysis 2.38x over NICSLU. Vendor README: >3x KLU sequential, >25x at 16 threads |
| HYLU (Chen, arXiv:2509.07690) | row-row, sup-row and sup-sup kernels chosen per matrix; same dual-mode schedule | vs PARDISO, 16 threads, large matrices only: numeric 2.36x (one-shot), 2.90x (repeated) |
| SubtreeLU (IEEE Xplore 11240789) | subtree-based scheduling to cut synchronisation | [S] only; no numbers obtained |

At what size does it pay? No paper read gives a clean threshold. CKTSO states scalability tracks arithmetic density (flops/nnz(LU)) and it silently drops to one thread for small/sparse matrices [V: `ug.pdf`, iparm[9]]. Our rule [E], to be replaced by a calibration micro-benchmark:

```
use threads for one matrix only if predicted_flops >= 5e6 && predicted_flops / nnz_lu >= 20
use min(6, P-cores) first (one L2 cluster), then 12; never schedule E-cores into the same barrier
```
Reasoning: a sparse scalar MAC stream runs at roughly 1 GFLOP/s order of magnitude, so 5e6 flops is a few ms; hundreds of levels times a microsecond-scale barrier is a few hundred microseconds. Below that, parallelise over instances, sweeps or device evaluation instead. The test matrices of section 12 had flops/nnz of 1.4 to 47, median single digits [V].

### 5.2 The dependency graph

For left-looking refactorisation, column `k` needs column `t` iff `U(t,k) != 0` (`t < k`). `level[k] = 1 + max level[t]` over U(:,k), 0-based roots. This is exact for fixed pivots and recomputed only after re-pivoting. Measured level counts are large relative to the work (rajat03: 7,602 columns, 315-368 levels; circuit_1: 68-163) [V], which is why a barrier per level everywhere is wrong.

### 5.3 Implementation

```
bulk phase:     levels in order while width(level) >= 2 * nthreads; static split of each level by
                cumulative flops; one barrier per level (merge consecutive levels into one region).
pipeline phase: remaining columns in (level, index) order; threads claim with fetch_add.

done: [AtomicU32]   // done[k] == generation means computed in this refactorisation; no per-run reset
fail_at: AtomicU32  // initially MAX

worker(k):
  if k >= fail_at.load(): skip
  scatter
  for t in U(:,k) ascending:
      while done[t].load(Acquire) != gen:
          if k >= fail_at.load(Relaxed): zero x; abandon k
          spin_loop()
      apply column t
  check pivot; on failure fail_at.fetch_min(k); zero x; abandon
  store L(:,k), diag[k];  done[k].store(gen, Release)
```
Why this is correct: a column `k < fail_at` depends only on columns `< k`, all of which are still computed. After the join, every column `< fail_at` is valid, so 4.6 "resume" starts at `fail_at`. No deadlock: claim order is topological and every wait re-checks `fail_at`.

Properties worth testing: results are **bitwise identical for any thread count**, because each column applies its updates in the same order.

Each thread needs its own dense `x` (nb values). Keep per-thread data 128-byte aligned (M-series cache line [V]).

### 5.4 Synchronisation on Apple silicon

- macOS does not offer core affinity on arm64: `THREAD_AFFINITY_POLICY` returns `KERN_NOT_SUPPORTED` [S: developer forum 703361 and XNU source excerpt]. Do not design around pinning.
- Set worker QoS to user-interactive so they stay on P-cores [E].
- Keep a persistent pool; spin for a bounded time, then park. `os_sync_wait_on_address` exists from macOS 14.4 [V: SDK header]; `std::thread::park` is the portable fallback.
- rayon (MIT/Apache) is fine for coarse parallelism (instances, blocks, device loading); its work stealing and wake-up are not designed for microsecond-scale level barriers [E]. Write a small static fork-join with spin barriers for the refactor kernel. `chili` and `forte` (both MIT/Apache) target low-overhead fork-join [V: crates.io]; neither was evaluated.
- **Not determined:** actual M3 Max intra/inter-cluster atomic latency and barrier cost. No text figures found. Measure on an idle machine before fixing the thresholds in 5.1 (ping-pong on one cache line; spin barrier at 2, 6, 12 threads).

### 5.5 Parallel triangular solves

Each nonzero takes part in exactly one MAC, so the solve is memory-bound and fine-grained. CKTSO reaches only 2.3x at 16 threads with an elaborate partitioning (bulk levels, then rectangular slices and sequential triangles), and partitions at all only when a dense corner holds >= 70 % of nnz(L) **and** >= 300,000 nonzeros [P]. **Keep the solve sequential.** Parallelise only across independent right-hand sides or instances.

## 6. Small-matrix tricks: compiled update streams

Gilbert-Peierls refactorisation spends much of its time on indirect addressing and dense-workspace gather/scatter. For a fixed pattern and pivot order every address is known. Precompute it.

Format: factor in place in one value array `v` (A scattered in, L and U out), no workspace.

```
scatter:  for e: v[dst[e]] = values[src[e]] * f[e]      (fill slots zeroed)
for each column k in order:
   for each t in U(:,k):                     // group header: u_slot, l_start, len
        u = v[u_slot]
        for m in 0..len:  v[dst[c+m]] -= v[l_start+m] * u      // L(:,t) is contiguous
        c += len
   div group: piv_slot, l_start, len  ->  check pivot, scale
```
Cost: one `u32` per MAC plus one header per group, so about `4 * flops/2` bytes. Level 1 (data-driven loop as above) first; specialise short lengths (1, 2, 3, 4+) with unrolled NEON arms. Level 2 (JIT to AArch64, e.g. Cranelift) only if level 1 profiles show dispatch dominating.

Use when the stream fits in cache: `flops <= ~4e6` (stream <= 8 MB, within one cluster's 16 MB L2) [E]; above that, stay with the dense-workspace kernel.

Evidence:
- Code generation from symbolic analysis: Sympiler reports 3.8x over Eigen and 1.5x over CHOLMOD on Cholesky [S].
- Precomputing index positions for GPU LU (ISLU, ICCAD 2024) is credited with large gains over other GPU solvers (geomean 3.8x to 9.5x); those comparisons also differ in other respects [P].
- We found **no published measurement** of an interpreted or JIT LU stream against KLU on CPU circuit matrices. Expected 1.5x to 3x on refactorisation for blocks under ~1e6 flops [E]. Prototype and measure before committing.

### 6.1 As built: the update of a front

Pivots with the same rows and columns are joined into fronts of up to 32 (`crates/sumac-sparse/src/plan.rs`). Their product L U is subtracted from the rest of the matrix in tiles of 8, 4, 2 or 1 rows by 4, 2 or 1 columns (`plan/kernels.rs`). Every entry of a tile is a chain of `width` fused multiply-subtracts that starts from zero, and is added to its target at the end.

**Rule:** a tile may use any instructions, but each entry goes through the same fused operations in the same order. The factors then have the same bits whatever the form of the loop. A test compares every tile with a plain chain, another runs every tile on blocks that end where memory must not be touched, and an ignored one prints hashes of the factors and solutions of a folder of matrices. The one thing left open is the sign and payload of a result that is not a number: they depend on how the compiler orders operands, differ between builds of the same source, and no such factor passes the pivot check. Tests in `plan.rs` put what is infinite or not a number into pivots, multipliers and entries of U, and expect the elimination to stop there.

Tiles with a form of their own, because their sums did not fit into the registers as the compiler laid them out [V: disassembly]:

| Tile | Processor | Instructions per pass, before | after |
|---|---|---|---|
| 8 by 4, real | ARM64 | 91, no vector operation, 20 loads from and stores to the stack | 24, 16 vector operations |
| 8 by 4, complex, as two of 4 by 4 | ARM64 | 145, 37 loads from and stores to the stack | 2 x 40, 32 vector operations each |
| 8 by 4, real | x86-64 with AVX2 and FMA | 110, no vector operation, 54 touch the stack | 16.5, 8 vector operations |

Effect on an M3 Max, one thread, smallest of 7 or 9 alternating runs [V]: refactorisation of a 10,000-transistor adder with parasitics 2.90 to 1.91 ms, `rajat03` 563 to 395 us, `transient` 22.4 to 11.0 ms, nothing where all pivots are single; the complex matrix of the same adder 5.91 to 5.21 ms. The AVX2 form was run under emulation only, so its speed is not known. That emulation (Rosetta, in Docker on Apple silicon) loses the flags of a shift when MULX follows, which can make a program built for `x86-64-v3` fail in places that have nothing to do with its numbers: build with `-C target-cpu=x86-64-v3 -C target-feature=-bmi2` to try the form there [V].

The complex tile of 4 by 4 takes the same form as each half of 8 by 4. On its own that changes nothing beyond the scatter: the compiler's loop had 54 instructions and did not touch the stack [V]. The complex tile of 8 by 2 is still as the compiler lays it out, with 71 instructions and 8 loads from and stores to the stack [V]. Where no form applies, as on x86-64 without AVX2, the loops are those of the plain code: the same numbers of instructions, multiplications and stack accesses in each [V: disassembly].

Tried and not kept [V]:
- Vector forms of the smaller real tiles: no difference beyond the scatter. Presumably because each has at most 16 chains, which four units with a latency of four cycles serve as fast one by one as in pairs [E].
- Collecting the unknowns to the right of a front once for the backward substitution, and taking 8 or 4 rows side by side. Solves of the large adder took 7 % less time, others 0 to 7 % less, `bcircuit` 2 % more; refactorisation and solve together did not change beyond the scatter.

## 7. Doing less work: partial refactorisation

Most devices in a mixed-signal circuit are latent at any instant, and linear elements never change at a fixed step size.

```
dirty_A = slots whose stamped value changed (the loader knows; do not compare floats afterwards)
for k ascending:
   dirty[k] = any dirty_A in M(:,k) in-block  or  any dirty[t] for t in U(:,k)
recompute only dirty columns (others keep L(:,k), diag[k]); F entries are just copied
```
O(nnz(U)) to decide, exact (bit-identical to a full refactorisation). A change of time step changes every capacitor entry and dirties nearly everything, so the gain is for constant-step stretches, chord iterations and digital-heavy mixed-signal partitions. To maximise it, order frequently changing columns late (constrained minimum degree), accepting somewhat more fill. Apple's Accelerate exposes the same idea as `SparseUpdatePartialRefactor` (macOS 15.5) [V: header]. Gain: unquantified [E]; instrument the fraction of dirty columns early.

## 8. Batched solves: one analysis, many value sets

Monte Carlo, corners, parameter sweeps, noise/AC frequency points share the pattern.

Three tiers, implement in this order:
1. **One instance per thread**, shared immutable `Symbolic` and (optionally) pivot order and L/U patterns, private values. Near-linear scaling until memory bandwidth limits [E]. No new numerics.
2. **SIMD-lane batching** on one core: layout `v[slot*W + lane]`, W = 2, 4 or 8 (NEON is 2 x f64 per register; W=4 or 8 amortises the index stream over more data) [E]. The index stream of section 6 is loaded once for W instances. Expected 2x to 4x per core over tier 1 for stream-friendly sizes [E].
3. **GPU batch** (Linux/Nvidia first), section 9.

Shared pivot order rules: choose pivots on the nominal corner; check per lane (`tau_r`); collect failed lanes and redo each as a scalar resume (4.6) with its own `BlockLu`. A lane must never force others to re-pivot. Instances in transient have independent time steps; batching lock-steps them (worst Newton count and smallest step), so prefer tier 1 for transient and tier 2 for DC/AC/noise sweeps [E].

AC analysis is the easiest batch: same pattern, complex values, one per frequency.

## 9. GPU refactorisation

### 9.1 What it takes

CPU does analysis and the first pivoted factorisation; GPU only refactorises and solves: level schedule, flattened index maps, all factors resident on device, a fallback to CPU when a pivot check fails.

- Level scheduling of columns (and sub-columns in right-looking form). Level widths are very uneven: many wide levels first, a long narrow tail; good kernels switch mode per level.
- GLU 1.0-3.0 use a hybrid right-looking update; that introduces a read/write hazard ("double-U" dependency) beyond the U pattern which must be added to the schedule. GLU3.0's relaxed rule: column k depends on i if (`U(i,k) != 0` and L(:,i) non-empty) or `L(k,i) != 0` [P: arXiv:1908.00204, Algorithm 4].

### 9.2 When it wins

| Work | Result [P] |
|---|---|
| Ren, Chen et al., DAC 2012 | wins only above about 200M flops; 7.9x over 1 CPU core, 1.49x over 8 cores on such matrices [S] |
| GLU3.0 (Peng, Tan), **single precision**, GTX Titan X | geomean 2.81x over NICSLU with 32 threads; 0.98x to 1.02x on two of 15 matrices |
| ISLU (Niu et al., ICCAD 2024), A800 | 49 circuit matrices: geomean 5.4x over KLU (arithmetic 82x), 4.75x over PARDISO 16t, 8.5x over GLU3.0 |
| "A GPU Sparse LU Solver for Small Sparse Matrices", arXiv:2612.34057 (power-flow Jacobians, RTX 3090) | cuDSS reaches 4.9 % of the DRAM-bandwidth bound even at batch 1024; their multifrontal solver 13.4x faster factorisation, 9.1x solve than cuDSS at batch 256; faster than cuDSS on 27 of 30 general matrices in FP64 (geomean 1.72x) |
| CKTSO-GPU | refactor/solve acceleration for "slightly dense" circuit matrices only [V: README] |

Reading: for a single small circuit matrix, the GPU loses to a good CPU kernel. It wins for large dense-ish factorisations, or for large batches. cuDSS offers uniform batching [S] and is closed source.

### 9.3 Apple GPUs and mixed precision

Metal Shading Language has no `double` (PyTorch documents this as a Metal limitation: https://docs.pytorch.org/docs/2.15/notes/mps.html [S]). So on the Mac a GPU can only factor in f32 (or slow emulated double-double, not recommended), with f64 refinement on CPU.

Theory [S/M: Carson & Higham]: LU refinement converges when `kappa(A) * u_f < 1`, i.e. kappa below roughly 1e7 for f32; GMRES-based refinement extends to about 1e8 or more. I found **no published study of f32-factor/f64-refine for SPICE matrices**.

So I measured it [V] (section 12; weighted matching and scaling; all arithmetic in the factorisation and triangular solves rounded to f32; residual in f64; stop at omega <= 4 eps):

- 14 of 17 circuit matrices: converged to omega about 1e-16 in 2 to 4 steps.
- oscil_dcop_01 (unscaled condition number 5.9e12): stalled at omega 2.3e-9.
- fpga_dcop_01 (condition 1.8e17): no useful solution (f64 also has no correct digits in x).
- rajat19 (condition 1.1e10): failed completely under weighted matching (omega 1.0), but converged in 11 steps under row-max scaling.

(Condition numbers from the matrices' pages on sparse.tamu.edu [V]; they are for the unscaled matrix.) rajat19 and oscil are warnings that f32 failure is not reliably predicted. Conclusion: f32 factors are usable as an optimistic path with a mandatory convergence monitor and f64 fallback, never as the only path. In residual-form Newton, one refinement step or none may suffice; that needs testing on real transients.

Recommendation: **no Metal work in the first releases.** The M3 Max CPU has the f64, and our matrices are small. Revisit for huge batched sweeps.

## 10. Rust crates and Apple Accelerate

Versions and licences from the crates.io API on 2026-12-22 [V]:

| Crate | Licence | Use for us |
|---|---|---|
| faer 0.24.4 | MIT | has sparse LU: supernodal and simplicial (`src/sparse/linalg/lu.rs`), AMD, COLAMD. No BTF, matching, pruning or frozen-pivot refactor found in that file [V: source search]. Use as a test oracle, dense kernels later, AMD now |
| amd 0.2.2 / colamd 0.1.0 | BSD-3-Clause | ordering ports; AMD usable directly |
| rslab (GitHub milanofthe/rslab) | MIT | pure-Rust, has a "KLU path": transversal, Tarjan, per-block AMD, Gilbert-Peierls, refactor; its README gives a refactorisation 2.03 times as fast as KLU's on 13 circuit matrices. Not used and not measured here |
| rlu 0.7.0 | BSD-3-Clause | small Gilbert-Peierls LU; reference only |
| rsparse 1.2.1 | MIT | CSparse-style direct solvers |
| klu-rs, klu_sys | Apache-2.0 bindings | link LGPL KLU: dev-dependency for benchmarks only, never in the shipped kernel |
| russell_sparse 6.1.0 | MIT | wrapper over C solvers |
| rayon 1.12, chili 0.2.1, forte 1.0.0-beta.2, paralight 0.0.13 | MIT/Apache | threading, see 5.4 |
| wide 1.8, pulp 0.22 | Zlib/Apache/MIT, MIT | portable SIMD |
| objc2-metal 0.3.2, wgpu | permissive | later, if ever |

**Apple Accelerate does have sparse LU**: `SparseFactorizationLU`, `...LUUnpivoted`, `...LUSPP` (pivoting within supernodes), `...LUTPP` (threshold partial pivoting), available from **macOS 15.5** (iOS 18.5); default `LU` is currently TPP. `SparseRefactor` and partial refactor exist; Hungarian (weighted matching) scaling needs macOS 26.0 [V: `Accelerate.framework/.../vecLib/.../Headers/Sparse/Solve.h` lines 1187-1297 in the installed SDK]. It is closed source, macOS only, with no BTF mentioned and no control over our schedules. It could serve as a second oracle and baseline on a Mac. Its performance on circuit matrices was not determined.

## 11. Benchmark matrices

SuiteSparse Matrix Collection, licence CC-BY 4.0 (cite Davis & Hu 2011) [V: sparse.tamu.edu/about]. Download `https://sparse.tamu.edu/MM/<Group>/<name>.tar.gz`. Sizes from `files/ssstats.csv` [V].

| Tier | Group/name (n, nnz) |
|---|---|
| Unit/CI (< 5k) | Rajat/rajat11 (135, 665); Sandia/oscil_dcop_01..57 (430, 1,544); YZhou/circuit204 (1,020, 5,883); Rajat/rajat19 (1,157, 3,699); Sandia/fpga_dcop_01..51, fpga_trans_01..02 (1,220, ~5.9k-7.4k); Sandia/adder_dcop_01..69 (1,813, ~11k); Rajat/rajat12 (1,879, 12,818); Hamm/add20 (2,395, 13,151); Bomhof/circuit_1 (2,624, 35,823); Grund/meg1 (2,904, 58,142); Bomhof/circuit_2 (4,510, 21,199); Hamm/add32 (4,960, 19,848) |
| Small (5k-50k) | Grund/meg4 (5,860, 25,258); Rajat/rajat03 (7,602, 32,653); Bomhof/circuit_3 (12,127, 48,137); Hamm/memplus (17,758, 99,147); Rajat/rajat27 (20,640, 97,353); Sandia/mult_dcop_01..03 (25,187, 193k); ATandT/onetone1, onetone2 (36,057, 336k / 223k, RF); Rajat/rajat15 (37,261, 444k); IBM_EDA/ckt11752_tr_0 (49,702, 333k) |
| Medium (50k-500k) | Hamm/bcircuit (68,902, 376k); Bomhof/circuit_4 (80,209, 308k); Sandia/ASIC_100ks (99,190, 579k); Hamm/hcircuit (105,676, 513k); IBM_EDA/trans4, dc1 (116,835, ~750k); Hamm/scircuit (170,998, 959k); Freescale/transient (178,866, 961k); Rajat/Raj1 (263,743, 1.30M); Sandia/ASIC_320ks (321,671, 1.32M) |
| Large | Sandia/ASIC_680ks (682,712, 1.69M); Freescale/memchip (2.71M, 13.3M); Freescale/Freescale1 (3.43M, 17.1M); Freescale/circuit5M (5.56M, 59.5M); mesh-like: AMD/G2_circuit (150,102, 727k), G3_circuit (1.59M, 7.66M) |

The numbered Sandia families are **matrix sequences with one pattern** (check per family; some differ slightly in nnz): exactly the refactorisation and re-pivot test.

Also needed [E]: our own dumps. Add a hook that writes every Jacobian of SKY130 ADC, PLL, charge-pump and buck transients from ngspice or Xyce. Public sets are old and contain no switched-capacitor or switching-converter sequences that I know of.

Metrics per matrix: analyse, factor, refactor, solve times; nnz(L+U); flops; number of resumes; omega; all against KLU and Sparse 1.3 (and CKTSO on x86 Linux).

## 12. Experiment behind the [V] numbers

Throwaway pure-Python implementation of sections 4.1, 4.2, 4.4, 4.6, 4.8, 4.9 (ordering: exact elimination-graph minimum degree, not AMD; refinement cap 12), which is not in the repository. 17 matrices: oscil_dcop_01, circuit204, fpga_dcop_01, fpga_trans_01, adder_dcop_01, adder_trans_01, rajat03, rajat04, rajat12, rajat19, add20, add32, circuit_1, circuit_2, circuit_3, meg1, meg4; random solution in [-1,1]; `tau = 1e-3`. It checks block upper triangularity, pattern equality with and without pruning, and a clean workspace after refactorisation. It measures no performance, and does not exercise 4.6 resume, 4.7 or section 5.

## 13. Recommended design, in priority order

| P | Work item | Expected gain | Basis |
|---|---|---|---|
| 0 | Correct sequential solver: 4.0-4.9, real + complex, BTF, AMD, strategy D and W, pruning, checked refactor with resume, transpose solve, refinement, condest; fuzz against dense LU, faer and Accelerate | parity target: within 1.5x of KLU | [E] |
| 1 | Residual-form Newton contract; factor reuse in the simulator | robustness; fewer refactorisations | [E] |
| 2 | Choose pre-pivot strategy and ordering by predicted flops; add AMF, later nested dissection | W vs D: 1.9x to 5x fewer flops on 5 of 17, 1.5x more on meg1 [V]; further 32 % geomean from best-of orderings [P: CKTSO] | |
| 3 | Instance-level parallelism for corners/Monte Carlo/sweeps | near-linear in P-cores (up to ~10x) | [E] |
| 4 | Compiled update stream for small blocks | 1.5-3x refactor | [E] |
| 5 | Partial refactorisation and latency-aware ordering | circuit dependent; instrument first | [E] |
| 6 | SIMD-lane batching | 2-4x per core on sweeps | [E] |
| 7 | Parallel refactorisation (bulk + pipeline) | about 3-5x at 8-16 threads averaged over large matrix sets [P: CKTSO]; little or nothing below ~5e6 flops [E] | |
| 8 | Supernodal row/dense-corner kernels, for post-layout | up to ~2x over scalar on large matrices | [E]; HYLU's 2.4-2.9x is against PARDISO, not against scalar |
| 9 | CUDA/ROCm batched refactorisation (f64) | several x over CPU for large batches or >2e8 flops | [P: 9.2], transfer to our workload [E] |
| - | Not planned: parallel triangular solve, Metal LU, parallel pivoted factorisation | | 5.5, 9.3, 4.4 |

API sketch:

```rust
let sym = Symbolic::analyze(&pattern, &values, &opts)?;          // 4.0-4.3
let mut lu = sym.factor(&values, &opts)?;                        // 4.4
match lu.refactor(&values) {                                     // 4.6
    Ok(stats) => {}
    Err(PivotFailed { at }) => lu.resume(&values, at)?,
}
lu.solve(&mut rhs); lu.solve_transpose(&mut rhs);
lu.refine(&a, &b, &mut x, &opts) -> BackwardError;
```

## 14. Open questions and things not verified

1. M3 Max atomic/barrier latency; hence all parallel thresholds.
2. Refactor MFLOP rate of each kernel on M3 Max; hence the 4e6 and 5e6 flop cut-offs.
3. `tau_r`, growth limit and refinement caps on real transient sequences.
4. NICSLU's exact serial/parallel rule (journal paper not obtained; publisher mirrors refused).
5. SubtreeLU results; KLU ACM paper itself (I used the author's thesis and user guide).
6. f32 behaviour inside actual Newton loops on SKY130 circuits.
7. Accelerate LU speed and behaviour on circuit matrices.
8. Which instruction Rosetta gets wrong in programs compiled to BMI2 (`.cargo/config.toml`), and how the solver runs on an x86-64 processor of its own: it was tried under emulation only.
9. Whether the transient analysis should skip the check of 4.9 (`solve_unchecked`), which it does not need where the devices are evaluated at the solution.
10. How often real circuits need any of the steps of 4.9 beyond the first. In the 16 runs of the benchmark 101 of 393776 solutions are refined and none needs new pivots [V]. `--stats` shows both counts for any run.
11. The check is stricter than its promise in a few systems at the ends of the range, and refuses a solution that is right: where the scaling rounds an entry, what that can hide is charged to every equation, not only to its own.
12. The wait before a return to the usual pivots is never reduced.
13. How large our SKY130 ADC/PLL/regulator matrices and flop counts really are. Measure first; it decides priorities 4 to 9.
14. Solutions that need more than one further correction are still refused after the factorisations from scratch of 4.9: 4 of 2340 on the 45 files, with right-hand sides that leave most unknowns zero. A second such correction makes all 4 good. But with two, `equations_that_have_shrunk_under_their_scaling_are_checked` gets a solution that is good by the check (73 units in its worst equation) and less accurate than that test's bound of 1e-14 on the unknowns, because the scaling is not fitted again. When to correct further and when to fit the scaling again is not decided.

## 15. Sources

Read: CKTSO https://arxiv.org/abs/2411.14082 ; HYLU https://arxiv.org/abs/2509.07690 ; GLU3.0 https://arxiv.org/abs/1908.00204 ; Basker https://arxiv.org/abs/1601.05725 ; small-matrix GPU LU https://arxiv.org/abs/2612.34057 ; ISLU https://www.ssslab.cn/assets/papers/2024-niu-ISLU-indexing.pdf ; KLU thesis https://ufdcimages.uflib.ufl.edu/UF/E0/01/17/21/00001/palamadai_e.pdf ; KLU User Guide https://github.com/DrTimothyAldenDavis/SuiteSparse/blob/dev/KLU/Doc/KLU_UserGuide.pdf ; RR-8977 https://perso.ens-lyon.fr/bora.ucar/papers/RR-8977.pdf ; CKTSO docs https://github.com/chenxm1986/cktso ; CKTSO-GPU https://github.com/chenxm1986/cktso-gpu ; NICSLU https://github.com/chenxm1986/nicslu ; rslab https://github.com/milanofthe/rslab ; SuiteSparse https://sparse.tamu.edu

Classic references to cite in code [M]: Gilbert & Peierls, SISSC 9 (1988); Eisenstat & Liu, SIMAX 13 (1992); Duff, ACM TOMS 7 (1981); Duff & Koster, SIMAX 22 (2001); Tarjan, SICOMP 1 (1972); Amestoy, Davis, Duff, SIMAX 17 (1996); Davis & Palamadai Natarajan, ACM TOMS 37 (2010); Hager, SISSC 5 (1984); Higham, ACM TOMS 14 (1988); Arioli, Demmel, Duff, SIMAX 10 (1989); Dembo, Eisenstat, Steihaug, SINUM 19 (1982).
