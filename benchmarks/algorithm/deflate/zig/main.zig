const std = @import("std");
const deflate = @import("deflate.zig");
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

pub fn main(init: std.process.Init) !u8 {
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    if (args.len < 2) return 2;
    const cmd = std.mem.span(args[1].ptr);

    if (std.mem.eql(u8, cmd, "check")) {
        if (args.len != 7) return 2;
        const raw = try readFileC(args[2].ptr);
        defer alloc.free(raw);
        const can = try readFileC(args[5].ptr);
        defer alloc.free(can);

        const cap = deflate.maxCompressedSize(raw.len);
        const out_fast = try alloc.alloc(u8, cap);
        defer alloc.free(out_fast);
        const out_def = try alloc.alloc(u8, cap);
        defer alloc.free(out_def);
        const out_dec = try alloc.alloc(u8, raw.len + 16);
        defer alloc.free(out_dec);
        const scratch = try alloc.create(deflate.Scratch);
        defer alloc.destroy(scratch);

        const fn_len = deflate.compressFast(raw, out_fast, scratch);
        const dn_len = deflate.compressDefault(raw, out_def, scratch);
        const dec_len = deflate.decompress(can, out_dec, raw.len) orelse return 1;
        if (fn_len == 0 or dn_len == 0 or dec_len != raw.len) return 1;

        try writeFileC(args[3].ptr, out_fast[0..fn_len]);
        try writeFileC(args[4].ptr, out_def[0..dn_len]);
        try writeFileC(args[6].ptr, out_dec[0..dec_len]);
        return 0;
    }

    if (std.mem.eql(u8, cmd, "rss")) {
        if (args.len != 5) return 2;
        const mode = std.mem.span(args[2].ptr);
        const in_buf = try readFileC(args[3].ptr);
        defer alloc.free(in_buf);
        const expected = try std.fmt.parseInt(usize, std.mem.span(args[4].ptr), 10);
        if (std.mem.eql(u8, mode, "decompress")) {
            const out = try alloc.alloc(u8, expected + 16);
            defer alloc.free(out);
            const n = deflate.decompress(in_buf, out, expected) orelse return 1;
            if (n != expected) return 1;
            std.mem.doNotOptimizeAway(out.ptr);
        } else {
            const cap = deflate.maxCompressedSize(in_buf.len);
            const out = try alloc.alloc(u8, cap);
            defer alloc.free(out);
            const scratch = try alloc.create(deflate.Scratch);
            defer alloc.destroy(scratch);
            const n = if (std.mem.eql(u8, mode, "fast"))
                deflate.compressFast(in_buf, out, scratch)
            else
                deflate.compressDefault(in_buf, out, scratch);
            if (n == 0) return 1;
            std.mem.doNotOptimizeAway(out.ptr);
        }
        return 0;
    }

    if (std.mem.eql(u8, cmd, "bench")) {
        if (args.len != 6) return 2;
        const raw = try readFileC(args[2].ptr);
        defer alloc.free(raw);
        const can = try readFileC(args[3].ptr);
        defer alloc.free(can);
        const warmups = try std.fmt.parseInt(isize, std.mem.span(args[4].ptr), 10);
        const samples = try std.fmt.parseInt(usize, std.mem.span(args[5].ptr), 10);

        const cap = deflate.maxCompressedSize(raw.len);
        const out_fast = try alloc.alloc(u8, cap);
        defer alloc.free(out_fast);
        const out_def = try alloc.alloc(u8, cap);
        defer alloc.free(out_def);
        const out_dec = try alloc.alloc(u8, raw.len + 16);
        defer alloc.free(out_dec);
        const scratch = try alloc.create(deflate.Scratch);
        defer alloc.destroy(scratch);

        const fn_len = deflate.compressFast(raw, out_fast, scratch);
        if ((deflate.decompress(out_fast[0..fn_len], out_dec, raw.len) orelse 0) != raw.len or !std.mem.eql(u8, out_dec[0..raw.len], raw)) return 1;
        const dn_len = deflate.compressDefault(raw, out_def, scratch);
        if ((deflate.decompress(out_def[0..dn_len], out_dec, raw.len) orelse 0) != raw.len or !std.mem.eql(u8, out_dec[0..raw.len], raw)) return 1;
        if ((deflate.decompress(can, out_dec, raw.len) orelse 0) != raw.len or !std.mem.eql(u8, out_dec[0..raw.len], raw)) return 1;

        const t_fast = try alloc.alloc(f64, samples);
        defer alloc.free(t_fast);
        const t_def = try alloc.alloc(f64, samples);
        defer alloc.free(t_def);
        const t_dec = try alloc.alloc(f64, samples);
        defer alloc.free(t_dec);

        var i: isize = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            const n = deflate.compressFast(raw, out_fast, scratch);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(out_fast[n >> 1] ^ @as(u8, @truncate(n)));
            if (i >= 0) t_fast[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }
        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            const n = deflate.compressDefault(raw, out_def, scratch);
            const t1 = std.Io.Clock.awake.now(init.io);
            std.mem.doNotOptimizeAway(out_def[n >> 1] ^ @as(u8, @truncate(n)));
            if (i >= 0) t_def[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }
        i = -warmups;
        while (i < @as(isize, @intCast(samples))) : (i += 1) {
            const t0 = std.Io.Clock.awake.now(init.io);
            const n = deflate.decompress(can, out_dec, raw.len) orelse return 1;
            const t1 = std.Io.Clock.awake.now(init.io);
            if (n != raw.len) return 1;
            if (n > 0) std.mem.doNotOptimizeAway(out_dec[n >> 1]);
            if (i >= 0) t_dec[@intCast(i)] = @as(f64, @floatFromInt(t0.durationTo(t1).nanoseconds)) / 1_000_000.0;
        }

        const crc = deflate.crc32(raw);
        var wbuf: [8192]u8 = undefined;
        var w = std.Io.File.stdout().writer(init.io, &wbuf);
        try w.interface.print("{{\"raw_bytes\":{d},\"raw_crc32\":{d},\"fast_compressed_bytes\":{d},\"default_compressed_bytes\":{d},\"compress_fast_ms\":[", .{ raw.len, crc, fn_len, dn_len });
        for (t_fast, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"compress_default_ms\":[", .{});
        for (t_def, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("],\"decompress_ms\":[", .{});
        for (t_dec, 0..) |v, idx| try w.interface.print("{s}{d:.6}", .{ if (idx > 0) "," else "", v });
        try w.interface.print("]}}\n", .{});
        try w.interface.flush();
        return 0;
    }

    return 2;
}
