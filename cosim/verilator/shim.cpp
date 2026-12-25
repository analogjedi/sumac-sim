/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Puts a model made by Verilator behind the C interface of Sumac. build.py
// compiles this with the model and with sumac_ports.h, which it writes.
//
// Each engine has its own VerilatedContext and therefore its own time, so any
// number of instances of a model can run in one simulation.

#include "Vfx.h"
#include "sumac_cosim.h"
#include "verilated.h"

#include <cmath>
#include <cstring>
#include <exception>
#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace {

template <class T> void set_bit(T &signal, uint32_t bit, bool value) {
    signal = static_cast<T>((signal & ~(static_cast<QData>(1) << bit)) | (static_cast<QData>(value) << bit));
}
template <std::size_t N> void set_bit(VlWide<N> &signal, uint32_t bit, bool value) {
    EData &word = signal.data()[bit / 32];
    word = (word & ~(EData(1) << (bit % 32))) | (EData(value) << (bit % 32));
}
template <class T> uint32_t get_bit(const T &signal, uint32_t bit) {
    return static_cast<uint32_t>(static_cast<QData>(signal) >> bit) & 1u;
}
template <std::size_t N> uint32_t get_bit(const VlWide<N> &signal, uint32_t bit) {
    return (signal.data()[bit / 32] >> (bit % 32)) & 1u;
}

#include "sumac_ports.h"

constexpr uint32_t N_PORTS = sizeof PORTS / sizeof PORTS[0];

struct Signal {
    uint32_t port, bit;
};

struct Engine {
    const fc_host *host = nullptr;
    // The context has to outlive the model, so it comes first.
    std::unique_ptr<VerilatedContext> context;
    std::unique_ptr<Vfx> top;
    std::vector<Signal> signals; // MSB first, as fc_change counts them
    std::vector<fc_change> last, changes;
    std::vector<char> watched;
    std::vector<std::string> args;
    fc_tick unit = 1;
    std::string error;
};

// The engine whose model is running: DPI functions and $stop have no other way
// to know.
thread_local Engine *running = nullptr;

// Everything that runs the model goes through here. Verilator records $finish on
// the context of the thread, not on that of the model.
template <class F> int guarded(Engine &e, F &&body) {
    Engine *before = running;
    running = &e;
    Verilated::threadContextp(e.context.get());
    int status;
    try {
        status = body();
    } catch (const std::exception &x) {
        e.error = x.what();
        status = FC_EMODEL;
    } catch (...) {
        e.error = "unknown C++ exception in the model";
        status = FC_EMODEL;
    }
    running = before;
    if (!e.error.empty()) return status < 0 ? status : FC_EMODEL;
    if (status == FC_OK && e.context->gotFinish()) return FC_FINISHED;
    return status;
}

fc_tick next_event(Engine &e) {
    if (e.context->gotFinish() || !e.top->eventsPending()) return FC_NEVER;
    return e.top->nextTimeSlot() * e.unit;
}

// Note the outputs that are not what was last reported.
void collect(Engine &e, bool all) {
    e.changes.clear();
    for (uint32_t id = 0; id < e.signals.size(); id++) {
        const Signal s = e.signals[id];
        if (PORTS[s.port].dir != FC_OUT || !(all || e.watched[id])) continue;
        fc_change c = {id, FC_L0, 0.0};
        get_port(*e.top, s.port, s.bit, c);
        if (all || c.logic != e.last[id].logic || std::memcmp(&c.real, &e.last[id].real, sizeof c.real) != 0) {
            e.last[id] = c;
            e.changes.push_back(c);
        }
    }
}

void report(Engine &e, fc_tick tick, fc_result *r) {
    r->tick = tick;
    r->next_event = next_event(e);
    r->n_changes = static_cast<uint32_t>(e.changes.size());
    r->changes = e.changes.data();
}

int apply(Engine &e, const fc_change *inputs, uint32_t count) {
    for (uint32_t k = 0; k < count; k++) {
        const fc_change &c = inputs[k];
        if (c.id >= e.signals.size() || PORTS[e.signals[c.id].port].dir != FC_IN) {
            e.error = "an input that does not exist was set";
            return FC_EUSAGE;
        }
        const Signal s = e.signals[c.id];
        if (PORTS[s.port].kind == FC_LOGIC && c.logic != FC_L0 && c.logic != FC_L1) {
            e.error = std::string("input '") + PORTS[s.port].name + "' was set to X or Z, which Verilator does not know";
            return FC_EUSAGE;
        }
        put_port(*e.top, s.port, s.bit, c);
    }
    return FC_OK;
}

// Evaluate the present time until nothing more is scheduled for it.
void settle(Engine &e) {
    e.top->eval();
    while (!e.context->gotFinish() && e.top->eventsPending() && e.top->nextTimeSlot() == e.context->time())
        e.top->eval();
}

