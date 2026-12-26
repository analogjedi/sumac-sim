/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Vectors, plots, output and files. Where nothing else is said, the expected lines are those
//! that ngspice 47 printed for the same block.

mod common;

use common::{block, output, with, Stand};

#[test]
fn let_makes_and_changes_vectors() {
    let cases = [
        ("let a = 3\nprint a", "a = 3.000000e+00\n"),
        ("let a1 = {1+2}\nprint a1", "a1 = 3.000000e+00\n"),
        ("let x = 7\nlet y = {$&x}*2\nprint y", "y = 1.400000e+01\n"),
        ("set n = -5\nlet z = 1-$n\nprint z", "z = 6.000000e+00\n"),
        ("let q = 1 > 2\nlet p = 2 gt 1\nprint q p", "q = 0.000000e+00\np = 1.000000e+00\n"),
        ("let a = '3 + 5'\nprint a", "a = 8.000000e+00\n"),
        ("let v = vector(3)\nlet v[1] = 7\nlet v[2] = v[1]*2\nprint v[0] v[1] v[2]", "v[0] = 0.000000e+00\nv[1] = 7.000000e+00\nv[2] = 1.400000e+01\n"),
        ("let i = 2\nlet v = vector(3)\nlet v[i-1] = 9\nprint v[i - 1]", "v[i - 1] = 9.000000e+00\n"),
        ("let v(zz) = 3\nprint zz v(zz)", "zz = 3.000000e+00\nv(zz) = 3.000000e+00\n"),
        ("let pi = 3\nprint pi", "pi = 3.000000e+00\n"),
        ("set i = 7\nlet v7 = 42\nprint v{$i}\nlet w{$i} = 3\nlet u = v{$i} + w$i\nprint u", "v7 = 4.200000e+01\nu = 4.500000e+01\n"),
        ("print half", "half = 5.000000e-01\n"),
    ];
    for (text, expected) in cases {
        assert_eq!(output(text), expected, "{text}");
    }
    // A name is looked up in the current plot, then in `const`, and is changed where it was found.
    let text = "let k = 0\nop\nlet k = k + 1\nlet fresh = 5\nprint const.k op1.fresh\nset p = $curplot\nsetplot const\nlet {$p}.more = 6\nprint {$p}.more";
    assert_eq!(output(text), "const.k = 1.000000e+00\nop1.fresh = 5.000000e+00\nop1.more = 6.000000e+00\n");
    assert_eq!(output("op\nlet a = 9\nprint v(a)\nlet b1 = a\nunlet b1\nunlet nosuch\nop\nprint a"), "v(a) = 9.000000e+00\na = 2.000000e+00\n");
    // A counter that was made before the first analysis lies in the plot const.
    let h = block("let k = 4\nop\nunlet k\nprint k\nunlet const.k\nlet m = 5\nac dec 1 1 10\nunlet op1.m\nsetplot op1\necho $?k");
    assert_eq!((&h.out[..], &h.err[..]), ("k = 4.000000e+00\n0\n", ""));
    assert_eq!(h.ended.told, ["d:3: 'unlet' looks in the current plot only: 'k' of the plot 'const' stays, 'unlet const.k' removes it"]);
    assert_eq!(block("let k = 4\nunlet k\nprint k").err, "d:3: there is no signal, parameter or constant 'k'\n");
}

#[test]
fn let_says_what_is_wrong() {
    let cases = [
        ("let a[0] = 9", "there is no vector 'a' of which an element could be set: make it first, 'let a = vector(10)'"),
        ("let v = vector(3)\nlet v[5] = 1", "'v[5]': the vector has 3 elements, from 0 to 2"),
        ("let v = vector(3)\nlet v[-1] = 1", "'v[-1]': the vector has 3 elements, from 0 to 2"),
        ("let v = vector(3)\nlet v[0,1] = 5", "'v[0,1]': one element can be set, not a range"),
        ("let v = vector(3)\nlet v[0] = j(1)", "'v' is real and cannot take a complex value"),
        ("let v = vector(3)\nlet v[0] = vector(3)", "'v[0]' takes one value, not 3"),
        ("let u", "the form is 'let NAME = EXPRESSION'"),
        ("let 5 = 3", "'5' is no name for a vector"),
        ("let a+b = 3", "'a+b' is no name for a vector"),
        ("let x y = 3", "'x y' is no name for a vector"),
        ("let x =", "the value of 'x' is missing"),
        ("let x = nosuch", "there is no signal, parameter or constant 'nosuch'"),
        // ngspice drops the braces and gives 7.
        ("let x = {1+2}*3", "'{1+2}': braces do not group in a block, ngspice drops them and works out what is left. Write '( )'"),
        ("dc v1 0 1 0.5\nunlet v-sweep", "'v-sweep' stays: the other vectors of dc1 are drawn over it"),
    ];
    for (text, expected) in cases {
        let h = block(text);
        assert_eq!((h.err.split_once(": ").unwrap_or_default().1.trim_end(), h.ended.failed), (expected, 1), "{text}");
    }
}

