/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Has a lot to do when the simulation is over.
module slow_end #(parameter LOOPS = 1000) (input logic a, output logic q);
    integer k, sum = 0;
    assign q = a;
    final begin
        for (k = 0; k < LOOPS; k = k + 1) sum = sum + k;
        $display("%0d", sum);
    end
endmodule
