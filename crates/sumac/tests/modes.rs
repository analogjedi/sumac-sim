/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Automated verification of `--numeric` and `--preset` promises (`docs/modes.md`).

use sumac::circuit::{Numeric, Preset};
use sumac::raw::{self, Format};
use sumac::{Control, Design, Error, LoadOptions, Mark, PlotInfo, Rules, Run, Sink, TranSpec};
use std::path::Path;

fn strip_raw_date(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"Date:") {
            if let Some(nl) = bytes[at..].iter().position(|&b| b == b'\n') {
                at += nl + 1;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

fn parse_and_run(deck: &str, opts: &[(&str, f64)]) -> (Run, Vec<u8>) {
    let mut design = Design::parse(deck, Path::new("modes.cir"), &LoadOptions::default()).unwrap();
    for &(k, v) in opts {
        design.set_option(k, v).unwrap();
    }
    let run = design.run().unwrap();
    assert!(run.error().is_none(), "{:?}", run.error());
    // Tests run side by side, and a clock may tell two of them the same time.
    static FILES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let file = FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("modes-{}-{file}.raw", std::process::id()));
    raw::write(&tmp, &run.plots, Format::Binary).unwrap();
    let bytes = strip_raw_date(&std::fs::read(&tmp).unwrap());
    let _ = std::fs::remove_file(&tmp);
    (run, bytes)
}

#[test]
fn default_invariance_and_accurate_alias_hold_every_bit_and_watch_count() {
    // Nonlinear diode + growing LC tank so both Newton/drawn steps and `Watch` questions run.
    let base = "invariance\n\
        v1 in 0 pulse(0 2 1u 20n 20n 8u 20u)\n\
        r1 in a 500\n\
        d1 a b dio\n\
        c1 b 0 2n\n\
        r2 b 0 2k\n\
        l1 osc 0 2.5330296u\n\
        c2 osc 0 100p\n\
        r3 osc 0 1k\n\
        g1 osc 0 osc 0 -1.01m\n\
        ik 0 osc pulse(0 10p 0 1n 1n 10n 1)\n\
        .model dio d(is=1e-14 cjo=5p tt=2n)\n\
        .tran 0.5u 60u\n";

    let (r_def, b_def) = parse_and_run(&format!("{base}.end\n"), &[]);
    let (r_card_sg, b_card_sg) =
        parse_and_run(&format!("{base}.options numeric=strict preset=golden\n.end\n"), &[]);
    let (r_api_sg, b_api_sg) = parse_and_run(&format!("{base}.end\n"), &[("numeric", 0.0), ("preset", 0.0)]);
    let (r_card_acc, b_card_acc) = parse_and_run(&format!("{base}.options preset=accurate\n.end\n"), &[]);
    let (r_api_acc, b_api_acc) = parse_and_run(&format!("{base}.end\n"), &[("preset", 1.0)]);

    assert_eq!(b_def, b_card_sg);
    assert_eq!(b_def, b_api_sg);
    assert_eq!(b_def, b_card_acc);
    assert_eq!(b_def, b_api_acc);

    let w0 = r_def.stats.analyses[0].work;
    assert!(w0.questions + w0.short_questions > 0 && w0.drawn > 20, "{w0:?}");
    for r in [&r_def, &r_card_sg, &r_api_sg, &r_card_acc, &r_api_acc] {
        assert_eq!(r.stats.analyses[0].work, w0);
        assert!(!r.stats.analyses[0].undrawn_sources);
        for sc in &r.stats.analyses[0].source_charges {
            assert_eq!((sc.q_mismatch_c, sc.undrawn_bound_c), (None, None), "golden measured no undrawn step: {sc:?}");
        }
    }
    assert_eq!(
        (r_def.stats.analyses[0].numeric, r_def.stats.analyses[0].preset),
        (Numeric::Strict, Preset::Golden)
    );
    assert_eq!((r_def.stats.analyses[0].numeric_asked, r_def.stats.analyses[0].preset_asked), (None, None));
    assert!(r_def.warnings.is_empty(), "{:?}", r_def.warnings);
    assert_eq!(r_card_acc.stats.analyses[0].preset, Preset::Golden);
    assert_eq!(r_card_acc.stats.analyses[0].preset_asked, Some(Preset::Accurate));
    assert!(
        r_card_acc.warnings.iter().any(|w| w.contains("preset=accurate runs the golden path")),
        "{:?}",
        r_card_acc.warnings
    );
    let (r_cert, b_cert) = parse_and_run(&format!("{base}.options numeric=certified\n.end\n"), &[]);
    assert_eq!(b_def, b_cert);
    assert_eq!(r_cert.stats.analyses[0].numeric, Numeric::Strict);
    assert_eq!(r_cert.stats.analyses[0].numeric_asked, Some(Numeric::Certified));
    assert!(
        r_cert.warnings.iter().any(|w| w.contains("numeric=certified runs the strict path")),
        "{:?}",
        r_cert.warnings
    );

    // Growing oscillator beside `q = f(time)` (`s.draws() == false` even in `golden`) uses
    // golden's watch limit in `golden` and fast's bilinear limit only in `fast`.
    let tq_deck = "tq\n\
        l1 osc 0 2.5u\n\
        c2 osc 0 100p\n\
        r3 osc 0 1k\n\
        g1 osc 0 osc 0 -1.2m\n\
        b1 osc 0 i='1u*v(osc)^3'\n\
        ik 0 osc pulse(0 10p 0 1n 1n 10n 1)\n\
        v2 x 0 1\n\
        r2 x y 1k\n\
        c3 y 0 q='1p*v(y)*(1+0.1*sin(628318*time))'\n\
        .save v(osc) v(y) i(v2)\n\
        .tran 0.2u 25u\n";
    let (r_tq_def, b_tq_def) = parse_and_run(&format!("{tq_deck}.end\n"), &[]);
    let (_, b_tq_gold) = parse_and_run(&format!("{tq_deck}.options preset=golden\n.end\n"), &[]);
    let (r_tq_fast, b_tq_fast) = parse_and_run(&format!("{tq_deck}.options preset=fast\n.end\n"), &[]);
    assert_eq!(b_tq_def, b_tq_gold);
    assert_ne!(b_tq_def, b_tq_fast);
    assert!(r_tq_def.stats.analyses[0].work.limited_steps > 100, "{:?}", r_tq_def.stats.analyses[0].work);
    assert!(r_tq_fast.stats.analyses[0].work.limited_steps > 100, "{:?}", r_tq_fast.stats.analyses[0].work);
    assert_ne!(
        r_tq_def.stats.analyses[0].work.limited_steps,
        r_tq_fast.stats.analyses[0].work.limited_steps
    );
}

#[test]
fn duplicate_options_warn_and_typos_suggest() {
    let deck = "dup\n\
        v1 a 0 1\n\
        r1 a 0 1k\n\
        .options preset=fast\n\
        .options preset=golden\n\
        .op\n\
        .end\n";
    let (run, _) = parse_and_run(deck, &[]);
    assert_eq!(run.stats.analyses[0].preset, Preset::Golden);
    assert!(
        run.warnings.iter().any(|w| w.contains("option 'preset'") && w.contains("fast") && w.contains("golden")),
        "{:?}",
        run.warnings
    );

    for (bad, hint) in [
        (".options preset=fats\n", "did you mean 'fast'"),
        (".options numeric=certifed\n", "did you mean 'certified'"),
        (".options preset\n", "needs a value"),
        (".options numeric\n", "needs a value"),
    ] {
        let err = Design::parse(
            &format!("bad\nv1 a 0 1\nr1 a 0 1k\n{bad}.op\n.end\n"),
            Path::new("bad.cir"),
            &LoadOptions::default(),
        )
        .and_then(|d| d.run())
        .unwrap_err();
        assert!(err.to_string().contains(hint), "expected '{hint}' in '{err}'");
    }
}

#[test]
fn fast_preset_reports_four_class_source_charges_and_window_alignment() {
    // All four source classes in one transient deck:
    // 1. Ground-tied voltage source `vgnd` driving R + floating `0 V` sense source `vsense` + C.
    // 2. Floating bridge `vsense` (`S_+` resistive, `S_-` purely capacitive grounded `ccap`).
    // 3. Behavioural current source `bi` (`@bi[i]`, `F = I`, `r = 0`).
    // 4. Loop: `vxfmr` across `k = 1.0` ideal-transformer primary `lp` (`k1 lp ls 1.0`).
    let deck = "four_classes\n\
        vgnd a 0 pulse(0 2 0.5u 0.5u 0.5u 2u 5u)\n\
        rgnd a 0 2k\n\
        rser a mid 500\n\
        vsense mid cap 0\n\
        ccap cap 0 2n\n\
        bi bnode 0 i=1m*v(a)\n\
        rbi bnode 0 1k\n\
        vxfmr pri 0 sin(0 1 200k)\n\
        lp pri 0 10u\n\
        ls sec 0 10u\n\
        k1 lp ls 1.0\n\
        rsec sec 0 100\n\
        .save v(cap) i(vgnd) i(vsense) @bi[i] i(vxfmr) i(lp)\n\
        .options numeric=strict preset=fast\n\
        .tran 50n 6u\n\
        .end\n";

    let (run_fast, _) = parse_and_run(deck, &[]);
    let rep = &run_fast.stats.analyses[0];
    assert_eq!((rep.numeric, rep.preset), (Numeric::Strict, Preset::Fast));
    assert!(rep.work.drawn > 0 && rep.work.drawn < rep.work.accepted);
    assert!(rep.undrawn_sources);
    assert!(
        run_fast.warnings.iter().any(|w| {
            w.contains("preset=fast uses plain second-order")
                && w.contains("their charge over the run is usually close, but not guaranteed")
        }),
        "{:?}",
        run_fast.warnings
    );

    // Only source currents appear in `source_charges` (inductor `i(lp)` does not).
    // Note: `.save @bi[i]` on a behavioural current source inserts ammeter `v_bi`.
    let names: Vec<&str> = rep.source_charges.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["i(vgnd)", "i(vsense)", "i(v_bi)", "i(vxfmr)"]);

    let by_name = |n: &str| rep.source_charges.iter().find(|s| s.name == n).unwrap();

    // Class 2 (`i(vgnd)`): finite `q_mismatch_c` and positive `undrawn_bound_c`.
    let gnd = by_name("i(vgnd)");
    assert!(gnd.q_mismatch_c.unwrap().is_finite());
    assert!(gnd.undrawn_bound_c.unwrap() >= gnd.q_mismatch_c.unwrap().abs());
    assert!(gnd.undrawn_bound_c.unwrap() > 0.0);

    // Class 3 (`i(vsense)`): `S_- = {cap}` is purely capacitive (`F_- = 0`), so total charge
    // equals `C * (v_cap(T) - v_cap(0))` and `min(bound(S_+), bound(S_-))` picks `S_-` with
    // zero conductive variation (`undrawn_bound_c == |q_mismatch_c|`)!
    let sense = by_name("i(vsense)");
    let vcap = run_fast.plots[0].signal("v(cap)").unwrap();
    let true_cap_q = 2e-9 * (vcap[vcap.len() - 1] - vcap[0]);
    assert!(
        (sense.charge_c + sense.q_mismatch_c.unwrap() - true_cap_q).abs() <= 1e-18,
        "sense={sense:?}, true_cap_q={true_cap_q:e}"
    );
    assert!(
        (sense.undrawn_bound_c.unwrap() - sense.q_mismatch_c.unwrap().abs()).abs() <= 1e-21,
        "floating bridge should select zero-conduction capacitive side: {sense:?}"
    );
    assert!(
        (sense.charge_c - true_cap_q).abs() <= sense.undrawn_bound_c.unwrap() + 1e-18,
        "sense={sense:?}, true_cap_q={true_cap_q:e}"
    );

    // Behavioural current source (`i(v_bi)` via netlist, plus direct `Save::Internal(bi, "i")` below):
    let bi = by_name("i(v_bi)");
    assert!(bi.q_mismatch_c.unwrap().abs() <= 1e-20, "{bi:?}");
    assert!(bi.undrawn_bound_c.unwrap() > 0.0, "{bi:?}");

    // Direct `Save::Internal(bi, "i")` (`Class 1` `RecordedSource::CurrentDevice`) via `Circuit` API:
    let mut c_cur = Design::parse(
        "cur_src\nv1 a 0 pulse(0 2 0.2u 0.4u 0.4u 1u 3u)\nr1 a 0 1k\nbi b 0 i=1m*v(a)\nr2 b 0 1k\n.options preset=fast\n.tran 50n 3u\n.end\n",
        Path::new("cur.cir"),
        &LoadOptions::default(),
    )
    .unwrap()
    .circuit()
    .unwrap();
    let bi_id = c_cur.find_device("bi").unwrap();
    c_cur.saves = vec![sumac::circuit::Save::Internal(bi_id, "i".into())];
    let run_cur = Design::from_circuit(c_cur).run().unwrap();
    let sc_cur = &run_cur.stats.analyses[0].source_charges;
    assert_eq!(sc_cur.len(), 1);
    assert_eq!(sc_cur[0].name, "i(@bi[i])");
    assert!(sc_cur[0].q_mismatch_c.unwrap().abs() <= 1e-20, "{sc_cur:?}");
    assert!(sc_cur[0].undrawn_bound_c.unwrap() > 0.0, "{sc_cur:?}");

    // Class 4 (`i(vxfmr)`): cycle of `!steady` unknowns -> `None` (`null` in JSON).
    let lp = by_name("i(vxfmr)");
    assert_eq!((lp.q_mismatch_c, lp.undrawn_bound_c), (None, None), "{lp:?}");
    let json = run_fast.stats.to_json();
    assert!(json.contains("\"numeric\":\"strict\",\"preset\":\"fast\""), "{json}");
    assert!(json.contains("\"undrawn_sources\":true"), "{json}");
    assert!(json.contains("\"i(vxfmr)\":{\"charge_c\":"), "{json}");
    assert!(json.contains("\"q_mismatch_c\":null,\"undrawn_bound_c\":null"), "{json}");

    // `start > 0` window alignment (`.tran 50n 6u 2.5u`): `charge_c + q_mismatch_c` on `vsense`
    // matches `C * (v_cap(6u) - v_cap(2.5u))` over the recorded window `[2.5u, 6u]`!
    let windowed = deck.replace(".tran 50n 6u", ".tran 50n 6u 2.5u");
    let (run_win, _) = parse_and_run(&windowed, &[]);
    let vcap_w = run_win.plots[0].signal("v(cap)").unwrap();
    let true_win_q = 2e-9 * (vcap_w[vcap_w.len() - 1] - vcap_w[0]);
    let sense_w = run_win.stats.analyses[0].source_charges.iter().find(|s| s.name == "i(vsense)").unwrap();
    assert!(
        (sense_w.charge_c + sense_w.q_mismatch_c.unwrap() - true_win_q).abs() <= 1e-18,
        "windowed sense={sense_w:?}, true_win_q={true_win_q:e}"
    );
}