#[test]
fn print_shows_numbers_and_tables() {
    let cases = [
        ("print a b", "a = 2.000000e+00\nb = 1.000000e+00\n"),
        ("print v(a) i(v1) v1#branch v(a,b)", "v(a) = 2.000000e+00\ni(v1) = -1.00000e-03\nv1#branch = -1.00000e-03\nv(a,b) = 1.000000e+00\n"),
        ("print a -b", "a -b = 1.000000e+00\n"),
        ("print a, b", "a = 2.000000e+00\nb = 1.000000e+00\n"),
        ("print a , b", "a , b = 2.000000e+00,1.000000e+00\n"),
        ("print (a) (b)", "(a) = 2.000000e+00\n(b) = 1.000000e+00\n"),
        ("print V(A)*2", "v(a)*2 = 4.000000e+00\n"),
        ("print all", "a = 2.000000e+00\nb = 1.000000e+00\nv1#branch = -1.00000e-03\n"),
        ("print allv", "a = 2.000000e+00\nb = 1.000000e+00\n"),
        ("print alli", "v1#branch = -1.00000e-03\n"),
        ("set numdgt = 3\nprint a i(v1)", "a = 2.000e+00\ni(v1) = -1.00e-03\n"),
        ("print line a", "a = 2.000000e+00\n"),
    ];
    for (text, expected) in cases {
        assert_eq!(output(&format!("op\n{text}")), expected, "{text}");
    }
    let rule = "-".repeat(80);
    let head = |columns: &str| format!("{0:33}small circuit\n{0:33}DC transfer characteristic\n{rule}\nIndex   {columns}\n{rule}\n", "");
    // A shorter vector leaves its place empty.
    assert_eq!(
        output("dc v1 0 1 0.5\nlet one = vecmax(b)\nprint a one"),
        head("v-sweep         a               one             ") + "0\t0.000000e+00\t0.000000e+00\t5.000000e-01\t\n1\t5.000000e-01\t5.000000e-01\t\t\t\n2\t1.000000e+00\t1.000000e+00\t\t\t\n"
    );
    assert_eq!(output("dc v1 0 1 0.5\nprint v-sweep"), head("v-sweep         ") + "0\t0.000000e+00\t\n1\t5.000000e-01\t\n2\t1.000000e+00\t\n");
    assert_eq!(output("dc v1 0 1 0.5\nprint line 3 a[1,2]"), "3 = 3.000000e+00\na[1,2] = (  5.000000e-01\t1.000000e+00\t)\n");
    // A line ends after five numbers, or after three complex ones, as in ngspice.
    let zeros = |n: usize| vec!["0.000000e+00"; n].join("\t");
    assert_eq!(output("let z = 0*vector(6)\nprint line z"), format!("z = (  {}\n\t0.000000e+00\t)\n", zeros(5)));
    assert_eq!(output("let z = 0*vector(5)\nprint line z"), format!("z = (  {}\n\t)\n", zeros(5)));
    assert_eq!(output("let z = (1,2)*(vector(4)+1)\nprint line z"),
        "z = (  1.000000e+00,2.000000e+00\t2.000000e+00,4.000000e+00\t3.000000e+00,6.000000e+00\n\t4.000000e+00,8.000000e+00\t)\n");
    assert_eq!(output("dc v1 0 1 0.5\nprint line a b"), "a = (  0.000000e+00\t5.000000e-01\t1.000000e+00\t)\nb = (  0.000000e+00\t2.500000e-01\t5.000000e-01\t)\n");
    let table = output("ac dec 1 1 10\nprint b vm(b)");
    assert!(table.ends_with("0\t1.000000e+00\t5.000000e-01,\t0.000000e+00\t5.000000e-01\t\n1\t1.000000e+01\t3.000000e-01,\t-4.00000e-01\t5.000000e-01\t\n"), "{table}");
    // As data the columns of one table are equally long.
    let tables = block("dc v1 0 1 0.5\nlet one = 1\nprint a one\nprint one").ended.tables;
    let names = |k: usize| tables[k].columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(" ");
    assert_eq!((tables.len(), names(0), names(1)), (2, "v-sweep a".into(), "one".into()));
}

