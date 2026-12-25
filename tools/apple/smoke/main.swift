/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Drives Sumac from Swift as an application would: load a netlist held in a
// string, run it, read waveforms, then step a second run by hand. Exits with 1
// and a message at the first thing that is not as the circuit equations say.

import Foundation
import Sumac

struct Failure: Error, CustomStringConvertible {
    let description: String
}

/// Turn a status into a thrown error that carries the handle's message.
func check(_ status: Int32, _ message: @autoclosure () -> UnsafePointer<CChar>?) throws {
    if status != SUMAC_OK {
        let text = message().map { String(cString: $0) } ?? ""
        throw Failure(description: "status \(status): \(text)")
    }
}

func expect(_ what: String, _ value: Double, _ want: Double, within tolerance: Double) throws {
    guard abs(value - want) <= tolerance else {
        throw Failure(description: "\(what) is \(value), expected \(want) within \(tolerance)")
    }
    print("\(what) = \(value) (expected \(want))")
}

// 1 kOhm into 1 nF, driven by a 1 V step: a time constant of 1 us.
let netlist = """
rc low pass
v1 in 0 pulse(0 1 0 1n 1n 1 2)
r1 in out 1k
c1 out 0 1n
.tran 10n 5u
.end
"""
let tau = 1e-6
/// The response to a step whose 1 ns edge is centred on 0.5 ns.
func response(_ t: Double) -> Double { 1 - exp(-(t - 0.5e-9) / tau) }

func run() throws {
    var made: OpaquePointer?
    try check(sumac_circuit_create(&made), nil)
    guard let circuit = made else { throw Failure(description: "no circuit") }
    defer { sumac_circuit_free(circuit) }
    try check(sumac_circuit_load_string(circuit, netlist, "rc.cir"), sumac_circuit_error(circuit))

    var made2: OpaquePointer?
    let status = sumac_circuit_run(circuit, nil, SUMAC_RAW_BINARY, &made2)
    defer { sumac_result_free(made2) }
    try check(status, sumac_circuit_error(circuit))
    guard let result = made2 else { throw Failure(description: "no result") }

    var signals = 0, points = 0
    var isComplex: Int32 = 0
    try check(sumac_result_plot_shape(result, 0, &signals, &points, &isComplex), sumac_result_error(result))

    /// A real signal of the first plot, copied out of the result.
    func signal(_ name: String) throws -> [Double] {
        var index = 0
        try check(sumac_result_find(result, 0, name, &index), sumac_result_error(result))
        var data: UnsafePointer<Double>?
        try check(sumac_result_data(result, 0, index, &data), sumac_result_error(result))
        return Array(UnsafeBufferPointer(start: data, count: points))
    }
    let time = try signal("time")
    let out = try signal("v(out)")
    guard let after = time.firstIndex(where: { $0 >= tau }), after > 0 else {
        throw Failure(description: "the run does not reach \(tau) s")
    }
    let part = (tau - time[after - 1]) / (time[after] - time[after - 1])
    try expect("v(out) at 1 us", out[after - 1] + part * (out[after] - out[after - 1]), response(tau), within: 2e-3)
    try expect("v(out) at the end", out[points - 1], response(5e-6), within: 1e-3)

    // Stepping by hand, with the program in control of the source.
    var made3: OpaquePointer?
    try check(sumac_sim_create(circuit, &made3), sumac_circuit_error(circuit))
    guard let sim = made3 else { throw Failure(description: "no simulation") }
    defer { sumac_sim_free(sim) }
    var node = 0
    try check(sumac_sim_signal_index(sim, "v(out)", &node), sumac_sim_error(sim))
    try check(sumac_sim_control(sim, "v1", 0), sumac_sim_error(sim))
    try check(sumac_sim_start(sim, 10e-9, 2e-6, 0, 0), sumac_sim_error(sim))
    try check(sumac_sim_set_source(sim, "v1", 1, 1e-9), sumac_sim_error(sim))
    var t = 0.0
    while t < 2e-6 {
        try check(sumac_sim_propose(sim, 2e-6, &t), sumac_sim_error(sim))
        try check(sumac_sim_commit(sim, 0), sumac_sim_error(sim))
    }
    var volts = 0.0
    try check(sumac_sim_value(sim, node, &volts), sumac_sim_error(sim))
    try expect("v(out) stepped by hand, at 2 us", volts, response(2e-6), within: 1e-3)

    // A mistake comes back as a status and a message, not as a crash. Loading
    // reads the text; what the circuit cannot contain is refused when it is used.
    var made4: OpaquePointer?
    try check(sumac_circuit_create(&made4), nil)
    defer { sumac_circuit_free(made4) }
    try check(sumac_circuit_load_string(made4, "title\nj1 d g 0 m\n.op\n.end\n", "bad.cir"), sumac_circuit_error(made4))
    var made5: OpaquePointer?
    let refused = sumac_circuit_run(made4, nil, SUMAC_RAW_BINARY, &made5)
    defer { sumac_result_free(made5) }
    let why = String(cString: sumac_circuit_error(made4))
    guard refused == SUMAC_ERR_NETLIST, why.contains("JFET") else {
        throw Failure(description: "a JFET gave status \(refused): \(why)")
    }
    print("refused: \(why)")
}

do {
    try run()
    print("smoke test passed, Sumac API \(sumac_api_version())")
} catch {
    FileHandle.standardError.write(Data("smoke test FAILED: \(error)\n".utf8))
    exit(1)
}
