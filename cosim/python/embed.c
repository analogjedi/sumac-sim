/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

/* The library of a Python model. It only makes sure that the Python for which
 * build.py made it runs in the process, and asks sumac_cosim.py for its table of
 * functions, which are ctypes callbacks. build.py gives the paths: CHOSEN_PYTHON is
 * the program, CHOSEN_PREFIX where its packages are. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE 1 /* for dladdr and RTLD_DEFAULT */
#endif
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "sumac_cosim.h"

#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#ifdef Py_GIL_DISABLED
#define FREE_THREADED 1
#else
#define FREE_THREADED 0
#endif

/* Why there will be no engine. The simulator can only be told when it asks for one,
 * so there is a table for this, too. */
static char reason[1500];

static void *no_engine(const fc_host *host, const fc_config *config) {
    (void)config;
    host->log(host->ctx, FC_ERROR, reason);
    return NULL;
}

/* Without an engine nobody calls these, but a table is not complete without them. */
static void no_destroy(void *e) {
    (void)e;
}
static fc_tick no_precision(void *e) {
    (void)e;
    return 1;
}
static const char *no_error(void *e) {
    (void)e;
    return reason;
}
static int no_ports(void *e, const fc_port **ports, uint32_t *count) {
    (void)e, (void)ports, (void)count;
    return FC_EUSAGE;
}
static int no_start(void *e, const fc_change *inputs, uint32_t count, fc_result *result) {
    (void)e, (void)inputs, (void)count, (void)result;
    return FC_EUSAGE;
}
static int no_advance(void *e, fc_tick limit, fc_result *result) {
    (void)limit;
    return no_start(e, NULL, 0, result);
}
static int no_exchange(void *e, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *result) {
    (void)t;
    return no_start(e, inputs, count, result);
}

static const fc_engine_vtbl refusal = {
    .abi_version = FC_ABI_VERSION, .struct_size = sizeof(fc_engine_vtbl),
    .create = no_engine, .destroy = no_destroy, .ports = no_ports, .precision = no_precision,
    .start = no_start, .advance = no_advance, .exchange = no_exchange, .last_error = no_error,
};

/* Whether the Python of this process is the one for which this library was made. There
 * is room for one: the functions of the first take calls that are meant for a second,
 * and each would tear up the objects of the other. */
static int fits(void) {
    const char *(*version)(void) = (const char *(*)(void))dlsym(RTLD_DEFAULT, "Py_GetVersion");
    const char *said;
    char own[24];
    Dl_info at = {0};
    if (!version) version = Py_GetVersion;
    said = version();
    dladdr((void *)version, &at);
    snprintf(own, sizeof own, "%d.%d.", PY_MAJOR_VERSION, PY_MINOR_VERSION);
    if (version == Py_GetVersion && strncmp(said, own, strlen(own)) == 0
        && !strstr(said, "free-threading") == !FREE_THREADED)
        return 1;
    snprintf(reason, sizeof reason,
             "this model was built for Python %s (%s), and this process has Python %.*s already (%s); there is room for one, "
             "so build all the models with the same Python",
             PY_VERSION, CHOSEN_PYTHON, (int)strcspn(said, " "), said, at.dli_fname ? at.dli_fname : "?");
    return 0;
}

/* Start that Python. Its name says where its standard library is and, if it belongs to a
 * virtual environment, the packages. Without it the first python3 in PATH would say so. */
static int start(void) {
    PyPreConfig before;
    PyConfig config;
    PyStatus status;
    if (access(CHOSEN_PYTHON, X_OK) != 0) {
        snprintf(reason, sizeof reason, "the Python for which this model was built is gone: %s", CHOSEN_PYTHON);
        return 0;
    }
    PyPreConfig_InitPythonConfig(&before);
    before.parse_argv = 0;
    before.coerce_c_locale = 0; /* The environment belongs to the simulator, */
    status = Py_PreInitialize(&before);
    if (!PyStatus_Exception(status)) {
        PyConfig_InitPythonConfig(&config);
        config.parse_argv = 0;
        config.configure_c_stdio = 0;
        config.install_signal_handlers = 0; /* and so does Ctrl-C. */
        status = PyConfig_SetBytesString(&config, &config.program_name, CHOSEN_PYTHON);
        if (!PyStatus_Exception(status)) status = Py_InitializeFromConfig(&config);
        PyConfig_Clear(&config);
    }
    if (PyStatus_Exception(status)) {
        snprintf(reason, sizeof reason, "%s does not start: %s", CHOSEN_PYTHON, status.err_msg ? status.err_msg : "?");
        return 0;
    }
    /* Let go of the interpreter lock; every callback takes it again. */
    (void)PyEval_SaveThread();
    return 1;
}

static const fc_engine_vtbl *ask(void) {
    const fc_engine_vtbl *table = NULL;
    PyObject *path, *here, *module, *address;
    path = PySys_GetObject("path"); /* borrowed */
    here = PyUnicode_FromString(SUMAC_PY_DIR);
    if (path && here && !PySequence_Contains(path, here)) PyList_Append(path, here);
    Py_XDECREF(here);
    module = PyImport_ImportModule("sumac_cosim");
    address = module ? PyObject_CallMethod(module, "table_address", "sss", SUMAC_PY_MODEL, SUMAC_PY_CLASS, CHOSEN_PREFIX)
                     : NULL;
    if (address) table = PyLong_AsVoidPtr(address);
    if (PyErr_Occurred()) {
        PyErr_Print();
        snprintf(reason, sizeof reason, "%s could not load %s/sumac_cosim.py: see above", CHOSEN_PYTHON, SUMAC_PY_DIR);
        table = &refusal;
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
    if (!fits()) return &refusal;
    /* Extension modules of Python expect its symbols to be visible to all, and
     * the simulator loads this library privately. */
    (void)dlopen(SUMAC_PY_LIBRARY, RTLD_NOW | RTLD_GLOBAL);
    if (!Py_IsInitialized() && !start()) return &refusal;
    lock = PyGILState_Ensure();
    table = ask();
    PyGILState_Release(lock);
    return table;
}
