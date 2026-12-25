/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Never comes to rest once go is 1: a ring of gates, delays of zero, or two
// processes that wake each other.
`timescale 1ns/1ps
/* verilator lint_off UNOPTFLAT */
module unrest #(parameter HOW = 0) (input logic go, output logic q);
    generate
        if (HOW == 0) begin
            logic a;
            assign a = go & ~q;
            assign q = a;
        end else if (HOW == 1) begin
            logic a = 0;
            assign q = a;
            initial begin
                wait (go);
                forever #0 a = ~a;
            end
        end else begin
            logic a = 0, b = 0;
            assign q = a;
            always @(posedge go or b) a <= go & ~b;
            always @(a) b <= a;
        end
    endgenerate
endmodule
