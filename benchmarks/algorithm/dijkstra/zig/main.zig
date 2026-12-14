const std = @import("std");
const dk = @import("dijkstra.zig");
const alloc = std.heap.c_allocator;

const c_FILE = opaque {};
extern "c" fn fopen(path: [*:0]const u8, mode: [*:0]const u8) ?*c_FILE;
extern "c" fn fclose(stream: *c_FILE) c_int;
extern "c" fn fseek(stream: *c_FILE, offset: c_long, whence: c_int) c_int;
extern "c" fn ftell(stream: *c_FILE) c_long;
extern "c" fn fread(ptr: [*]u8, size: usize, nmemb: usize, stream: *c_FILE) usize;
extern "c" fn fwrite(ptr: [*]const u8, size: usize, nmemb: usize, stream: *c_FILE) usize;

fn readFileC(path: [*:0]const u8) ![]u8 {
    const f = fopen(path, "rb") orelse return error.OpenFailed;
    defer _ = fclose(f);
    if (fseek(f, 0, 2) != 0) return error.SeekFailed;
    const sz_long = ftell(f);
    if (sz_long < 0) return error.TellFailed;
    if (fseek(f, 0, 0) != 0) return error.SeekFailed;
    const sz: usize = @intCast(sz_long);
    const buf = try alloc.alloc(u8, sz);
    if (sz > 0) {
        const got = fread(buf.ptr, 1, sz, f);
        if (got != sz) return error.ReadFailed;
    }
    return buf;
}

fn writeFileC(path: [*:0]const u8, data: []const u8) !void {
    const f = fopen(path, "wb") orelse return error.OpenFailed;
    defer _ = fclose(f);
    if (data.len > 0) {
        const put = fwrite(data.ptr, 1, data.len, f);
        if (put != data.len) return error.WriteFailed;
    }
}

fn readUint(buf: []const u8, start: usize, delim: u8) struct { val: usize, next: usize } {
    var p = start;
    var v: usize = 0;
    while (p < buf.len and buf[p] != delim) : (p += 1) {
        v = v * 10 + (buf[p] - '0');
    }
    return .{ .val = v, .next = p + 1 };
}

pub fn main(init: std.process.Init) !u8 {
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    if (args.len < 2) return 2;
    const cmd = std.mem.span(args[1].ptr);

    if (std.mem.eql(u8, cmd, "check")) {
        if (args.len != 4) return 2;
        const buf = try readFileC(args[2].ptr);
        defer alloc.free(buf);

        var out: std.ArrayListUnmanaged(u8) = .empty;
        defer out.deinit(alloc);
        var tmp: [64]u8 = undefined;

        const r0 = readUint(buf, 0, '\n');
        var p = r0.next;
        for (0..r0.val) |_| {
            const is_sssp = buf[p] == 's';
            while (p < buf.len and buf[p] != ' ') p += 1;
            p += 1;
            const rs = readUint(buf, p, ' ');
            const rd = readUint(buf, rs.next, ' ');
            const rl = readUint(buf, rd.next, '\n');
            const csv = buf[rl.next .. rl.next + rl.val];
            p = rl.next + rl.val + 1;

            var g = try dk.Graph.build(alloc, csv);
            defer g.deinit();
            var sc = try dk.Scratch.init(alloc, &g);
            defer sc.deinit();

            var dist: i32 = -1;
            var rlen: usize = 0;
            if (is_sssp) {
                const res = dk.querySssp(&g, &sc, @intCast(rs.val), @intCast(rd.val));
                dist = res.dist;
                rlen = res.route_len;
            } else {
                const res = dk.queryBidir(&g, &sc, @intCast(rs.val), @intCast(rd.val));
                dist = res.dist;
                rlen = res.route_len;
            }

            if (dist < 0) {
                try out.appendSlice(alloc, "UNREACHABLE\n");
            } else {
                const hops = if (rlen > 0) rlen - 1 else 0;
                const hdr = try std.fmt.bufPrint(&tmp, "{d} {d} ", .{ dist, hops });
                try out.appendSlice(alloc, hdr);
                for (0..rlen) |i| {
                    if (i > 0) try out.appendSlice(alloc, "->");
                    const ns = try std.fmt.bufPrint(&tmp, "{d}", .{sc.route[i]});
                    try out.appendSlice(alloc, ns);
                }
                try out.append(alloc, '\n');
            }
        }
        try writeFileC(args[3].ptr, out.items);
        return 0;
    }

    if (std.mem.eql(u8, cmd, "rss")) {
        if (args.len != 5) return 2;
        const is_sssp = std.mem.eql(u8, std.mem.span(args[2].ptr), "sssp");
        const csv = try readFileC(args[3].ptr);
        defer alloc.free(csv);
        const expected = try std.fmt.parseInt(i64, std.mem.span(args[4].ptr), 10);
        var g = try dk.Graph.build(alloc, csv);
        defer g.deinit();
        var sc = try dk.Scratch.init(alloc, &g);
        defer sc.deinit();
        const res = if (is_sssp) dk.runSsspBatch(&g, &sc) else dk.runBidirBatch(&g, &sc);
        std.mem.doNotOptimizeAway(res);
        return if (res.primary == expected) 0 else 1;
    }

    if (std.mem.eql(u8, cmd, "bench")) {
        if (args.len != 5) return 2;
        const csv = try readFileC(args[2].ptr);
        defer alloc.free(csv);
        const warmups = try std.fmt.parseInt(isize, std.mem.span(args[3].ptr), 10);
        const samples = try std.fmt.parseInt(usize, std.mem.span(args[4].ptr), 10);

        const t_build = try alloc.alloc(f64, samples);
        defer alloc.free(t_build);
        const t_sssp = try alloc.alloc(f64, samples);
        defer alloc.free(t_sssp);
        const t_bidir = try alloc.alloc(f64, samples);
        defer alloc.free(t_bidir);

        var g = try dk.Graph.build(alloc, &.{});
        var i: isize = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            g.deinit();
            const t0 = std.Io.Clock.awake.now(init.io);
            g = try dk.Graph.build(alloc, csv);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(g.num_nodes);
            if (i >= 0) t_build[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }
        defer g.deinit();

        const build_csum = g.checksum();
        var sc = try dk.Scratch.init(alloc, &g);
        defer sc.deinit();

        var r_sssp: dk.BatchResult = undefined;
        var r_bidir: dk.BatchResult = undefined;

        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            r_sssp = dk.runSsspBatch(&g, &sc);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(r_sssp);
            if (i >= 0) t_sssp[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }

        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            r_bidir = dk.runBidirBatch(&g, &sc);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(r_bidir);
            if (i >= 0) t_bidir[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }

        var wbuf: [8192]u8 = undefined;
        var w = std.Io.File.stdout().writer(init.io, &wbuf);
        try w.interface.print(
            "{{\"raw_bytes\":{d},\"num_nodes\":{d},\"num_edges\":{d},\"build_checksum\":{d},\"sssp_visited\":{d},\"sssp_checksum\":{d},\"bidir_reachable\":{d},\"bidir_checksum\":{d},\"build_ms\":[",
            .{ csv.len, g.num_nodes, g.num_edges, build_csum, r_sssp.primary, r_sssp.checksum, r_bidir.primary, r_bidir.checksum },
        );
        for (t_build, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"sssp_ms\":[", .{});
        for (t_sssp, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"bidir_ms\":[", .{});
        for (t_bidir, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("]}}\n", .{});
        try w.interface.flush();
        return 0;
    }

    return 2;
}