#[test]
fn output_goes_to_files() {
    let h = block("op\nprint a b > po.txt\nprint b >> po.txt\necho a>F1\necho b >> F1\necho 1 > f5 2\nset n = 3\necho x > out{$n}.txt\nlisting > l.txt\nprint 3 > 2");
    assert_eq!((h.out.as_str(), h.err.as_str()), ("", ""));
    let expected = [("po.txt", "a = 2.000000e+00\nb = 1.000000e+00\nb = 1.000000e+00\n"), ("F1", "a\nb\n"), ("f5", "1 2\n"), ("out3.txt", "x\n"), ("l.txt", "small circuit\nv1 a 0 2\n"), ("2", "3 = 3.000000e+00\n")];
    for (name, text) in expected {
        assert_eq!(h.files.get(name).map(String::as_str), Some(text), "{name}");
    }
    assert_eq!(h.files.len(), expected.len());
    let h = block("echo x >\necho a > /tmp/x\nprint (2 > 1)");
    assert_eq!((h.out.as_str(), h.err.as_str()), ("(2 > 1) = 1.000000e+00\n", "d:1: the name of a file is missing after '>'\nd:2: /tmp/x lies outside\n"));
    // A table keeps its columns: a line with a hole in it is not written.
    let h = block("op\necho r $&b >> t\necho s $&none $&b >> t\necho u $&b >> t");
    assert_eq!((h.files["t"].as_str(), h.ended.failed), ("r 1\nu 1\n", 1));
    // ngspice writes a file `out` here.
    let h = block("set n = 3\necho x > out$n.txt");
    assert_eq!((h.files.len(), h.ended.failed), (0, 1));
}

#[test]
fn wrdata_writes_columns() {
    let file = |text: &str| {
        let h = block(&format!("{text}\nwrdata Out.txt a b"));
        assert_eq!((h.err.as_str(), h.out.as_str()), ("", ""), "{text}");
        h.files["Out.txt"].clone()
    };
    assert_eq!(file("dc v1 0 1 0.5"), " 0.00000000e+00  0.00000000e+00  0.00000000e+00  0.00000000e+00 \n 5.00000000e-01  5.00000000e-01  5.00000000e-01  2.50000000e-01 \n 1.00000000e+00  1.00000000e+00  1.00000000e+00  5.00000000e-01 \n");
    assert_eq!(file("op\nset wr_vecnames"), " a               a               a               b              \n 2.00000000e+00  2.00000000e+00  2.00000000e+00  1.00000000e+00 \n");
    assert_eq!(file("op\nset wr_singlescale\nset numdgt = 3"), " 2.000e+00  2.000e+00  1.000e+00 \n");
    let h = block("ac dec 1 1 10\nset wr_vecnames\nset wr_singlescale\nwrdata x b vm(b) b[1]\nwrdata y nosuch b\nwrdata z\nset appendwrite\nunset wr_vecnames\nwrdata x vm(b)");
    let expected = " frequency       b               b               vm(b)           b[1]            b[1]           \n \
                    1.00000000e+00  5.00000000e-01  0.00000000e+00  5.00000000e-01  3.00000000e-01 -4.00000000e-01 \n \
                    1.00000000e+01  3.00000000e-01 -4.00000000e-01  5.00000000e-01  3.00000000e-01 -4.00000000e-01 \n \
                    1.00000000e+00  5.00000000e-01 \n 1.00000000e+01  5.00000000e-01 \n";
    assert_eq!(h.files["x"], expected);
    // Nothing is written when an item cannot be worked out.
    assert!(!h.files.contains_key("y") && h.ended.failed == 2, "{}", h.err);
}

#[test]
fn write_chooses_what_goes_into_a_raw_file() {
    let raw = |text: &str| {
        let h = block(text);
        assert_eq!(h.err, "", "{text}");
        h.calls.into_iter().filter(|c| c.starts_with("raw ") || c.starts_with("  ")).collect::<Vec<_>>()
    };
    assert_eq!(raw("op\nwrite"), ["raw rawspice.raw append=false ascii=false", "  small circuit, Operating Point: v(a)[1] v(b)[1] i(v1)[1]"]);
    assert_eq!(raw("dc v1 0 1 0.5\nset filetype=ascii\nset appendwrite\nwrite Out.raw a a+ b v1#branch"), ["raw Out.raw append=true ascii=true", "  small circuit, DC transfer characteristic: v-sweep[3] v(a)[3] a+b[3] i(v1)[3]"]);
    // Vectors of another length than the scale make a plot of their own, where ngspice fills
    // them up with zeros.
    assert_eq!(
        raw("dc v1 0 1 0.5\nlet most = vecmax(b)\nset curplottitle = \"Run 1\"\nset curplotname = Sweep\nwrite x.raw most b"),
        ["raw x.raw append=false ascii=false", "  run 1, sweep: v-sweep[3] v(b)[3]", "  run 1, sweep: most[1]"]
    );
    assert_eq!(raw("op\ndc v1 0 1 0.5\nwrite x.raw op1.a b"), ["raw x.raw append=false ascii=false", "  small circuit, Operating Point: op1.a[1]", "  small circuit, DC transfer characteristic: v-sweep[3] v(b)[3]"]);
    let h = block("op\nwrite x.raw nosuch");
    assert_eq!((h.calls.len(), h.ended.failed), (1, 1));
    assert_eq!(output("op\nwrite x.raw a\nset filetype = ascii\nwrite y.raw a"), "binary raw file \"x.raw\"\nASCII raw file \"y.raw\"\n");
}

