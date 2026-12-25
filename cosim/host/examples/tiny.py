# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""The Python counterpart of tiny.sv."""

from sumac_cosim import Edge, In, Model, Out, Timer


class Echo(Model):
    ports = [In("a"), Out("q"), Out("tick")]
    triggers = [Edge("a")]

    def on_start(self, inp, out):
        out.q = 1 - inp.a

    def on_event(self, t, inp, out):
        out.q = 1 - inp.a


class Tick(Echo):
    triggers = [Timer(5e-9)]

    def on_event(self, t, inp, out):
        out.tick = 1 - out.tick


class Silent(Echo):
    triggers = [Timer(5e-9)]

    def on_event(self, t, inp, out):
        pass