#[test]
fn fast_preset_bounds_post_jump_coil_impulse_voltage_and_leaves_gear_trbdf2_unchanged() {
    // Hard switch `s1` opening in series with `ls = 5 nH` (no parallel cap at node `s`) and
    // freewheeling diode `d1`: without a post-jump `Mark::After` row, the GV jump voltage at `s`
    // smears across the next step and corrupts `int v_ls dt` against `L_s * Delta I`.
    let jump_deck = "inductive_jump\n\
        vbus bus 0 400\n\
        vg g 0 pulse(0 10 0.2u 5n 5n 1u 5u)\n\
        lload bus sw 100u\n\
        d1 sw bus dmod\n\
        s1 sw s g 0 swmod\n\
        ls s 0 5n\n\
        .model dmod d(is=1e-12 rs=0.05 cjo=20p tt=10n)\n\
        .model swmod sw(vt=5 vh=0.5 ron=0.05 roff=100meg)\n\
        .tran 20n 2.5u\n";

    let (run_fast, _) = parse_and_run(&format!("{jump_deck}.options preset=fast\n.end\n"), &[]);
    let plot = &run_fast.plots[0];
    assert!(plot.marks.contains(&Mark::After), "post-jump AFTER row must bound coil impulse voltage");
    let t = plot.signal("time").unwrap();
    let vs = plot.signal("v(s)").unwrap();
    let ils = plot.signal("i(ls)").unwrap();
    // Around the opening alone. Over the whole run the area misses more, because the ringing after the
    // switch has closed is drawn: 20 % of the largest flux here, and 200 % with every step drawn.
    let (a, b) = (t.partition_point(|&t| t < 1.19e-6), t.partition_point(|&t| t < 1.22e-6));
    let flux_int: f64 = (a + 1..b).map(|k| 0.5 * (t[k] - t[k - 1]) * (vs[k - 1] + vs[k])).sum();
    let flux_state = 5e-9 * (ils[b - 1] - ils[a]);
    let scale = (5e-9 * ils.iter().fold(0.0_f64, |m, &i| m.max(i.abs()))).max(1e-12);
    assert!(
        (flux_int - flux_state).abs() <= 5e-2 * scale,
        "flux_int={flux_int:e}, flux_state={flux_state:e}, scale={scale:e}"
    );

    // `method=gear` and `method=trbdf2` keep their own formulas and rows regardless of `preset=fast`,
    // emit the no-effect warning, and report `preset = golden, preset_asked = fast`.
    for method in ["gear", "trbdf2"] {
        let (_, b_gold) = parse_and_run(&format!("{jump_deck}.options method={method} preset=golden\n.end\n"), &[]);
        let (r_mfast, b_mfast) =
            parse_and_run(&format!("{jump_deck}.options method={method} preset=fast\n.end\n"), &[]);
        assert_eq!(b_gold, b_mfast, "method={method} changed under preset=fast");
        assert_eq!(r_mfast.stats.analyses[0].work.rows_after, 0);
        assert_eq!(r_mfast.stats.analyses[0].preset, Preset::Golden);
        assert_eq!(r_mfast.stats.analyses[0].preset_asked, Some(Preset::Fast));
        assert!(
            r_mfast.warnings.iter().any(|w| w.contains(&format!("preset=fast has no effect with method={method}"))),
            "{:?}",
            r_mfast.warnings
        );
        assert!(
            !r_mfast.warnings.iter().any(|w| w.contains("plain second-order")),
            "{:?}",
            r_mfast.warnings
        );
    }
}

