/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Puts SystemC modules behind the C interface of Sumac.
//
// UNTESTED against SystemC: it has only been compiled against the declarations
// in standin/. It needs SystemC 2.3.2 or later (IEEE 1666-2011).
//
// In one source file of the library:
//
//     #include "sumac_sc.h"
//
//     static void build(sumac_sc::Builder &b) {
//         Divider *d = new Divider("divider");   // lives as long as the process
//         b.in("clk", d->clk);
//         b.out("q", d->q);
//     }
//     SUMAC_SC_MODEL(build)
//
// and build it, with the same C++ standard as SystemC itself (one line; a
// backslash at the end of a comment is a warning with GCC):
//
//     c++ -std=c++17 -shared -fPIC -fvisibility=hidden -ffp-contract=off
//         -I$SYSTEMC/include -Icosim/systemc -Icrates/sumac-cosim/include
//         model.cpp -L$SYSTEMC/lib -lsystemc -o libmodel.so
//
// Without -ffp-contract=off a compiler fuses products and sums on some
// processors, and the model computes other last bits there.
//
// Ports may be bool, sc_uint<W> and double. There is no sc_main: every signal is
// created and bound here, with the initial value of its input, so that the start
// is not seen as an edge.
//
// SystemC has one kernel per process. So there can be only one engine of this
// kind in a simulation, and it cannot be started again: a feedback loop through
// the analog side is seen by the model as it settles, and a second run needs a
// new process.
#ifndef SUMAC_SC_H
#define SUMAC_SC_H

#include <systemc>

#include <cstring>
#include <exception>
#include <functional>
#include <memory>
#include <string>
#include <vector>

#include "sumac_cosim.h"

namespace sumac_sc {

template <class T> struct Traits;
template <> struct Traits<bool> {
    static const uint32_t kind = FC_LOGIC, width = 1;
    static bool set(bool, uint32_t, const fc_change &c) { return c.logic == FC_L1; }
    static void get(bool v, uint32_t, fc_change &c) { c.logic = v ? FC_L1 : FC_L0; }
};
template <int W> struct Traits<sc_dt::sc_uint<W>> {
    static const uint32_t kind = FC_LOGIC, width = W;
    static sc_dt::sc_uint<W> set(const sc_dt::sc_uint<W> &v, uint32_t bit, const fc_change &c) {
        const uint64_t mask = uint64_t(1) << bit, old = v.to_uint64();
        return sc_dt::sc_uint<W>(c.logic == FC_L1 ? old | mask : old & ~mask);
    }
    static void get(const sc_dt::sc_uint<W> &v, uint32_t bit, fc_change &c) {
        c.logic = (v.to_uint64() >> bit) & 1 ? FC_L1 : FC_L0;
    }
};
template <> struct Traits<double> {
    static const uint32_t kind = FC_REAL, width = 1;
    static double set(double, uint32_t, const fc_change &c) { return c.real; }
    static void get(double v, uint32_t, fc_change &c) { c.real = v; }
};

struct Port {
    std::string name;
    uint32_t dir, kind, width, phase;
    virtual ~Port() {}
    virtual void stage(uint32_t bit, const fc_change &c) = 0; // collect an input
    virtual void bind() = 0;                                  // create the signal
    virtual void write() = 0;
    virtual void read(uint32_t bit, fc_change &c) const = 0;
};

template <class T> struct InPort : Port {
    sc_core::sc_in<T> *port;
    std::unique_ptr<sc_core::sc_signal<T>> signal;
    T value = T();
    void stage(uint32_t bit, const fc_change &c) override { value = Traits<T>::set(value, bit, c); }
    void bind() override {
        signal.reset(new sc_core::sc_signal<T>(("sumac_" + name).c_str(), value));
        port->bind(*signal);
    }
    void write() override { signal->write(value); }
    void read(uint32_t bit, fc_change &c) const override { Traits<T>::get(value, bit, c); }
};

template <class T> struct OutPort : Port {
    sc_core::sc_out<T> *port;
    std::unique_ptr<sc_core::sc_signal<T>> signal;
    void stage(uint32_t, const fc_change &) override {}
    void bind() override {
        signal.reset(new sc_core::sc_signal<T>(("sumac_" + name).c_str()));
        port->bind(*signal);
    }
    void write() override {}
    void read(uint32_t bit, fc_change &c) const override { Traits<T>::get(signal->read(), bit, c); }
};

class Builder {
  public:
    std::vector<std::unique_ptr<Port>> ports;