void *create(const fc_host *host, const fc_config *config) {
    try {
        auto e = std::make_unique<Engine>();
        e->host = host;
        e->context = std::make_unique<VerilatedContext>();
        e->context->threads(1);
        // 0 would make Verilator pick a seed by itself.
        const uint64_t seed = config->seed % 2147483646u;
        e->context->randSeed(static_cast<int>(seed ? seed : 1));
        // Verilator would ignore anything else without a word.
        for (uint32_t k = 0; k < config->argc; k++)
            if (config->argv[k][0] != '+') {
                host->log(host->ctx, FC_ERROR, (std::string("unknown argument '") + config->argv[k]
                                                + "'; a Verilog model takes plusargs").c_str());
                return nullptr;
            }
        e->args.assign(1, "sumac");
        e->args.insert(e->args.end(), config->argv, config->argv + config->argc);
        std::vector<const char *> argv;
        for (const std::string &a : e->args) argv.push_back(a.c_str());
        e->context->commandArgs(static_cast<int>(argv.size()), argv.data());
        Verilated::threadContextp(e->context.get());
        e->top = std::make_unique<Vfx>(e->context.get(), "TOP");
        const int precision = e->context->timeprecision();
        if (precision < -15) {
            host->log(host->ctx, FC_ERROR, "the model counts time more finely than 1 fs");
            return nullptr;
        }
        for (int k = -15; k < precision; k++) e->unit *= 10;
        for (uint32_t port = 0; port < N_PORTS; port++)
            for (uint32_t bit = PORTS[port].width; bit-- > 0;) e->signals.push_back({port, bit});
        e->last.resize(e->signals.size());
        e->watched.assign(e->signals.size(), 1);
        return e.release();
    } catch (const std::exception &x) {
        host->log(host->ctx, FC_ERROR, x.what());
        return nullptr;
    }
}

Engine &engine(void *p) { return *static_cast<Engine *>(p); }

void destroy(void *p) {
    Engine *e = static_cast<Engine *>(p);
    Verilated::threadContextp(e->context.get());
    delete e;
}

int ports(void *, const fc_port **list, uint32_t *count) {
    *list = PORTS;
    *count = N_PORTS;
    return FC_OK;
}

fc_tick precision(void *p) { return engine(p).unit; }

void watch(void *p, const uint32_t *ids, uint32_t count) {
    Engine &e = engine(p);
    e.watched.assign(e.signals.size(), 0);
    for (uint32_t k = 0; k < count; k++)
        if (ids[k] < e.watched.size()) e.watched[ids[k]] = 1;
}

int start(void *p, const fc_change *inputs, uint32_t count, fc_result *r) {
    Engine &e = engine(p);
    return guarded(e, [&] {
        const int status = apply(e, inputs, count);
        if (status != FC_OK) return status;
        settle(e);
        collect(e, true);
        report(e, 0, r);
        return static_cast<int>(FC_OK);
    });
}

int advance(void *p, fc_tick limit, fc_result *r) {
    Engine &e = engine(p);
    return guarded(e, [&] {
        e.changes.clear();
        for (fc_tick t = next_event(e); t < limit; t = next_event(e)) {
            e.context->time(t / e.unit);
            settle(e);
            collect(e, false);
            if (!e.changes.empty() || e.context->gotFinish()) {
                report(e, t, r);
                return static_cast<int>(FC_OK);
            }
        }
        // Time stays at the last slot: nothing happens between it and the limit.
        report(e, limit, r);
        return static_cast<int>(FC_OK);
    });
}

int exchange(void *p, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *r) {
    Engine &e = engine(p);
    return guarded(e, [&] {
        if (t / e.unit < e.context->time() || next_event(e) < t) {
            e.error = "inputs were given for a time the model has passed or has not reached";
            return static_cast<int>(FC_EUSAGE);
        }
        e.context->time(t / e.unit);
        const int status = apply(e, inputs, count);
        if (status != FC_OK) return status;
        settle(e);
        collect(e, false);
        report(e, t, r);
        return static_cast<int>(FC_OK);
    });
}

const char *last_error(void *p) { return engine(p).error.c_str(); }

int finish(void *p) {
    Engine &e = engine(p);
    const int status = guarded(e, [&] {
        e.top->final();
        return static_cast<int>(FC_OK);
    });
    return status == FC_FINISHED ? FC_OK : status;
}

} // namespace

// $stop, $fatal and failed assertions. The default ends the whole process.
void vl_stop(const char *filename, int linenum, const char *hier) VL_MT_UNSAFE {
    const std::string what = std::string("$stop, $fatal or a failed assertion at ") + filename + ":"
                             + std::to_string(linenum) + (hier ? std::string(" in ") + hier : std::string());
    if (running) running->error = what;
    Verilated::threadContextp()->gotFinish(true);
}

// Errors of the runtime, such as a loop of gates that does not come to rest. After
// some of them it cannot go on, so this must not return. It is reported at once as
// well, because an exception ends the program if it comes from a process of the
// model that has waited for a time or an event.
void vl_fatal(const char *filename, int linenum, const char *, const char *msg) VL_MT_UNSAFE {
    std::string what = msg && *msg ? msg : "a fatal error";
    if (filename && *filename) what += std::string(", ") + filename + ":" + std::to_string(linenum);
    if (running) running->host->log(running->host->ctx, FC_ERROR, what.c_str());
    throw std::runtime_error(what);
}

#ifdef SUMAC_PROBES
extern "C" int sumac_probe_open(const char *node) {
    const int id = running->host->probe_open(running->host->ctx, node);
    if (id < 0) running->error = std::string("cannot probe node '") + node + "'";
    return id;
}
extern "C" double sumac_probe_read(int id) {
    double v = 0.0;
    // A node opened after the start has no value until the analog side moves.
    // Returning 0 V for it would be a wrong reading, so it is an error.
    if (running->host->probe_read(running->host->ctx, id, &v) != FC_OK)
        running->error = "a probe was read before it has a value; open probes in an initial block";
    return v;
}
#define CAPS (FC_CAP_LOOKAHEAD | FC_CAP_RESETTABLE | FC_CAP_PROBES)
#else
#define CAPS (FC_CAP_LOOKAHEAD | FC_CAP_RESETTABLE)
#endif

extern "C" FC_EXPORT const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi) {
    static const fc_engine_vtbl table = {
        FC_ABI_VERSION, sizeof table, CAPS,     0,          create, destroy, ports, precision,
        start,          advance,      exchange, last_error, finish, watch,   nullptr, nullptr,
    };
    return host_abi == FC_ABI_VERSION ? &table : nullptr;
}
