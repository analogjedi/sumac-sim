/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Words, variables, conditions and loops. Where nothing else is said, the expected lines are
//! those that ngspice 47 printed for the same block.

mod common;

use common::{block, lines, output, with, Stand};
use sumac_script::read;

#[test]
fn echo_prints_words() {
    let cases = [
        ("echo a   b\tc", "a b c"),
        ("echo a,b c , d", "a b c , d"),
        ("echo a, b x,y ,z", "a b x y ,z"),
        ("echo (1, 2, 3) v(a, b) f(a,b) \"p, q\", r", "(1, 2, 3) v(a, b) f(a,b) p, q r"),
        ("echo \"two  blanks\" 'and  here'", "two  blanks and  here"),
        ("echo don't", "don't"),
        ("echo \\\"q\\\" a\\\\b", "\"q\" a\\b"),
        ("echo \"a\\b\"", "a\\b"),
        ("echo {x} a{b}c", "x abc"),
        ("echo 5$ now", "5"),
        ("echo a$", "a$"),
        ("echo TT 1.50 2K", "TT 1.50 2K"),
        ("echo", ""),
        ("echo cost: $5", "cost:"),
    ];
    for (text, expected) in cases {
        assert_eq!(block(text).out, format!("{expected}\n"), "{text}");
    }
    assert_eq!(output("echo -n a\necho -n \" b\"\necho c\necho -n end"), "a bc\nend\n");
}

#[test]
fn variables_are_put_in() {
    assert_eq!(output("echo {$inputdir}/x.lib"), "decks/x.lib\n");
    let set = "set a = 5\nset t = \"x y\"\nset l = ( 1 2 3 )\nset q = ( p \"q r\" s )\nset e = ( )\nset on\n";
    let cases = [
        ("echo {$a}x $a/b $a:b $a+b $a$a", "5x 5/b 5:b 5+b 55"),
        ("echo \"$a\" '$a'", "5 5"),
        ("echo $?a $?nosuch $?on $on", "1 0 1 TRUE"),
        ("echo $l $#l $l[1] $l[2-3] $l[3-1] $l[-2] $l[2-] $l[0]", "1 2 3 3 1 2 3 3 2 1 1 2 2 3 1"),
        ("echo x$l y", "x1 2 3 y"),
        ("echo $l[4]", ""),
        ("echo $q[2] $#q $#e", "q r 3 0"),
        ("set i = 2\nlet k = 3\necho $l[$i] $l[$&k]", "2 3"),
        ("let k = 3\necho $&k:$&k $&k/$&k,$&k", "3:3 3/3 3"),
        ("echo $t", "x y"),
        ("set n = ( $l t )\necho $#n $n", "4 1 2 3 t"),
        ("echo $A", "5"),
        ("echo $ a", ""),
    ];
    for (text, expected) in cases {
        assert_eq!(output(&format!("{set}{text}")), format!("{expected}\n"), "{text}");
    }
}

#[test]
fn numbers_in_variables() {
    // What looks like a number is one, and is shown with six digits.
    for (word, shown) in [("007", "7"), ("1.50", "1.5"), ("1meg", "1000000"), ("-123456789", "-123456789"), ("1e-12", "1E-12"), ("123456789012", "1.23457E+11"), ("1234567.5", "1.23457E+06"), ("-5.5e3", "-5500"), ("10mV", "0.01"), ("+3", "3")] {
        assert_eq!(output(&format!("set x = {word}\necho $x")), format!("{shown}\n"), "{word}");
    }
    // Not in double quotes: `out_$x.txt` with a voltage of "1.80".
    for (value, shown) in [("\"007\"", "007"), ("\"1.80\"", "1.80"), ("\"2k\"", "2k"), ("'2k'", "2000"), ("( \"1.80\" 1.80 )", "1.80 1.8")] {
        assert_eq!(output(&format!("set x = {value}\necho $x")), format!("{shown}\n"), "{value}");
    }
    assert_eq!(output("set x = \"2k\"\nlet y = $x + 1\nprint y\nset z = $x\necho $z\nset numdgt = \"3\"\nprint y"), "y = 2.001000e+03\n2000\ny = 2.001e+03\n");
    // A variable shows whole numbers whole, a vector six digits, also by way of a `foreach`.
    assert_eq!(output("let k = 1234567\nset x = $&k\necho $x $&k\nforeach y $&k $x\necho $y\nlet z = $y - k\nprint z\nend"),
        "1234567 1.23457E+06\n1.23457E+06\nz = 0.000000e+00\n1234567\nz = 0.000000e+00\n");
    // ngspice makes numbers of these, 2E-09, 3000, 1.2 and 0, and drops the rest.
    for word in ["2n3904", "3k3", "1.2.3", "0x10"] {
        assert_eq!(output(&format!("set x = {word}\necho $x")), format!("{word}\n"));
    }
    // Shown with six digits, but worked with as it is; ngspice loses the rest here.
    assert_eq!(output("let third = 1/3\nset s = $&third\necho $s\nlet back = $s*3 - 1\nprint back"), "0.333333\nback = 0.000000e+00\n");
    assert_eq!(output("let v = vector(3)/3\necho $&v\nforeach x $&v\nlet y = $x*3 - 1\nend\nprint y"), "0 0.333333 0.666667\ny = 1.000000e+00\n");
}

