/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The divider and phase/frequency detector of pll.sv in SystemC, with the VCO
// and the reference outside. See systemc/sumac_sc.h for how to build it.
// Untested against SystemC.
#include "sumac_sc.h"

SC_MODULE(Pll) {
    sc_core::sc_in<bool> ref, vco;
    sc_core::sc_out<bool> up, dn;
    unsigned count;
    bool u, d;

    void divide() {
        count = (count + 1) % 8;
        if (count == 4) { // the feedback edge
            d = true;
            compare();
        }
    }
    void reference() {
        u = true;
        compare();
    }
    void compare() {
        // Both set: clear both. Without the 1 ns of the Verilog there is a dead
        // zone, which a real design would not want.
        if (u && d) u = d = false;
        up.write(u);
        dn.write(d);
    }

    SC_CTOR(Pll) : count(0), u(false), d(false) {
        SC_METHOD(divide);
        sensitive << vco.pos();
        dont_initialize();
        SC_METHOD(reference);
        sensitive << ref.pos();
        dont_initialize();
    }
};

static void build(sumac_sc::Builder &b) {
    Pll *pll = new Pll("pll"); // lives as long as the process
    b.in("ref", pll->ref);
    b.in("vco", pll->vco);
    b.out("up", pll->up);
    b.out("dn", pll->dn);
}
SUMAC_SC_MODEL(build)