#[test]
fn plots_are_listed_chosen_and_destroyed() {
    let text = "op\nop\nset curplot = new\necho $curplot\ndestroy op2\nop\ndc v1 0 1 1\nac lin 1 1 1\ntran 1u 3u\necho $curplot : $plots\nset curplottitle = \"My Title\"\nsetplot op1\nsetplot\ndestroy ac2 dc2\ndestroy\necho $curplot\ndestroy all\necho $curplot";
    assert_eq!(
        output(text),
        "unknown2\ntran2 : const op1 unknown2 op2 dc2 ac2 tran2\n\
         List of plots available:\n\n\
         \ttran2\tmy title (Transient Analysis)\n\
         \tac2\tsmall circuit (AC Analysis)\n\
         \tdc2\tsmall circuit (DC transfer characteristic)\n\
         \top2\tsmall circuit (Operating Point)\n\
         \tunknown2\tAnonymous (unknown)\n\
         Current op1\tsmall circuit (Operating Point)\n\
         \tconst\tConstant values (constants)\n\
         tran2\nconst\n"
    );
    let h = block("setplot nosuch\ndestroy const\nsetplot previous\nop\nsetplot previous\nsetplot next\necho $curplot $curplotname: $curplottitle");
    assert_eq!(h.err, "d:1: there is no plot 'nosuch', only const\nd:2: the plot 'const' stays\nd:3: there is no previous plot; 'const' stays the current one\n");
    // A loop that misses them says so in every round, and not with every name.
    assert_eq!(block("repeat 7\nop\nend\ndestroy op9").err, "d:4: there is no plot 'op9', only const op1 op2 op3 op4 op5 op6 op7\n");
    assert_eq!(block("repeat 20\nop\nend\ndestroy op21").err, "d:4: there is no plot 'op21', only const op1 op2 op3 ... op17 op18 op19 op20\n");
    assert_eq!(h.out, "op1 Operating Point: small circuit\n");
}

#[test]
fn display_lists_vectors() {
    let expected = "Here are the vectors currently active:\n\nTitle: small circuit\nName: ac1 (AC Analysis)\n\n    \
                    b                   : voltage, complex, 2 long\n    frequency           : frequency, real, 2 long [default scale]\n    k                   : notype, real, 1 long\n";
    assert_eq!(output("ac dec 1 1 10\nlet k = 1\ndisplay"), expected);
    assert_eq!(output("set curplot = new\ndisplay"), "There are no vectors currently active.\n");
    let h = block("op\nlet p = a*1\nsettype power p\nsettype nosuch p\nsetscale b\ndisplay p b nosuch");
    assert!(h.out.ends_with("    p                   : power, real, 1 long\n    b                   : voltage, real, 1 long [default scale]\n"), "{}", h.out);
    assert_eq!(h.ended.failed, 2);
}