#[test]
fn set_in_all_its_forms() {
    assert_eq!(output("set x=5\nset y= 6\nset z =7\nset p=1 q=2 r\necho $x $y $z $p $q $r"), "5 6 7 1 2 TRUE\n");
    assert_eq!(output("set w = one two\necho $w $?two"), "one 1\n");
    assert_eq!(output("set h = abc=def\nset v = (a)\nset g = v(out)\necho $h $v $g"), "abc=def (a) v(out)\n");
    // Case is lost unless `setcs` keeps it.
    assert_eq!(output("set a = \"Ab C\"\nsetcs b = \"Ab C\"\necho $a $b"), "ab c Ab C\n");
    // Only what is typed loses it, not what a variable puts in: a path has to stay what it is.
    assert_eq!(output("setcs b = \"Ab C\"\nset c = \"Xx/$b\"\nset l = ( $b Dd )\necho $c $l\nforeach f $b/Yy Zz\necho $f\nend"), "xx/Ab C Ab C dd\nAb C/yy\nzz\n");
    assert_eq!(output("setcs R = 1\nset r = 2\nset Q = 3\necho $R $r $Q $q $?Q\nunset R\necho $R"), "1 2 3 3 1\n2\n");
    assert_eq!(output("set u=(1 2 3)\necho $#u $u"), "3 1 2 3\n");
    assert_eq!(output("set a = 1\nunset a\nunset nosuch\necho $?a"), "0\n");
    assert_eq!(output("set b = 2 a = 1\nset"), "a\t1\nb\t2\n");
    assert_eq!(block("set x =\necho $?x").err, "d:1: the value of 'x' is missing after '='\n");
    assert_eq!(block("set l = ( 1 2").err, "d:1: ')' is missing at the end of the list 'l'\n");
    assert_eq!(block("set l = ( 1 2 )t").err, "d:1: a blank is missing behind the ')' of the list 'l'\n");
    assert_eq!(block("set l = ( 1) 2 )").err, "d:1: ')' is no name\n");
    // As in ngspice, but there without a word.
    let h = block("set k = ( 5 6 7 )\nset l = $k\necho $l $?6 $?8");
    assert_eq!((&h.out[..], &h.ended.told[..]), ("5 1 0\n", &["d:2: 'set' made a variable named '6'. The values of a list stand in parentheses: 'set l = ( $k )'".to_string(),
        "d:2: 'set' made a variable named '7'. The values of a list stand in parentheses: 'set l = ( $k )'".to_string()][..]));
}

#[test]
fn what_is_not_there_is_an_error_and_the_block_goes_on() {
    let h = block("echo a $nosuch b\necho $&nosuch\nset x = $nosuch\necho $?x\nbogus 1\necho end");
    assert_eq!(h.out, "a b\n\n0\nend\n");
    assert_eq!(
        h.err,
        "d:1: there is no variable 'nosuch'\n\
         d:2: '$&nosuch': there is no signal, parameter or constant 'nosuch'\n\
         d:3: there is no variable 'nosuch'\n\
         d:5: 'bogus' is not a command of this program\n"
    );
    assert_eq!(h.ended.failed, 4);
    // ngspice takes the two characters into the name as well.
    let h = block("set out = a\necho $out-1 $out.raw");
    assert_eq!(h.err, "d:2: there is no variable 'out-1': '-' belongs to the name. Write '{$out}-1'\nd:2: there is no variable 'out.raw': '.' belongs to the name. Write '{$out}.raw'\n");
    assert_eq!(output("set out = a\necho {$out}-1 {$out}.raw"), "a-1 a.raw\n");
    assert_eq!(block("echo $$").ended.failed, 1);
    assert_eq!(block("echo a{b,c}d").err, "d:1: '{b,c}': braces with a comma in them are not taken here, nor by ngspice\n");
}

