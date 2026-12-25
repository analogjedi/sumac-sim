/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Ends the simulation in one of several ways, after a few nanoseconds.
`timescale 1ns/1ps
module ends #(parameter HOW = 0) (input logic go, output logic q = 0);
    int n = 0;
    final $display("final block ran");
    always @(posedge go) begin
        #5 q = 1;
        #5;
        if (HOW == 0) $finish;
        if (HOW == 1) $fatal(1, "deliberately");
        if (HOW == 2) $stop;
    end
endmodule
