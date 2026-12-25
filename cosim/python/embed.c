/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* The library of a Python model. It only makes sure that there is a Python
 * interpreter in the process and asks sumac_cosim.py for its table of
 * functions, which are ctypes callbacks. build.py gives the paths. */
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "sumac_cosim.h"

#include <dlfcn.h>

static const fc_engine_vtbl *ask(void) {
    const fc_engine_vtbl *table = NULL;
    PyObject *path, *here, *module, *address;
    path = PySys_GetObject("path"); /* borrowed */
    here = PyUnicode_FromString(SUMAC_PY_DIR);
    if (path && here && !PySequence_Contains(path, here)) PyList_Append(path, here);
    Py_XDECREF(here);
    module = PyImport_ImportModule("sumac_cosim");
    address = module ? PyObject_CallMethod(module, "table_address", "ss", SUMAC_PY_MODEL, SUMAC_PY_CLASS) : NULL;
    if (address) table = PyLong_AsVoidPtr(address);
    if (PyErr_Occurred()) {
        PyErr_Print();
        table = NULL;
    }
    Py_XDECREF(address);
    Py_XDECREF(module);
    return table;
}

FC_EXPORT const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi) {
    static const fc_engine_vtbl *table;
    PyGILState_STATE lock;
    if (host_abi != FC_ABI_VERSION) return NULL;
    if (table) return table;
    /* Extension modules of Python expect its symbols to be visible to all, and
     * the simulator loads this library privately. */
    (void)dlopen(SUMAC_PY_LIBRARY, RTLD_NOW | RTLD_GLOBAL);
    if (!Py_IsInitialized()) {
        /* No signal handlers: Ctrl-C belongs to the simulator. */
        Py_InitializeEx(0);
        /* Let go of the interpreter lock; every callback takes it again. */
        (void)PyEval_SaveThread();
    }
    lock = PyGILState_Ensure();
    table = ask();
    PyGILState_Release(lock);
    return table;
}
