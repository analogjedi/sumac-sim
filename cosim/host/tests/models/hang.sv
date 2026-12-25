/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// A loop without delay.
`timescale 1ns/1ps
module bad(input logic go, output logic q = 0);
    always @(posedge go) forever q = !q;
endmodule
