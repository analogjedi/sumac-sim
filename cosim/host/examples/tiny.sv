/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// MODE 0: only q = !a. MODE 1: tick toggles every 5 ns. MODE 2: the same clock
// runs, but nothing outside sees it.
`timescale 1ns/1ps
module tiny #(parameter MODE = 0) (input logic a, output logic q, output logic tick = 0);
    logic inner = 0;
    assign q = !a;
    if (MODE == 1) always #5 tick = !tick;
    if (MODE == 2) always #5 inner = !inner;
endmodule
