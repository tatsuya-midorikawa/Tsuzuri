const std = @import("std");
const rx = @import("regex_engine.zig");
const alloc = std.heap.c_allocator;

const PAT_PREFILTER = "\\b(?:ERROR|WARN|FATAL|CRITICAL|TIMEOUT|REFUSED)\\b";
const PAT_DFA = "[a-z]{3,12}_[a-z]{3,12}(?:_[0-9]{1,4})?";
const PAT_CAPTURES = "\\[(\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2})Z\\]\\s+(INFO|WARN|ERROR)\\s+svc=([a-z0-9-]+)\\s+lat=(\\d+)us";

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
            const is_find = buf[p] == 'f';
            while (p < buf.len and buf[p] != ' ') p += 1;
            p += 1;
            const rp = readUint(buf, p, ' ');
            const rt = readUint(buf, rp.next, '\n');
            const pat = buf[rt.next .. rt.next + rp.val];
            const tstart = rt.next + rp.val + 1;
            const text = buf[tstart .. tstart + rt.val];
            p = tstart + rt.val + 1;

            var re = try rx.Regex.compile(alloc, pat);
            defer re.deinit();
            const sc = try rx.Scratch.init(alloc, &re);
            defer sc.deinit();

            if (is_find) {
                var spans: std.ArrayListUnmanaged([2]usize) = .empty;
                defer spans.deinit(alloc);
                var pos: usize = 0;
                while (pos <= text.len) {
                    const sp = rx.findAt(&re, text, pos, sc) orelse break;
                    try spans.append(alloc, .{ sp.s, sp.e });
                    pos = if (sp.e > sp.s) sp.e else sp.s + 1;
                }
                const cnt_s = try std.fmt.bufPrint(&tmp, "{d}", .{spans.items.len});
                try out.appendSlice(alloc, cnt_s);
                for (spans.items) |sp| {
                    const item_s = try std.fmt.bufPrint(&tmp, " {d}:{d}", .{ sp[0], sp[1] });
                    try out.appendSlice(alloc, item_s);
                }
                try out.append(alloc, '\n');
            } else {
                const ng = re.num_groups;
                var matches: std.ArrayListUnmanaged([rx.MAX_GROUPS * 2]isize) = .empty;
                defer matches.deinit(alloc);
                var slots: [rx.MAX_GROUPS * 2]isize = undefined;
                var pos: usize = 0;
                while (pos <= text.len and rx.capturesAt(&re, text, pos, sc, &slots)) {
                    try matches.append(alloc, slots);
                    const s: usize = @intCast(slots[0]);
                    const e: usize = @intCast(slots[1]);
                    pos = if (e > s) e else s + 1;
                }
                const cnt_s = try std.fmt.bufPrint(&tmp, "{d}", .{matches.items.len});
                try out.appendSlice(alloc, cnt_s);
                for (matches.items) |m| {
                    try out.append(alloc, ' ');
                    for (0..ng) |g| {
                        if (g > 0) try out.append(alloc, ',');
                        const gs = try std.fmt.bufPrint(&tmp, "{d}:{d}", .{ m[2 * g], m[2 * g + 1] });
                        try out.appendSlice(alloc, gs);
                    }
                }
                try out.append(alloc, '\n');
            }
        }
        try writeFileC(args[3].ptr, out.items);
        return 0;
    }

    if (std.mem.eql(u8, cmd, "rss")) {
        if (args.len != 5) return 2;
        const is_caps = std.mem.eql(u8, std.mem.span(args[2].ptr), "captures");
        const text = try readFileC(args[3].ptr);
        defer alloc.free(text);
        const expected = try std.fmt.parseInt(usize, std.mem.span(args[4].ptr), 10);
        var re = try rx.Regex.compile(alloc, if (is_caps) PAT_CAPTURES else PAT_DFA);
        defer re.deinit();
        const sc = try rx.Scratch.init(alloc, &re);
        defer sc.deinit();
        const res = rx.scanStats(&re, text, sc, is_caps);
        if (res.count != expected) return 1;
        std.mem.doNotOptimizeAway(res.checksum);
        return 0;
    }

    if (std.mem.eql(u8, cmd, "bench")) {
        if (args.len != 5) return 2;
        const text = try readFileC(args[2].ptr);
        defer alloc.free(text);
        const warmups = try std.fmt.parseInt(isize, std.mem.span(args[3].ptr), 10);
        const samples = try std.fmt.parseInt(usize, std.mem.span(args[4].ptr), 10);

        var re_pre = try rx.Regex.compile(alloc, PAT_PREFILTER);
        defer re_pre.deinit();
        var re_dfa = try rx.Regex.compile(alloc, PAT_DFA);
        defer re_dfa.deinit();
        var re_cap = try rx.Regex.compile(alloc, PAT_CAPTURES);
        defer re_cap.deinit();

        const sc_pre = try rx.Scratch.init(alloc, &re_pre);
        defer sc_pre.deinit();
        const sc_dfa = try rx.Scratch.init(alloc, &re_dfa);
        defer sc_dfa.deinit();
        const sc_cap = try rx.Scratch.init(alloc, &re_cap);
        defer sc_cap.deinit();

        const t_pre = try alloc.alloc(f64, samples);
        defer alloc.free(t_pre);
        const t_dfa = try alloc.alloc(f64, samples);
        defer alloc.free(t_dfa);
        const t_cap = try alloc.alloc(f64, samples);
        defer alloc.free(t_cap);

        var r_pre: rx.ScanResult = undefined;
        var r_dfa: rx.ScanResult = undefined;
        var r_cap: rx.ScanResult = undefined;

        var i: isize = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            r_pre = rx.scanStats(&re_pre, text, sc_pre, false);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(r_pre.checksum);
            if (i >= 0) t_pre[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }
        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            r_dfa = rx.scanStats(&re_dfa, text, sc_dfa, false);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(r_dfa.checksum);
            if (i >= 0) t_dfa[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }
        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            r_cap = rx.scanStats(&re_cap, text, sc_cap, true);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(r_cap.checksum);
            if (i >= 0) t_cap[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }

        var wbuf: [8192]u8 = undefined;
        var w = std.Io.File.stdout().writer(init.io, &wbuf);
        try w.interface.print(
            "{{\"raw_bytes\":{d},\"prefilter_matches\":{d},\"prefilter_checksum\":{d},\"dfa_matches\":{d},\"dfa_checksum\":{d},\"captures_matches\":{d},\"captures_checksum\":{d},\"prefilter_ms\":[",
            .{ text.len, r_pre.count, r_pre.checksum, r_dfa.count, r_dfa.checksum, r_cap.count, r_cap.checksum },
        );
        for (t_pre, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"dfa_ms\":[", .{});
        for (t_dfa, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"captures_ms\":[", .{});
        for (t_cap, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("]}}\n", .{});
        try w.interface.flush();
        return 0;
    }

    return 2;
}