    // Inputs that change together are applied in the order of their phases.
    template <class T> void in(const char *name, sc_core::sc_in<T> &port, uint32_t phase = 0) {
        std::unique_ptr<InPort<T>> p(new InPort<T>());
        p->port = &port;
        add(std::move(p), name, FC_IN, Traits<T>::kind, Traits<T>::width, phase);
    }
    template <class T> void out(const char *name, sc_core::sc_out<T> &port) {
        std::unique_ptr<OutPort<T>> p(new OutPort<T>());
        p->port = &port;
        add(std::move(p), name, FC_OUT, Traits<T>::kind, Traits<T>::width, 0);
    }

  private:
    template <class P>
    void add(std::unique_ptr<P> p, const char *name, uint32_t dir, uint32_t kind, uint32_t width, uint32_t phase) {
        p->name = name;
        p->dir = dir;
        p->kind = kind;
        p->width = width;
        p->phase = phase;
        ports.push_back(std::move(p));
    }
};

struct Signal {
    Port *port;
    uint32_t bit;
};

struct Engine {
    Builder builder;
    std::vector<fc_port> table;
    std::vector<Signal> signals; // MSB first, as fc_change counts them
    std::vector<fc_change> last, changes;
    std::vector<char> watched;
    bool started = false;
    std::string error;
};

inline fc_tick now() { return sc_core::sc_time_stamp().value(); }
inline bool stopped() { return sc_core::sc_get_status() == sc_core::SC_STOPPED; }

inline fc_tick next_event() {
    if (stopped()) return FC_NEVER;
    if (sc_core::sc_pending_activity_at_current_time()) return now();
    if (!sc_core::sc_pending_activity()) return FC_NEVER;
    return now() + sc_core::sc_time_to_pending_activity().value();
}

// Run the delta cycles of the present time.
inline void settle() {
    while (!stopped() && sc_core::sc_pending_activity_at_current_time()) sc_core::sc_start(sc_core::SC_ZERO_TIME);
}

// Move to time t. Events at t are triggered, their processes not yet run.
inline void move_to(fc_tick t) {
    if (t > now() && !stopped()) sc_core::sc_start(sc_core::sc_time::from_value(t - now()), sc_core::SC_RUN_TO_TIME);
}

inline void collect(Engine &e, bool all) {
    e.changes.clear();
    for (uint32_t id = 0; id < e.signals.size(); id++) {
        const Signal s = e.signals[id];
        if (s.port->dir != FC_OUT || !(all || e.watched[id])) continue;
        fc_change c = {id, FC_L0, 0.0};
        s.port->read(s.bit, c);
        if (all || c.logic != e.last[id].logic || std::memcmp(&c.real, &e.last[id].real, sizeof c.real) != 0) {
            e.last[id] = c;
            e.changes.push_back(c);
        }
    }
}

inline int report(Engine &e, fc_tick tick, fc_result *r) {
    r->tick = tick;
    r->next_event = next_event();
    r->n_changes = static_cast<uint32_t>(e.changes.size());
    r->changes = e.changes.data();
    return stopped() ? FC_FINISHED : FC_OK;
}

inline void stage(Engine &e, const fc_change *inputs, uint32_t count) {
    for (uint32_t k = 0; k < count; k++) {
        const fc_change &c = inputs[k];
        if (c.id >= e.signals.size() || e.signals[c.id].port->dir != FC_IN) throw std::string("no such input");
        const Signal s = e.signals[c.id];
        if (s.port->kind == FC_LOGIC && c.logic != FC_L0 && c.logic != FC_L1)
            throw "input '" + s.port->name + "' was set to X or Z";
        s.port->stage(s.bit, c);
    }
}

// No exception may cross the C interface.
template <class F> int guarded(void *p, F body) {
    Engine &e = *static_cast<Engine *>(p);
    try {
        return body(e);
    } catch (const std::exception &x) { // sc_report is one of these
        e.error = x.what();
    } catch (const std::string &x) {
        e.error = x;
    } catch (...) {
        e.error = "unknown C++ exception in the model";
    }
    return FC_EMODEL;
}

inline void *create(const fc_host *host, void (*build)(Builder &)) {
    static bool made = false;
    if (made) {
        host->log(host->ctx, FC_ERROR, "there is one SystemC kernel per process, and it has been used");
        return nullptr;
    }
    made = true;
    try {
        sc_core::sc_set_time_resolution(1, sc_core::SC_FS); // before any sc_time exists
        std::unique_ptr<Engine> e(new Engine());
        build(e->builder);
        for (const auto &p : e->builder.ports) {
            e->table.push_back({p->name.c_str(), p->dir, p->kind, p->width, p->phase});
            for (uint32_t bit = p->width; bit-- > 0;) e->signals.push_back({p.get(), bit});
        }
        e->last.resize(e->signals.size());
        e->watched.assign(e->signals.size(), 1);
        return e.release();
    } catch (const std::exception &x) {
        host->log(host->ctx, FC_ERROR, x.what());
        return nullptr;
    }
}

// The signals stay: the modules of the kernel are still bound to them.
inline void destroy(void *) {}

inline int ports(void *p, const fc_port **list, uint32_t *count) {
    Engine &e = *static_cast<Engine *>(p);
    *list = e.table.data();
    *count = static_cast<uint32_t>(e.table.size());
    return FC_OK;
}

inline fc_tick precision(void *) { return 1; }

inline int start(void *p, const fc_change *inputs, uint32_t count, fc_result *r) {
    return guarded(p, [&](Engine &e) {
        stage(e, inputs, count);
        for (const auto &port : e.builder.ports) port->bind();
        sc_core::sc_start(sc_core::SC_ZERO_TIME); // elaborates and initialises
        settle();
        e.started = true;
        collect(e, true);
        return report(e, 0, r);
    });
}

inline int advance(void *p, fc_tick limit, fc_result *r) {
    return guarded(p, [&](Engine &e) {
        e.changes.clear();
        for (fc_tick t = next_event(); t < limit; t = next_event()) {
            move_to(t);
            settle();
            collect(e, false);
            if (!e.changes.empty() || stopped()) return report(e, t, r);
        }
        return report(e, limit, r);
    });
}

inline int exchange(void *p, fc_tick t, const fc_change *inputs, uint32_t count, fc_result *r) {
    return guarded(p, [&](Engine &e) {
        if (t < now() || next_event() < t) {
            e.error = "inputs were given for a time the model has passed or has not reached";
            return static_cast<int>(FC_EUSAGE);
        }
        move_to(t);
        stage(e, inputs, count);
        for (const auto &port : e.builder.ports) port->write();
        // At least once, to let the writes take effect.
        if (!stopped()) sc_core::sc_start(sc_core::SC_ZERO_TIME);
        settle();
        collect(e, false);
        return report(e, t, r);
    });
}

inline const char *last_error(void *p) { return static_cast<Engine *>(p)->error.c_str(); }

inline int finish(void *p) {
    return guarded(p, [](Engine &e) {
        if (e.started && !stopped()) sc_core::sc_stop(); // calls end_of_simulation
        return static_cast<int>(FC_OK);
    });
}

inline void watch(void *p, const uint32_t *ids, uint32_t count) {
    Engine &e = *static_cast<Engine *>(p);
    e.watched.assign(e.signals.size(), 0);
    for (uint32_t k = 0; k < count; k++)
        if (ids[k] < e.watched.size()) e.watched[ids[k]] = 1;
}

} // namespace sumac_sc

// The SystemC library refers to sc_main even though nothing here calls it.
#define SUMAC_SC_MODEL(build)                                                                                   \
    int sc_main(int, char *[]) { return 0; }                                                                    \
    static void *sumac_sc_create(const fc_host *host, const fc_config *) { return sumac_sc::create(host, build); } \
    extern "C" FC_EXPORT const fc_engine_vtbl *sumac_cosim_entry(uint32_t host_abi) {                           \
        static const fc_engine_vtbl table = {                                                                   \
            FC_ABI_VERSION,      sizeof(fc_engine_vtbl), FC_CAP_LOOKAHEAD,    0,                                \
            sumac_sc_create,     sumac_sc::destroy,      sumac_sc::ports,     sumac_sc::precision,              \
            sumac_sc::start,     sumac_sc::advance,      sumac_sc::exchange,  sumac_sc::last_error,             \
            sumac_sc::finish,    sumac_sc::watch,        nullptr,             nullptr,                          \
        };                                                                                                      \
        return host_abi == FC_ABI_VERSION ? &table : nullptr;                                                   \
    }

#endif