#[test]
fn fast_preset_coilstop_does_not_reverse_current_after_settling() {
    let deck = "coilstop\n\
        V1 s 0 pwl(0 0 1n 8.9)\n\
        V2 g 0 pulse(5 0 210.00n 20p 20p 1 2)\n\
        S1 s x g 0 SW\n\
        D1 0 x DI\n\
        L1 x o 2.8u\n\
        V3 o 0 pwl(0 0 100n 0 101n 20)\n\
        .model SW sw(vt=2.5 vh=0 ron=0.19 roff=710meg)\n\
        .model DI D(is=9.9e-11 n=0.01)\n\
        .options preset=fast reltol=1e-3\n\
        .tran 0.52n 250.01n\n\
        .save i(l1) v(x)\n\
        .end\n";
    let (run, _) = parse_and_run(deck, &[]);
    let plot = &run.plots[0];
    let t = plot.signal("time").unwrap();
    let il = plot.signal("i(l1)").unwrap();
    for (&s, &i) in t.iter().zip(il).filter(|(&s, _)| s > 210.05e-9) {
        assert!(i.abs() < 1e-6, "coilstop reversed to {i} A at {s} s");
    }

    // 400 V `n = 0.01` switched flyback clamp at `reltol = 1e-4`: mid-run `two_stages`
    // clamp arrival calms reflected Stage-2 rates so the next trapezoidal step does not
    // bounce below the 400 V rail before the coil finishes discharging (~104.08 us).
    let flyback_deck = "flyback_400v\n\
        v1 s 0 12\n\
        vm s m 0\n\
        l1 m x 1m\n\
        r1 x 0 100k\n\
        c1 x 0 100p\n\
        s1 x 0 g 0 sw\n\
        .model sw sw(vt=2.5 vh=0 ron=0.1 roff=1e9)\n\
        bg g 0 v='(time > 1u && time < 101u) ? 5 : 0'\n\
        d1 x r di\n\
        .model di d(is=1e-9 n=0.01)\n\
        vr r 0 400\n\
        .options preset=fast reltol=1e-4\n\
        .tran 1u 120u\n\
        .save v(x) i(vm)\n\
        .end\n";
    let (r_fly, _) = parse_and_run(flyback_deck, &[]);
    let t_fly = r_fly.plots[0].signal("time").unwrap();
    let x_fly = r_fly.plots[0].signal("v(x)").unwrap();
    let clamped: Vec<(f64, f64)> = t_fly
        .iter()
        .copied()
        .zip(x_fly.iter().copied())
        .filter(|&(t, _)| (101.03368e-6..=104.0e-6).contains(&t))
        .collect();
    assert!(!clamped.is_empty());
    for (t, v) in clamped {
        assert!(v >= 400.0, "clamp bounced below 400 V to {v} V at {t:e} s");
    }
}

#[test]
fn fast_preset_tames_positive_real_regenerative_growth() {
    for reltol in [1e-3, 1e-4] {
        let deck = format!(
            "growth\n\
             Vc c 0 3\n\
             Ra c a 10k\n\
             Rb c b 10k\n\
             G1 a 0 b 0 0.2m\n\
             G2 b 0 a 0 0.2m\n\
             Ca a 0 1p\n\
             Cb b 0 1p\n\
             .ic v(a)=1.0000000005 v(b)=0.9999999995\n\
             .options preset=fast reltol={reltol}\n\
             .tran 10n 214.21n uic\n\
             .save v(a) v(b)\n\
             .end\n"
        );
        let (run, _) = parse_and_run(&deck, &[]);
        let plot = &run.plots[0];
        let (t, a, b) = (
            plot.signal("time").unwrap(),
            plot.signal("v(a)").unwrap(),
            plot.signal("v(b)").unwrap(),
        );
        let mut checked = 0;
        for (&s, (&va, &vb)) in t.iter().zip(a.iter().zip(b)) {
            let diff = va - vb;
            if diff > 1e-8 && diff < 0.1 {
                let off = (s * 1e8 / (diff / 1e-9).ln() - 1.0).abs();
                assert!(off < 10.0 * reltol, "reltol={reltol}: growth time off by {} reltol at {s} s", off / reltol);
                checked += 1;
            }
        }
        assert!(checked >= 5, "reltol={reltol}: only {checked} points in regenerative range");
    }

    // Three-state negative-resistance fold with 1 fF (`width = 0.5 mV`): once `v(x)` crosses
    // onto the stable middle branch (~1.4 V around 0.7 ms), `tamed()` refreshes derivatives
    // from the committed point rather than clamping steps to femtoseconds with pre-fold slopes.
    let tristate_deck = "tristate_1ff\n\
        vs s 0 pwl(0 0 1m 4 2m 0)\n\
        r1 s x 1k\n\
        b1 x 0 i='v(x)/1e3 - 0.4e-3*(tanh((v(x)-1)/0.5e-3) + tanh((v(x)-1.5)/0.5e-3))'\n\
        c1 x 0 1f\n\
        .options preset=fast reltol=1e-3\n\
        .tran 2u 2m\n\
        .save v(x) v(s)\n\
        .end\n";
    let (r_tri, _) = parse_and_run(tristate_deck, &[]);
    assert!(
        r_tri.stats.analyses[0].work.accepted < 5_000,
        "stale growth slopes caused crawl: {:?}",
        r_tri.stats.analyses[0].work
    );
    let t_tri = r_tri.plots[0].signal("time").unwrap();
    let x_tri = r_tri.plots[0].signal("v(x)").unwrap();
    let mid: Vec<f64> = t_tri
        .iter()
        .zip(x_tri)
        .filter(|(&t, _)| (0.705e-3..=0.720e-3).contains(&t))
        .map(|(_, &v)| v)
        .collect();
    assert!(!mid.is_empty() && mid.iter().all(|&v| (1.38..=1.48).contains(&v)), "mid={mid:?}");
}

