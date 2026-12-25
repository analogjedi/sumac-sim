# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Digital PWM controller of a 3.3 V to 1.8 V buck converter, 2 MHz.

At the start of every period it reads the output voltage, computes the duty
cycle with a PID law and turns the high side on; a wake-up turns it off again.
"""

from sumac_cosim import AIn, Model, Out, Timer

PERIOD = 500e-9
PERIOD_FS = 500_000_000


class Pwm(Model):
    ports = [AIn("vout"), Out("gate")]
    triggers = [Timer(PERIOD)]

    def on_start(self, inp, out):
        self.integral = 0.0
        self.last = 0.0

    def on_event(self, t, inp, out):
        if t % PERIOD_FS:           # not the start of a period: end of the pulse
            out.gate = 0
            return None
        target = 1.8 * min(t / 20e9, 1.0)       # soft start over 20 us
        error = target - inp.vout
        self.integral += 0.015 * error
        duty = target / 3.3 + 0.8 * error + self.integral + 4.0 * (error - self.last)
        self.last = error
        on = round(min(max(duty, 0.0), 0.9) * PERIOD_FS)
        out.gate = 1 if on else 0
        return t + on if on else None
