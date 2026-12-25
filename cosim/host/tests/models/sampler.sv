/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Reads its input every 10 ns by itself, in two ways.
`timescale 1ns/1ps
module sampler(input real x, output real direct, output real clocked);
    logic clk = 0;
    initial begin
        direct = 0.0;
        forever #10 direct = x;
    end
    always #5 clk = !clk;
    always @(negedge clk) clocked = x;
endmodule