#[test]
fn fast_preset_warns_without_sources_and_reports_watched_phase_lag() {
    // 1. High-Q undamped LC ring (`ringphase`, `re = 0`): `Watch` keeps drawn steps active
    //    (`drawn > 0`, `rows_within == 0`) so no plain-trapezoidal phase lag accumulates, while
    //    voltage-only `.save v(x)` still receives the upfront `preset=fast` warning.
    let ring_deck = "ring_only\n\
        v1 a 0 pwl(0 0 10u 0 10.01u 1)\n\
        l1 a x 1m\n\
        c1 x 0 1n\n\
        .save v(x)\n\
        .options preset=fast reltol=1e-3\n\
        .tran 1u 120u\n\
        .end\n";
    let (r_ring, _) = parse_and_run(ring_deck, &[]);
    let rep_ring = &r_ring.stats.analyses[0];
    assert!(rep_ring.source_charges.is_empty());
    assert!(!rep_ring.undrawn_sources);
    assert!(rep_ring.work.drawn > 0 && rep_ring.work.rows_within == 0);
    assert_eq!(rep_ring.fast_oscillator_phase_rad, None);
    assert!(r_ring.warnings.iter().any(|w| w.contains("preset=fast uses plain second-order")));

    // 2. Low-Q 3-stage growing ring during small-signal startup (`re / im ~ 0.43 > 0.2`): steps
    //    remain undrawn (`drawn == 0`), and `Watch` reports accumulated phase lag in both
    //    `--stats` and the warning.
    let low_q_ring = "low_q_ring\n\
        v1 k 0 pulse(0 1m 0 10n 10n 50n 1)\n\
        rk k a 100k\n\
        b1 a 0 i=4m*tanh(2*v(c))\n\
        r1 a 0 1k\n\
        c1 a 0 1n\n\
        b2 b 0 i=4m*tanh(2*v(a))\n\
        r2 b 0 1k\n\
        c2 b 0 1n\n\
        b3 c 0 i=4m*tanh(2*v(b))\n\
        r3 c 0 1k\n\
        c3 c 0 1n\n\
        .save v(a)\n\
        .options preset=fast reltol=1e-3\n\
        .tran 0.1u 2u\n\
        .end\n";
    let (r_lowq, _) = parse_and_run(low_q_ring, &[]);
    let rep_lowq = &r_lowq.stats.analyses[0];
    assert!(rep_lowq.work.drawn < rep_lowq.work.accepted);
    let lag = rep_lowq.fast_oscillator_phase_rad.expect("Watch must record undrawn ring phase lag");
    assert!(lag > 0.01 && lag < 20.0, "unexpected phase lag {lag} rad");
    assert!(r_lowq.stats.to_json().contains("\"fast_oscillator_phase_rad\":"), "{}", r_lowq.stats.to_json());
    assert!(
        r_lowq.warnings.iter().any(|w| w.contains("watched oscillation phase lag up to") && w.contains("cycles")),
        "{:?}",
        r_lowq.warnings
    );

    // Whole-period sine across RC where the net charge is near 0 and the residual is not: it stands
    // in `--stats`, and the warning does not take it for an error of the charge.
    let ac_deck = "rcp_mismatch\n\
        v1 in 0 sin(0 5 100k)\n\
        r1 in out 100\n\
        c1 out 0 10n\n\
        c2 in 0 10n\n\
        .save v(out) i(v1)\n\
        .options preset=fast reltol=1e-2\n\
        .tran 1u 20u\n\
        .end\n";
    let (r_ac, _) = parse_and_run(ac_deck, &[]);
    let sc = &r_ac.stats.analyses[0].source_charges[0];
    assert!(sc.q_mismatch_c.is_some());
    assert!(r_ac.warnings.iter().all(|w| !w.contains("mismatch")), "{:?}", r_ac.warnings);
}

