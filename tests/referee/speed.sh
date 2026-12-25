#!/bin/sh
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# The runs behind the tables of BASELINE.md.  They are independent: start several parts at
# once when the machine has cores to spare, e.g. "speed.sh small & speed.sh
# sweep &", and `referee.py report` at the end.  Without arguments all parts run
# one after another, which takes about half an hour.  SUMAC=path picks the
# sumac command.
cd "$(dirname "$0")" || exit 1
run() { python3 referee.py run "$@" ${SUMAC:+--sumac "$SUMAC"}; }
small="opamp_op opamp_ac opamp_step strongarm bandgap_op bandgap_temp bandgap_startup ring31
  chargepump_pll dickson sc_integrator adder_100"
medium="buck adder_1000 adder_1000_rc"
few="strongarm ring31 dickson sc_integrator buck adder_1000 adder_1000_rc"

for part in ${*:-small medium sweep heavy threads large}; do
  case $part in
    # Every simulator as its users run it.
    small)   run $small --sim ngspice,xyce,sumac --repeats 5 ;;
    medium)  run $medium --sim ngspice,xyce,sumac --repeats 3 ;;
    # Tolerance against largest step, for the race at equal accuracy.
    sweep)   run $small --sim ngspice,xyce,sumac --lib comb --reltol 1e-2,1e-4,1e-5 --repeats 3
             run $small --sim ngspice,xyce,sumac --lib comb --reltol 1e-2,1e-3,1e-4,1e-5 --steps 4,0.25 --repeats 3 ;;
    heavy)   run $medium --sim ngspice,xyce,sumac --lib comb --reltol 1e-2,1e-4,1e-5
             run $medium --sim ngspice,xyce,sumac --lib comb --reltol 1e-2,1e-3,1e-4,1e-5 --steps 4,0.25 ;;
    # Which ngspice build, and what more threads bring.
    threads) run $few --sim ngspice --lib comb --repeats 3 --build fast
             run $few --sim ngspice,sumac --lib comb --repeats 3 --threads 4
             run $few --sim ngspice --lib comb --repeats 3 --build fast --threads 4 ;;
    # Minutes per run, so once each.
    large)   run adder_10000 --sim ngspice,xyce,sumac
             run adder_10000 --sim ngspice,xyce,sumac --lib comb --reltol 1e-2,1e-3 --steps 4
             run adder_10000 --sim ngspice,sumac --lib comb --threads 4 ;;
    *)       echo "speed.sh: unknown part '$part'" >&2; exit 2 ;;
  esac
done
