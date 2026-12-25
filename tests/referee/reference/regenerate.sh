#!/bin/sh
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Recompute the reference data with ngspice, then try to move it by other means:
# tighter settings, another integration rule, Xyce.
# Needs ngspice (install/ngspice), Xyce and the SKY130 kit.  Takes about an hour
# for all cases, most of it for the 10,000-transistor adder; name cases to do
# fewer.
referee="$(dirname "$0")/../referee.py"
python3 "$referee" reference "$@" --jobs 4 && exec python3 "$referee" confirm "$@" --jobs 4
