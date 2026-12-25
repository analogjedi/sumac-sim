/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The controller of pwm.py in Verilog: the two must give the same waveforms.
`timescale 1ns/1fs
module pwm(input real vout, output reg gate);
    real target, error, last, integral, duty, on;

    initial begin
        gate = 0;
        last = 0;
        integral = 0;
        #500;
        forever begin
            target = 1.8 * ($realtime < 20000.0 ? $realtime / 20000.0 : 1.0);
            error = target - vout;
            integral = integral + 0.015 * error;
            duty = target / 3.3 + 0.8 * error + integral + 4.0 * (error - last);
            last = error;
            on = 500.0 * (duty < 0.0 ? 0.0 : duty > 0.9 ? 0.9 : duty);
            if (on > 0.0) begin
                gate = 1;
                #(on) gate = 0;
                #(500.0 - on);
            end else
                #500;
        end
    end
endmodule
