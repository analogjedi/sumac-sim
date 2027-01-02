# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Run with: python3 -m unittest discover -s python/tests
(SUMAC_LIBRARY names the library if it is not in a usual place.)"""

import cmath
import contextlib
import io
import json
import math
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import unittest
import unittest.mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "examples"))

import sumac  # noqa: E402

R, C = 1e3, 1e-9


def low_pass():
    c = sumac.Circuit("low pass")
    c.V("v1", "in", "0", dc=0.0, ac=1.0, pulse=(0, 1, 0, 1e-12, 1e-12, 1.0, 2.0))
    c.R("R1", "in", "OUT", R)
    c.C("c1", "out", "0", C)
    return c


class Running(unittest.TestCase):
    def test_every_analysis_against_the_exact_solution(self):
        c = low_pass()
        c.option("reltol", 1e-5)
        c.op()
        c.ac("dec", 3, 1e3, 1e7)
        c.tran(5e-8, 5e-6, max_step=2e-8)
        c.dc("v1", 0.0, 1.0, 0.5)
        result = c.run()
        self.assertEqual([p.kind for p in result], ["op", "ac", "tran", "dc"])
        self.assertEqual(result["op"]["out"][0], 0.0)

        ac = result["ac"]
        self.assertTrue(ac.complex)
        for f, v in zip(ac.scale, ac["v(out)"]):
            exact = 1 / (1 + 2j * math.pi * f * R * C)
            self.assertLess(abs(v - exact), 1e-12)

        tran = result["tran"]
        time, out = tran["time"], tran["v(OUT)"]
        self.assertEqual(len(time), tran.points)
        self.assertEqual(tran.units["time"], "s")
        for t, v in zip(time, out):
            self.assertAlmostEqual(v, 1 - math.exp(-t / (R * C)) if t > 1e-12 else 0.0, delta=2e-3)
        self.assertEqual(time[-1], 5e-6)

        self.assertEqual(list(result["dc"].scale), [0.0, 0.5, 1.0])
        self.assertEqual(list(result["dc"]["out"]), [0.0, 0.5, 1.0])
        self.assertEqual(result.stats["unknowns"], 3)
        self.assertEqual([a["type"] for a in result.stats["analyses"]], ["op", "ac", "tran", "dc"])

    def test_plots_say_which_analysis_they_are_from(self):
        c = low_pass()
        c.tran(1e-7, 1e-6)
        c.op()
        c.noise("out", "v1", "dec", 3, 1e3, 1e6)
        c.tran(1e-7, 2e-6)
        result = c.run()
        self.assertEqual([p.kind for p in result], ["tran", "op", "noise", "noise_total", "tran"])
        self.assertEqual([p.analysis for p in result], [0, 1, 2, 2, 3])
        self.assertEqual([p["time"][-1] for p in result if p.kind == "tran"], [1e-6, 2e-6])
        # One that gives no plot is counted all the same.
        c = sumac.loads("t\nv1 a 0 0 external\nr1 a 0 1k\n.tran 1n 1u\n.op\n.end\n")
        with self.assertRaises(sumac.StateError) as caught:
            c.run()
        self.assertEqual([p.analysis for p in caught.exception.result], [1])

    def test_nothing_computed_leaves_no_file(self):
        flag = sumac.Cancel()
        flag.request()
        c = low_pass()
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "out.raw")
            with self.assertRaisesRegex(sumac.ArgumentError, "no analysis"):
                c.run(raw=path)
            self.assertEqual(os.listdir(folder), [])
            c.op()
            with self.assertRaises(sumac.Cancelled) as caught:
                c.run(raw=path, cancel=flag)
            self.assertEqual(os.listdir(folder), [])
            with self.assertRaisesRegex(sumac.StateError, "no results"):
                caught.exception.result.write_raw(path)
            self.assertEqual(os.listdir(folder), [])

    def test_values_outlive_the_result_object(self):
        c = low_pass()
        c.dc("v1", 0.0, 2.0, 1.0)
        values = c.run()["dc"]["in"]
        for _ in range(3):
            c.run()
        self.assertEqual(list(values), [0.0, 1.0, 2.0])
        with self.assertRaises((TypeError, ValueError)):
            values[0] = 1.0

    def test_marks_say_which_rows_are_points(self):
        # The edge puts 1 A into c2 from its corner on. Behind r1 the lines need rows for the charge.
        netlist = "t\nv1 in 0 pulse(0 1 1u 1n 1n 5u 12u)\nr1 in out 1k\nc1 out 0 1n\nc2 in 0 1n\n.op\n.tran 2u 24u\n.end\n"
        result = sumac.loads(netlist).run()
        self.assertEqual(result["op"].marks, bytes([sumac.POINT]))
        plot = result["tran"]
        marks, time, current = plot.marks, plot["time"], plot["i(v1)"]
        self.assertEqual(len(marks), len(plot))
        self.assertEqual({sumac.POINT, sumac.AFTER, sumac.WITHIN}, set(marks))
        self.assertEqual((marks[0], marks[-1]), (sumac.POINT, sumac.POINT))
        # Just after a corner is one rounding later. 1 nF takes 1 A at 1 V/ns, from there on.
        k = marks.index(sumac.AFTER)
        self.assertLess(time[k] - time[k - 1], 1e-20)
        self.assertLess(abs(current[k - 1]), 1e-6)
        self.assertAlmostEqual(current[k], -1.0, delta=2e-3)

    def test_noise_of_a_resistor(self):
        c = sumac.Circuit()
        c.V("v1", "a", "0", dc=0.0, ac=1.0)
        c.R("r1", "a", "out", R)
        c.R("r2", "out", "0", R)
        c.noise("out", "v1", "lin", 3, 1e3, 3e3)
        result = c.run()
        density = math.sqrt(4 * 1.380649e-23 * 300.15 * R / 2)
        for v in result["noise"]["onoise_spectrum"]:
            self.assertAlmostEqual(v / density, 1.0, places=5)
        self.assertAlmostEqual(result["noise"]["inoise_spectrum"][0] / (2 * density), 1.0, places=5)
        total = result["noise_total"]["onoise_total"][0]
        self.assertAlmostEqual(total / (density * math.sqrt(2e3)), 1.0, places=5)

    def test_temperature_sweep_and_parameters_of_devices(self):
        c = sumac.Circuit()
        c.V("v1", "a", "0", dc=1.0)
        c.R("r1", "a", "b", 1e3, tc1=1e-3)
        c.R("r2", "b", "0", 1e3)
        c.dc("temp", -23.0, 127.0, 50.0)
        plot = c.run()["dc"]
        self.assertEqual(plot.signals[0], "temp-sweep")
        for t, v in zip(plot.scale, plot["b"]):
            self.assertAlmostEqual(v, 1e3 / (1e3 + 1e3 * (1 + 1e-3 * (t - 27))), places=12)

    def test_a_transistor_that_heats_itself(self):
        c = sumac.Circuit()
        hot = c.model("hot", "npn", level=4, **{"is": 1e-17}, rth=300.0)
        c.V("vc", "c", "0", dc=3.0)
        c.V("vb", "b", "0", dc=0.85)
        c.BJT("q1", "c", "b", "0", hot, substrate="0", thermal="dt")
        c.op()
        plot = c.run()["op"]
        power = -3.0 * plot["i(vc)"][0] - 0.85 * plot["i(vb)"][0]
        self.assertGreater(plot["dt"][0], 0.1)
        self.assertAlmostEqual(plot["dt"][0] / (300.0 * power), 1.0, places=6)

    def test_raw_file_while_running(self):
        c = low_pass()
        c.tran(1e-7, 2e-6)
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "out.raw")
            self.assertIsNone(c.run(raw=path, keep=False))
            with open(path, "rb") as f:
                header = f.read(600).decode("latin-1")
            self.assertIn("Plotname: Transient Analysis", header)
            self.assertIn("\tv(out)\tvoltage", header)
            kept = c.run()
            points = kept["tran"].points
            self.assertIn(f"No. Points: {points} ", header)
            kept.write_raw(path, ascii=True)
            with open(path) as f:
                self.assertIn("Values:", f.read())


class Errors(unittest.TestCase):
    def test_messages_name_the_culprit(self):
        c = sumac.Circuit()
        c.V("v1", "a", "0", dc=1.0)
        with self.assertRaisesRegex(sumac.ArgumentError, "v1"):
            c.V("v1", "a", "0", dc=1.0)
        with self.assertRaisesRegex(sumac.ArgumentError, "v9"):
            c.F("f1", "a", "0", "v9", 1.0)
        with self.assertRaisesRegex(sumac.ArgumentError, "reltoll"):
            c.option("reltoll", 1e-3)
        with self.assertRaisesRegex(sumac.ArgumentError, "analysis"):
            c.run()
        c.R("r1", "a", "0", 1e3, bogus=1.0)
        c.op()
        with self.assertRaisesRegex(sumac.BuildError, "r1.*bogus"):
            c.run()
        c.param("w", 1.0)
        with self.assertRaisesRegex(sumac.StateError, "'w'"):
            c.run()

    def test_a_failed_analysis_keeps_the_others(self):
        c = sumac.Circuit()
        c.V("v1", "a", "0", dc=1.0)
        c.V("v2", "a", "0", dc=2.0)
        c.op()
        with self.assertRaises(sumac.SolveError) as caught:
            c.run()
        self.assertEqual(len(caught.exception.result), 0)
        self.assertIn("error", caught.exception.result.stats["analyses"][0])


    def test_an_error_comes_with_what_was_noticed_before_it(self):
        """The cause is often a card that was skipped or taken for the title."""
        title = ".model dd d\nv1 a 0 1\nd1 a 0 dd\n.op\n.end\n"
        unclosed = "t\n.disto dec 10 1 1g\n.subckt s a\nr1 a 0 1\n.end\n"
        cases = [
            (lambda: sumac.loads(unclosed), "never closed", "'.disto'"),
            (lambda: sumac.loads(title).run(), "unknown model 'dd'", "the first line is the title"),
            (lambda: sumac.loads(title).simulation(), "unknown model 'dd'", "the first line is the title"),
        ]
        for call, message, warning in cases:
            with self.assertRaisesRegex(sumac.NetlistError, message) as caught:
                call()
            self.assertEqual(len(caught.exception.warnings), 1)
            self.assertIn(warning, caught.exception.warnings[0])
            if hasattr(BaseException, "add_note"):
                self.assertIn("\nwarning: ", "".join(traceback.format_exception_only(caught.exception)))

    def test_a_level_that_nothing_fixes_is_a_warning(self):
        """The answer rests on an imagined past, so a script has to hear of it."""
        c = sumac.loads("t\nv1 in 0 5\ncc in m 1u\nrm m 0 1meg\ng1 0 out m 0 1m\nc1 out 0 1n\n.op\n.end\n")
        c.run()
        self.assertEqual(len(c.warnings), 1)
        self.assertIn("no direct current fixes the level v(out) = 5 MV", c.warnings[0])

    def test_a_negative_resistance_is_a_warning(self):
        """No other state is there, and a script may well want one."""
        c = sumac.loads("t\nv1 a 0 10\nvc c 0 3\nr1 a b 1k\nr2 b 0 r={1k*(1-v(c))}\n.op\n.end\n")
        self.assertAlmostEqual(float(c.run()["op"]["b"][0]), 20.0)
        self.assertEqual(len(c.warnings), 1)
        self.assertIn("the resistance of r2 (-2 kOhm with 20 V across it) is negative", c.warnings[0])
        # Whoever steps by hand hears of it, too, and once.
        sim = c.simulation()
        self.assertEqual(sim.warnings, [])
        for begin in (sim.op, lambda: sim.start(1e-10, 1e-9)):
            begin()
            self.assertAlmostEqual(sim["b"], 20.0)
            self.assertEqual(sim.warnings, c.warnings)
        # In a loop they are about the present point, and do not pile up.
        sim = c.simulation()
        sim.control("v1", 0.0)
        for v in (1.0, 2.0, 3.0):
            sim.control("v1", v)
            sim.op()
            [warning] = sim.warnings
            self.assertIn(f"with {2 * v:g} V across it", warning)
        sim.control("vc", 0.0)
        sim.op()
        self.assertEqual(sim.warnings, [])

    #: At 5 mA/V a tank of 1 nH and 1 pF with 1 kohm across it grows by e in 0.5 ns.
    TANK = "t\nl1 a 0 1n\nc1 a 0 1p\nr1 a 0 1k\ng1 a 0 a 0 {}\n.op\n.end\n"

    def test_a_state_that_cannot_stand_is_said_to_be_one(self):
        c = sumac.loads(self.TANK.format("-5m"))
        c.run()
        self.assertEqual(len(c.warnings), 1)
        self.assertIn("the operating point is not stable: v(a) would oscillate at", c.warnings[0])
        stands, modes = c.simulation().stability()
        self.assertIs(stands, False)
        (mode,) = modes
        self.assertIsInstance(mode, sumac.Growing)
        self.assertEqual(mode.nodes, ["v(a)"])
        self.assertAlmostEqual(mode.rate / 2e9, 1.0, places=6)
        self.assertAlmostEqual(mode.frequency / (math.sqrt(1e21 - 4e18) / (2 * math.pi)), 1.0, places=6)
        # The same words from a sweep or a block, and from a simulation at its present point.
        self.assertEqual(c.simulate().warnings, c.warnings)
        sim = c.simulation()
        sim.op()
        self.assertEqual(sim.warnings, c.warnings)

        c = sumac.loads(self.TANK.format("0.5m"))
        c.run()
        self.assertEqual(c.warnings, [])
        self.assertEqual(c.simulation().stability(), (True, []))

    def test_a_processor_that_does_not_do_is_named(self):
        """No circuit is made there, and the library has the reason."""

        class Refusing:
            def sumac_circuit_create(self, out):
                return 7

            def sumac_circuit_error(self, circuit):
                return b"this processor computes wrong numbers" if circuit is None else b""

        with unittest.mock.patch.object(sys.modules["sumac._circuit"], "lib", Refusing()):
            with self.assertRaisesRegex(sumac.UnsupportedError, "^this processor computes wrong numbers$"):
                sumac.Circuit()


class Mistakes(unittest.TestCase):
    def test_negative_counts_do_not_wrap_around(self):
        c = low_pass()
        with self.assertRaises(ValueError):
            c.ac("lin", -1, 1.0, 2.0)
        with self.assertRaises(ValueError):
            c.noise("out", "v1", "dec", -1, 1.0, 2.0)
        with self.assertRaises(ValueError):
            c.seed(-1)

    def test_none_is_no_node_unless_it_means_left_out(self):
        c = low_pass()
        m, q = c.model("m", "nmos"), c.model("q", "npn")
        with self.assertRaisesRegex(ValueError, r"^'m1': None is no name of a node \(node 4 of 4\)$"):
            c.MOSFET("m1", "in", "out", "0", None, m)
        for wrong in (
            lambda: c.R("r2", "in", None, 1e3),
            lambda: c.E("e1", "x", "0", None, "0", 2.0),
            lambda: c.node(None),
            lambda: c.ic(None, 1.0),
            lambda: c.nodeset(None, 1.0),
            lambda: c.noise(None, "v1", "dec", 1, 1.0, 2.0),
        ):
            with self.assertRaisesRegex(ValueError, "None is no name of a node"):
                wrong()
        # Nothing of what was refused is in the circuit, and a node may have a number for a name.
        c.BJT("q1", "out", "in", 0, q, substrate=None, thermal=None)
        c.R("r3", "in", 7, 1e3)
        c.op()
        self.assertEqual(c.run()["op"].signals, ["v(in)", "v(out)", "v(7)", "i(v1)"])

    def test_a_substrate_that_is_left_out_is_ground(self):
        def current(**how):
            c = sumac.Circuit()
            c.V("v1", "c", "0", dc=1.0)
            c.V("v2", "b", "0", dc=0.6)
            c.BJT("q1", "c", "b", "0", c.model("q", "npn", level=how.pop("level")), **how)
            c.op()
            return c.run()["op"]["i(v1)"][0]

        for level in (1, 4):
            self.assertLess(current(level=level), -1e-7)
            self.assertEqual(current(level=level), current(level=level, substrate="0"))

    def test_a_coil_is_not_coupled_with_itself(self):
        c = low_pass()
        c.L("l1", "out", "0", 1e-6)
        with self.assertRaisesRegex(sumac.SumacError, "^'k1' couples 'l1' with itself$"):
            c.K("k1", "l1", "l1", 0.5)

    def test_what_is_refused_leaves_nothing_in_the_circuit(self):
        c = low_pass()
        c.L("l1", "out", "0", 1e-6)
        c.L("l2", "out", "0", 1e-6)
        q = c.model("q", "npn")
        for refused, said in (
            (lambda: c.K("K1", "L1", "l1", 0.5), "^'k1' couples 'l1' with itself$"),
            (lambda: c.K("k1", "l1", "l3", 0.5), "no device 'l3'"),
            (lambda: c.K("k1", "l1", "l2", "0.5"), "^'k1': k is a number, not '0.5'$"),
            (lambda: c.F("f1", "x", "0", "v9", 1.0), "no device 'v9'"),
            (lambda: c.R("r2", "x", "0", "1k"), "^'r2': r is a number, not '1k'$"),
            (lambda: c.R("r1", "x", "0", 1e3), "'r1' is defined twice"),
            (lambda: c.BJT("q1", "x", "y", "0", q + 1), "^there is no model number 1$"),
            (lambda: c.V("v2", "x", "0", dc=1.0, sin=(0, 1, 1e3), exp=(0, 1, 0, 1, 2, 1)), "one waveform"),
            (lambda: c.V("v2", "x", "0", pulse=(0, 1, 0, 0, 0)), "rise and fall times"),
            (lambda: c.I("i2", "x", "0", pwl=[(1, 0), (0, 1)]), None),
            (lambda: c.I("i2", "x", "0", dc=math.inf), "finite"),
            (lambda: c.model("q2", "npn", bf="100"), "^'q2': bf is a number, not '100'$"),
        ):
            with self.assertRaisesRegex((sumac.SumacError, ValueError, TypeError), said or ""):
                refused()
        c.K("k1", "l1", "l2", 0.5)
        c.BJT("q1", "out", "in", "0", c.model("q2", "npn"))
        c.V("v2", "a", "0", dc=1.0)
        c.I("i2", "a", "0", dc=1.0)
        c.op()
        self.assertEqual(c.run()["op"].signals, ["v(in)", "v(out)", "v(a)", "i(v1)", "i(l1)", "i(l2)", "i(v2)"])

    def test_advancing_to_a_time_that_is_not_a_number(self):
        sim = low_pass().simulation()
        sim.start(1e-7, 1e-6)
        with self.assertRaises(ValueError):
            sim.advance(math.nan)

    def test_an_internal_error_is_not_hidden_by_the_next_call(self):
        c = low_pass()
        real = c._handle.call

        def broken(function, *args):
            name = function.__name__
            if name == "sumac_circuit_run":
                raise sumac.InternalError("internal error: boom")
            if name == "sumac_circuit_warning_count":
                raise sumac.StateError("the handle can only be freed")
            real(function, *args)

        c._handle.call = broken
        with self.assertRaisesRegex(sumac.InternalError, "boom"):
            c.run()

    def test_results_survive_a_raw_file_that_cannot_be_written(self):
        try:
            import resource
        except ImportError:
            self.skipTest("needs Unix file size limits")
        c = low_pass()
        c.tran(1e-9, 1e-5)
        with tempfile.TemporaryDirectory() as folder:
            old_limit = resource.getrlimit(resource.RLIMIT_FSIZE)
            old_handler = signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
            resource.setrlimit(resource.RLIMIT_FSIZE, (20000, old_limit[1]))
            try:
                with self.assertRaises(sumac.FileError) as caught:
                    c.run(raw=os.path.join(folder, "full.raw"))
            finally:
                resource.setrlimit(resource.RLIMIT_FSIZE, old_limit)
                signal.signal(signal.SIGXFSZ, old_handler)
            with open(os.path.join(folder, "full.raw"), "rb") as f:
                written = f.read()
        self.assertIsNotNone(caught.exception.result)
        # What is left on the disk is still a consistent raw file.
        if written:
            head, data = written.split(b"Binary:\n")
            count = int(head.split(b"No. Points:")[1].split()[0])
            self.assertEqual(len(data), 8 * count * len(caught.exception.result[0].signals))


def endless():
    """A run that would take hours."""
    c = low_pass()
    c.tran(1e-9, 1.0, max_step=1e-9)
    return c


def slow_start():
    """A simulation whose operating point takes a while."""
    ladder = ["ladder", "v1 n0 0 1"]
    for k in range(20000):
        ladder += [f"r{k} n{k} n{k + 1} 1", f"d{k} n{k + 1} 0 dm"]
    ladder += ["r_out n20000 out 1", "r_end out 0 1k", ".model dm d is=1e-15", ".end"]
    return sumac.loads("\n".join(ladder), threads=1).simulation()


class Stopping(unittest.TestCase):
    def check_partial(self, result):
        self.assertTrue(result.cancelled)
        plot = result["tran"]
        self.assertGreater(plot.points, 1)
        self.assertIn("cancelled at t = ", plot.error)
        end = plot["time"][-1]
        self.assertAlmostEqual(plot["out"][-1], 1 - math.exp(-end / (R * C)), delta=2e-3)

    def test_cancel_from_another_thread_keeps_the_waveform(self):
        c = endless()
        cancel = sumac.Cancel()
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "out.raw")
            threading.Timer(0.3, cancel.request).start()
            with self.assertRaises(sumac.Cancelled) as caught:
                c.run(raw=path, cancel=cancel)
            with open(path, "rb") as f:
                header = f.read(600).decode("latin-1")
        self.check_partial(caught.exception.result)
        self.assertIn("INCOMPLETE", header)
        self.assertIn(f"No. Points: {caught.exception.result['tran'].points} ", header)
        # The request stands until it is taken back.
        self.assertTrue(cancel.requested)
        with self.assertRaises(sumac.Cancelled) as caught:
            c.run(cancel=cancel)
        self.assertEqual(len(caught.exception.result), 0)
        cancel.reset()
        quick = low_pass()
        quick.tran(1e-7, 2e-6)
        self.assertFalse(quick.run(cancel=cancel).cancelled)

    def test_progress_is_reported_where_the_run_was_called(self):
        c = low_pass()
        c.op()
        c.tran(1e-7, 2e-6)
        seen, threads = [], set()

        def progress(p):
            seen.append(p)
            threads.add(threading.get_ident())
            with self.assertRaises(sumac.StateError):
                c.temp(30)

        points = c.run(progress=progress, interval=0.0)["tran"].points
        self.assertEqual(threads, {threading.get_ident()})
        self.assertEqual((seen[-1].analysis, seen[-1].reached, seen[-1].end), (1, 2e-6, 2e-6))
        self.assertLessEqual(points - 1, seen[-1].steps)
        self.assertEqual(seen, sorted(seen))
        c.temp(30)

    def test_the_last_report_is_not_lost(self):
        # The work ends while the report before its last one is being handed over.
        from sumac._control import run_interruptible

        class Handle:
            def __init__(self):
                self.waiting = set()

        taken, seen = threading.Event(), []

        def work(mailbox, stop):
            mailbox.put("first")
            taken.wait()
            mailbox.put("last")

        def progress(p):
            seen.append(p)
            taken.set()
            time.sleep(0.05)  # the work has ended by now

        self.assertEqual(run_interruptible(Handle(), None, work, progress), (None, None))
        self.assertEqual(seen, ["first", "last"])

    def test_a_run_from_its_own_callback_is_refused(self):
        c = low_pass()
        c.tran(1e-7, 2e-6)
        seen = []

        def progress(p):
            seen.append(p)
            with self.assertRaises(sumac.StateError):
                c.run()
            # Whatever was tried, the circuit stays out of reach until it has ended.
            with self.assertRaises(sumac.StateError):
                c.temp(30)

        points = c.run(progress=progress, interval=0.0)["tran"].points
        # Reports that come faster than they are taken are dropped, all but the
        # last: how many arrive depends on the machine, that the last does not.
        self.assertEqual(seen[-1].reached, seen[-1].end)
        self.assertEqual(c.run()["tran"].points, points)

    def test_an_exception_in_the_callback_stops_the_run(self):
        def progress(p):
            raise RuntimeError("enough")

        with self.assertRaisesRegex(RuntimeError, "enough") as caught:
            endless().run(progress=progress)
        self.check_partial(caught.exception.result)

    @unittest.skipIf(sys.platform == "win32", "sends a signal")
    def test_control_c_needs_no_preparation(self):
        # In a process of its own, as a user would have it.
        program = """
