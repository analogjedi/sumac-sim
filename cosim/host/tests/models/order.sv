/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Which value of a does the flip-flop sample when both change together?
`timescale 1ns/1ps
module order(input logic clk, input logic a, output logic q = 0);
    wire d;
    assign d = !a;
    always @(posedge clk) q <= d;
endmodule
