/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Controller of an 8-bit successive approximation ADC. The DAC and the
// comparator are analog: cmp is 1 while the input is above the DAC voltage.
`timescale 1ns/1ps
module sar(input wire cmp, output reg [7:0] code, output reg done);
    reg clk = 0;
    reg [2:0] n;            // bit on trial

    initial begin
        code = 8'h80;
        done = 0;
        n = 7;
    end

    always #5 clk = !clk;   // 100 MHz

    always @(posedge clk)
        if (!done) begin
            if (!cmp) code[n] <= 0;
            if (n == 0)
                done <= 1;
            else begin
                code[n - 1] <= 1;
                n <= n - 1;
            end
        end
endmodule
