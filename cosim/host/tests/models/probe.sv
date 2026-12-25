/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Looks up a node voltage through DPI and passes it on. Verilator only.
`timescale 1ns/1ps
module probe(input logic go, output real y);
    import "DPI-C" context function int sumac_probe_open(input string node);
    import "DPI-C" context function real sumac_probe_read(input int id);
    int id;
    initial begin
        y = 0.0;
        id = sumac_probe_open("sense");
        forever #10 y = sumac_probe_read(id);
    end
endmodule