#[test]
fn functions_and_series() {
    let text = "define f(x) x*2\ndefine g(x,y) x + y*f(x)\nprint f(3) g(1,2)\nprint f(1+2)\ndefine h (a) a^2\nprint h(3)\ndefine f(x) x*3\ndefine f(x,y) x-y\nprint f(5) f(5,3)\nundefine h\ndefine";
    assert_eq!(output(text), "f(3) = 6.000000e+00\ng(1,2) = 5.000000e+00\nf(1+2) = 6.000000e+00\nh(3) = 9.000000e+00\nf(5) = 1.500000e+01\nf(5,3) = 2.000000e+00\ng(x,y) = x + y*f(x)\nf(x) = x*3\nf(x,y) = x-y\n");
    // Its own `max` and `par`, the resistance of two in parallel, as every deck for ngspice may.
    let text = "op\ndefine max(x,y) (x gt y) * x + 10\ndefine par(a,b) a*b/(a+b)\nprint max(3,1) par(1k,3k) par('b*2') db(10)";
    assert_eq!(output(text), "max(3,1) = 1.300000e+01\npar(1k,3k) = 7.500000e+02\npar('b*2') = 2.000000e+00\ndb(10) = 2.000000e+01\n");
    // What would never be asked, or would change what other expressions mean.
    let h = block("op\ndefine vm(a) a+1\ndefine db(x) x*7\nprint db(10) vm(b)");
    let stays = |name: &str| format!("'{name}' is a function of this program and stays what it is: take another name\n");
    assert_eq!((h.out.as_str(), h.err), ("db(10) = 2.000000e+01\nvm(b) = 1.000000e+00\n", format!("d:2: {}d:3: {}", stays("vm"), stays("db"))));
    let series = |text: &str| output(&format!("let q = 7\ncompose v {text}\necho $&v"));
    for (text, expected) in [
        ("values 1 2 3k", "1 2 3000"),
        ("values 1 + 2 3", "3 3"),
        ("values q q*2 $&q", "7 14 7"),
        ("values 1,2 3", "1 2 3"),
        ("start=1 stop=2 step=0.25", "1 1.25 1.5 1.75 2"),
        ("start = 0 stop = 10 step = 5", "0 5 10"),
        ("start=1 stop=0 step=-0.5", "1 0.5 0"),
        ("start=1 stop=2 lin=5", "1 1.25 1.5 1.75 2"),
        ("center=5 span=2 step=1", "4 5 6"),
        ("start=1 stop=100 dec=2", "1 3.16228 10 31.6228 100"),
        ("start=1 stop=10 log=3", "1 3.16228 10"),
        ("start=q stop=2*q oct=1", "7 14"),
    ] {
        assert_eq!(series(text), format!("{expected}\n"), "{text}");
    }
    let h = block("compose\ncompose v\ncompose v start=1\ncompose v start=1 stop=2 step=-1\ncompose v start=1 stop=2 random=3\ncompose v start=0 stop=2 dec=3\ncompose v start=0 stop=1e9 step=1e-3\ndefine f\ndefine f(1) x\ndefine f(x) x +");
    assert_eq!(h.ended.failed, 10, "{}", h.err);
}

#[test]
fn commands_for_the_circuit() {
    let text = "op\nlet x = 4\nset r = 2k\nlet third = 1/3\n\
                alter r1 x\nalter r1 = x*1k\nalter r1 = {x*200}\nalter r1 = 3k + 1k\nalter r1 3k\nalter r1 $r\nalter r1 = $&third\n\
                alter r1 resistance 1k\nalter r1 resistance = 2k\nalter @r1[resistance] = 3k\nalter v1 dc = 6\nalter v1 dc -5\nalter @M.X1.M1[W] = 2u\nalter r1 x - 2\n\
                altermod rm tc1 = 0.02\naltermod @nch[vto] = 0.7\naltermod nch pch vto = x/10\naltermod nch vto 0.5\n\
                alterparam rv = 3k\noption temp = 27 reltol=1e-4 klu\nset temp=127\nset method = Gear\nsave all @m1[id]\nreset\nsetseed 5\n\
                dc temp 0 $&x 1\ntran 1u {$r} uic\nnoise v(b, 0) v1 dec 10 1 1k";
    let expected = "op\nalter r1 4\nalter r1 4000\nalter r1 800\nalter r1 4000\nalter r1 3000\nalter r1 2000\nalter r1 0.3333333333333333\n\
                    alter r1[resistance] 1000\nalter r1[resistance] 2000\nalter r1[resistance] 3000\nalter v1[dc] 6\nalter v1[dc] -5\nalter m.x1.m1[w] 0.000002\nalter r1 2\n\
                    altermod rm(tc1) 0.02\naltermod nch(vto) 0.7\naltermod nch(vto) 0.4\naltermod pch(vto) 0.4\naltermod nch(vto) 0.5\n\
                    alterparam rv 3000\noption temp Some(\"27\")\noption reltol Some(\"1e-4\")\noption temp Some(\"127\")\noption method Some(\"gear\")\nsave all @m1[id]\nreset\noption seed Some(\"5\")\n\
                    dc temp 0 4 1\ntran 1u 2000 uic\nnoise v(b,0) v1 dec 10 1 1k";
    let h = block(text);
    assert_eq!(h.calls.join("\n"), expected);
    // The stand-in runs no noise analysis.
    assert_eq!((h.err.lines().count(), h.ended.told.join("\n")), (1, "d:24: option 'klu' is not supported: ignored".into()), "{}", h.err);
    let h = block("option temp = 27 reltol=1e-4\noption method=Gear\necho $temp $reltol $method\nunset temp\nreset\nunset temp\necho $?temp $?reltol");
    assert_eq!(h.out, "27 0.0001 Gear\n0 0\n");
    assert_eq!(h.err, "d:4: the option 'temp' stays as it is: give it another value, or take all changes back with 'reset'\n");
    let h = block("alter r1\nalter r1 = vector(3)\nalter @v1[pulse] = [ 0 5 ]\naltermod x = 3\naltermod nch file = a\nalterparam sub w = 3\nalter r1 = nosuch\nsave");
    assert_eq!((h.ended.failed, h.calls.len()), (8, 0), "{}", h.err);
}

