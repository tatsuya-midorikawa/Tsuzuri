// End-to-end Swift checks of `--emit bindings-swift` for `tests/fixtures/bindings_native` (M11).
// Compiled via bridging header (`-import-objc-header`) and via module map (`NativeC`), in Swift 5,
// Swift 6, and `-default-isolation MainActor`, and with `-DTRAP_MODE` against `native_trap.swift`.
import Dispatch
#if canImport(NativeC)
import NativeC
#endif

#if TRAP_MODE
typealias Api = NativeTrap
#else
typealias Api = Native
#endif

private func check(_ condition: Bool, _ message: String = "assertion failed", line: UInt = #line) {
    if !condition {
        fatalError("\(message) at line \(line)")
    }
}

@main
nonisolated enum HostBindingsSwiftTest {
    static func main() {
        #if TRAP_MODE
        do {
            check(try Api.add(40, 2) == 42)
            check(try Api.add_u64(UInt64.max, 0) == UInt64.max)
            check(try Api.widen(-128, 65535, 4_294_967_295) == -128 + 65535 + 4_294_967_295)
            check(try Api.narrow(300) == 44 && (try Api.narrow(-129)) == 127)
            check(try Api.negate(true) == false && (try Api.negate(false)) == true)
            check(try Api.twice32(0.1) == Float(0.1) * 2)
            check(try Api.sum_float([0.5, 0.25]) == 0.75 && (try Api.sum_float([])) == 0.0)
            check(try Api.checksum([1, 2, 255]) == 258)
            check(try Api.make_bytes(4) == [0, 1, 2, 3] && (try Api.make_bytes(0)).isEmpty)
            let copied = try Api.copy_values([1, -2, Int64.max])
            check(copied == [1, -2, Int64.max])
            check(try Api.copy_text("héllo 🍵") == "héllo 🍵")
            check(try Api.copy_utf8("ü🍵") == "ü🍵")
            check(try Api.scaled([0.5, 0.25], 4.0) == [2.0, 1.0])

            let sample = tz_record_4Main_6Sample(
                flags: tz_record_4Main_5Flags(tiny: -1, wide: 65535, flag: 1),
                amount: 1.5
            )
            let updated = try Api.update(sample)
            check(updated.flags.tiny == -1 && updated.flags.wide == 65535 && updated.flags.flag == 0 && updated.amount == 2.5)
            check(try Api.area(tz_record_8Geometry_5Point(x: 2.0, y: 3.5)) == 7.0)
            let window = tz_record_4Main_6Window(values: (1, 2, 3), scale: 2.0, mark: 7)
            check(try Api.window_total(window) == 19.0)
            let madeWindow = try Api.make_window(5)
            check(madeWindow.values.0 == 5 && madeWindow.values.1 == 10 && madeWindow.values.2 == -5 && madeWindow.scale == 0.5 && madeWindow.mark == 255)
            check(try Api.counters(10) == 30)

            let rawHandle = OpaquePointer(bitPattern: 0x1234)!
            let counter = Api.Counter(raw: rawHandle)
            check(try Api.pass_through(counter) == counter)
            var cell: Int64 = 41
            let cellResult = try withUnsafeMutablePointer(to: &cell) { ptr in
                try Api.peek(Api.Counter(raw: OpaquePointer(ptr)))
            }
            check(cellResult == 41)
            try Api.check(5)

            var caughtDivide = false
            do {
                _ = try Api.divide(1, 0)
            } catch let error as Api.TrapError {
                caughtDivide = error.kind == 1 && error.kindName == "integer division by zero"
                    && error.description.hasPrefix("trap: integer division by zero (site ")
            }
            check(caughtDivide, "expected integer division by zero TrapError")
            check(try Api.divide(-7, 2) == -3)

            var caughtAssert = false
            do {
                try Api.check(-1)
            } catch let error as Api.TrapError {
                caughtAssert = error.kindName == "assertion failed"
            }
            check(caughtAssert, "expected assertion failed TrapError")
            check(try Api.copy_text("after") == "after")
        } catch {
            fatalError("unexpected error: \(error)")
        }
        #else
        if CommandLine.arguments.count > 1 {
            _ = Api.divide(1, 0)
            return
        }
        check(Api.add(40, 2) == 42)
        check(Api.add_u64(UInt64.max, 0) == UInt64.max)
        check(Api.widen(-128, 65535, 4_294_967_295) == -128 + 65535 + 4_294_967_295)
        check(Api.narrow(300) == 44 && Api.narrow(-129) == 127)
        check(Api.negate(true) == false && Api.negate(false) == true)
        check(Api.twice32(0.1) == Float(0.1) * 2)
        check(Api.sum_float([0.5, 0.25]) == 0.75 && Api.sum_float([]) == 0.0)
        check(Api.checksum([1, 2, 255]) == 258)
        check(Api.make_bytes(4) == [0, 1, 2, 3] && Api.make_bytes(0).isEmpty)
        check(Api.copy_values([1, -2, Int64.max]) == [1, -2, Int64.max])
        check(Api.copy_text("héllo 🍵") == "héllo 🍵")
        check(Api.copy_utf8("ü🍵") == "ü🍵")
        check(Api.scaled([0.5, 0.25], 4.0) == [2.0, 1.0])

        let sample = tz_record_4Main_6Sample(
            flags: tz_record_4Main_5Flags(tiny: -1, wide: 65535, flag: 1),
            amount: 1.5
        )
        let updated = Api.update(sample)
        check(updated.flags.tiny == -1 && updated.flags.wide == 65535 && updated.flags.flag == 0 && updated.amount == 2.5)
        check(Api.area(tz_record_8Geometry_5Point(x: 2.0, y: 3.5)) == 7.0)
        let window = tz_record_4Main_6Window(values: (1, 2, 3), scale: 2.0, mark: 7)
        check(Api.window_total(window) == 19.0)
        let madeWindow = Api.make_window(5)
        check(madeWindow.values.0 == 5 && madeWindow.values.1 == 10 && madeWindow.values.2 == -5 && madeWindow.scale == 0.5 && madeWindow.mark == 255)
        check(Api.counters(10) == 30)

        let rawHandle = OpaquePointer(bitPattern: 0x1234)!
        let counter = Api.Counter(raw: rawHandle)
        check(Api.pass_through(counter) == counter)
        var cell: Int64 = 41
        let cellResult = withUnsafeMutablePointer(to: &cell) { ptr in
            Api.peek(Api.Counter(raw: OpaquePointer(ptr)))
        }
        check(cellResult == 41)
        Api.check(5)

        // Concurrent calls from background GCD workers (validates `nonisolated` under `-default-isolation MainActor`).
        let results = UnsafeMutableBufferPointer<Int64>.allocate(capacity: 16)
        results.initialize(repeating: 0)
        defer { results.deallocate() }
        let baseAddr = Int(bitPattern: results.baseAddress!)
        DispatchQueue.concurrentPerform(iterations: 16) { index in
            UnsafeMutablePointer<Int64>(bitPattern: baseAddr)![index] = Api.add(Int64(index), 10)
        }
        var total: Int64 = 0
        for index in 0..<16 {
            total += results[index]
        }
        check(total == 16 * 10 + 15 * 16 / 2)

        var stats = tsuzuri_allocation_stats()
        tsuzuri_alloc_stats(&stats)
        check(stats.live_bytes == 0 && stats.allocations == stats.frees, "leaked bytes: \(stats.live_bytes)")
        #endif
    }
}
