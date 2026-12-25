/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Feedback divider and phase/frequency detector of a charge-pump PLL with a
// 10 MHz reference and a divider of 8. up and dn switch the charge pump.
//
// The VCO stands in for an oscillator that would be transistors: it reads the
// voltage of the loop filter and runs at 40 MHz + 50 MHz/V.
`timescale 1ns/1fs
module pll(input real vctrl, output logic up, output logic dn, output logic vco);
    logic refclk = 0;
    logic [2:0] count = 0;
    wire feedback = count[2];
    real half;

    initial vco = 0;
    initial up = 0;
    initial dn = 0;

    always #50 refclk = !refclk;

    always begin
        half = 500.0 / (40.0 + 50.0 * (vctrl > -0.7 ? vctrl : -0.7));
        #(half) vco = !vco;
    end

    always @(posedge vco) count <= count + 1;

    // Both flip-flops are cleared 1 ns after both are set, which leaves a short
    // pulse in lock and so no dead zone.
    wire clear;
    assign #1 clear = up & dn;

    always @(posedge refclk or posedge clear)
        if (clear) up <= 0; else up <= 1;

    always @(posedge feedback or posedge clear)
        if (clear) dn <= 0; else dn <= 1;
endmodule