#[test]
fn what_is_told_once() {
    let h = block("foreach x 1 2\nplot v(a) db(b) vs time xlimit 0 1\nhardcopy a.ps v(a)\nshow r1\nend\nset xbrushwidth = 3\nset sqrnoise\n.tran 1n 1u\nlisting e\nversion\noptran 0 0 0 50n 10u 0\nremzerovec");
    assert_eq!(
        h.ended.told,
        [
            "d:2: 'plot': this program draws nothing; 'write FILE v(a) db(b)' or --raw FILE writes the data",
            "d:3: 'hardcopy': this program draws nothing; 'write FILE v(a)' or --raw FILE writes the data",
            "d:4: 'show' is not a command of this program: nothing is shown. 'print @m1[gm]' shows one value of a device",
            "d:7: 'set sqrnoise' has no effect here: noise spectra stay in V/sqrt(Hz)",
            "d:9: 'listing' shows the netlist as it is read: subcircuits stay calls and expressions stay expressions",
            "d:11: 'optran' has no effect: this program finds an operating point in its own way",
        ]
    );
    assert_eq!((h.err.as_str(), h.out.as_str()), ("d:8: '.tran' is a card and belongs outside the block\n", "small circuit\nv1 a 0 2\na stand-in\n"));
}

#[test]
fn measurements_in_a_block() {
    let h = block("tran 1u 3u\nmeas tran most max v(b)\nlet twice = most*2\nprint twice\nmeas tran early find v(b) at=$&twice\nmeas tran half when v(b)=0.5\nmeas tran");
    assert_eq!(h.out.lines().filter(|l| l.starts_with("most = 2") || l.starts_with("twice = 4") || l.starts_with("early failed") || l.starts_with("half = 5")).count(), 4, "{}", h.out);
    assert_eq!((h.ended.measured.len(), h.ended.failed), (3, 1), "{}", h.err);
    assert_eq!(h.ended.measured[2].value, Some(0.5e-6));
}

#[test]
fn values_that_no_plot_has_are_asked_of_the_circuit() {
    assert_eq!(output("print @R1[r]\nop\nlet p = @r1[r]*i(v1)^2\nprint p"), "@r1[r] = 1.000000e+03\np = 1.000000e-03\n");
    assert_eq!(block("print @r1[x]").ended.failed, 1);
}

#[test]
fn cards_follow_a_block() {
    let after = |text: &str| with(Stand { cards_after: true, ..Stand::default() }, 1000, text);
    let h = after("op\nop\ndestroy op1");
    assert_eq!(h.calls, ["op", "op", "rest [1]", "op"]);
    assert_eq!(h.ended.plots.iter().map(|p| (p.name.as_str(), p.origin)).collect::<Vec<_>>(), [("op2", Some(1)), ("op3", Some(2))]);
    assert_eq!(after("op\nquit").calls, ["op"]);
    let h = after("op\nremcirc\nprint a\nop");
    assert_eq!((&h.calls[..], h.err.as_str()), (&["op".to_string()][..], "d:4: there is no circuit any more: 'remcirc' took it away\n"));
    assert_eq!(after("repeat\nend").calls, [""; 0]);
}

#[test]
fn whether_an_analysis_went_well() {
    let h = block("op\necho $sim_status\ntran 1u\necho $sim_status\nop\necho $sim_status");
    assert_eq!((h.out.as_str(), h.ended.failed), ("0\n1\n0\n", 1));
}

#[test]
fn a_circuit_that_cannot_be_simulated_ends_the_block() {
    // Whatever fails first, the circuit is the reason that counts.
    for first in ["tran 1u", "alter r1", "let x = nosuch"] {
        let h = with(Stand { fault: true, ..Stand::default() }, 1000, &format!("echo a\n{first}\nprint out\necho b"));
        assert_eq!((h.out.as_str(), h.err.as_str(), h.ended.stopped.as_deref()), ("a\n", "", Some("the circuit is at fault")), "{first}");
    }
    assert_eq!(with(Stand { fault: true, ..Stand::default() }, 1000, "echo a").ended.stopped, None);
}