#[test]
fn conditions() {
    let test = |c: &str| output(&format!("op\nlet x = 2\nif {c}\necho yes\nelse\necho no\nend"));
    for c in ["x = 2", "x eq 2 and v(b) eq 1", "( x eq 2 ) and ( b eq 1 )", "$&x = 2", "x > 1 & b < 3", "x >= 2", "x <= 2", "abs(x - 2) < 1e-9", "vector(3)", "(x = 2)", "'x = 2'", "$?curplot", "not 0"] {
        assert_eq!(test(c), "yes\n", "{c}");
    }
    for c in ["x <> 2", "0", "x > 2", "$?nosuch", "not x"] {
        assert_eq!(test(c), "no\n", "{c}");
    }
    // ngspice asks no more of an empty variable.
    assert_eq!(output("set x = \"\"\nif $x\necho yes\nelse\necho no\nend"), "no\n");
    let h = block("if nosuch\necho yes\nelse\necho no\nend\nif\necho yes\nend\nif 1 == 1\necho yes\nend\nwhile nosuch\nend");
    assert_eq!(h.out, "no\n");
    assert_eq!(
        h.err,
        "d:1: there is no signal, parameter or constant 'nosuch'\n\
         d:6: a condition is missing\n\
         d:9: '==' in '1 == 1': write '='\n\
         d:12: there is no signal, parameter or constant 'nosuch'\n"
    );
}

#[test]
fn loops() {
    assert_eq!(output("let i = 0\nwhile i < 3\nif i = 1\nlet i = i + 1\ncontinue\nend\necho i $&i\nlet i = i + 1\nendwhile"), "i 0\ni 2\n");
    assert_eq!(output("let i = 10\ndowhile i < 3\necho once $&i\nlet i = i + 1\nend"), "once 10\n");
    assert_eq!(output("repeat 2\necho r\nendrepeat\nrepeat 0\necho never\nend\nset n = 3\nrepeat $n\necho -n x\nend"), "r\nr\nxxx\n");
    assert_eq!(output("foreach x a b\necho $x\nendforeach\necho last $x"), "a\nb\nlast b\n");
    // Words stay as they were typed, but for their case.
    assert_eq!(output("foreach v 1.50 2K 3e-9 \"x y\" -5 2N3904 1,2\necho $v\nend"), "1.50\n2k\n3e-9\nx y\n-5\n2n3904\n1\n2\n");
    assert_eq!(output("set l = ( p \"q r\" )\nforeach v $l r\necho $v\nend"), "p\nq r\nr\n");
    // ngspice runs this with the values `(1`, `2` and `3)`.
    assert_eq!(output("foreach v ( 1 2 3 )\necho $v\nend\nforeach v (1 2)\necho $v\nend"), "1\n2\n3\n1\n2\n");
    // A parenthesis that closes before the end is part of a word.
    assert_eq!(output("foreach v (1) 2 (3)\necho -n {$v}/\nend\necho\nforeach v ((1) 2)\necho -n {$v}/\nend\necho"), "(1)/2/(3)/\n(1)/2/\n");
    assert_eq!(output("set l = ( a (2) b f(x) last )\nset m=((1) (2))\necho $#l $l $#m $m"), "5 a (2) b f(x) last 2 (1) (2)\n");
    // One in quotes or out of a variable is a character.
    assert_eq!(output("set l = ( \"a ) b\" c )\nset m = ( \":)\" x '(' y )\nset s = ')'\nset n = ( $s ($l) x )\necho $#l $l $#m $m $#n $n"), "2 a ) b c 4 :) x ( y 4 ) (a ) b c) x\n");
    assert_eq!(output("set l = \"( a b )\"\nset m = '('\necho $#l $l $#m $m\nforeach v $l\necho -n {$v}/\nend\necho"), "1 ( a b ) 1 (\n( a b )/\n");
    // Within a word a number has six digits, alone it has all.
    assert_eq!(output("let k = 1/3\nforeach v x$&k $&k\necho $v\nend\nlet d = $v*3 - 1\nprint d"), "x0.333333\n0.333333\nd = 0.000000e+00\n");
    assert_eq!(output("foreach a 1 2 3\nforeach b x y\nif $a = 2\nbreak 2\nend\necho $a $b\nend\nend\necho $a"), "1 x\n1 y\n2\n");
    assert_eq!(output("foreach a 1 2\nforeach b x y\ncontinue 2\nend\necho never\nend\necho $a"), "2\n");
}

