/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// What the inputs are at time 0 is not an edge. `old` shows the one case in
// which the two simulators differ.
`timescale 1ns/1ps
module initial_values(input logic clk, input logic a, output logic [3:0] edges = 0,
                      output logic comb, output logic old = 0);
    always @(posedge clk) edges <= edges + 1;
    always_comb comb = a;
    always @* old = a;
endmodule