/// The numbers have a mean of 0 and spread as the manual says: one part in 100 off at most with
/// 100,000 of them, and the same in every run.
#[test]
fn random_numbers() {
    let near = |text: &str, want: f64| {
        let h = output(&format!("let r = {text}\nprint mean(r) stddev(r)"));
        let found: Vec<f64> = h.lines().map(|l| l.split(" = ").nth(1).unwrap().parse().unwrap()).collect();
        assert!(found[0].abs() < 0.01 && (found[1] - want).abs() < 0.01, "{text}: {found:?}");
    };
    near("sgauss(vector(100000))", 1.0);
    near("sunif(vector(100000))", 1.0 / 3f64.sqrt());
    near("exponential(unitvec(100000)) - 1", 1.0);
    near("poisson(4*unitvec(100000)) - 4", 2.0);
    // 0, 1 or 2.
    near("rnd(3*unitvec(100000)) - 1", (2.0f64 / 3.0).sqrt());

    let two = "define gauss(nom, var) (nom + nom*var*sgauss(0))\nlet a = gauss(5, 0.1)\nlet b = gauss(5, 0.1)\nprint a b\n";
    let first = output(two);
    assert_eq!(first, output(two));
    let [a, b] = first.lines().collect::<Vec<_>>()[..] else { panic!("{first}") };
    assert_ne!(a[1..], b[1..]);
    // A seed begins a row of its own, and the same seed the same row.
    let seeds = "setseed 7\nlet x = sunif(0)\nsetseed 8\nlet y = sunif(0)\nsetseed 7\nlet z = sunif(0)\nif x = z and x <> y\necho same\nend";
    assert_eq!(output(seeds), "same\n");
}

#[test]
fn plots_come_out_with_what_was_added() {
    let h = with(Stand::default(), 1000, "op\nop\nlet k = 5\ndestroy op1\nset curplot = new\nlet z = 1");
    let found: Vec<_> = h.ended.plots.iter().map(|p| (p.name.as_str(), p.origin, p.vectors.len())).collect();
    assert_eq!(found, [("op2", Some(1), 4), ("unknown2", None, 1)]);
}

/// `v(b)` rises from 0 to 1 V in 1 us and to 2 V in 2 us more, and was solved at 0, 1 and 3 us.
#[test]
fn a_transient_plot_on_a_grid() {
    let grid = output("tran 1u 3u\nlet twice = 2*b\nlet one = 1\nlinearize\nprint time[2] b[2] twice[2] length(b)\necho $plots $curplotname\nsetplot tran1\nlinearize B\ndisplay");
    assert_eq!(
        grid,
        "time[2] = 2.000000e-06\nb[2] = 1.500000e+00\ntwice[2] = 3.000000e+00\nlength(b) = 4.000000e+00\n\
         const tran1 tran2 Transient Analysis (linearized)\n\
         Here are the vectors currently active:\n\nTitle: small circuit\nName: tran3 (Transient Analysis (linearized))\n\n    \
         b                   : voltage, real, 4 long\n    time                : time, real, 4 long [default scale]\n"
    );
    // The grid of the analysis that made the plot, or one of the user.
    let own = output("tran 1u 3u\ntran 0.5u 3u\nsetplot tran1\nlinearize b\nprint length(b)\nsetplot tran2\nlet lin-tstart = 1u\nlet lin-tstop=2u\nlet lin-tstep = 0.25u\nlinearize b\nprint length(b) b[1]");
    assert_eq!(
        own,
        "length(b) = 4.000000e+00\n\
         linearize tstart is set to: 1.000000e-06\nlinearize tstop is set to: 2.000000e-06\nlinearize tstep is set to: 2.500000e-07\n\
         length(b) = 5.000000e+00\nb[1] = 1.125000e+00\n"
    );
    let wrong = [
        ("op\nlinearize", "only a transient analysis can be put on an even grid, and 'op1' is none"),
        ("tran 0 3u\nlinearize", "the analysis was given no step: 'tran STEP STOP' does that, or 'let lin-tstep = STEP'"),
        ("tran 1u 3u\nlinearize nosuch", "there is no signal 'nosuch' in tran1"),
        ("tran 1u 3u\nlet one = 1\nlinearize one", "'one' is not as long as time"),
        ("tran 1u 3u\nlet lin-tstep = -1\nlinearize", "the grid needs a step above zero"),
    ];
    for (text, expected) in wrong {
        let h = block(text);
        assert_eq!((h.err.split_once(": ").unwrap_or_default().1.trim_end(), h.ended.failed, h.ended.plots.len()), (expected, 1, 1), "{text}");
    }
    // Those that are there are done.
    let h = block("tran 1u 3u\nlinearize b np=65536\nprint length(b)");
    assert_eq!((h.err.as_str(), h.out.as_str()), ("d:2: there is no signal 'np=65536' in tran1\n", "length(b) = 4.000000e+00\n"));
}

