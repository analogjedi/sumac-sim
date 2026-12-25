/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// A bit of everything, for comparing the two Verilog simulators.
`timescale 1ns/1ps
module stress #(parameter STEP = 3) (
    input logic clk, input logic rst, input logic [6:0] a, input logic [99:0] w, input real x,
    output logic [31:0] acc = 0, output logic [63:0] rot = 64'h1, output logic [99:0] inv,
    output logic [6:0] twice, output logic toggle = 0, output logic pulse = 0, output real y);

    logic iclk = 0;
    always #(STEP) iclk = !iclk;

    always_ff @(posedge clk or posedge rst)
        if (rst) acc <= 0;
        else acc <= acc + 32'(a);

    always @(posedge iclk) begin
        rot <= {rot[62:0], rot[63] ^ (x > 0.5)};
        toggle <= !toggle;
    end

    always @(posedge clk) begin
        pulse <= 1;
        #1.5 pulse <= 0;
    end

    assign inv = ~w;
    always_comb twice = a + a;
    always_comb y = x * 3.0 + a;
endmodule
