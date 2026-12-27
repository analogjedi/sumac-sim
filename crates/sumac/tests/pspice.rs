//! What libraries for PSpice use and ngspice reads only in a mode of its own: the switches
//! `vswitch` and `iswitch`, the signs `&`, `|` and `~`, the names `temp`, `vt` and `gmin`, and
//! `t_abs` on the model card of a resistor.

use sumac::{Design, LoadOptions, Run};
use std::path::Path;

const BOLTZMANN: f64 = 1.38064852e-23;
const CHARGE: f64 = 1.6021766208e-19;
const FOUR_KT: f64 = 4.0 * BOLTZMANN * 300.15;

fn design(text: &str) -> Design {
    Design::parse(text, Path::new("deck.cir"), &LoadOptions::default()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// Runs the lines after a title.
#[track_caller]
fn run(lines: &str) -> Run {
    let run = design(&format!("title\n{lines}\n.end\n")).run().unwrap_or_else(|e| panic!("{e}\n{lines}"));
    assert!(run.error().is_none(), "{:?}", run.error());
    run
}

/// What is said about lines that must not run.
#[track_caller]
fn refused(lines: &str) -> String {
    match Design::parse(&format!("title\n{lines}\n.end\n"), Path::new("deck.cir"), &LoadOptions::default()).and_then(|d| d.run()) {
        Err(e) => e.to_string(),
        Ok(run) => run.error().unwrap_or_else(|| panic!("this should be refused:\n{lines}")).to_string(),
    }
}

/// The voltage of a node at the operating point.
#[track_caller]
fn at(lines: &str, node: &str) -> f64 {
    run(&format!("{lines}\n.op")).plots[0].signal(node).unwrap()[0]
}

#[track_caller]
fn close(got: f64, wanted: f64, part: f64) {
    assert!((got - wanted).abs() <= part * wanted.abs(), "{got:e} instead of {wanted:e}");
}

/// The resistance after the reference of PSpice.
fn law(control: f64, on: f64, off: f64, r_on: f64, r_off: f64) -> f64 {
    let x = ((control - (on + off) / 2.0) / (on - off)).clamp(-0.5, 0.5);
    ((r_on * r_off).sqrt().ln() + (r_on / r_off).ln() * (1.5 * x - 2.0 * x * x * x)).exp()
}

/// 1 V through the switch into 1 kohm.
fn divided(r: f64) -> f64 {
    1e3 / (1e3 + r)
}

fn by_voltage(card: &str, sweep: &str) -> String {
    format!("v1 a 0 1\nvc c 0 0\ns1 a b c 0 sm\nr1 b 0 1k\n.model sm vswitch{card}\n.dc vc {sweep}")
}

fn by_current(card: &str, sweep: &str) -> String {
    format!("v1 a 0 1\nic 0 c 0\nvm c 0 0\nw1 a b vm sm\nr1 b 0 1k\n.model sm iswitch{card}\n.dc ic {sweep}")
}

/// v(b) for `ron=10 roff=1meg` at 17 values of the control, from half its distance below `off`
/// to half of it above `on`. ngspice 47, with `ngbehavior=psa`, from its raw file.
const NGSPICE: [f64; 17] = [
    0.000999000999000999, 0.000999000999000999, 0.000999000999000999, 0.000999000999000999, 0.000999000999000999,
    0.001637314434681713, 0.00600666583755002, 0.03679183145012452, 0.24025307335048793, 0.7236037903339826,
    0.94301400413559, 0.9838646238122576, 0.9900990099009891, 0.9900990099017951, 0.9900990099009901,
    0.9900990099009901, 0.9900990099009901,
];
/// The same from Xyce 7.10, which gives them for the `iswitch` with 2 mA and 1 mA, too.
const XYCE: [f64; 17] = [
    0.000999000999000999, 0.000999000999000999, 0.000999000999000999, 0.000999000999000999, 0.000999000999000999,
    0.0016373144346817884, 0.006006665837551339, 0.03679183145022934, 0.2402530733520421, 0.7236037903334964,
    0.94301400413568, 0.983864623812253, 0.9900990099009901, 0.9900990099009901, 0.9900990099009901,
    0.9900990099009901, 0.9900990099009901,
];
/// ngspice 47 for that `iswitch`.
const NGSPICE_BY_CURRENT: [f64; 17] = [
    0.0009990009990009988, 0.0009990009990009983, 0.0009990009990009994, 0.0009990009990009999, 0.0009990009990009994,
    0.004199256914706526, 0.017472091494833468, 0.0697582873589064, 0.24025307335204293, 0.5714631174083826,
    0.8490204427886776, 0.959536673967636, 0.9900990099009901, 0.9900990099009901, 0.9900990099009901,
    0.9900990099009901, 0.9900990099009901,
];

#[test]
fn the_resistance_goes_smoothly_from_one_limit_to_the_other() {
    let card = "(von=2 voff=1 ron=10 roff=1meg)";
    let run = run(&by_voltage(card, "0.5 2.5 0.125"));
    let v = run.plots[0].signal("b").unwrap();
    assert_eq!(v.len(), 17);
    for (k, &v) in v.iter().enumerate() {
        close(v, divided(law(0.5 + 0.125 * k as f64, 2.0, 1.0, 10.0, 1e6)), 1e-9);
        close(v, NGSPICE[k], 2e-7);
        close(v, XYCE[k], 2e-7);
    }
    // Half-way it is the geometric mean of the two.
    close(v[8], divided(1e7f64.sqrt()), 1e-12);
    // With the limits exchanged it is the same the other way round.
    let mirror = self::run(&by_voltage("(von=1 voff=2 ron=10 roff=1meg)", "0.5 2.5 0.125"));
    for (a, b) in v.iter().zip(mirror.plots[0].signal("b").unwrap().iter().rev()) {
        close(*a, *b, 1e-12);
    }
}

#[test]
fn a_current_controls_by_the_same_law() {
    let run = run(&by_current("(ion=2m ioff=1m ron=10 roff=1meg)", "0.5m 2.5m 0.125m"));
    let v = run.plots[0].signal("b").unwrap();
    assert_eq!(v.len(), 17);
    for (k, &v) in v.iter().enumerate() {
        close(v, divided(law(0.5 + 0.125 * k as f64, 2.0, 1.0, 10.0, 1e6)), 1e-9);
        close(v, XYCE[k], 2e-7);
    }
    // ngspice has another law here, a straight line in the logarithm. Whoever changes ours to
    // that shall know that it was a choice.
    let apart = v.iter().zip(NGSPICE_BY_CURRENT).map(|(a, b)| (a / b).max(b / a)).fold(0.0, f64::max);
    assert!(apart > 2.0 && apart < 4.0, "{apart}");
}

#[test]
fn a_card_without_parameters_has_the_values_of_the_reference() {
    let volts = run(&by_voltage("", "0 1 0.25"));
    let amperes = run(&by_current("", "0 1m 0.25m"));
    for run in [volts, amperes] {
        let v = run.plots[0].signal("b").unwrap();
        assert_eq!(v.len(), 5);
        for (k, &v) in v.iter().enumerate() {
            close(v, divided(law(0.25 * k as f64, 1.0, 0.0, 1.0, 1e6)), 1e-9);
        }
    }
}

/// The derivative of v(b) by the control, half-way: on paper, from `.ac` and from two points.
#[test]
fn the_slope_is_exact() {
    let r = 1e7f64.sqrt();
    let slope = -1e3 / (1e3 + r).powi(2) * r * 1e-5f64.ln() * 1.5;
    let deck = "v1 a 0 1\nvc c 0 1.5 ac 1\ns1 a b c 0 sm\nr1 b 0 1k\n.model sm vswitch(von=2 voff=1 ron=10 roff=1meg)";
    let small = run(&format!("{deck}\n.ac lin 1 1k 1k"));
    close(small.plots[0].signal("b").unwrap()[0], slope, 1e-9);
    // The second point starts from the first and may end as far off as the tolerance allows.
    let steps = run(&format!("{deck}\n.options reltol=1e-8 vntol=1e-14\n.dc vc 1.499995 1.500005 10u"));
    let v = steps.plots[0].signal("b").unwrap();
    assert_eq!(v.len(), 2);
    close((v[1] - v[0]) / 10e-6, slope, 1e-5);
    // The same for one that a current controls, of which there are three in parallel.
    let deck = "v1 a 0 1\nic 0 c 1.5m ac 1m\nvm c 0 0\nw1 a b vm sm m=3\nr1 b 0 1k\n.model sm iswitch(ion=2m ioff=1m ron=30 roff=3meg)";
    let small = run(&format!("{deck}\n.ac lin 1 1k 1k"));
    close(small.plots[0].signal("b").unwrap()[0], slope, 1e-9);
}

#[test]
fn the_control_draws_no_current() {
    let v = at("vc in 0 1.3\nrc in c 1g\nv1 a 0 1\ns1 a b c 0 sm\nr1 b 0 1k\n.model sm vswitch", "c");
    close(v, 1.3, 1e-12);
}

/// `ron` and `roff` count as they are written, however extreme, and either may be the larger.
#[test]
fn no_limit_is_applied_to_the_resistances() {
    for (r_on, r_off) in [("1u", "1e15"), ("1meg", "1")] {
        let deck = format!("i1 0 a 1f\ns1 a 0 c 0 sm\n.model sm vswitch(ron={r_on} roff={r_off})\n");
        let number = |s: &str| if s == "1u" { 1e-6 } else if s == "1meg" { 1e6 } else { s.parse().unwrap() };
        for (control, r) in [(3, number(r_on)), (-3, number(r_off))] {
            let v = at(&format!("{deck}vc c 0 {control}"), "a");
            close(v, 1e-15 * r, 1e-9);
        }
    }
    let said = refused(&by_voltage("(ron=0)", "0 1 1"));
    assert_eq!(said, "s1: ron of model 'sm' is 0, but must be positive");
    let said = refused(&by_current("(roff=-1)", "0 1m 1m"));
    assert_eq!(said, "w1: roff of model 'sm' is -1, but must be positive");
}

#[test]
fn a_switch_without_a_way_between_its_limits_is_refused() {
    assert_eq!(
        refused(&by_voltage("(voff=1)", "0 1 1")),
        "s1: model 'sm': 'von' and 'voff' are both 1 V; a switch of type 'vswitch' needs two different values (for a threshold use type 'sw' with 'vt')"
    );
    assert_eq!(
        refused(&by_current("(ion=0.5 ioff=0.5)", "0 1 1")),
        "w1: model 'sm': 'ion' and 'ioff' are both 0.5 A; a switch of type 'iswitch' needs two different values (for a threshold use type 'csw' with 'it')"
    );
}

/// Libraries write a switch with hysteresis under the names of the smooth ones.
#[test]
fn a_threshold_on_the_card_makes_it_a_switch_with_hysteresis() {
    let deck = |by_voltage: &str, by_current: &str| {
        run(&format!(
            "vc c 0 pwl(0 0 10u 3 20u 1 30u 2 40u 0)\nv1 a 0 5\ns1 a b c 0 s_st\nr1 b 0 2k\nc1 b 0 1n\n\
             rm c d 1k\nvm d 0 0\nw1 a e vm c_st\nr2 e 0 2k\n\
             .model s_st {by_voltage}(vt=1.5 vh=0.3 ron=100 roff=1g)\n.model c_st {by_current}(it=1.5m ih=0.3m ron=100 roff=1g)\n.tran 1u 40u"
        ))
    };
    let (theirs, ours) = (deck("vswitch", "iswitch"), deck("sw", "csw"));
    let (theirs, ours) = (&theirs.plots[0], &ours.plots[0]);
    assert_eq!(theirs.columns, ours.columns);
    let largest = |name: &str| ours.signal(name).unwrap().iter().fold(0.0f64, |m, v| m.max(*v));
    for name in ["b", "c", "e"] {
        assert_eq!(theirs.signal(name).unwrap(), ours.signal(name).unwrap());
        assert!(largest(name) > 2.0, "{name}");
    }
    // Only one of the two parameters, and a sweep that calls the card by the word it has.
    close(at("v1 a 0 1\ns1 a b a 0 sm\nr1 b 0 1k\n.model sm vswitch(vt=0.5 ron=1k)", "b"), 0.5, 1e-9);
    close(at("v1 a 0 1\nw1 a b v1 sm\nr1 b 0 1k\n.model sm iswitch(ih=1 ron=1k)", "b"), 1e-9, 1e-2);
    let steps = "v1 a 0 1\ns1 a b a 0 sm\nr1 b 0 1k\n.model sm vswitch(vt=0.5 ron=1k)\n.step vswitch sm(ron) list 1k 3k\n.op";
    let design = design(&format!("title\n{steps}\n.end\n"));
    let outcome = design.simulate(&sumac::Rules::default(), &mut sumac::Control::default()).unwrap();
    assert_eq!(outcome.error().map(ToString::to_string), None);
    assert_eq!(outcome.steps.len(), 2);

    let both = "a switch is one or the other";
    assert_eq!(
        refused(&by_voltage("(von=1 vt=0.5)", "0 1 1")),
        format!("deck.cir:6: model 'sm' gives 'von' or 'voff' together with 'vt' or 'vh': {both}")
    );
    assert_eq!(
        refused(&by_current("(ioff=1 ih=0.5)", "0 1 1")),
        format!("deck.cir:7: model 'sm' gives 'ion' or 'ioff' together with 'it' or 'ih': {both}")
    );
}

#[test]
fn on_and_off_have_no_effect_and_a_warning_says_so() {
    let plain = run(&by_voltage("", "0 1 0.25"));
    assert!(plain.warnings.is_empty(), "{:?}", plain.warnings);
    let said = run(&by_voltage("", "0 1 0.25").replace("0 sm", "0 sm off"));
    assert_eq!(plain.plots[0].signal("b").unwrap(), said.plots[0].signal("b").unwrap());
    assert_eq!(said.warnings, ["deck.cir:4: 's1': 'off' has no effect on a switch whose model is of type 'vswitch'"]);
    let said = run(&by_current("", "0 1m 1m").replace("vm sm", "vm sm on"));
    assert_eq!(said.warnings, ["deck.cir:5: 'w1': 'on' has no effect on a switch whose model is of type 'iswitch'"]);
}

/// The square of the voltage noise at a node, in V^2/Hz.
#[track_caller]
fn noise(lines: &str, node: &str) -> f64 {
    let run = run(&format!("{lines}\n.noise v({node}) vac lin 1 1k 1k"));
    assert!(run.warnings.iter().all(|w| !w.contains("thermal")), "{:?}", run.warnings);
    run.plots[0].signal("onoise_spectrum").unwrap()[0].powi(2)
}

#[test]
fn a_switch_has_the_noise_of_its_resistance() {
    // 1 V across it, half-way between its limits, beside a resistor that has none.
    let r = 1e7f64.sqrt();
    let deck = "vac c 0 1.5 ac 1\nv1 a 0 1\ns1 a b c 0 sm\nr1 b 0 1k noisy=0\n.model sm vswitch(von=2 voff=1 ron=10 roff=1meg)";
    let parallel = 1.0 / (1.0 / r + 1e-3);
    close(noise(deck, "b"), FOUR_KT / r * parallel * parallel, 1e-9);
}

#[test]
fn the_signs_of_pspice() {
    let value = |e: &str| at(&format!("v8 e 0 1\nv9 z 0 0\nb1 o 0 v={e}\nr1 o 0 1"), "o");
    for (a, x) in [("v(z)", false), ("v(e)", true)] {
        assert_eq!(value(&format!("~{a}")), !x as u8 as f64);
        for (b, y) in [("v(z)", false), ("v(e)", true)] {
            for (one, two, and) in [("&", "&&", true), ("|", "||", false)] {
                let wanted = if and { x && y } else { x || y } as u8 as f64;
                assert_eq!(value(&format!("{a}{one}{b}")), wanted, "{a}{one}{b}");
                assert_eq!(value(&format!("{a} {two} {b}")), wanted, "{a}{two}{b}");
            }
        }
    }
    // From an example of ngspice, with another signal.
    let logic = |v8: f64| at(&format!("v8 8 0 {v8}\nv9 9 0 0\nb1 1 0 v=~(~v(9)&v(8)) + 0.5\nr1 1 0 1"), "1");
    assert_eq!((logic(1.0), logic(0.0)), (0.5, 1.5));
    // In parameters, without quotes, in a function and in an if, and in what is made of results.
    let deck = ".param p=1 q=0 x={p&~q} y=p & q\n.func f(a,b) {a|b}\n.if (q | p)\nv1 a 0 {x+2*y+4*f(q,p)}\n.else\nv1 a 0 9\n.endif\nr1 a 0 1";
    assert_eq!(at(deck, "a"), 5.0);
    // It binds as the doubled one: `|` more loosely than `&`, `~` more tightly than both.
    assert_eq!(at("v1 a 0 {1 | 1 & 0}\nr1 a 0 1", "a"), 1.0);
    // `^` is no exclusive or.
    assert_eq!(at("v1 a 0 {3^1}\nr1 a 0 1", "a"), 3.0);
}

#[test]
fn the_names_of_pspice() {
    // In ngspice's PSpice mode `vt` is `(temper + 273.15) * 8.6173303e-5`.
    close(at(".param x={vt}\nv1 a 0 {x}\nr1 a 0 1", "a"), 300.15 * 8.6173303e-5, 1e-7);
    close(at("v1 a 0 {vt}\nr1 a 0 1\n.temp 85", "a"), BOLTZMANN * 358.15 / CHARGE, 1e-12);
    assert_eq!(at("v1 a 0 {temp}\nr1 a 0 1\n.temp 85", "a"), 85.0);
    // In a behavioural source as well.
    close(at("b1 a 0 v=v(b)*vt+temp\nv1 b 0 1\nr1 a 0 1\n.options temp=50", "a"), 50.0 + BOLTZMANN * 323.15 / CHARGE, 1e-12);
    // `gmin` is the option, wherever the card stands and even if a parameter gives it.
    assert_eq!(at("v1 a 0 {gmin*1e12}\nr1 a 0 1", "a"), 1.0);
    close(at("v1 a 0 {gmin*1e10}\nr1 a 0 1\n.options gmin=1e-10", "a"), 1.0, 1e-12);
    close(at("b1 a 0 v=gmin*1e10\nr1 a 0 1\n.param g=2e-10\n.options gmin={g}", "a"), 2.0, 1e-12);
    // One's own parameter of that name counts, also from a caller, and an argument of a function.
    let own = ".param vt=0.7 temp=1 gmin=2\nv1 a 0 {vt+temp+gmin}\nr1 a 0 1\nx1 b sub\n.subckt sub o\nv1 o 0 {vt+temp+gmin}\nr1 o 0 1\n.ends";
    close(at(own, "a"), 3.7, 1e-15);
    close(at(own, "b"), 3.7, 1e-15);
    assert_eq!(at(".func f(vt) {2*vt}\nv1 a 0 {f(3)}\nr1 a 0 1", "a"), 6.0);
}

/// An option that a program sets, and not the deck, is the one that expressions see.
#[test]
fn the_option_gmin_of_a_program_reaches_the_expressions() {
    let mut design = design("title\nv1 a 0 {gmin*1e9}\nr1 a 0 1\n.options gmin=1e-10\n.op\n.end\n");
    design.set_option("gmin", 1e-9).unwrap();
    close(design.run().unwrap().plots[0].signal("a").unwrap()[0], 1.0, 1e-12);
}

#[test]
fn a_model_card_gives_the_temperature_of_its_resistors() {
    // 300.15 K and 1 kohm, whatever the temperature of the circuit is.
    let deck = |card: &str, line: &str| format!("vac c 0 0 ac 1\nr1 c a 1k noisy=0\nr2 a 0 rm {line}\n.model rm res(r=1k {card})\n.options temp=127");
    let (all, hot) = (FOUR_KT * 1e3 / 4.0, FOUR_KT * 1e3 / 4.0 * 400.15 / 300.15);
    close(noise(&deck("", ""), "a"), hot, 1e-9);
    close(noise(&deck("t_abs=27", ""), "a"), all, 1e-9);
    assert_eq!(noise(&deck("t_abs=-273.15", ""), "a"), 0.0);
    // The line comes first, and a difference counts from the card.
    close(noise(&deck("t_abs=-273.15", "temp=27"), "a"), all, 1e-9);
    close(noise(&deck("t_abs=0", "dtemp=27"), "a"), all, 1e-9);
    // The value goes with it: `tc1` from 27 degrees on.
    let half = |card: &str, value: &str| at(&format!("v1 a 0 1\nr1 a b 1k\nr2 b 0 {value} rm\n.model rm r(tc1=10m {card})\n.options temp=127"), "b");
    close(half("", "1k"), 2.0 / 3.0, 1e-12);
    close(half("t_abs=77", "1k"), 1.5 / 2.5, 1e-12);
    // A resistor whose value is an expression has a model card like any other.
    close(half("t_abs=77", "r={1k+0*v(a)}"), 1.5 / 2.5, 1e-12);
    let live = |card: &str| format!("vac c 0 0 ac 1\nr1 c a 1k noisy=0\nr2 a 0 rm r={{1k+0*v(a)}}\n.model rm res({card})\n.options temp=127");
    close(noise(&live("t_abs=27"), "a"), all, 1e-9);
    assert_eq!(noise(&live("t_abs=-273.15"), "a"), 0.0);

    let said = "r2: model 'rm': 't_abs' is -300, below -273.15 degrees Celsius";
    assert_eq!(refused(&format!("{}\n.op", deck("t_abs=-300", ""))), said);
    assert_eq!(refused(&format!("{}\n.op", live("t_abs=-300"))), said);
}

/// What is another simulator's, by its name.
#[test]
fn what_stays_refused() {
    for (lines, said) in [
        ("s1 a b c 0 sm\n.model sm vswitch(vhon=1)", "s1: model 'sm' has an unknown parameter 'vhon'"),
        ("s1 a b c 0 sm\n.model sm vswitch(td=1n)", "s1: model 'sm' has an unknown parameter 'td'"),
        ("s1 a b c 0 sm\n.model sm switch(on=1 off=0)", "deck.cir:3: models of type 'switch' are not supported (needed for 'sm')"),
        ("s1 a b c 0 sm\n.model sm iswitch", "deck.cir:2: model 'sm' describes a current-controlled switch, not a voltage-controlled switch"),
        ("vm c 0 0\nw1 a b vm sm\n.model sm vswitch", "deck.cir:3: model 'sm' describes a voltage-controlled switch, not a current-controlled switch"),
        ("s1 a b sm control={v(c)}\n.model sm vswitch", "deck.cir:2: 's1' needs 4 nodes, but has 3"),
        ("s1 a b sm off control={v(c)}\n.model sm vswitch", "deck.cir:2: 's1' has no model"),
        ("c1 a 0 1n cm\n.model cm c(t_abs=27)", "c1: model 'cm' has an unknown parameter 't_abs'"),
        ("r3 a 0 1k rm\n.model rm r(t_measured=27)", "r3: model 'rm' has an unknown parameter 't_measured'"),
    ] {
        assert_eq!(refused(&format!("{lines}\nr1 a 0 1\nr2 b c 1\nrc c 0 1\n.op")), said, "{lines}");
    }
}

/// PSpice's exclusive or would be 0 here. The power is 1, and that must not pass in silence.
#[test]
fn a_power_of_two_conditions_is_pointed_out() {
    let said = "'^' is the power here, as in ngspice, and no exclusive or as in PSpice: between two conditions write '!='";
    for (text, warned) in [
        ("(v(1)>0)^(v(1)>-1)", true),
        ("~(v(1)>2)^((v(1)>0)&(v(1)<3))", true),
        ("(v(1)>0)!=(v(1)>-1)", false),
        ("(v(1)>0)^2", false),
        ("v(1)^(v(1)>0)", false),
    ] {
        let found = run(&format!("v1 1 0 1\nb1 2 0 v={text}\n.op")).warnings;
        assert_eq!(found.iter().any(|w| w.contains(said)), warned, "{text}: {found:?}");
    }
}