import sys, threading, os, signal
# Unless the tests run in the background, where a shell has interrupts ignored.
signal.signal(signal.SIGINT, signal.default_int_handler)
sys.path[:0] = [%r, %r]
import sumac, test_sumac
threading.Timer(0.5, os.kill, (os.getpid(), signal.SIGINT)).start()
try:
    test_sumac.endless().run()
except KeyboardInterrupt as e:
    assert e.result.cancelled and e.result["tran"].points > 1
    print("stopped", e.result["tran"].points)
sim = test_sumac.low_pass().simulation()
threading.Timer(0.5, os.kill, (os.getpid(), signal.SIGINT)).start()
sim.start(1e-9, 1.0, max_step=1e-9)
try:
    sim.advance(1.0)
except KeyboardInterrupt:
    t = sim.time
    assert 0 < t < 1 and sim.advance(t + 1e-9) == t + 1e-9
    print("stepping stopped")
""" % (ROOT, os.path.dirname(os.path.abspath(__file__)))
        done = subprocess.run([sys.executable, "-c", program], capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertRegex(done.stdout, "^stopped .*\nstepping stopped\n$")
        self.assertEqual(done.stderr, "")

    def test_nobody_but_the_caller_writes_the_flag_of_the_caller(self):
        def quick(**how):
            c = low_pass()
            c.tran(1e-7, 2e-6)
            return c.run(**how)

        def raises(p):
            raise KeyboardInterrupt

        flag = sumac.Cancel()
        with self.assertRaises(KeyboardInterrupt) as caught:
            endless().run(cancel=flag, progress=raises, interval=0.0)
        self.check_partial(caught.exception.result)
        self.assertFalse(flag.requested)
        self.assertEqual(len(quick(cancel=flag)), 1)

        # Another run with the same flag goes on, and is stopped by the flag itself.
        with self.assertRaises(sumac.Cancelled) as caught:
            other = []

            def progress(p):
                if not other:
                    with self.assertRaises(KeyboardInterrupt):
                        endless().run(cancel=flag, progress=raises, interval=0.0)
                    other.append(p)
                elif p.steps > other[0].steps:
                    flag.request()

            endless().run(cancel=flag, progress=progress, interval=0.0)
        self.check_partial(caught.exception.result)
        self.assertTrue(flag.requested)
        self.assertEqual(flag._watching, {})

    def test_a_request_through_the_pointer_of_the_flag_stops_a_run(self):
        # Code that holds only the pointer, a C library for instance, cannot
        # call `request`.
        from sumac._lib import lib

        flag = sumac.Cancel()
        late = threading.Timer(10.0, flag.request)  # a run that is not stopped must not hang the tests
        late.start()
        try:
            threading.Timer(0.2, lib.sumac_cancel_request, (flag.pointer,)).start()
            began = time.monotonic()
            with self.assertRaises(sumac.Cancelled) as caught:
                endless().run(cancel=flag)
            self.assertLess(time.monotonic() - began, 5.0)
        finally:
            late.cancel()
        self.check_partial(caught.exception.result)
        self.assertTrue(flag.requested)
        self.assertEqual(flag._watching, {})

    @unittest.skipIf(sys.platform == "win32", "sends a signal")
    def test_control_c_leaves_the_flag_of_a_simulation_alone(self):
        sim = slow_start()
        old = signal.signal(signal.SIGINT, signal.default_int_handler)
        try:
            timer = threading.Timer(0.2, os.kill, (os.getpid(), signal.SIGINT))
            timer.start()
            with self.assertRaises(KeyboardInterrupt):
                while True:
                    sim.op()
            timer.join()
        finally:
            signal.signal(signal.SIGINT, old)
        self.assertFalse(sim.cancel.requested)
        sim.op()

        # And a request that was made is not taken back by it.
        def handler(number, frame):
            sim.cancel.request()
            raise KeyboardInterrupt

        old = signal.signal(signal.SIGINT, handler)
        try:
            timer = threading.Timer(0.2, os.kill, (os.getpid(), signal.SIGINT))
            timer.start()
            with self.assertRaises(KeyboardInterrupt):
                while True:
                    sim.op()
            timer.join()
        finally:
            signal.signal(signal.SIGINT, old)
        self.assertTrue(sim.cancel.requested)
        with self.assertRaises(sumac.Cancelled):
            sim.op()
        sim.cancel.reset()
        sim.op()

    @unittest.skipIf(sys.platform == "win32", "sends a signal")
    def test_a_signal_handler_is_refused_at_once(self):
        """While ``op`` runs elsewhere, the main thread waits; what its handlers do
        must not wait for the end of that."""
        sim = slow_start()
        sim.op()
        seen = []

        def handler(number, frame):
            for use in (sim.values, sim.proposed, lambda: sim["out"], sim.op):
                began = time.monotonic()
                try:
                    use()
                    outcome = None
                except Exception as e:
                    outcome = type(e)
                seen.append((bool(sim._handle.waiting), outcome, time.monotonic() - began))

        took = time.monotonic()
        sim.op()
        took = time.monotonic() - took
        old = signal.signal(signal.SIGUSR1, handler)
        try:
            for _ in range(50):
                timer = threading.Timer(took / 4, os.kill, (os.getpid(), signal.SIGUSR1))
                timer.start()
                sim.op()
                timer.join()
                if any(waiting for waiting, _, _ in seen):
                    break
                del seen[:]
        finally:
            signal.signal(signal.SIGUSR1, old)
        self.assertEqual([outcome for _, outcome, _ in seen], [sumac.StateError] * 4)
        self.assertLess(max(delay for _, _, delay in seen), took / 4)

    def test_a_simulation_is_cancelled_and_goes_on(self):
        def finish(interrupted):
            sim = low_pass().simulation()
            sim.start(step=1e-8, stop=2e-6)
            sim.advance(1e-6)
            if interrupted:
                sim.cancel.request()
                before = sim.time, sim["out"]
                for use in (lambda: sim.advance(2e-6), lambda: sim.propose(2e-6)):
                    with self.assertRaises(sumac.Cancelled):
                        use()
                self.assertEqual((sim.time, sim["out"]), before)
                sim.cancel.reset()
            sim.advance(2e-6)
            return sim["out"]

        self.assertEqual(finish(True), finish(False))
        sim = low_pass().simulation()
        sim.cancel.request()
        with self.assertRaises(sumac.Cancelled):
            sim.op()
        with self.assertRaises(sumac.Cancelled):
            sim.start(step=1e-8, stop=2e-6)
        sim.cancel.reset()
        sim.op()


DIVIDER = """divider
v1 in 0 1
r1 in out {rx}
r2 out 0 rmod 1k
.model rmod r(tc1=1m)
.param rx=1k
.op
.dc v1 0 1 0.5
"""


def told(error):
    return str(error).replace("netlist:", "")


class Sweeping(unittest.TestCase):
    def test_each_step_is_the_run_with_its_values(self):
        cards = ".step param rx list 1k 3k\n.step v1 2 3 1\n.temp 27 127\n.step rmod(tc1) 1m 2m 1m\n"
        c = sumac.loads(DIVIDER + cards, threads=4)
        outcome = c.simulate()
        self.assertEqual((len(outcome), len(outcome.steps), outcome.warnings), (16, 16, []))
        self.assertEqual(c.steps(), [step.values for step in outcome])
        self.assertEqual(outcome[1].values, {"rx": 3e3, "v1": 2.0, "rmod(tc1)": 1e-3, "temp": 27.0})
        self.assertEqual(list(outcome[1].values), ["rx", "v1", "rmod(tc1)", "temp"])
        for k, step in enumerate(outcome):
            own = sumac.loads(DIVIDER, temp=step.values["temp"], params={"rx": step.values["rx"]})
            own.alter("v1", step.values["v1"])
            own.alter("rmod(tc1)", step.values["rmod(tc1)"])
            result = own.run()
            self.assertEqual((step.index, step.error, step.plot_names), (k, None, ["op1", "dc1"]))
            self.assertEqual(len(step.result), 2)
            for mine, its in zip(result, step.result):
                self.assertEqual(mine.signals, its.signals)
                for name in mine.signals:
                    self.assertEqual(list(mine[name]), list(its[name]))
        # r2 = 1k (1 + 2m * 100) and 3 V.
        self.assertAlmostEqual(outcome[-1].result["op"]["out"][0], 3 * 1200 / 4200, places=9)
        with self.assertRaisesRegex(sumac.NetlistError, "asks for one run for each value of 'rx'"):
            c.run()

    def test_a_circuit_without_a_sweep_has_one_step(self):
        outcome = sumac.loads(DIVIDER).simulate()
        self.assertEqual([step.values for step in outcome], [{}])
        self.assertEqual(outcome[0].result["op"]["out"][0], 0.5)
        built = low_pass()
        built.op()
        self.assertEqual(built.steps(), [{}])
        self.assertEqual([p.kind for p in built.simulate()[0].result], ["op"])
        with self.assertRaisesRegex(sumac.StateError, "only a circuit read from a netlist"):
            built.alter("r1", 1.0)

    def test_values_outlive_the_outcome(self):
        c = sumac.loads(DIVIDER + ".step param rx list 1k 3k\n")
        values = c.simulate()[1].result["dc"]["out"]
        for _ in range(3):
            c.simulate()
        self.assertEqual([round(v, 12) for v in values], [0.0, 0.125, 0.25])

    def test_a_step_that_fails_is_raised_with_all_the_others(self):
        text = DIVIDER.replace("{rx}", "{1k/rx}") + ".step param rx list 1 0 3\n"
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "out.raw")
            with self.assertRaises(sumac.NetlistError) as caught:
                sumac.loads(text).simulate(raw=path)
            with open(path, "rb") as f:
                titles = re.findall(rb"Title: [^\n]*", f.read())
        self.assertEqual(told(caught.exception), "step 2 of 3 (rx=0): 3: division by zero in '{1k/rx}'")
        self.assertEqual(titles, [b"Title: divider [step %d of 3: rx=%d]" % (k, k) for k in (1, 1, 3, 3)])
        outcome = caught.exception.outcome
        self.assertEqual([told(step.error) for step in outcome], ["None", "3: division by zero in '{1k/rx}'", "None"])
        self.assertEqual([step.result is None for step in outcome], [False, True, False])
        self.assertEqual(outcome[2].result["op"]["out"][0], 0.75)
        # If none can begin there are no steps.
        with self.assertRaises(sumac.NetlistError) as caught:
            sumac.loads(text.replace("list 1 0 3", "list 0 0")).simulate()
        self.assertIsNone(caught.exception.outcome)

    def test_a_block_runs_in_each_step_and_its_lines_are_data(self):
        block = ".control\nop\nlet half = v(out)/2\nprint half\nquit\n.endc\n"
        outcome = sumac.loads(DIVIDER + ".step param rx list 1k 3k\n" + block).simulate()
        self.assertEqual([step.output for step in outcome], [[(False, "half = 2.500000e-01")], [(False, "half = 1.250000e-01")]])
        self.assertEqual([(step.quit, step.error) for step in outcome], [(0, None)] * 2)
        self.assertEqual(outcome[1].result["op"]["half"][0], 0.125)
        self.assertIn("step 2 of 2: rx=3000\nhalf = 1.250000e-01\n", outcome.text())
        with self.assertRaisesRegex(sumac.NetlistError, r"1 command of the block failed \(.*:10\)") as caught:
            sumac.loads(DIVIDER + ".control\nprint nosuch\necho on\n.endc\n").simulate()
        [step] = caught.exception.outcome
        self.assertEqual([wrong for wrong, _ in step.output], [True, False])
        self.assertIn("'nosuch'", step.output[0][1])
        self.assertIsNone(step.quit)

    def test_a_file_that_cannot_be_written_does_not_cost_the_results(self):
        c = sumac.loads(DIVIDER + ".step param rx list 1k 3k\n")
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaises(sumac.FileError) as caught:
                c.simulate(raw=os.path.join(folder, "none", "out.raw"))
        self.assertEqual(len(caught.exception.outcome), 2)

    def test_the_example_of_the_manual(self):
        root = os.path.dirname(ROOT)
        with open(os.path.join(root, "docs", "sweeps.md"), encoding="utf-8") as f:
            (example,) = re.findall(r"```python\n(.*?)```", f.read(), re.DOTALL)
        with tempfile.TemporaryDirectory() as folder:
            os.mkdir(os.path.join(folder, "examples"))
            shutil.copy(os.path.join(root, "examples", "sweep.cir"), os.path.join(folder, "examples"))
            environment = dict(os.environ, PYTHONPATH=ROOT)
            shown = subprocess.run([sys.executable, "-B", "-c", example], cwd=folder, env=environment, check=True, capture_output=True, text=True)
            self.assertTrue(os.path.exists(os.path.join(folder, "sweep.raw")))
        lines = shown.stdout.splitlines()
        self.assertEqual(len(lines), 8)
        for k, line in enumerate(lines[:6]):
            rx, temp, corner, out = map(float, line.split())
            self.assertEqual((rx, temp), ((1e3, 2e3, 5e3)[k % 3], (27.0, 77.0)[k // 3]))
            tau = rx * (1 + 2e-3 * (temp - 27)) * C
            self.assertAlmostEqual(corner * 2 * math.pi * tau, 1, delta=1e-5)
            self.assertAlmostEqual(out, 1 - math.exp(-25e-6 / tau), delta=1e-3)
        self.assertEqual(lines[6].count(","), 5)
        # Twice the capacitance.
        self.assertAlmostEqual(float(lines[7].strip("[]").split(", ")[0]) * 4 * math.pi * R * C, 1, delta=1e-5)

    def test_progress_counts_the_steps_and_cancel_stops_them(self):
        seen = []
        sumac.loads(DIVIDER + ".step param rx 1 20 1\n").simulate(progress=seen.append, interval=0.0)
        self.assertEqual(seen[-1], (0, 20.0, 20.0, 20))
        flag = sumac.Cancel()
        c = sumac.loads(DIVIDER + ".step param rx 1 5000 1\n.tran 1n 1u 0 1n\n", threads=2)

        def stop(progress):
            seen.append(progress)
            flag.request()

        with self.assertRaises(sumac.Cancelled) as caught:
            c.simulate(progress=stop, interval=0.0, cancel=flag)
        outcome = caught.exception.outcome
        self.assertEqual(len(outcome), 5000)
        self.assertIsNone(outcome[0].error)
        self.assertIsNone(outcome[-1].result)
        self.assertIn("cancelled", outcome[-1].error)


class Measuring(unittest.TestCase):
    """A ramp of 2 V in 1 ms behind a divider by 2, then by 4/3."""

    RAMP = """ramp
