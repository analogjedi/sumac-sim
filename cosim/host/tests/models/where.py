# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""A model that starts only in the Python whose prefix and standard library it is given."""

import os
import sys

from sumac_cosim import Model, Out


class Where(Model):
    ports = [Out("q")]

    def __init__(self, args, seed):
        super().__init__(args, seed)
        found = [sys.prefix, os.__file__]
        assert found == args, "this is the Python of %s, and not of %s" % (found, args)
        __import__("only_here")  # a package of that Python