#[test]
fn points_only_stepping_host_control_block_and_comma_refusals() {
    struct PointsOnlySink(Vec<Vec<f64>>);
    impl Sink for PointsOnlySink {
        fn begin(&mut self, _: &PlotInfo) -> Result<(), Error> {
            Ok(())
        }
        fn point(&mut self, row: &[f64]) -> Result<(), Error> {
            self.0.push(row.to_vec());
            Ok(())
        }
        fn points_only(&self) -> bool {
            true
        }
        fn end(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    // 1. `--points-only` on `golden`, and `golden` with `method=gear` or `method=trbdf2`,
    //    leave `undrawn_sources = false` and `q_mismatch_c`, `undrawn_bound_c` as `None` (`null`).
    let rc_deck = "pts\nv1 in 0 pulse(0 2 0.5u 10n 10n 2u 5u)\nc1 in 0 1n\nr1 in out 500\nc2 out 0 1n\n.tran 0.5u 5u\n.end\n";
    let d_gold = Design::parse(rc_deck, Path::new("pts.cir"), &LoadOptions::default()).unwrap();
    let mut sink_g = PointsOnlySink(Vec::new());
    let run_g = d_gold.run_into(&mut sink_g).unwrap();
    let sc_g = &run_g.stats.analyses[0].source_charges[0];
    assert!(!run_g.stats.analyses[0].undrawn_sources);
    assert_eq!((sc_g.q_mismatch_c, sc_g.undrawn_bound_c), (None, None));
    assert!(run_g.stats.to_json().contains("\"q_mismatch_c\":null,\"undrawn_bound_c\":null"));

    for method in ["gear", "trbdf2"] {
        let gear_deck = rc_deck.replace(".tran", &format!(".options method={method}\n.tran"));
        let (r_gear, _) = parse_and_run(&gear_deck, &[]);
        let rep_gear = &r_gear.stats.analyses[0];
        assert!(!rep_gear.undrawn_sources);
        let sc_gear = &rep_gear.source_charges[0];
        assert_eq!((sc_gear.q_mismatch_c, sc_gear.undrawn_bound_c), (None, None));
        assert!(r_gear.stats.to_json().contains("\"q_mismatch_c\":null,\"undrawn_bound_c\":null"));
    }

    // 2. Stepping host (`Simulation`) receives the `preset=fast` warning (and live oscillator phase lag).
    let mut d_host = Design::parse(
        "host_osc\n\
         v1 k 0 external\n\
         rk k a 100k\n\
         b1 a 0 i=4m*tanh(2*v(c))\n\
         r1 a 0 1k\n\
         c1 a 0 1n\n\
         b2 b 0 i=4m*tanh(2*v(a))\n\
         r2 b 0 1k\n\
         c2 b 0 1n\n\
         b3 c 0 i=4m*tanh(2*v(b))\n\
         r3 c 0 1k\n\
         c3 c 0 1n\n\
         .options preset='FAST' numeric=\"CERTIFIED\"\n\
         .tran 0.1u 2u\n\
         .end\n",
        Path::new("host.cir"),
        &LoadOptions::default(),
    )
    .unwrap();
    d_host.set_external("v1", Some(0.0));
    let mut sim = d_host.simulation().unwrap();
    assert!(sim.warnings().iter().any(|w| w.contains("numeric=certified runs the strict path")));
    sim.start(&TranSpec { step: 0.1e-6, stop: 2e-6, max_step: None, uic: false }).unwrap();
    assert!(
        sim.warnings().iter().any(|w| w.contains("preset=fast uses plain second-order")),
        "{:?}",
        sim.warnings()
    );
    sim.set("v1", 1e-3, 10e-9).unwrap();
    while sim.time().unwrap() < 2e-6 {
        sim.propose(2e-6).unwrap();
        sim.commit(false).unwrap();
    }
    assert!(
        sim.warnings().iter().any(|w| w.contains("watched oscillation phase lag")),
        "{:?}",
        sim.warnings()
    );

    // 3. `.control` `option preset=fast` overrides CLI `golden` for subsequent transient runs.
    let ctl_deck = "ctl_modes\n\
        v1 in 0 pulse(0 1 0.5u 10n 10n 2u 5u)\n\
        r1 in out 1k\n\
        c1 out 0 1n\n\
        .control\n\
        tran 0.2u 4u\n\
        option preset=FAST numeric=CERTIFIED\n\
        tran 0.2u 4u\n\
        .endc\n\
        .end\n";
    let mut d_ctl = Design::parse(ctl_deck, Path::new("ctl.cir"), &LoadOptions::default()).unwrap();
    d_ctl.set_option("preset", 0.0).unwrap();
    let outcome = d_ctl.simulate(&Rules::default(), &mut Control::default()).unwrap();
    assert!(outcome.error().is_none(), "{:?}", outcome.error());
    let analyses = &outcome.steps[0].run.as_ref().unwrap().stats.analyses;
    assert_eq!(analyses.len(), 2);
    assert_eq!((analyses[0].preset, analyses[0].preset_asked), (Preset::Golden, None));
    assert_eq!(
        (analyses[1].numeric, analyses[1].numeric_asked, analyses[1].preset),
        (Numeric::Strict, Some(Numeric::Certified), Preset::Fast)
    );
    assert!(analyses[0].work.drawn > analyses[1].work.drawn);

    // 4. Comma lists on `preset`, `numeric` and `method` are refused.
    for bad in [
        ".options preset=fast,golden\n",
        ".options numeric=strict,certified\n",
        ".options method=trap,gear\n",
    ] {
        let err = Design::parse(
            &format!("comma\nv1 a 0 1\nr1 a 0 1k\n{bad}.op\n.end\n"),
            Path::new("comma.cir"),
            &LoadOptions::default(),
        )
        .and_then(|d| d.run())
        .unwrap_err();
        assert!(err.to_string().contains("takes one value"), "got: {err}");
    }
}

#[test]
fn fast_preset_exhibits_corner_rate_alternation_and_solves_steep_offset_clamp() {
    // 1. Undrawn off-center smooth corner (`v(t) = 0.5e6 * (t - 420n) * (1 + tanh((t - 420n)/5n))`
    //    across 1 nF, turning on at `420 ns` inside the undrawn `[400n, 500n]` step with no
    //    declared source corner): consecutive undrawn trapezoidal steps alternate above and below
    //    `i_true = -1 mA`, while `charge_c + q_mismatch_c` still equals `-C * (v(T) - v(0))`.
    let quad_deck = "smooth_kink\n\
         v1 a 0 0\n\
         b1 x a v='0.5e6*(time-420n)*(1+tanh((time-420n)/5n))'\n\
         c1 x 0 1n\n\
         .save v(x) i(v1)\n\
         .options preset=fast reltol=1e-2\n\
         .tran 100n 800n 0 100n\n\
         .end\n";
    let (r_quad, _) = parse_and_run(quad_deck, &[]);
    let plot_q = &r_quad.plots[0];
    let tq = plot_q.signal("time").unwrap();
    let iq = plot_q.signal("i(v1)").unwrap();
    let vx = plot_q.signal("v(x)").unwrap();
    let errs: Vec<f64> = tq
        .iter()
        .zip(iq)
        .filter(|(&t, _)| t >= 499e-9)
        .map(|(_, &i)| i - (-1e-3))
        .collect();
    assert!(
        errs.windows(2).any(|w| w[0] * w[1] < 0.0 && w[0].abs() > 1e-6),
        "expected alternating rate error on undrawn steps, got {errs:?}"
    );
    let sc_q = &r_quad.stats.analyses[0].source_charges[0];
    let true_q = -1e-9 * (vx[vx.len() - 1] - vx[0]);
    assert!((sc_q.charge_c + sc_q.q_mismatch_c.unwrap() - true_q).abs() <= 1e-17);

    // 2. Steep `offset` clamp (`n=1 inside 10A 0.001`) settles at `1.6 mV`, never stuck at `400.35 V`.
    let offset_deck = "offset_clamp\n\
        i2 0 1 10\n\
        i1 0 1 pwl(0 5m 1u 5m 1.001u 0)\n\
        rl 1 0 1.6meg\n\
        b1 1 0 i='10 + 1e-9*(exp(min((v(1)-400)/0.0258649, 700)) - 1)'\n\
        .options preset=fast reltol=1e-3\n\
        .tran 10n 3u\n\
        .save v(1)\n\
        .end\n";
    let (r_off, _) = parse_and_run(offset_deck, &[]);
    let t_off = r_off.plots[0].signal("time").unwrap();
    let v_off = r_off.plots[0].signal("v(1)").unwrap();
    for (&s, &v) in t_off.iter().zip(v_off).filter(|(&s, _)| s >= 1.01e-6) {
        assert!((v - 1.6e-3).abs() < 1e-4, "offset stuck at {v} V at {s} s");
    }
}

#[test]
fn fast_preset_holds_switched_rc_charge_watched_tank_charge_and_dcm_buck_peak() {
    let area = |t: &[f64], y: &[f64]| -> f64 {
        (1..t.len()).map(|k| 0.5 * (t[k] - t[k - 1]) * (y[k - 1] + y[k])).sum()
    };

    // 1. Switched RC behind a pulsed source (`rc_switch`): `AFTER` and `WITHIN` rows on post-corner
    //    and post-switch drawn bursts hold whole-run charge within 0.5 % of `golden`.
    let rc_sw = "rc_sw\n\
        v1 a 0 pulse(0 5 1u 10n 10n 4u 10u)\n\
        s1 a s ctl 0 sw\n\
        vc ctl 0 pulse(0 1 0.5u 20n 20n 2u 5u)\n\
        .model sw sw(vt=0.5 vh=0.1 ron=0.05 roff=1e7)\n\
        rs s 0 10k\n\
        cs s 0 100p\n\
        .save i(v1) v(s)\n\
        .tran 0.1u 20u\n";
    let (r_rc_g, _) = parse_and_run(&format!("{rc_sw}.end\n"), &[]);
    let (r_rc_f, _) = parse_and_run(&format!("{rc_sw}.options preset=fast\n.end\n"), &[]);
    let q_rc_g = area(r_rc_g.plots[0].signal("time").unwrap(), r_rc_g.plots[0].signal("i(v1)").unwrap());
    let q_rc_f = area(r_rc_f.plots[0].signal("time").unwrap(), r_rc_f.plots[0].signal("i(v1)").unwrap());
    assert!((q_rc_f / q_rc_g - 1.0).abs() < 5e-3, "q_rc_f={q_rc_f:e}, q_rc_g={q_rc_g:e}");

    // 2. Dickson pump beside a high-Q tank (`dickson_tank`): `Watch` draws tank steps AND writes
    //    `WITHIN` rows while keeping `undrawn_sources` active for any undrawn steps.
    let tank = "dickson_tank\n\
        vdd vin 0 5\n\
        v1 p1 0 pulse(0 5 0 1n 1n 49n 100n)\n\
        v2 p2 0 pulse(5 0 0 1n 1n 49n 100n)\n\
        m1 vin vin n1 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m2 n1 n1 n2 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m3 n2 n2 n3 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m4 n3 n3 n4 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m5 n4 n4 out 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        c1 p1 n1 10p\n\
        c2 p2 n2 10p\n\
        c3 p1 n3 10p\n\
        c4 p2 n4 10p\n\
        co out 0 20p\n\
        rl out 0 1meg\n\
        .model n nmos level=1 vto=0.7 kp=100u gamma=0.45 phi=0.65 lambda=0.02 tox=20n cgso=0.2n cgdo=0.2n cj=1e-4 mj=0.5 cjsw=0.2n mjsw=0.33 pb=0.8\n\
        ltk 0 tk 7.32042e-5\n\
        ctk tk 0 1e-11\n\
        rtk tk 0 81168.8\n\
        .save v(out) i(vdd) i(v1) i(v2)\n\
        .tran 1n 4u\n";
    let (r_tk_g, _) = parse_and_run(&format!("{tank}.end\n"), &[]);
    let (r_tk_f, _) = parse_and_run(&format!("{tank}.options preset=fast\n.end\n"), &[]);
    let q_tk_g = area(r_tk_g.plots[0].signal("time").unwrap(), r_tk_g.plots[0].signal("i(vdd)").unwrap());
    let q_tk_f = area(r_tk_f.plots[0].signal("time").unwrap(), r_tk_f.plots[0].signal("i(vdd)").unwrap());
    assert!((q_tk_f / q_tk_g - 1.0).abs() < 5e-3, "q_tk_f={q_tk_f:e}, q_tk_g={q_tk_g:e}");
    assert!(r_tk_f.stats.analyses[0].work.rows_within > 0);
    assert!(r_tk_f.stats.analyses[0].undrawn_sources);

    // 3. Discontinuous buck without switching-node capacitor (`dcm_buck`): single coil-flux
    //    rate reflection projects `v(x)` so it never exceeds the 12 V supply.
    let dcm = "dcm_buck\n\
        vi vi 0 12\n\
        vg g 0 pulse(0 5 0 19.7n 19.7n 5.334u 8.3608u)\n\
        .model sw sw(vt=2.5 vh=0 ron=0.108 roff=41.9k)\n\
        .model dd d(is=1e-9 n=1.1 rs=0.0433)\n\
        s1 vi x g 0 sw\n\
        d1 0 x dd\n\
        l1 x o 13.96u\n\
        c1 o 0 3.864u\n\
        r1 o 0 21.64\n\
        .options preset=fast\n\
        .save v(x) i(l1)\n\
        .tran 167.22n 167.216u\n\
        .end\n";
    let (r_dcm, _) = parse_and_run(dcm, &[]);
    let t_dcm = r_dcm.plots[0].signal("time").unwrap();
    let x_dcm = r_dcm.plots[0].signal("v(x)").unwrap();
    let vmax = t_dcm
        .iter()
        .zip(x_dcm)
        .filter(|(&t, _)| t >= 134e-6)
        .fold(f64::NEG_INFINITY, |m, (_, &v)| m.max(v));
    assert!(vmax <= 12.01, "DCM buck false peak vmax = {vmax} V");

    // 4. The same where the step before the reflection has ended while the diode let go, so that the
    //    rate of the coil has its kink there: 15.0 to 16.3 V before that was looked at.
    for width in ["5.1276u", "5.5718u", "5.4059u", "5.0648u", "5.1316u"] {
        let deck = dcm.replace("5.334u", width).replace("roff=41.9k", "roff=10meg").replace("s1 vi", "rs x 0 30k\ns1 vi");
        let (run, _) = parse_and_run(&deck, &[]);
        let (t, x) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("v(x)").unwrap());
        let most = t.iter().zip(x).filter(|(&t, _)| t >= 134e-6).fold(f64::NEG_INFINITY, |m, (_, &v)| m.max(v));
        assert!(most <= 12.01, "pulses of {width}: {most} V");
    }
}

/// A tank that a pulse of current strikes: no source holds a node.
const PULSED_TANK: &str = "pulsed_tank\n\
    i1 0 a pulse(0 10m 0.1u 10n 10n 0.5u 1)\n\
    l1 a 0 15.9155u\n\
    c1 a 0 1.59155n\n\
    r1 a 0 5k\n\
    .save v(a)\n\
    .tran 0.05u 10u\n";

/// A bridge on a source that floats but for 1 megohm. Its diodes let go without any corner, and the
/// line inductance rings with 10 nF.
const MAINS_BRIDGE: &str = "mains_bridge\n\
    v1 a n sin(0 325 50)\n\
    rs a b 0.5\n\
    ls b x 1m\n\
    d1 x p d\n\
    d2 n p d\n\
    d3 0 x d\n\
    d4 0 n d\n\
    cx x n 10n\n\
    rg n 0 1meg\n\
    c1 p 0 47u\n\
    rl p 0 2k\n\
    .model d d(is=1e-9 n=1.5 rs=20m cjo=50p tt=2u)\n\
    .save v(p) i(v1)\n\
    .options reltol=1e-2\n\
    .tran 0.1m 30m\n";

/// A resonant converter: each half cycle leaves the leakages of its transformer ringing with the
/// junctions of the diodes at 100 MHz.
const RESONANT: &str = "resonant\n\
    vin in 0 400\n\
    s1 in s g 0 sw\n\
    s2 s 0 h 0 sw\n\
    d1 0 s db\n\
    d2 s in db\n\
    vg g 0 pulse(0 1 0 20n 20n 1.2u 2.6u)\n\
    vh h 0 pulse(0 1 1.3u 20n 20n 1.2u 2.6u)\n\
    cr s r 6.8n\n\
    lr r p 20u\n\
    l1 p 0 107u\n\
    l2 x 0 2.66u\n\
    l3 0 y 2.66u\n\
    k1 l1 l2 0.999\n\
    k2 l1 l3 0.999\n\
    k3 l2 l3 0.999\n\
    da x o dd\n\
    db y o dd\n\
    co o 0 47u ic=31.6\n\
    ro o 0 8.65\n\
    .model sw sw(vt=.5 vh=.1 ron=.05 roff=1e6)\n\
    .model db d(is=1e-9 n=1.1 rs=.02 cjo=100p)\n\
    .model dd d(is=1e-9 n=1.1 rs=.02 cjo=1n)\n\
    .save v(o)\n\
    .tran 0.1u 15.6u uic\n";

/// `fast` may not change what the default does, nor how much of it. These are the numbers from
/// just before there was a `fast`. A change to the default's steps changes them, and then they
/// have to be written anew on purpose.
#[test]
fn default_work_is_what_it_was_before_fast() {
    for (deck, work) in [(PULSED_TANK, [266, 4, 266, 1374]), (MAINS_BRIDGE, [1593, 146, 1593, 16103]), (RESONANT, [3351, 129, 3295, 39297])] {
        let (run, _) = parse_and_run(&format!("{deck}.end\n"), &[]);
        let w = &run.stats.analyses[0].work;
        assert_eq!([w.accepted, w.rejected, w.drawn, w.solves].map(|n| n as u64), work, "{}", &deck[..12]);
    }
}

/// A circuit in which no source holds a node has storage all the same, and bursts.
#[test]
fn fast_preset_draws_where_no_source_holds_a_node() {
    let (run, _) = parse_and_run(&format!("{PULSED_TANK}.options preset=fast\n.end\n"), &[]);
    assert!(run.stats.analyses[0].work.drawn > 0);
    let (t, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("v(a)").unwrap());
    let (golden, _) = parse_and_run(&format!("{PULSED_TANK}.options reltol=1e-6\n.end\n"), &[]);
    let (tr, vr) = (golden.plots[0].signal("time").unwrap(), golden.plots[0].signal("v(a)").unwrap());
    let crest = |t: &[f64], v: &[f64]| t.iter().zip(v).filter(|(&t, _)| t > 9e-6).fold(0.0_f64, |m, (_, v)| m.max(v.abs()));
    let (off, most) = (crest(t, v) - crest(tr, vr), crest(tr, vr));
    assert!(off.abs() < 0.03 * most, "crest {} V, should be {most} V", crest(t, v));

    let (run, _) = parse_and_run(&format!("{MAINS_BRIDGE}.options preset=fast\n.end\n"), &[]);
    let w = &run.stats.analyses[0].work;
    // 1,759 steps where the default takes 1,593. It had been 17,022.
    assert!(w.drawn > 0 && w.accepted < 3000, "{} drawn of {}", w.drawn, w.accepted);
}

/// What a diode leaves ringing is drawn until it is damped. Plain trapezoidal steps followed it for
/// ever, with 18,358 steps where the default takes 3,351.
#[test]
fn fast_preset_damps_what_rings_in_a_leakage() {
    let (run, _) = parse_and_run(&format!("{RESONANT}.options preset=fast\n.end\n"), &[]);
    let w = &run.stats.analyses[0].work;
    assert!(w.accepted < 5500 && w.drawn < w.accepted, "{} drawn of {}", w.drawn, w.accepted);
}

/// A current falls at a clamp as steep as `exp(v / 0.26 mV)`. The drawn end of the first step after the
/// corner went to -6.6e77 V and stayed there, in `fast` and in the default, in 9 of 20 such circuits.
#[test]
fn a_drawn_first_step_stays_this_side_of_a_steep_clamp() {
    for k in 0..21 {
        let (c, r) = (0.97 + 0.003 * f64::from(8 * k % 21), 1.6 * (0.97 + 0.003 * f64::from(5 * k % 21)));
        for (reltol, preset) in [("1e-2", "fast"), ("1e-2", "golden"), ("1e-3", "fast"), ("1e-3", "golden")] {
            let deck = format!(
                "steep clamp\n\
                 i2 0 1 0.1\n\
                 i1 0 1 pwl(0 5m 1u 5m 1.001u 0)\n\
                 rl 1 0 {r}meg\n\
                 b1 1 0 i = 0.1 + 1e-9*(exp(min((v(1)-400)/0.00025852, 700)) - 1)\n\
                 c1 1 0 {c}p\n\
                 .options reltol={reltol} preset={preset}\n\
                 .tran 10n 3u\n\
                 .end\n"
            );
            let (run, _) = parse_and_run(&deck, &[]);
            let most = run.plots[0].signal("v(1)").unwrap().iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            assert!(most < 404.0, "{preset} at {reltol}, {c} pF and {r} megohms: {most:e} V");
        }
    }
}

/// A rectifier behind a choke, whose diodes need microseconds to let go and then leave it ringing at
/// some megahertz. Now and then the ringing refuses two steps in a row, and then a few are drawn. While
/// those began the count of its turns anew, it was never damped: 426,200 and 653,548 steps, where the
/// default takes 2,595 and 3,892.
#[test]
fn fast_preset_damps_what_rings_behind_a_choke() {
    for (volts, henry, pico, micro, ohms, most) in [(183.9, "24.7u", 65.8, 75.4, 193.0, 9_000), (256.0, "25.6u", 97.6, 97.2, 73.1, 45_000)] {
        let deck = format!(
            "rectifier behind a choke\n\
             v0 a n sin(0 {volts} 400)\n\
             l0 a b {henry}\n\
             r0 b c .1\n\
             d1 c o dd\n\
             d2 0 c dd\n\
             d3 n o dd\n\
             d4 0 n dd\n\
             co o 0 {micro}u\n\
             ro o 0 {ohms}\n\
             .model dd d(is=1e-9 n=1.5 rs=.02 cjo={pico}p tt=5u)\n\
             .save v(o)\n\
             .options preset=fast\n\
             .tran 15u 7.5m\n\
             .end\n"
        );
        let (run, _) = parse_and_run(&deck, &[]);
        let w = &run.stats.analyses[0].work;
        assert!(w.accepted < most, "{} drawn of {}", w.drawn, w.accepted);
    }
}

/// A clamp at 12 V loses 2.3 of its 7.6 mA beyond zero and lets go to -2100 V, a voltage far larger than any
/// before. That end of the drawn first step was once taken for a lost one, and the node stayed for 7 ns.
#[test]
fn a_clamp_lets_go_to_a_far_larger_voltage() {
    for reltol in ["1e-2", "1e-3", "1e-4"] {
        let deck = format!(
            "clamp lets go\n\
             i1 0 1 pwl(0 0.00763923 1u 0.00763923 1.00233139u -0.00229177)\n\
             r1 1 0 916253\n\
             i2 0 1 10\n\
             b1 1 0 i = 10 + 1.0802e-11*(exp(min((v(1)-12)/0.000118378, 700)) - 1)\n\
             .options reltol={reltol} preset=golden\n\
             .tran 10n 3u\n\
             .end\n"
        );
        let (run, _) = parse_and_run(&deck, &[]);
        let plot = &run.plots[0];
        let after = plot.signal("time").unwrap().iter().zip(plot.signal("v(1)").unwrap()).filter(|(t, _)| **t > 1.00234e-6);
        let worst = after.fold(0.0_f64, |m, (_, v)| m.max((v + 0.00229177 * 916253.0).abs()));
        assert!(worst < 0.1, "reltol {reltol}: {worst} V off");
    }
}

/// An idle switch, or one that switches in an unrelated subcircuit, must not turn off `fast_draws` on a
/// passive high-Q resonator or `dickson_tank`, nor knock a growing high-Q oscillator off drawn steps.
#[test]
fn fast_preset_keeps_high_q_draws_with_idle_or_uncoupled_switches() {
    let interp = |ts: &[f64], ys: &[f64], t: f64| -> f64 {
        let k = ts.partition_point(|&x| x < t);
        if k == 0 {
            ys[0]
        } else if k >= ts.len() {
            ys[ys.len() - 1]
        } else {
            let h = ts[k] - ts[k - 1];
            if h <= 0.0 { ys[k] } else { ys[k - 1] + (ys[k] - ys[k - 1]) * ((t - ts[k - 1]) / h) }
        }
    };
    let area = |t: &[f64], y: &[f64]| -> f64 {
        (1..t.len()).map(|k| 0.5 * (t[k] - t[k - 1]) * (y[k - 1] + y[k])).sum()
    };

    // 1. Damped 1 MHz, Q = 157 Gm-C resonator (`re = -2e4 < 0`) with an idle disconnected switch,
    //    an idle switch wired directly to the resonator node, and an actively toggling uncoupled switch.
    let gmc_base = "gmc_high_q\n\
        c1 a 0 1n\n\
        c2 b 0 1n\n\
        ra a 0 50k\n\
        rb b 0 50k\n\
        g1 0 a b 0 6.283185307179586e-3\n\
        g3 b 0 a 0 6.283185307179586e-3\n\
        ik 0 a pulse(0 12.56637m 0 1n 1n 250n 1)\n";
    let (r_ref, _) = parse_and_run(&format!("{gmc_base}.save v(a)\n.options reltol=1e-6\n.tran 5n 120u\n.end\n"), &[]);
    let (t_ref, v_ref) = (r_ref.plots[0].signal("time").unwrap(), r_ref.plots[0].signal("v(a)").unwrap());
    let late_peak = t_ref
        .iter()
        .zip(v_ref)
        .filter(|(&t, _)| t >= 80e-6)
        .fold(0.0_f64, |m, (_, &v)| m.max(v.abs()));

    for (label, never_switches, extra) in [
        ("disconnected idle switch", true, "sidle idle_a 0 0 0 sw_idle\nridle idle_a 0 1k\n.model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n"),
        ("direct idle reset switch", true, "sreset a 0 0 0 sw_rst\n.model sw_rst sw(vt=2.5 vh=0.1 ron=1 roff=1e15)\n"),
        (
            "uncoupled sine-driven switch",
            false,
            "vsine gs 0 sin(0 2 4k)\n\
             sother other_a 0 gs 0 sw_other\n\
             rother other_a 0 1k\n\
             .model sw_other sw(vt=0.5 vh=0.05 ron=10 roff=1e8)\n",
        ),
        (
            "once_series (closes at 2 us onto 1 Gohm)",
            false,
            "vctl ctl 0 pwl(0 0 2u 0 2.01u 5)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 1g\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
        (
            "sense_once (connects 10 Mohm at 20 us)",
            false,
            "vctl ctl 0 pwl(0 0 20u 0 20.01u 5)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 10meg\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
        (
            "toggle_2u_60u (toggles at 2 us and 60 us)",
            false,
            "vctl ctl 0 pwl(0 0 2u 0 2.01u 5 60u 5 60.01u 0)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 10meg\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
        (
            "a switch in another circuit that switches 50 times",
            false,
            "vctl ctl 0 pulse(0 5 20u 10n 10n 700n 1.5u)\n\
             vo o 0 1\n\
             s1 o x ctl 0 sw_idle\n\
             rx x 0 1k\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
        (
            "startup_pulse_2u_2p4u (two close edges at startup, then idle)",
            false,
            "vctl ctl 0 pwl(0 0 2u 0 2.01u 5 2.4u 5 2.41u 0)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 10meg\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
    ] {
        for (reltol, tol_frac) in [("1e-3", 0.08), ("1e-4", 0.015)] {
            let deck = format!("{gmc_base}{extra}.save v(a)\n.options preset=fast reltol={reltol}\n.tran 50n 120u\n.end\n");
            let (run, _) = parse_and_run(&deck, &[]);
            let (t, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("v(a)").unwrap());
            let (gold, _) = parse_and_run(&format!("{gmc_base}{extra}.save v(a)\n.options preset=golden reltol={reltol}\n.tran 50n 120u\n.end\n"), &[]);
            let (tg, vg) = (gold.plots[0].signal("time").unwrap(), gold.plots[0].signal("v(a)").unwrap());
            let late_err = (0..=400)
                .map(|k| {
                    let s = 80e-6 + 40e-6 * (k as f64) / 400.0;
                    (interp(t, v, s) - interp(tg, vg, s)).abs()
                })
                .fold(0.0_f64, f64::max);
            assert!(
                late_err < tol_frac * late_peak,
                "{label} ({reltol}): late error vs golden {late_err:.4} V on {late_peak:.4} V peak (drawn {}/{})",
                run.stats.analyses[0].work.drawn,
                run.stats.analyses[0].work.accepted
            );
            if never_switches {
                assert_eq!(run.stats.analyses[0].fast_oscillator_phase_rad, None, "{label}: unexpected undrawn phase lag");
            }
        }
    }

    // 1b. `once_damp`: releases a 100 Ohm damping resistor at 2 us, pulsed at 3 us (both single release
    //     and a second brief toggle onto 1 Gohm at 60 us).
    for (label, extra) in [
        (
            "once_damp (releases 100 Ohm at 2 us)",
            "vctl ctl 0 pwl(0 5 2u 5 2.01u 0)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 100\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
        (
            "once_damp + second switch at 60 us",
            "vctl ctl 0 pwl(0 5 2u 5 2.01u 0)\n\
             s1 a x ctl 0 sw_idle\n\
             rx x 0 100\n\
             vctl2 ctl2 0 pwl(0 0 60u 0 60.01u 5)\n\
             s2 b x2 ctl2 0 sw_idle\n\
             rx2 x2 0 1g\n\
             .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n",
        ),
    ] {
        let damp_base = gmc_base.replace("pulse(0 12.56637m 0 1n 1n 250n 1)", "pulse(0 12.56637m 3u 1n 1n 250n 1)");
        for (reltol, tol_frac) in [("1e-3", 0.08), ("1e-4", 0.015)] {
            let (gold, _) = parse_and_run(&format!("{damp_base}{extra}.save v(a)\n.options preset=golden reltol={reltol}\n.tran 50n 120u\n.end\n"), &[]);
            let (run, _) = parse_and_run(&format!("{damp_base}{extra}.save v(a)\n.options preset=fast reltol={reltol}\n.tran 50n 120u\n.end\n"), &[]);
            let (tg, vg) = (gold.plots[0].signal("time").unwrap(), gold.plots[0].signal("v(a)").unwrap());
            let (t, v) = (run.plots[0].signal("time").unwrap(), run.plots[0].signal("v(a)").unwrap());
            let peak = tg.iter().zip(vg).filter(|(&s, _)| s >= 80e-6).fold(0.0_f64, |m, (_, &y)| m.max(y.abs()));
            let late_err = (0..=400)
                .map(|k| {
                    let s = 80e-6 + 40e-6 * (k as f64) / 400.0;
                    (interp(t, v, s) - interp(tg, vg, s)).abs()
                })
                .fold(0.0_f64, f64::max);
            assert!(
                late_err < tol_frac * peak,
                "{label} ({reltol}): late error vs golden {late_err:.4} V on {peak:.4} V peak (drawn {}/{})",
                run.stats.analyses[0].work.drawn,
                run.stats.analyses[0].work.accepted
            );
        }
    }

    // 2. `dickson_tank` with an idle switch: `drawn`, `rows_within` and supply charge stay as without it.
    let tank_sw = "dickson_tank_idle_sw\n\
        vdd vin 0 5\n\
        v1 p1 0 pulse(0 5 0 1n 1n 49n 100n)\n\
        v2 p2 0 pulse(5 0 0 1n 1n 49n 100n)\n\
        m1 vin vin n1 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m2 n1 n1 n2 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m3 n2 n2 n3 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m4 n3 n3 n4 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        m5 n4 n4 out 0 n w=50u l=1u ad=100p as=100p pd=54u ps=54u\n\
        c1 p1 n1 10p\n\
        c2 p2 n2 10p\n\
        c3 p1 n3 10p\n\
        c4 p2 n4 10p\n\
        co out 0 20p\n\
        rl out 0 1meg\n\
        .model n nmos level=1 vto=0.7 kp=100u gamma=0.45 phi=0.65 lambda=0.02 tox=20n cgso=0.2n cgdo=0.2n cj=1e-4 mj=0.5 cjsw=0.2n mjsw=0.33 pb=0.8\n\
        ltk 0 tk 7.32042e-5\n\
        ctk tk 0 1e-11\n\
        rtk tk 0 81168.8\n\
        sidle idle_a 0 0 0 sw_idle\n\
        ridle idle_a 0 1k\n\
        .model sw_idle sw(vt=2.5 vh=0.1 ron=1 roff=1e9)\n\
        .save v(out) i(vdd) i(v1) i(v2)\n\
        .tran 1n 4u\n";
    let (r_tk_g, _) = parse_and_run(&format!("{tank_sw}.end\n"), &[]);
    let (r_tk_f, _) = parse_and_run(&format!("{tank_sw}.options preset=fast\n.end\n"), &[]);
    let q_tk_g = area(r_tk_g.plots[0].signal("time").unwrap(), r_tk_g.plots[0].signal("i(vdd)").unwrap());
    let q_tk_f = area(r_tk_f.plots[0].signal("time").unwrap(), r_tk_f.plots[0].signal("i(vdd)").unwrap());
    assert!((q_tk_f / q_tk_g - 1.0).abs() < 5e-3, "q_tk_f={q_tk_f:e}, q_tk_g={q_tk_g:e}");
    assert!(
        r_tk_f.stats.analyses[0].work.rows_within > 500,
        "rows_within collapsed to {}",
        r_tk_f.stats.analyses[0].work.rows_within
    );

    // 3. Growing Q = 1,570 Gm-C oscillator (`re = +2e3 > 0`) alongside a sine-driven switch:
    //    `fast_draws` must not drop to `false` at switch transitions while `s.held` uses `drawn = true`.
    let osc_sw = "gmc_growing_sine_sw\n\
        c1 a 0 1n\n\
        c2 b 0 1n\n\
        gneg a 0 a 0 -4e-6\n\
        blim a 0 i='1e-4 * v(a)^3'\n\
        g1 0 a b 0 6.283185307179586e-3\n\
        g3 b 0 a 0 6.283185307179586e-3\n\
        ik 0 a pulse(0 1m 0 1n 1n 50n 1)\n\
        vsine gs 0 sin(0 2 4k)\n\
        sother other_a 0 gs 0 sw_other\n\
        rother other_a 0 1k\n\
        .model sw_other sw(vt=0.5 vh=0.05 ron=10 roff=1e8)\n\
        .save v(a)\n\
        .tran 50n 120u\n";
    let (r_osc_ref, _) = parse_and_run(&format!("{osc_sw}.options reltol=1e-6\n.end\n"), &[]);
    let (r_osc_f, _) = parse_and_run(&format!("{osc_sw}.options preset=fast reltol=1e-3\n.end\n"), &[]);
    let (t_or, v_or) = (r_osc_ref.plots[0].signal("time").unwrap(), r_osc_ref.plots[0].signal("v(a)").unwrap());
    let (t_of, v_of) = (r_osc_f.plots[0].signal("time").unwrap(), r_osc_f.plots[0].signal("v(a)").unwrap());
    let osc_peak = t_or.iter().zip(v_or).filter(|(&t, _)| t >= 80e-6).fold(0.0_f64, |m, (_, &v)| m.max(v.abs()));
    let osc_err = (0..=400)
        .map(|k| {
            let s = 80e-6 + 40e-6 * (k as f64) / 400.0;
            (interp(t_of, v_of, s) - interp(t_or, v_or, s)).abs()
        })
        .fold(0.0_f64, f64::max);
    assert_eq!(r_osc_f.stats.analyses[0].fast_oscillator_phase_rad, None);
    assert!(osc_err < 0.05 * osc_peak, "growing osc + sine switch error {osc_err:.4} V on {osc_peak:.4} V");

    // 4. What the drawn steps cost converters that ring between their pulses: at most 10 % more solves
    //    than before for one that pulses all the time (87,780), and 25 % for one that pulses in bursts
    //    (17,893; it takes 17 % more, without being closer). A rule that saved those 17 % by counting
    //    the switchings cost resonators beside a switch their whole amplitude. The default takes 25,500.
    let buck_dcm = "buck_light_load_dcm\n\
        vin in 0 12\n\
        vg g 0 pulse(0 5 0 10n 10n 500n 4u)\n\
        s1 in sw g 0 hs\n\
        .model hs sw(vt=2.5 vh=0.5 ron=100m roff=10meg)\n\
        d1 0 sw sch\n\
        .model sch d(is=1e-7 n=1.05 rs=50m cjo=60p vj=0.5 m=0.45)\n\
        coss sw 0 100p\n\
        l1 sw a 10u\n\
        rdcr a out 60m\n\
        rcore sw a 5k\n\
        cout out 0 22u\n\
        rload out 0 100\n\
        .ic v(out)=5\n\
        .save v(out) v(sw) i(vin) i(l1)\n\
        .options preset=fast reltol=1e-3\n\
        .tran 40n 200u uic\n\
        .end\n";
    let (r_bdcm, _) = parse_and_run(buck_dcm, &[]);
    let w_bdcm = &r_bdcm.stats.analyses[0].work;
    assert!(
        w_bdcm.solves <= 96_558,
        "buck-light-load DCM slowed down: acc={} drawn={} solves={} (baseline 87,780)",
        w_bdcm.accepted,
        w_bdcm.drawn,
        w_bdcm.solves
    );

    let burst_buck = "burst_buck_ringing\n\
        vin in 0 12\n\
        vburst en 0 pulse(5 0 12u 10n 10n 38u 50u)\n\
        vclk clk 0 pulse(0 5 0 10n 10n 500n 4u)\n\
        bg g 0 v='min(v(en), v(clk))'\n\
        s1 in sw g 0 hs\n\
        .model hs sw(vt=2.5 vh=0.5 ron=100m roff=10meg)\n\
        d1 0 sw sch\n\
        .model sch d(is=1e-7 n=1.05 rs=50m cjo=60p vj=0.5 m=0.45)\n\
        coss sw 0 100p\n\
        l1 sw a 10u\n\
        rdcr a out 60m\n\
        rcore sw a 5k\n\
        cout out 0 22u\n\
        rload out 0 100\n\
        .ic v(out)=5\n\
        .save v(out) v(sw) i(vin)\n\
        .options preset=fast reltol=1e-3\n\
        .tran 40n 100u uic\n\
        .end\n";
    let (r_bburst, _) = parse_and_run(burst_buck, &[]);
    let w_bburst = &r_bburst.stats.analyses[0].work;
    assert!(
        w_bburst.solves <= 22_400,
        "burst-buck slowed down: acc={} drawn={} solves={} (baseline 17,893)",
        w_bburst.accepted,
        w_bburst.drawn,
        w_bburst.solves
    );
}

/// When the drawn projection of a post-corner `fast_burst` first step is discarded so `p.drawn` is
/// `false` while `p.fast_burst` is `true`, `next_row` still completes the corner (`AFTER`/`WITHIN` rows).
#[test]
fn fast_burst_undrawn_first_step_still_completes_corner_rows() {
    let area = |t: &[f64], y: &[f64]| -> f64 {
        (1..t.len()).map(|k| 0.5 * (t[k] - t[k - 1]) * (y[k - 1] + y[k])).sum()
    };
    let deck = "burst_undrawn_fallback\n\
        vsup sup 0 0\n\
        i2 sup 1 0.1\n\
        i1 sup 1 pwl(0 5m 1u 5m 1.001u 0)\n\
        rl 1 0 1.6meg\n\
        b1 1 0 i = 0.1 + 1e-9*(exp(min((v(1)-400)/0.00025852, 700)) - 1)\n\
        c1 1 0 1p\n\
        .save i(vsup) v(1)\n\
        .tran 10n 3u\n";
    let (r_g, _) = parse_and_run(&format!("{deck}.options reltol=1e-2 preset=golden\n.end\n"), &[]);
    let (r_f, _) = parse_and_run(&format!("{deck}.options reltol=1e-2 preset=fast\n.end\n"), &[]);
    let q_g = area(r_g.plots[0].signal("time").unwrap(), r_g.plots[0].signal("i(vsup)").unwrap());
    let q_f = area(r_f.plots[0].signal("time").unwrap(), r_f.plots[0].signal("i(vsup)").unwrap());
    assert!((q_f - q_g).abs() <= 1e-3 * q_g.abs(), "q_f={q_f:e}, q_g={q_g:e}");
}