/// Four rows of 0, 1, 1.5 and 2 V: their sum over 4, twice (0 - 1.5) - i (1 - 2) over 4, and the
/// alternating sum over 4.
#[test]
fn spectra_and_harmonics() {
    let lines = output("tran 1u 3u\nlinearize\nset specwindow=none\nfft v(b)\nprint b[0] b[1] b[2] frequency[1]\ndisplay b\nsetplot tran2\nfft 2*b all\nprint mag(b[2]) mag(sp3.v(b)[2])");
    assert_eq!(
        lines,
        "FFT: Time span: 4e-06 s, input length: 4, zero padding: 0\nFFT: Frequency resolution: 250000 Hz, output length: 3\n\
         b[0] = 1.125000e+00,0.000000e+00\nb[1] = -7.50000e-01,5.000000e-01\nb[2] = -3.75000e-01,0.000000e+00\nfrequency[1] = 2.500000e+05\n\
         Here are the vectors currently active:\n\nTitle: small circuit\nName: sp2 (Spectrum)\n\n    b                   : voltage, complex, 3 long\n\
         FFT: Time span: 4e-06 s, input length: 4, zero padding: 0\nFFT: Frequency resolution: 250000 Hz, output length: 3\n\
         mag(b[2]) = 3.750000e-01\nmag(sp3.v(b)[2]) = 3.750000e-01\n"
    );
    // From 1 us to 3 us the signal is a ramp of 1 V: harmonic n has 1/(pi n).
    let h = block("tran 1u 3u\nset nfreqs = 3\nfourier 500k v(b)\nprint thd11 thd11/50-1 lt 1e-9\nset nfreqs = 4\nfourier 500k b 2*b\nprint thd21/thd22");
    assert_eq!(h.err, "");
    assert!(h.out.starts_with("Fourier analysis for v(b):\n  No. Harmonics: 3, THD: 50 %\n\nHarmonic Frequency"), "{}", h.out);
    let row = |k: usize| h.out.lines().nth(5 + k).unwrap().split_whitespace().map(|w| w.parse::<f64>().unwrap()).collect::<Vec<_>>();
    assert_eq!(row(0)[..3], [0.0, 0.0, 1.5]);
    for n in [1.0, 2.0] {
        let row = row(n as usize);
        assert_eq!(row[..2], [n, n * 5e5]);
        // The ramp falls against its sines, so they stand at half a turn, whichever its sign.
        assert!((row[2] * std::f64::consts::PI * n - 1.0).abs() < 1e-5 && row[3].abs() == 180.0 && row[4] == 1.0 / n, "{row:?}");
    }
    assert!(h.out.contains("thd11 = 5.000000e+01\nthd11/50-1 lt 1e-9 = 1.000000e+00\n") && h.out.ends_with("thd21/thd22 = 1.000000e+00\n"), "{}", h.out);
    assert_eq!(h.ended.fourier.iter().map(|f| (f.signal.as_str(), f.harmonics.len())).collect::<Vec<_>>(), [("v(b)", 3), ("b", 4), ("2*b", 4)]);
    assert_eq!((h.ended.shown.measured, h.ended.shown.tables, h.ended.shown.fourier), (0, 0, 3));

    let wrong = [
        ("op\nfft b", "a spectrum is made of a transient analysis, and 'op1' is none"),
        ("tran 1u 3u\nfft b", "the rows are not evenly spaced in time: 'linearize' puts them on a grid first"),
        ("tran 1u 3u\nlinearize\nfft", "the form is 'fft SIGNAL ...'"),
        ("tran 1u 3u\nlinearize\nfft nosuch", "there is no signal, parameter or constant 'nosuch'"),
        ("tran 1u 3u\nlinearize\nset specwindow=nosuch\nfft b", "'set specwindow = nosuch' names no window: none, rectangular, bartlet, triangle, blackman, blackmanharris, hanning, cosine, hamming, gaussian or flattop"),
        ("tran 1u 3u\nfourier 1 b", "'b': the analysis lasts 3 us, which is less than the 1 s it takes"),
        ("tran 1u 3u\nfourier b", "no signal follows the frequency 'b'"),
        ("tran 1u 3u\nset nfreqs=0\nfourier 500k b", "'set nfreqs' takes a whole number from 1 to 10000"),
        ("op\nfourier 1k b", "'b': only a transient analysis has a Fourier analysis"),
    ];
    for (text, expected) in wrong {
        let h = block(text);
        assert_eq!((h.err.split_once(": ").unwrap_or_default().1.trim_end(), h.ended.failed), (expected, 1), "{text}");
    }
}
