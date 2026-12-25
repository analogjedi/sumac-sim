# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Models that go wrong, to see that nothing goes wrong quietly."""

from sumac_cosim import Falling, In, Model, Out, Rising, Timer


class Raises(Model):
    ports = [In("go"), Out("q")]
    triggers = [Timer(10e-9)]

    def on_event(self, t, inp, out):
        raise RuntimeError("deliberately")


class TooWide(Model):
    ports = [In("go"), Out("q", 4)]
    triggers = [Timer(10e-9)]

    def on_event(self, t, inp, out):
        out.q = 16


class Finishes(Model):
    ports = [In("go"), Out("q")]
    triggers = [Timer(10e-9)]

    def on_event(self, t, inp, out):
        out.q = 1
        self.finish()


class Asks(Model):
    """Has no triggers and asks to be woken from the start on."""

    ports = [Out("q")]

    def on_start(self, inp, out):
        return 5000000

    def on_event(self, t, inp, out):
        out.q = 1 - out.q
        return t + 10000000


class AsksForThePast(Asks):
    def on_start(self, inp, out):
        return 0


class Edges(Model):
    """Counts falling edges of go; must not be woken by rising ones."""

    ports = [In("go"), Out("q", 8), Out("calls", 8)]
    triggers = [Falling("go")]

    def on_event(self, t, inp, out):
        assert inp.fell("go") and not inp.rose("go")
        out.calls = out.calls + 1
        out.q = int(self.args[0]) + out.calls