#[test]
fn labels() {
    assert_eq!(output("let k = 0\nlabel again\nlet k = k + 1\necho k $&k\nif k < 3\ngoto again\nend\necho done"), "k 1\nk 2\nk 3\ndone\n");
    // ngspice finds a label only behind it.
    assert_eq!(output("goto skip\necho never\nlabel skip\necho end"), "end\n");
    assert_eq!(output("foreach v 1 2 3\nif $v = 2\ngoto out\nend\necho $v\nend\nlabel out\necho out $v"), "1\nout 2\n");
    let h = block("goto nowhere\necho on");
    assert_eq!((h.out.as_str(), h.err.as_str()), ("on\n", "d:1: there is no label 'nowhere' in this list of commands or around it\n"));
}

#[test]
fn what_is_wrong_with_a_statement() {
    let h = block("break\ncontinue\nend\nelse\nforeach\necho never\nend\nrepeat x\necho never\nend\nrepeat -1\necho never\nend\nrepeat 2\nbreak 2\nend\necho on");
    assert_eq!(h.out, "on\n");
    assert_eq!(
        h.err,
        "d:1: 'break' stands in 0 loops, not 1\n\
         d:2: 'continue' stands in 0 loops, not 1\n\
         d:3: there is nothing that this 'end' ends\n\
         d:4: there is no 'if' that this 'else' belongs to\n\
         d:5: the form is 'foreach NAME VALUE ...'\n\
         d:8: 'x' is no number of times. The value of a vector is '$&NAME'\n\
         d:11: cannot repeat -1 times\n\
         d:15: 'break' stands in 1 loops, not 2\n\
         d:15: 'break' stands in 1 loops, not 2\n"
    );
    assert_eq!(read(&lines("echo\nwhile 1\necho"), &mut |_| {}).unwrap_err().message, "d:2: this 'while' has no 'end'");
}

#[test]
fn an_endless_loop_ends() {
    for (text, place) in [
        ("while 1\nend\necho never", 1),
        ("repeat\nend", 1),
        ("label a\ngoto a", 2),
        // Each run of the inner loop is short, and there is no end to them.
        ("repeat\nrepeat 7\nend\nend", 2),
        ("dowhile 1\nif 1\ncontinue\nend\nend", 1),
    ] {
        let h = block(text);
        assert_eq!(h.ended.stopped.as_deref(), Some(format!("d:{place}: gone round 1000 times and taken for endless. 'set looplimit = N' in the block allows more").as_str()), "{text}");
        assert_eq!(h.out, "");
    }
    let h = block("set looplimit = 2000\nlet k = 0\nwhile k < 1500\nlet k = k + 1\nend\necho $&k");
    assert_eq!((h.out.as_str(), h.ended.stopped), ("1500\n", None));
    // It is asked before every statement and every round: 1 while, 2 round, 3 echo, 4 round, 5 echo.
    let h = with(Stand { stop_after: Some(5), ..Stand::default() }, 1000, "while 1\necho x\nend");
    assert_eq!((h.out.as_str(), h.ended.stopped.as_deref()), ("x\nx\n", Some("cancelled")));
    let h = with(Stand { stop_after: Some(50), ..Stand::default() }, 1000, "while 1\nend");
    assert_eq!(h.ended.stopped.as_deref(), Some("cancelled"));
}