.param rb=1k
v1 in 0 pwl(0 0 1m 2) ac 1
r1 in out 1k
r2 out 0 {rb}
.step param rb list 1k 3k
.tran 0.5m 1m
.ac lin 1 1k 1k
.print tran v(out) par('v(in)-v(out)')
.print ac v(out)
.meas tran Late when v(out)=1.25
.meas tran top max v(out) from=0.1m
.meas tran twice param='2*top'
.end
"""

    def test_measurements_are_numbers_with_a_name(self):
        outcome = sumac.loads(self.RAMP).simulate()
        self.assertEqual([list(step.measures) for step in outcome], [["late", "top", "twice"]] * 2)
        late, top = (outcome[1].measures[name] for name in ("late", "top"))
        self.assertAlmostEqual(float(late), 1 / 1200, places=12)
        self.assertEqual((late.analysis, late.form, late.at, late.why), ("tran", "when", None, None))
        self.assertAlmostEqual(top.value, 1.5, places=12)
        self.assertEqual((top.at, top.start, top.stop, top.trig, top.targ), (1e-3, 1e-4, 1e-3, None, None))
        failed = outcome[0].measures["late"]
        self.assertEqual((failed.value, failed.why), (None, "v(out) never reaches 1.25 between 0 s and 1 ms"))
        with self.assertRaisesRegex(ValueError, "measurement 'late' failed: v.out. never reaches 1.25"):
            float(failed)
        self.assertIsNone(outcome.measure("late")[0])
        for found, right in zip(outcome.measure("TWICE"), [2.0, 3.0]):
            self.assertAlmostEqual(found, right, places=12)
        with self.assertRaisesRegex(ValueError, "no measurement 'early'; there are late, top, twice"):
            outcome.measure("early")

    def test_printed_tables_are_columns(self):
        tran, ac = sumac.loads(self.RAMP).simulate()[1].tables
        self.assertEqual((tran.analysis, len(tran), tran.units[0]), ("tran", 3, "s"))
        self.assertEqual(tran.columns, ["time", "v(out)", "par('v(in)-v(out)')"])
        self.assertEqual(tran.column("TIME"), [0.0, 5e-4, 1e-3])
        for found, right in zip(tran.column("v(out)") + tran.column(-1), [0, 0.75, 1.5, 0, 0.25, 0.5]):
            self.assertAlmostEqual(found, right, places=12)
        with self.assertRaisesRegex(ValueError, "no column 'v.in.'; there are time, v.out."):
            tran.column("v(in)")
        with self.assertRaises(IndexError):
            tran.column(3)
        self.assertEqual((ac.analysis, ac.column(0)), ("ac", [1000 + 0j]))
        self.assertAlmostEqual(ac.column("v(out)")[0], 0.75 + 0j, places=12)

    def test_text_json_and_harmonics(self):
        deck = "sine\nv1 in 0 sin(0 1 1k)\nr1 in 0 1k\n.tran 1u 2m 0 1u\n.four 1k v(in)\n.end\n"
        outcome = sumac.loads(deck, name="sine.cir").simulate()
        (four,) = outcome[0].fourier
        self.assertEqual((four["signal"], four["fundamental"], len(four["harmonics"])), ("v(in)", 1000.0, 10))
        self.assertAlmostEqual(four["harmonics"][1]["magnitude"], 1.0, places=5)
        self.assertLess(four["thd"], 0.01)
        whole = json.loads(outcome.json())
        self.assertEqual((whole["deck"], whole["title"], whole["exit"]), ("sine.cir", "sine", 0))
        self.assertEqual(whole["steps"][0]["fourier"], [four])
        self.assertTrue(outcome.text().startswith("sine\ntransient analysis: 0 s to 2 ms, "))
        self.assertIn("Fourier analysis for v(in):", outcome.text())


class Overwriting(unittest.TestCase):
    def test_the_netlist_and_its_includes_are_never_written_to(self):
        with tempfile.TemporaryDirectory() as folder:
            deck, part, link = (os.path.join(folder, n) for n in ("deck.cir", "part.inc", "link.raw"))
            texts = {deck: "t\n.include part.inc\nv1 a 0 1\n.op\n.end\n", part: "r1 a 0 1k\n"}
            for path, text in texts.items():
                with open(path, "w") as f:
                    f.write(text)
            os.symlink(part, link)
            c = sumac.load(deck)
            result = c.run(raw=os.path.join(folder, "fine.raw"))
            dotted = os.path.join(folder, ".", "deck.cir")
            for path in (deck, part, link, dotted):
                for write in (lambda p: c.run(raw=p), result.write_raw):
                    with self.assertRaisesRegex(sumac.ArgumentError, "not overwriting"):
                        write(path)
            for path, text in texts.items():
                with open(path) as f:
                    self.assertEqual(f.read(), text)


class Stepping(unittest.TestCase):
    def test_propose_interpolate_commit_and_drive(self):
        c = low_pass()
        sim = c.simulation()
        with self.assertRaises(sumac.StateError):
            sim.propose(1e-6)
        with self.assertRaisesRegex(sumac.StateError, "control"):
            sim.set("v1", 1.0, 1e-9)
        sim.control("v1", 0.0)
        sim.start(step=1e-8, stop=20e-6, max_step=2e-8)
        with self.assertRaises(sumac.StateError):
            sim.commit()
        sim.advance(1e-6)
        self.assertEqual(sim.time, 1e-6)
        self.assertEqual(sim["out"], 0.0)
        sim.set("v1", 1.0, ramp=1e-9)
        t = sim.propose(5e-6)
        self.assertGreater(t, 1e-6)
        self.assertEqual(sim.time, 1e-6, "a proposal is not committed")
        middle = sim.interpolate("out", 0.5 * (1e-6 + t))
        self.assertTrue(0.0 <= middle <= sim.proposed()[1][sim.index("out")])
        sim.commit()
        sim.advance(3e-6)
        # One time constant after the middle of the ramp, and another one.
        self.assertAlmostEqual(sim["out"], 1 - math.exp(-(3e-6 - 1.0005e-6) / (R * C)), delta=2e-3)
        self.assertAlmostEqual(sim["i(v1)"], -(1 - sim["out"]) / R, delta=1e-9)
        sim.advance(1.0)
        self.assertEqual(sim.time, 20e-6)
        with self.assertRaisesRegex(sumac.StateError, "stop time"):
            sim.propose(30e-6)
        # Starting again begins afresh, from the value given to control.
        sim.start(step=1e-8, stop=1e-6)
        self.assertEqual((sim.time, sim["out"]), (0.0, 0.0))

    def test_handles_work_from_several_threads(self):
        failures = []

        def work():
            try:
                for _ in range(20):
                    c = low_pass()
                    c.tran(1e-7, 2e-6)
                    out = c.run()["tran"]["out"]
                    assert 0.8 < out[-1] < 0.9, out[-1]
            except Exception as e:  # reported below
                failures.append(e)

        threads = [threading.Thread(target=work) for _ in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(failures, [])

    def test_numeric_and_preset_modes(self):
        self.assertEqual((sumac.NUMERIC_STRICT, sumac.NUMERIC_CERTIFIED), (0, 1))
        self.assertEqual((sumac.PRESET_GOLDEN, sumac.PRESET_ACCURATE, sumac.PRESET_FAST), (0, 1, 2))
        netlist = "t\nv1 in 0 pulse(0 1 1u 1n 1n 5u 12u)\nr1 in out 1k\nc1 out 0 1n\nc2 in 0 1n\n.tran 2u 24u\n.end\n"
        r_def = sumac.loads(netlist).run()
        r_sg = sumac.loads(netlist, numeric="strict", preset="golden").run()
        r_acc = sumac.loads(netlist, preset="accurate").run()
        r_int = sumac.loads(netlist, numeric=sumac.NUMERIC_STRICT, preset=sumac.PRESET_ACCURATE).run()
        for other in (r_sg, r_acc, r_int):
            self.assertEqual(r_def["tran"].marks, other["tran"].marks)
            for sig in ("time", "v(in)", "v(out)", "i(v1)"):
                self.assertEqual(bytes(memoryview(r_def["tran"][sig])), bytes(memoryview(other["tran"][sig])))

        c = sumac.loads(netlist)
        with self.assertRaises(TypeError):
            c.option("preset", True)
        with self.assertRaises(TypeError):
            c.option("numeric", False)
        with self.assertRaises(TypeError):
            c.option("preset", None)
        with self.assertRaises(TypeError):
            c.option("numeric", None)
        with self.assertRaises(sumac.ArgumentError):
            c.option("preset", "turbo")
        with self.assertRaises(sumac.ArgumentError):
            c.option("numeric", "fuzzy")

        c_bool = sumac.loads(netlist, stability=False)
        c_bool.option("stability", True)
        c_bool.option("stability", False)
        c_bool.run()

        c_upper = sumac.loads(netlist, numeric="CERTIFIED", preset="Accurate")
        r_upper = c_upper.run()
        self.assertTrue(any("numeric=certified runs the strict path" in w for w in c_upper.warnings))
        self.assertTrue(any("preset=accurate runs the golden path" in w for w in c_upper.warnings))
        u_stats = r_upper.stats["analyses"][0]
        self.assertEqual(
            (u_stats["numeric"], u_stats["numeric_asked"], u_stats["preset"], u_stats["preset_asked"]),
            ("strict", "certified", "golden", "accurate"),
        )

        # Netlist `.options` is not shadowed when Python passes neither keyword.
        card_fast = netlist.replace(".end\n", ".options numeric=certified preset=fast\n.end\n")
        c_fast = sumac.loads(card_fast)
        r_fast = c_fast.run()
        tran_stats = r_fast.stats["analyses"][0]
        self.assertEqual(
            (tran_stats["numeric"], tran_stats["numeric_asked"], tran_stats["preset"]),
            ("strict", "certified", "fast"),
        )
        self.assertNotIn("preset_asked", tran_stats)
        self.assertTrue(tran_stats["undrawn_sources"])
        self.assertIn("i(v1)", tran_stats["source_charges"])
        self.assertLess(len(r_fast["tran"]["time"]), len(r_def["tran"]["time"]))
        self.assertTrue(any("plain second-order" in w for w in c_fast.warnings))

        # Stepping host (`Simulation.warnings`) receives the `preset=fast` warning too.
        c_step = sumac.loads(netlist)
        c_step.option("preset", "FAST")
        sim_fast = c_step.simulation()
        sim_fast.start(step=2e-6, stop=24e-6)
        self.assertTrue(any("plain second-order" in w for w in sim_fast.warnings))


class Examples(unittest.TestCase):
    def test_closed_loop_regulates(self):
        import closed_loop

        voltage, _ = closed_loop.run(report=lambda line: None)
        self.assertAlmostEqual(voltage, closed_loop.TARGET, delta=0.02)

    def test_the_page_on_blocks(self):
        with open(os.path.join(os.path.dirname(ROOT), "docs", "control.md"), encoding="utf-8") as f:
            page = f.read()
        deck = page.split("<<'END'\n")[1].split("END\n")[0]
        code = page.split("\n```python\n")[1].split("\n```")[0]
        said = io.StringIO()
        before = os.getcwd()
        with tempfile.TemporaryDirectory() as folder:
            os.chdir(folder)
            try:
                with open("low.cir", "w", encoding="utf-8") as f:
                    f.write(deck)
                with contextlib.redirect_stdout(said):
                    exec(code, {})
            finally:
                os.chdir(before)
        rise, last, end = said.getvalue().splitlines()[-3:]
        self.assertAlmostEqual(float(rise), 5e-6 * math.log(9), delta=1e-10)
        out, product = map(float, last.split())
        self.assertAlmostEqual(out, 1 - math.exp(-5), delta=1e-4)
        self.assertAlmostEqual(product, math.log(9) / (2 * math.pi), delta=1e-5)
        self.assertEqual(end, "None")


class Cycles(unittest.TestCase):
    PULSED = (
        "pulsed load\n"
        "vdd supply 0 1.8\n"
        "rfeed supply out 1k\n"
        "cout out 0 100p\n"
        "iload out 0 pulse(10u 110u 100n 20n 20n 380n 1u)\n"
        ".options method=trap reltol=1e-6\n"
        ".save v(out) i(vdd)\n"
        ".tran 7n 4.3u\n"
        ".end\n"
    )

    def test_period_and_source_cycles_match_meas_and_stream_on_caller_thread(self):
        c = sumac.loads(self.PULSED)
        caller = threading.get_ident()
        streamed = []

        def receive(cycle):
            self.assertEqual(threading.get_ident(), caller)
            streamed.append(cycle)

        self.assertIsNone(c.cycles(["v(out)", "i(vdd)"], period=1e-6, origin=0.0, receive=receive))
        returned = c.cycles(["v(out)", "i(vdd)"], period=1e-6, origin=0.0)
        self.assertEqual(streamed, returned)
        self.assertEqual(len(returned), 5)
        self.assertEqual([cy.complete for cy in returned], [True, True, True, True, False])
        self.assertAlmostEqual(returned[-1].duration, 0.3e-6, places=15)

        total_q = sum(-cy["i(vdd)"].integ for cy in returned[:4])
        expected_q = 4 * 50e-12 + 100e-12 * (returned[3]["out"].last - returned[0]["out"].first)
        self.assertLess(abs(total_q - expected_q), 1e-4 * expected_q)

        # Source-triggered cycles start at delay = 100 ns.
        by_src = c.cycles(["out", "i(vdd)"], source="iload")
        self.assertEqual(len(by_src), 5)
        self.assertAlmostEqual(by_src[0].start, 100e-9, places=18)
        self.assertTrue(by_src[3].complete)
        self.assertFalse(by_src[4].complete)

        # Compare cycle 2 bit-for-bit against .meas on the same deck.
        cy2 = returned[2]
        meas_deck = self.PULSED.replace(
            ".end\n",
            f".param ta={cy2.start!r} tb={cy2.end!r}\n"
            ".meas tran q integ i(vdd) from=ta to=tb\n"
            ".meas tran r rms i(vdd) from=ta to=tb\n"
            ".meas tran hi max v(out) from=ta to=tb\n"
            ".meas tran lo min v(out) from=ta to=tb\n"
            ".end\n",
        )
        m = sumac.loads(meas_deck).simulate()[0].measures
        self.assertEqual(cy2["i(vdd)"].integ, m["q"].value)
        self.assertEqual(cy2["i(vdd)"].rms, m["r"].value)
        self.assertEqual(cy2["v(out)"].max, m["hi"].value)
        self.assertEqual(cy2["v(out)"].min, m["lo"].value)

    def test_crossing_trigger_callback_stop_exceptions_and_reentrancy(self):
        ring_path = os.path.join(os.path.dirname(ROOT), "examples", "ring.cir")
        c = sumac.load(ring_path)
        cycles = c.cycles(["v(a)", "i(vdd)"], trigger="v(a)", level=0.9, edge="rise", origin=0.5e-9, holdoff=100e-12)
        self.assertGreaterEqual(len(cycles), 10)
        self.assertAlmostEqual(cycles[1].duration * 1e12, 399.4, delta=5.0)

        # Returning False stops cleanly and raises sumac.Cancelled, even on a short
        # run where the engine thread finishes before a slow receiver returns False.
        seen = []
        with self.assertRaises(sumac.Cancelled):
            c.cycles(
                ["v(a)"],
                trigger="v(a)",
                level=0.9,
                edge=sumac.EDGE_RISE,
                receive=lambda cy: (seen.append(cy.index), False)[1] if cy.index == 2 else None,
            )
        self.assertEqual(seen, [2])

        short_c = sumac.loads(self.PULSED)
        with self.assertRaises(sumac.Cancelled):
            short_c.cycles(
                ["v(out)"],
                period=1e-6,
                origin=0.0,
                receive=lambda cy: (time.sleep(0.05), False)[1] if cy.index == 0 else None,
            )
        with self.assertRaises(sumac.Cancelled):
            short_c.cycles(
                ["v(out)"],
                period=1e-6,
                origin=0.0,
                receive=lambda cy: False if cy.index == 4 else None,
            )

        # 300 cycles (> 64-item bounded mailbox) with a slow receiver lose nothing.
        many_deck = (
            "many\n"
            "v1 in 0 pulse(0 1 0 5n 5n 45n 100n)\n"
            "r1 in out 1k\n"
            "c1 out 0 50p\n"
            ".save v(out)\n"
            ".tran 20n 30u\n"
            ".end\n"
        )
        many_c = sumac.loads(many_deck)
        expected_300 = many_c.cycles(["v(out)"], source="v1")
        self.assertEqual(len(expected_300), 300)
        slow_seen = []

        def slow_recv(cy):
            if cy.index % 30 == 0:
                time.sleep(0.002)
            slow_seen.append(cy)

        self.assertIsNone(many_c.cycles(["v(out)"], source="v1", receive=slow_recv))
        self.assertEqual(slow_seen, expected_300)

        # Copy and pickle preserve Cycle objects across process boundaries.
        import copy
        import pickle

        self.assertEqual(copy.copy(expected_300[0]), expected_300[0])
        self.assertEqual(copy.deepcopy(expected_300[0]), expected_300[0])
        self.assertEqual(pickle.loads(pickle.dumps(expected_300[0])), expected_300[0])

        # External Cancel from another thread reports 'cancelled at t =' and attaches partial cycles.
        flag = sumac.Cancel()
        long_c = sumac.loads("l\nv1 in 0 pulse(0 1 0 1n 1n 500n 1u)\nr1 in out 1k\nc1 out 0 1n\n.tran 2n 10m 0 2n\n.end\n")
        timer = threading.Timer(0.05, flag.request)
        timer.start()
        try:
            with self.assertRaises(sumac.Cancelled) as caught:
                long_c.cycles(["v(out)"], period=1e-6, cancel=flag)
        finally:
            timer.cancel()
        self.assertIn("cancelled at t =", str(caught.exception))
        self.assertIsInstance(caught.exception.cycles, list)

        # max_rows raises SolveError with partial cycles attached.
        with self.assertRaises(sumac.SolveError) as row_err:
            short_c.cycles(["v(out)"], period=1e-6, origin=0.0, max_rows=35)
        self.assertGreater(len(row_err.exception.cycles), 0)
        self.assertFalse(row_err.exception.cycles[-1].complete)

        # Custom exception raised in receive propagates intact; circuit re-entry raises StateError.
        class Boom(RuntimeError):
            pass

        with self.assertRaises(Boom):
            many_c.cycles(["v(out)"], source="v1", receive=lambda cy: (_ for _ in ()).throw(Boom("stop")) if cy.index == 100 else None)

        with self.assertRaises(sumac.StateError):
            c.cycles(["v(a)"], period=1e-9, receive=lambda _cy: c.run())

        # Mistakes are caught with clear Python exceptions.
        with self.assertRaises(TypeError):
            c.cycles("v(a)", period=1e-9)
        with self.assertRaises(TypeError):
            c.cycles(["v(a)"], period=1e-9, periods=1.5)
        with self.assertRaises(TypeError):
            c.cycles(["v(a)"], period=1e-9, periods=True)
        with self.assertRaises(ValueError):
            c.cycles([], period=1e-9)
        with self.assertRaises(ValueError):
            c.cycles(["v(a)"], period=1e-9, source="vdd")
        with self.assertRaises(ValueError):
            c.cycles(["v(a)"], trigger="v(a)")
        with self.assertRaises(ValueError):
            c.cycles(["v(a)"], period=1e-9, edge="sideways")
        with self.assertRaises(ValueError):
            c.cycles(["v(a)"], period=1e-9, holdoff=1e-12)
        with self.assertRaises(ValueError):
            short_c.cycles(["v(out)"], trigger="@iload", level=50e-6)


if __name__ == "__main__":
    unittest.main()