#[test]
fn a_loop_that_fills_the_memory_ends() {
    let stopped = |text: &str| block(text).ended.stopped;
    let full = |place: usize, rounds: usize| {
        Some(format!(
            "d:{place}: {rounds} rounds have left more than 0.1 MB in memory. 'destroy all' lets go of the plots, 'save' takes fewer signals, and \
             'set memlimit = N' in the block allows N bytes"
        ))
    };
    // Three numbers with names in each plot.
    assert_eq!(stopped("set memlimit = 1e5\nwhile 1\nop\nend"), full(2, 109));
    assert_eq!(stopped("set memlimit = 1e5\nlabel a\nop\ngoto a"), full(4, 109));
    let thousand = "x".repeat(1000);
    assert_eq!(stopped(&format!("set memlimit = 1e5\nwhile 1\necho {thousand}\nend")), full(2, 96));
    assert_eq!(stopped(&format!("set memlimit = 1e5\nwhile 1\necho -n {thousand}\nend")), full(2, 101));
    assert_eq!(stopped("set memlimit = 1e5\nwhile 1\ncompose v start=1 stop=1000 step=1\nprint v > f\nend"), full(2, 12));
    assert_eq!(stopped(&format!("set memlimit = 1e5\nset k = {thousand}\nwhile 1\nset x$k = 1\nset k = $k$k\nend")), full(3, 7));
    // What is given back does not count, nor what was there before the loop.
    let endless = Some("d:3: gone round 1000 times and taken for endless. 'set looplimit = N' in the block allows more".to_string());
    assert_eq!(stopped("set memlimit = 1e5\ncompose v start=1 stop=1e5 step=1\nwhile 1\nop\nlet a = 1\nset n = 5\ndestroy all\nend"), endless);
}

#[test]
fn a_line_stays_within_bounds() {
    let h = block("set x = abcdefghij\nrepeat 21\nset x = \"$x$x\"\nend\necho $?x");
    assert_eq!((h.out.as_str(), h.err.as_str()), ("1\n", &*"d:3: the line has more than 10000000 characters once its variables are put in\n".repeat(2)));
    let h = block("compose v values 1 2\nrepeat 24\ncompose v values v v\nend\nlet n = length(v)\nprint n");
    assert_eq!((h.out.as_str(), h.err.as_str()), ("n = 8.388608e+06\n", &*"d:3: 'compose' makes 1 to 1e7 values, not more\n".repeat(2)));
}

#[test]
fn quit_ends_the_block() {
    for (text, code) in [("quit", 0), ("quit 3", 3), ("set e = 2\nforeach x 1 2\nif $x = 1\nquit $e\nend\nend", 2)] {
        let h = block(&format!("{text}\necho never"));
        assert_eq!((h.out.as_str(), h.ended.quit), ("", Some(code)), "{text}");
    }
    assert_eq!(block("quit x\necho on").out, "on\n");
}

#[test]
fn texts_are_compared() {
    for (a, b, d) in [("abc", "abc", 0), ("abc", "abd", -1), ("abz", "aba", 25), ("ab", "abc", -99)] {
        assert_eq!(output(&format!("strcmp r {a} {b}\necho $r")), format!("{d}\n"));
    }
    assert_eq!(output("op\nstrcmp r \"$curplot\" op1\necho $r"), "0\n");
    assert_eq!(block("strcmp r a").ended.failed, 1);
}

/// Nothing in this crate can start a program.
#[test]
fn no_program_is_started() {
    let h = block("shell touch x\nsystem ls\n!ls\n`ls`\ncd ..\nedit\necho `ls`\necho 'a `ls`'\nset x = `ls`\nlet x = `ls`\nif `ls`\nend\nforeach f `ls`\nend\nprint `ls`");
    assert_eq!((h.ended.failed, h.out.as_str()), (13, "`ls`\na `ls`\n"), "{}", h.err);
    assert_eq!(h.err.matches("a deck starts no other program").count(), 12, "{}", h.err);
    assert!(h.err.starts_with("d:1: 'shell' is refused: a deck starts no other program\n"), "{}", h.err);
    let sources = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap();
    for file in sources {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for word in ["process::", "Command::new", "libc", "extern \"C\""] {
            assert!(!text.contains(word), "{}: {word}", path.display());
        }
    }
    // `osdi` and `pre_osdi` warn once and let built-in models run; other code loaders remain refused.
    let osdi = block("pre_osdi psp103.osdi\nosdi r3_cmc.osdi\necho ok");
    assert_eq!((osdi.ended.failed, osdi.out.as_str()), (0, "ok\n"), "{}", osdi.err);
    assert_eq!(osdi.ended.told, ["d:1: 'osdi' has no effect: compiled Verilog-A models are not loaded"]);
    let plain_osdi = block("osdi r3_cmc.osdi\necho ok");
    assert_eq!(plain_osdi.ended.told, ["d:1: 'osdi' has no effect: compiled Verilog-A models are not loaded"]);
    let refused = block("codemodel x.cm\nuse y");
    assert_eq!(refused.ended.failed, 2, "{}", refused.err);
}
