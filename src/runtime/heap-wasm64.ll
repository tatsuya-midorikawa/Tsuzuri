@__heap_base = external global i8
@tz.heap.end = internal global i64 ptrtoint (ptr @__heap_base to i64)
@tz.heap.free = internal global i64 0
@tz.heap.small = internal global [32 x i64] zeroinitializer
@tz.heap.smallmask = internal global i64 0
@tz.heap.fast = internal global [32 x i64] zeroinitializer
@tz.heap.fastmask = internal global i64 0
@tz.heap.largest = internal global i64 0
@tz.heap.skipped = internal global i64 0
@tz.slab.partial = internal global [4 x i64] zeroinitializer
@tz.slab.dir = internal global [1024 x i64] zeroinitializer
@tz.slab.counts = internal global [1024 x i32] zeroinitializer
declare i64 @llvm.wasm.memory.size.i64(i32)
declare i64 @llvm.wasm.memory.grow.i64(i32, i64)
declare i64 @llvm.cttz.i64(i64, i1)
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)

; heap-wasm.ll for 64-bit memory, with words of 8 bytes. A block is a 16-byte header and a payload, both
; 16-byte aligned, with a capacity that is a multiple of 16 and at least 32 (the 16 bytes of the header
; count in it: a request of n bytes needs max(32, n + 31 rounded down to 16)). The heap starts at
; __heap_base, which the linker aligns to 16, and ends at @tz.heap.end. Header word 0 holds the capacity
; with two flags in its low bits: FREE (1) and PREV_FREE (2: the block before this one is free). A free
; block also holds the next (+8) and previous (+16) block of its list and, in its last eight bytes, its
; capacity, which the block after it reads to find it. Free blocks of capacity 32 to 528 are in the list
; of their capacity, @tz.heap.small[capacity / 16 - 2] (last in, first out); @tz.heap.smallmask has a bit
; for every list that is not empty, so a request finds the smallest list that serves it with one count of
; trailing zeros. Larger free blocks are in one list in address order, @tz.heap.free, and a request takes
; the first that fits, except that a block from which it would cut a rest of 64 KiB or more, and at least
; four times its own size, is passed over: a hole that has been cut up is no longer the hole of the next
; large request. A block of more than twice the largest recent request is not passed over
; (@tz.heap.largest is the largest capacity asked of the lists of large blocks, which loses 1/64 with every
; such request): no recent request has come near it. When every block that fits is passed over, the end of
; the heap serves the request while the end can grow, and otherwise the first block that was passed over is cut.
; Skipping a second or further block in one search is allowed only while @tz.heap.skipped (bytes served
; from the end while a large free block exists, capped above 16 KiB and reset to 0 when a request of 64 KiB
; or more reuses a free block) plus the current request is at most 16 KiB; otherwise the first block that
; was passed over is cut at once so repeated rounds of small parts never leave one new hole per round.
; A block of capacity 32 to 528 that is released is not merged at once: it is pushed on the list of its
; capacity in @tz.heap.fast (next in the payload word at +16) and stays an ordinary block that is in
; use for every other block, so a request of that capacity pops it back in a few instructions, which
; is all that @tz.alloc and @tz.free do for such a block (they are small enough to be inlined; the
; rest is out of line). Only when no other list can serve a request and the heap would have to grow
; are all of those blocks released for real (@tz.heap.flush), which merges them with their
; neighbours. @tz.heap.fastmask has a bit for every list of @tz.heap.fast that is not empty and
; maybe for some that are: a pop does not clear the bit, a flush does.
; A block at the end of the heap grows in place (@tz.realloc), and one that touches the end when it is
; released is given back by lowering the end, so a heap that is emptied again is empty. A block that
; has to move is copied with llvm.memcpy, which is memory.copy: every WASM build enables bulk memory.
; Invariants: two free blocks are never adjacent (a release merges both neighbours), no free block
; touches @tz.heap.end, PREV_FREE is set exactly when the block before is free (a block in
; @tz.heap.fast is not free), and every free block is in the list of its capacity once.

; Makes the block a free block of the given size, whose neighbours are already merged, and links it in.
define internal void @tz.heap.insert(i64 %block, i64 %size) nounwind {
entry:
  %p = inttoptr i64 %block to ptr
  %flags = or i64 %size, 1
  store i64 %flags, ptr %p
  %limit = add i64 %block, %size
  %footer = sub i64 %limit, 8
  %footerp = inttoptr i64 %footer to ptr
  store i64 %size, ptr %footerp
  %successor = inttoptr i64 %limit to ptr
  %sflags = load i64, ptr %successor
  %marked = or i64 %sflags, 2
  store i64 %marked, ptr %successor
  %binned = icmp ule i64 %size, 528
  br i1 %binned, label %bin, label %ordered
bin:
  %class = lshr i64 %size, 4
  %index = sub i64 %class, 2
  %slot = getelementptr [32 x i64], ptr @tz.heap.small, i64 0, i64 %index
  %first = load i64, ptr %slot
  %bnextp = getelementptr i8, ptr %p, i64 8
  store i64 %first, ptr %bnextp
  %bprevp = getelementptr i8, ptr %p, i64 16
  store i64 0, ptr %bprevp
  store i64 %block, ptr %slot
  %occupied = icmp ne i64 %first, 0
  br i1 %occupied, label %chain, label %publish
chain:
  %fp = inttoptr i64 %first to ptr
  %fprev = getelementptr i8, ptr %fp, i64 16
  store i64 %block, ptr %fprev
  br label %exit
publish:
  %mask = load i64, ptr @tz.heap.smallmask
  %bit = shl i64 1, %index
  %marked_mask = or i64 %mask, %bit
  store i64 %marked_mask, ptr @tz.heap.smallmask
  br label %exit
ordered:
  %head = load i64, ptr @tz.heap.free
  br label %search
search:
  %current = phi i64 [ %head, %ordered ], [ %following, %advance ]
  %previous = phi i64 [ 0, %ordered ], [ %current, %advance ]
  %last = icmp eq i64 %current, 0
  %later = icmp ugt i64 %current, %block
  %place = or i1 %last, %later
  br i1 %place, label %link, label %advance
advance:
  %cp = inttoptr i64 %current to ptr
  %np = getelementptr i8, ptr %cp, i64 8
  %following = load i64, ptr %np
  br label %search
link:
  %nextp = getelementptr i8, ptr %p, i64 8
  store i64 %current, ptr %nextp
  %prevp = getelementptr i8, ptr %p, i64 16
  store i64 %previous, ptr %prevp
  %inner = icmp ne i64 %previous, 0
  br i1 %inner, label %afterprevious, label %athead
athead:
  store i64 %block, ptr @tz.heap.free
  br label %fixnext
afterprevious:
  %pp = inttoptr i64 %previous to ptr
  %ppn = getelementptr i8, ptr %pp, i64 8
  store i64 %block, ptr %ppn
  br label %fixnext
fixnext:
  %hasnext = icmp ne i64 %current, 0
  br i1 %hasnext, label %backlink, label %exit
backlink:
  %cp2 = inttoptr i64 %current to ptr
  %cprev = getelementptr i8, ptr %cp2, i64 16
  store i64 %block, ptr %cprev
  br label %exit
exit:
  ret void
}

; Takes a free block out of its list.
define internal void @tz.heap.unlink(i64 %block) nounwind {
entry:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %size = and i64 %flags, -16
  %nextp = getelementptr i8, ptr %p, i64 8
  %next = load i64, ptr %nextp
  %prevp = getelementptr i8, ptr %p, i64 16
  %prev = load i64, ptr %prevp
  %inner = icmp ne i64 %prev, 0
  br i1 %inner, label %middle, label %first
first:
  %binned = icmp ule i64 %size, 528
  br i1 %binned, label %binhead, label %largehead
largehead:
  store i64 %next, ptr @tz.heap.free
  br label %fixnext
binhead:
  %class = lshr i64 %size, 4
  %index = sub i64 %class, 2
  %slot = getelementptr [32 x i64], ptr @tz.heap.small, i64 0, i64 %index
  store i64 %next, ptr %slot
  %emptied = icmp eq i64 %next, 0
  br i1 %emptied, label %clear, label %fixnext
clear:
  %mask = load i64, ptr @tz.heap.smallmask
  %bit = shl i64 1, %index
  %inverse = xor i64 %bit, -1
  %cleared = and i64 %mask, %inverse
  store i64 %cleared, ptr @tz.heap.smallmask
  br label %fixnext
middle:
  %pp = inttoptr i64 %prev to ptr
  %ppn = getelementptr i8, ptr %pp, i64 8
  store i64 %next, ptr %ppn
  br label %fixnext
fixnext:
  %hasnext = icmp ne i64 %next, 0
  br i1 %hasnext, label %backlink, label %exit
backlink:
  %np = inttoptr i64 %next to ptr
  %npp = getelementptr i8, ptr %np, i64 16
  store i64 %prev, ptr %npp
  br label %exit
exit:
  ret void
}

; Uses an unlinked free block for a request of the given capacity: the rest, if it is at least 32,
; becomes a free block. Its predecessor is not free, so the block keeps PREV_FREE clear.
define internal i64 @tz.heap.take(i64 %block, i64 %needed) nounwind {
entry:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %capacity = and i64 %flags, -16
  %remaining = sub i64 %capacity, %needed
  %split = icmp uge i64 %remaining, 32
  br i1 %split, label %splitblock, label %whole
splitblock:
  store i64 %needed, ptr %p
  %rest = add i64 %block, %needed
  call void @tz.heap.insert(i64 %rest, i64 %remaining)
  ret i64 %block
whole:
  store i64 %capacity, ptr %p
  %after = add i64 %block, %capacity
  %ap = inttoptr i64 %after to ptr
  %aflags = load i64, ptr %ap
  %cleared = and i64 %aflags, -3
  store i64 %cleared, ptr %ap
  ret i64 %block
}

; Moves the end of the heap up by `needed` bytes from `begin`, if that stays within the limit and the
; memory has the pages or can grow by them; the caller sets the end.
define internal i1 @tz.heap.extend(i64 %begin, i64 %needed) nounwind {
entry:
  %end = add i64 %begin, %needed
  %within = icmp ule i64 %end, 16777216
  br i1 %within, label %capacitycheck, label %refused
capacitycheck:
  %pages = call i64 @llvm.wasm.memory.size.i64(i32 0)
  %ceil = add i64 %end, 65535
  %required = lshr i64 %ceil, 16
  %grow = icmp ugt i64 %required, %pages
  br i1 %grow, label %expand, label %granted
expand:
  %delta = sub i64 %required, %pages
  %oldpages = call i64 @llvm.wasm.memory.grow.i64(i32 0, i64 %delta)
  %failed = icmp eq i64 %oldpages, -1
  br i1 %failed, label %refused, label %granted
granted:
  ret i1 true
refused:
  ret i1 false
}

; Gives a block that is in use back to the heap: it is merged with a free block on either side, given
; back to the end of the heap when it touches it, and otherwise linked in its list.
define internal void @tz.heap.release(i64 %block) noinline nounwind {
entry:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %size = and i64 %flags, -16
  %behind = and i64 %flags, 2
  %mergeback = icmp ne i64 %behind, 0
  br i1 %mergeback, label %back, label %ahead
back:
  %footer = sub i64 %block, 8
  %footerp = inttoptr i64 %footer to ptr
  %before = load i64, ptr %footerp
  %earlier = sub i64 %block, %before
  call void @tz.heap.unlink(i64 %earlier)
  %joined = add i64 %size, %before
  br label %ahead
ahead:
  %first = phi i64 [ %block, %entry ], [ %earlier, %back ]
  %total = phi i64 [ %size, %entry ], [ %joined, %back ]
  %following = add i64 %first, %total
  %end = load i64, ptr @tz.heap.end
  %attop = icmp eq i64 %following, %end
  br i1 %attop, label %trim, label %inspect
trim:
  store i64 %first, ptr @tz.heap.end
  br label %exit
inspect:
  %fp = inttoptr i64 %following to ptr
  %fflags = load i64, ptr %fp
  %freebit = and i64 %fflags, 1
  %mergeahead = icmp ne i64 %freebit, 0
  br i1 %mergeahead, label %forward, label %link
forward:
  call void @tz.heap.unlink(i64 %following)
  %fsize = and i64 %fflags, -16
  %more = add i64 %total, %fsize
  br label %link
link:
  %whole = phi i64 [ %total, %inspect ], [ %more, %forward ]
  call void @tz.heap.insert(i64 %first, i64 %whole)
  br label %exit
exit:
  ret void
}

; Releases every block of @tz.heap.fast for real. A list may be empty while its bit is set: a request
; that takes the last block of a list leaves the bit, and the next release of that capacity sets it again.
define internal void @tz.heap.flush() noinline nounwind {
entry:
  br label %next
next:
  %mask = load i64, ptr @tz.heap.fastmask
  %done = icmp eq i64 %mask, 0
  br i1 %done, label %exit, label %step
step:
  %index = call i64 @llvm.cttz.i64(i64 %mask, i1 true)
  %bit = shl i64 1, %index
  %inverse = xor i64 %bit, -1
  %cleared = and i64 %mask, %inverse
  store i64 %cleared, ptr @tz.heap.fastmask
  %slot = getelementptr [32 x i64], ptr @tz.heap.fast, i64 0, i64 %index
  %head = load i64, ptr %slot
  store i64 0, ptr %slot
  br label %drain
drain:
  %block = phi i64 [ %head, %step ], [ %following, %run ]
  %empty = icmp eq i64 %block, 0
  br i1 %empty, label %next, label %run
run:
  %bp = inttoptr i64 %block to ptr
  %linkp = getelementptr i8, ptr %bp, i64 16
  %following = load i64, ptr %linkp
  call void @tz.heap.release(i64 %block)
  br label %drain
exit:
  ret void
}

; Uses a block of the large list for a request of the given capacity and returns it, in use. A rest above
; 528 takes the place of the block in the list; any other rest goes to its own list.
define internal i64 @tz.heap.carve(i64 %block, i64 %needed) nounwind {
entry:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %capacity = and i64 %flags, -16
  %remaining = sub i64 %capacity, %needed
  %big = icmp ugt i64 %remaining, 528
  br i1 %big, label %replace, label %generic
replace:
  %nextp = getelementptr i8, ptr %p, i64 8
  %next = load i64, ptr %nextp
  %prevp = getelementptr i8, ptr %p, i64 16
  %prev = load i64, ptr %prevp
  %rest = add i64 %block, %needed
  %rp = inttoptr i64 %rest to ptr
  %rflags = or i64 %remaining, 1
  store i64 %rflags, ptr %rp
  %rnextp = getelementptr i8, ptr %rp, i64 8
  store i64 %next, ptr %rnextp
  %rprevp = getelementptr i8, ptr %rp, i64 16
  store i64 %prev, ptr %rprevp
  %limit = add i64 %block, %capacity
  %footer = sub i64 %limit, 8
  %footerp = inttoptr i64 %footer to ptr
  store i64 %remaining, ptr %footerp
  store i64 %needed, ptr %p
  %inner = icmp ne i64 %prev, 0
  br i1 %inner, label %afterprevious, label %athead
athead:
  store i64 %rest, ptr @tz.heap.free
  br label %fixnext
afterprevious:
  %pp = inttoptr i64 %prev to ptr
  %ppn = getelementptr i8, ptr %pp, i64 8
  store i64 %rest, ptr %ppn
  br label %fixnext
fixnext:
  %hasnext = icmp ne i64 %next, 0
  br i1 %hasnext, label %backlink, label %done
backlink:
  %np = inttoptr i64 %next to ptr
  %npp = getelementptr i8, ptr %np, i64 16
  store i64 %rest, ptr %npp
  br label %done
done:
  ret i64 %block
generic:
  call void @tz.heap.unlink(i64 %block)
  %taken = call i64 @tz.heap.take(i64 %block, i64 %needed)
  ret i64 %taken
}

; Records bytes placed at the end of the heap while a large free block exists, stopping above 16 KiB
; so the counter never wraps around.
define internal void @tz.heap.count_skipped(i64 %needed) nounwind {
entry:
  %skipped = load i64, ptr @tz.heap.skipped
  %under = icmp ule i64 %skipped, 16384
  %room = sub i64 16384, %skipped
  %fits = icmp ule i64 %needed, %room
  %addable = and i1 %under, %fits
  %next = add i64 %skipped, %needed
  %updated = select i1 %addable, i64 %next, i64 16385
  store i64 %updated, ptr @tz.heap.skipped
  ret void
}

; The slow path of @tz.alloc for a request of the given capacity: the lists by capacity, the large list,
; releasing the blocks of @tz.heap.fast for real, and the end of the heap. Returns null when the heap
; cannot grow. It stays out of line, so that @tz.alloc is small enough to be inlined.
define internal ptr @tz.heap.alloc_slow(i64 %needed) noinline nounwind {
entry:
  %binned = icmp ule i64 %needed, 528
  br i1 %binned, label %bins, label %large
bins:
  %class = lshr i64 %needed, 4
  %index = sub i64 %class, 2
  %mask = load i64, ptr @tz.heap.smallmask
  %above = shl i64 -1, %index
  %eligible = and i64 %mask, %above
  %any = icmp ne i64 %eligible, 0
  br i1 %any, label %frombin, label %large
frombin:
  %lowest = call i64 @llvm.cttz.i64(i64 %eligible, i1 true)
  %slot = getelementptr [32 x i64], ptr @tz.heap.small, i64 0, i64 %lowest
  %binhead = load i64, ptr %slot
  call void @tz.heap.unlink(i64 %binhead)
  %binblock = call i64 @tz.heap.take(i64 %binhead, i64 %needed)
  %binp = inttoptr i64 %binblock to ptr
  %bindata = getelementptr i8, ptr %binp, i64 16
  ret ptr %bindata
large:
  %head = load i64, ptr @tz.heap.free
  %seen = load i64, ptr @tz.heap.largest
  %faded = lshr i64 %seen, 6
  %fading = sub i64 %seen, %faded
  %bigger = icmp ugt i64 %needed, %fading
  %largest = select i1 %bigger, i64 %needed, i64 %fading
  store i64 %largest, ptr @tz.heap.largest
  br label %search
search:
  %block = phi i64 [ %head, %large ], [ %next, %advance ]
  %held = phi i64 [ 0, %large ], [ %heldnext, %advance ]
  %empty = icmp eq i64 %block, 0
  br i1 %empty, label %miss, label %inspect
inspect:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %capacity = and i64 %flags, -16
  %nextp = getelementptr i8, ptr %p, i64 8
  %next = load i64, ptr %nextp
  %enough = icmp uge i64 %capacity, %needed
  br i1 %enough, label %candidate, label %advance
advance:
  %heldnext = phi i64 [ %held, %inspect ], [ %block, %hold ], [ %held, %another ]
  br label %search
candidate:
  ; A request that would cut a rest of 64 KiB or more, and at least four times its own size, from a block
  ; passes the block over: a hole that is cut into pieces is no longer the hole of the next large request.
  ; That holds only for a block of at most twice the largest recent request: a hole that no recent request
  ; has come near is not kept for one that may never come (a heap of blocks of a few KB to a few hundred KB
  ; would otherwise grow to its limit around the big free blocks that merging leaves). The first block that
  ; matches is always passed over; skipping a second or later block is allowed only while @tz.heap.skipped
  ; plus the request stays within 16 KiB.
  %rest = sub i64 %capacity, %needed
  %restlarge = icmp uge i64 %rest, 65536
  %quarter = lshr i64 %rest, 2
  %wasteful = icmp uge i64 %quarter, %needed
  %cut = and i1 %restlarge, %wasteful
  %midpoint = lshr i64 %capacity, 1
  %plausible = icmp ule i64 %midpoint, %largest
  %keep = and i1 %cut, %plausible
  br i1 %keep, label %hold, label %reuse
hold:
  ; The first block that was passed over is remembered: it is cut when the end of the heap cannot grow
  ; or when skipping another request would exceed the 16 KiB skipped-byte budget.
  %unheld = icmp eq i64 %held, 0
  br i1 %unheld, label %advance, label %another
another:
  %skipped = load i64, ptr @tz.heap.skipped
  %under = icmp ule i64 %skipped, 16384
  %room = sub i64 16384, %skipped
  %fits = icmp ule i64 %needed, %room
  %allowed = and i1 %under, %fits
  br i1 %allowed, label %advance, label %reuseheld
prefertop:
  %topbegin = load i64, ptr @tz.heap.end
  %topgrown = call i1 @tz.heap.extend(i64 %topbegin, i64 %needed)
  br i1 %topgrown, label %topallocated, label %reuseheld
topallocated:
  %topend = add i64 %topbegin, %needed
  store i64 %topend, ptr @tz.heap.end
  %topheader = inttoptr i64 %topbegin to ptr
  store i64 %needed, ptr %topheader
  call void @tz.heap.count_skipped(i64 %needed)
  %toppayload = getelementptr i8, ptr %topheader, i64 16
  ret ptr %toppayload
reuse:
  %reuselarge = icmp uge i64 %needed, 65536
  br i1 %reuselarge, label %resetskipped, label %reusetaken
resetskipped:
  store i64 0, ptr @tz.heap.skipped
  br label %reusetaken
reusetaken:
  %taken = call i64 @tz.heap.carve(i64 %block, i64 %needed)
  %takenp = inttoptr i64 %taken to ptr
  %data = getelementptr i8, ptr %takenp, i64 16
  ret ptr %data
reuseheld:
  %heldlarge = icmp uge i64 %needed, 65536
  br i1 %heldlarge, label %resetskippedheld, label %reuseheldtaken
resetskippedheld:
  store i64 0, ptr @tz.heap.skipped
  br label %reuseheldtaken
reuseheldtaken:
  %takenheld = call i64 @tz.heap.carve(i64 %held, i64 %needed)
  %heldp = inttoptr i64 %takenheld to ptr
  %heldata = getelementptr i8, ptr %heldp, i64 16
  ret ptr %heldata
miss:
  %passed = icmp ne i64 %held, 0
  br i1 %passed, label %prefertop, label %nofit
nofit:
  %pending = load i64, ptr @tz.heap.fastmask
  %stocked = icmp ne i64 %pending, 0
  br i1 %stocked, label %flushing, label %bump
flushing:
  call void @tz.heap.flush()
  br i1 %binned, label %bins, label %large
bump:
  %begin = load i64, ptr @tz.heap.end
  %grown = call i1 @tz.heap.extend(i64 %begin, i64 %needed)
  br i1 %grown, label %allocated, label %refused
allocated:
  %end = add i64 %begin, %needed
  store i64 %end, ptr @tz.heap.end
  %header = inttoptr i64 %begin to ptr
  store i64 %needed, ptr %header
  %anyfree = load i64, ptr @tz.heap.free
  %hasfree = icmp ne i64 %anyfree, 0
  br i1 %hasfree, label %count_bump, label %allocated_done
count_bump:
  call void @tz.heap.count_skipped(i64 %needed)
  br label %allocated_done
allocated_done:
  %payload = getelementptr i8, ptr %header, i64 16
  ret ptr %payload
refused:
  ret ptr null
}

define internal i1 @tz.slab.is(i64 %addr) nounwind {
entry:
  %l1 = lshr i64 %addr, 24
  %in_range = icmp ult i64 %l1, 1024
  br i1 %in_range, label %lookup, label %no
lookup:
  %dirp = getelementptr [1024 x i64], ptr @tz.slab.dir, i64 0, i64 %l1
  %leaf = load i64, ptr %dirp
  %has_leaf = icmp ne i64 %leaf, 0
  br i1 %has_leaf, label %probe, label %no
probe:
  %chunk = lshr i64 %addr, 12
  %bit_idx = and i64 %chunk, 4095
  %word_idx = lshr i64 %bit_idx, 5
  %bit_pos64 = and i64 %bit_idx, 31
  %bit_pos = trunc i64 %bit_pos64 to i32
  %leafp = inttoptr i64 %leaf to ptr
  %wordp = getelementptr i32, ptr %leafp, i64 %word_idx
  %word = load i32, ptr %wordp
  %shifted = lshr i32 %word, %bit_pos
  %bit = trunc i32 %shifted to i1
  ret i1 %bit
no:
  ret i1 false
}

define internal i64 @tz.slab.lead(i64 %block) nounwind {
entry:
  %rem = and i64 %block, 4095
  %aligned = icmp eq i64 %rem, 0
  %pad = sub i64 4096, %rem
  %tiny = icmp eq i64 %pad, 16
  %adjusted = select i1 %tiny, i64 4112, i64 %pad
  %lead = select i1 %aligned, i64 0, i64 %adjusted
  ret i64 %lead
}

define internal i64 @tz.slab.alloc_page() noinline nounwind {
entry:
  %seen = load i64, ptr @tz.heap.largest
  %faded = lshr i64 %seen, 6
  %fading = sub i64 %seen, %faded
  %bigger = icmp ugt i64 4096, %fading
  %largest = select i1 %bigger, i64 4096, i64 %fading
  store i64 %largest, ptr @tz.heap.largest
  br label %restart
restart:
  %flushed = phi i1 [ false, %entry ], [ true, %flushing ]
  %head = load i64, ptr @tz.heap.free
  br label %search
search:
  %block = phi i64 [ %head, %restart ], [ %next, %advance ]
  %held = phi i64 [ 0, %restart ], [ %heldnext, %advance ]
  %empty = icmp eq i64 %block, 0
  br i1 %empty, label %miss, label %inspect
inspect:
  %p = inttoptr i64 %block to ptr
  %flags = load i64, ptr %p
  %capacity = and i64 %flags, -16
  %nextp = getelementptr i8, ptr %p, i64 8
  %next = load i64, ptr %nextp
  %lead = call i64 @tz.slab.lead(i64 %block)
  %needed = add i64 %lead, 4096
  %enough = icmp uge i64 %capacity, %needed
  br i1 %enough, label %candidate, label %advance
advance:
  %heldnext = phi i64 [ %held, %inspect ], [ %block, %hold ], [ %held, %another ]
  br label %search
candidate:
  %rest = sub i64 %capacity, %needed
  %restlarge = icmp uge i64 %rest, 65536
  %quarter = lshr i64 %rest, 2
  %wasteful = icmp uge i64 %quarter, %needed
  %cut = and i1 %restlarge, %wasteful
  %midpoint = lshr i64 %capacity, 1
  %plausible = icmp ule i64 %midpoint, %largest
  %keep = and i1 %cut, %plausible
  br i1 %keep, label %hold, label %reuse
hold:
  %unheld = icmp eq i64 %held, 0
  br i1 %unheld, label %advance, label %another
another:
  %skipped = load i64, ptr @tz.heap.skipped
  %under = icmp ule i64 %skipped, 16384
  %room = sub i64 16384, %skipped
  %fits = icmp ule i64 %needed, %room
  %allowed = and i1 %under, %fits
  br i1 %allowed, label %advance, label %reuseheld
miss:
  %passed = icmp ne i64 %held, 0
  br i1 %passed, label %prefertop, label %nofit
nofit:
  br i1 %flushed, label %bump, label %check_flush
check_flush:
  %pending = load i64, ptr @tz.heap.fastmask
  %stocked = icmp ne i64 %pending, 0
  br i1 %stocked, label %flushing, label %bump
flushing:
  call void @tz.heap.flush()
  br label %restart
prefertop:
  %topbegin = load i64, ptr @tz.heap.end
  %toplead = call i64 @tz.slab.lead(i64 %topbegin)
  %topneeded = add i64 %toplead, 4096
  %topgrown = call i1 @tz.heap.extend(i64 %topbegin, i64 %topneeded)
  br i1 %topgrown, label %from_top_pref, label %reuseheld
from_top_pref:
  %topend = add i64 %topbegin, %topneeded
  store i64 %topend, ptr @tz.heap.end
  call void @tz.heap.count_skipped(i64 %topneeded)
  br label %init_top
bump:
  %begin = load i64, ptr @tz.heap.end
  %blead = call i64 @tz.slab.lead(i64 %begin)
  %bneeded = add i64 %blead, 4096
  %grown = call i1 @tz.heap.extend(i64 %begin, i64 %bneeded)
  br i1 %grown, label %from_bump, label %refused
from_bump:
  %end = add i64 %begin, %bneeded
  store i64 %end, ptr @tz.heap.end
  br label %init_top
init_top:
  %tbase = phi i64 [ %topbegin, %from_top_pref ], [ %begin, %from_bump ]
  %tlead = phi i64 [ %toplead, %from_top_pref ], [ %blead, %from_bump ]
  %tpage = add i64 %tbase, %tlead
  %tpagep = inttoptr i64 %tpage to ptr
  store i64 4096, ptr %tpagep
  %has_tlead = icmp ne i64 %tlead, 0
  br i1 %has_tlead, label %split_top, label %register
split_top:
  %tbasep = inttoptr i64 %tbase to ptr
  store i64 %tlead, ptr %tbasep
  call void @tz.heap.release(i64 %tbase)
  br label %register
reuse:
  br label %carve_chosen
reuseheld:
  %hlead = call i64 @tz.slab.lead(i64 %held)
  %hneeded = add i64 %hlead, 4096
  br label %carve_chosen
carve_chosen:
  %cblock = phi i64 [ %block, %reuse ], [ %held, %reuseheld ]
  %clead = phi i64 [ %lead, %reuse ], [ %hlead, %reuseheld ]
  %cneeded = phi i64 [ %needed, %reuse ], [ %hneeded, %reuseheld ]
  %taken = call i64 @tz.heap.carve(i64 %cblock, i64 %cneeded)
  %takenp = inttoptr i64 %taken to ptr
  %tflags = load i64, ptr %takenp
  %tactual = and i64 %tflags, -16
  %cpage = add i64 %taken, %clead
  %has_clead = icmp ne i64 %clead, 0
  br i1 %has_clead, label %split_carved, label %register
split_carved:
  %cslab_cap = sub i64 %tactual, %clead
  %cpagep = inttoptr i64 %cpage to ptr
  store i64 %cslab_cap, ptr %cpagep
  store i64 %clead, ptr %takenp
  call void @tz.heap.release(i64 %taken)
  br label %register
register:
  %page = phi i64 [ %tpage, %init_top ], [ %tpage, %split_top ], [ %cpage, %carve_chosen ], [ %cpage, %split_carved ]
  %l1 = lshr i64 %page, 24
  %in_dir = icmp ult i64 %l1, 1024
  br i1 %in_dir, label %have_l1, label %rollback_page
have_l1:
  %dirp = getelementptr [1024 x i64], ptr @tz.slab.dir, i64 0, i64 %l1
  %existing_leaf = load i64, ptr %dirp
  %has_leaf = icmp ne i64 %existing_leaf, 0
  br i1 %has_leaf, label %set_bit, label %alloc_leaf
alloc_leaf:
  %fast_slot = getelementptr [32 x i64], ptr @tz.heap.fast, i64 0, i64 31
  %fast_head = load i64, ptr %fast_slot
  %fast_hit = icmp ne i64 %fast_head, 0
  br i1 %fast_hit, label %pop_leaf, label %slow_leaf
pop_leaf:
  %fhp = inttoptr i64 %fast_head to ptr
  %fpayload = getelementptr i8, ptr %fhp, i64 16
  %fnext = load i64, ptr %fpayload
  store i64 %fnext, ptr %fast_slot
  br label %check_leaf
slow_leaf:
  %spayload = call ptr @tz.heap.alloc_slow(i64 528)
  br label %check_leaf
check_leaf:
  %new_leafp = phi ptr [ %fpayload, %pop_leaf ], [ %spayload, %slow_leaf ]
  %leaf_null = icmp eq ptr %new_leafp, null
  br i1 %leaf_null, label %rollback_page, label %zero_leaf
rollback_page:
  call void @tz.heap.release(i64 %page)
  ret i64 0
zero_leaf:
  br label %zero_loop
zero_loop:
  %zi = phi i64 [ 0, %zero_leaf ], [ %znext, %zero_body ]
  %zdone = icmp eq i64 %zi, 128
  br i1 %zdone, label %publish_leaf, label %zero_body
zero_body:
  %zwp = getelementptr i32, ptr %new_leafp, i64 %zi
  store i32 0, ptr %zwp
  %znext = add i64 %zi, 1
  br label %zero_loop
publish_leaf:
  %new_leaf = ptrtoint ptr %new_leafp to i64
  store i64 %new_leaf, ptr %dirp
  br label %set_bit
set_bit:
  %leaf = phi i64 [ %existing_leaf, %have_l1 ], [ %new_leaf, %publish_leaf ]
  %leafp = inttoptr i64 %leaf to ptr
  %chunk = lshr i64 %page, 12
  %bit_idx = and i64 %chunk, 4095
  %word_idx = lshr i64 %bit_idx, 5
  %bit_pos64 = and i64 %bit_idx, 31
  %bit_pos = trunc i64 %bit_pos64 to i32
  %mask = shl i32 1, %bit_pos
  %wordp = getelementptr i32, ptr %leafp, i64 %word_idx
  %old_word = load i32, ptr %wordp
  %new_word = or i32 %old_word, %mask
  store i32 %new_word, ptr %wordp
  %cntp = getelementptr [1024 x i32], ptr @tz.slab.counts, i64 0, i64 %l1
  %cnt = load i32, ptr %cntp
  %ncnt = add i32 %cnt, 1
  store i32 %ncnt, ptr %cntp
  ret i64 %page
refused:
  ret i64 0
}

define internal ptr @tz.slab.alloc(i32 %cls) nounwind {
entry:
  %cls64 = zext i32 %cls to i64
  %slotp = getelementptr [4 x i64], ptr @tz.slab.partial, i64 0, i64 %cls64
  %page = load i64, ptr %slotp
  %has_page = icmp ne i64 %page, 0
  br i1 %has_page, label %from_partial, label %new_slab
from_partial:
  %pagep = inttoptr i64 %page to ptr
  %fheadp = getelementptr i8, ptr %pagep, i64 32
  %fhead = load i64, ptr %fheadp
  %has_free = icmp ne i64 %fhead, 0
  br i1 %has_free, label %pop_free, label %bump_slot
pop_free:
  %itemp = inttoptr i64 %fhead to ptr
  %next_free = load i64, ptr %itemp
  store i64 %next_free, ptr %fheadp
  %bumpp0 = getelementptr i8, ptr %pagep, i64 28
  %bump0 = load i32, ptr %bumpp0
  br label %took_slot
bump_slot:
  %bumpp1 = getelementptr i8, ptr %pagep, i64 28
  %bump1 = load i32, ptr %bumpp1
  %csizep = getelementptr i8, ptr %pagep, i64 16
  %csize = load i32, ptr %csizep
  %next_bump = add i32 %bump1, %csize
  store i32 %next_bump, ptr %bumpp1
  %bump1_64 = zext i32 %bump1 to i64
  %bumped = getelementptr i8, ptr %pagep, i64 %bump1_64
  br label %took_slot
took_slot:
  %result = phi ptr [ %itemp, %pop_free ], [ %bumped, %bump_slot ]
  %rem_free = phi i64 [ %next_free, %pop_free ], [ 0, %bump_slot ]
  %bump_after = phi i32 [ %bump0, %pop_free ], [ %next_bump, %bump_slot ]
  %inusep = getelementptr i8, ptr %pagep, i64 24
  %inuse = load i32, ptr %inusep
  %inuse_next = add i32 %inuse, 1
  store i32 %inuse_next, ptr %inusep
  %no_free = icmp eq i64 %rem_free, 0
  %at_end = icmp eq i32 %bump_after, 4096
  %full = and i1 %no_free, %at_end
  br i1 %full, label %unlink_full, label %done
unlink_full:
  %next_slabp = getelementptr i8, ptr %pagep, i64 40
  %next_slab = load i64, ptr %next_slabp
  store i64 %next_slab, ptr %slotp
  store i64 0, ptr %next_slabp
  %prev_slabp = getelementptr i8, ptr %pagep, i64 48
  store i64 0, ptr %prev_slabp
  %has_next_slab = icmp ne i64 %next_slab, 0
  br i1 %has_next_slab, label %fix_next_prev, label %done
fix_next_prev:
  %nslabp = inttoptr i64 %next_slab to ptr
  %nprevp = getelementptr i8, ptr %nslabp, i64 48
  store i64 0, ptr %nprevp
  br label %done
new_slab:
  %fresh = call i64 @tz.slab.alloc_page()
  %missing = icmp eq i64 %fresh, 0
  br i1 %missing, label %none, label %init_slab
init_slab:
  %freshp = inttoptr i64 %fresh to ptr
  %cls1 = add i32 %cls, 1
  %fcsize = shl i32 %cls1, 4
  %fcsizep = getelementptr i8, ptr %freshp, i64 16
  store i32 %fcsize, ptr %fcsizep
  %fclsp = getelementptr i8, ptr %freshp, i64 20
  store i32 %cls, ptr %fclsp
  %finusep = getelementptr i8, ptr %freshp, i64 24
  store i32 1, ptr %finusep
  %fbump = add i32 64, %fcsize
  %fbumpp = getelementptr i8, ptr %freshp, i64 28
  store i32 %fbump, ptr %fbumpp
  %ffreep = getelementptr i8, ptr %freshp, i64 32
  store i64 0, ptr %ffreep
  %fnextp = getelementptr i8, ptr %freshp, i64 40
  store i64 0, ptr %fnextp
  %fprevp = getelementptr i8, ptr %freshp, i64 48
  store i64 0, ptr %fprevp
  store i64 %fresh, ptr %slotp
  %first_slot = getelementptr i8, ptr %freshp, i64 64
  ret ptr %first_slot
done:
  ret ptr %result
none:
  ret ptr null
}

define internal void @tz.slab.release_empty(i64 %page) noinline nounwind {
entry:
  %pagep = inttoptr i64 %page to ptr
  %clsp = getelementptr i8, ptr %pagep, i64 20
  %cls = load i32, ptr %clsp
  %cls64 = zext i32 %cls to i64
  %nextp = getelementptr i8, ptr %pagep, i64 40
  %next = load i64, ptr %nextp
  %prevp = getelementptr i8, ptr %pagep, i64 48
  %prev = load i64, ptr %prevp
  %has_prev = icmp ne i64 %prev, 0
  br i1 %has_prev, label %unlink_prev, label %unlink_head
unlink_prev:
  %prev_pagep = inttoptr i64 %prev to ptr
  %prev_nextp = getelementptr i8, ptr %prev_pagep, i64 40
  store i64 %next, ptr %prev_nextp
  br label %unlink_next
unlink_head:
  %headp = getelementptr [4 x i64], ptr @tz.slab.partial, i64 0, i64 %cls64
  store i64 %next, ptr %headp
  br label %unlink_next
unlink_next:
  %has_next = icmp ne i64 %next, 0
  br i1 %has_next, label %fix_next, label %clear_bit
fix_next:
  %next_pagep = inttoptr i64 %next to ptr
  %next_prevp = getelementptr i8, ptr %next_pagep, i64 48
  store i64 %prev, ptr %next_prevp
  br label %clear_bit
clear_bit:
  %l1 = lshr i64 %page, 24
  %dirp = getelementptr [1024 x i64], ptr @tz.slab.dir, i64 0, i64 %l1
  %leaf = load i64, ptr %dirp
  %leafp = inttoptr i64 %leaf to ptr
  %chunk = lshr i64 %page, 12
  %bit_idx = and i64 %chunk, 4095
  %word_idx = lshr i64 %bit_idx, 5
  %bit_pos64 = and i64 %bit_idx, 31
  %bit_pos = trunc i64 %bit_pos64 to i32
  %bit = shl i32 1, %bit_pos
  %inv = xor i32 %bit, -1
  %wordp = getelementptr i32, ptr %leafp, i64 %word_idx
  %old_word = load i32, ptr %wordp
  %new_word = and i32 %old_word, %inv
  store i32 %new_word, ptr %wordp
  call void @tz.heap.release(i64 %page)
  %cntp = getelementptr [1024 x i32], ptr @tz.slab.counts, i64 0, i64 %l1
  %cnt = load i32, ptr %cntp
  %ncnt = sub i32 %cnt, 1
  store i32 %ncnt, ptr %cntp
  %no_slabs = icmp eq i32 %ncnt, 0
  br i1 %no_slabs, label %free_leaf, label %exit
free_leaf:
  store i64 0, ptr %dirp
  %leaf_hdr = sub i64 %leaf, 16
  call void @tz.heap.release(i64 %leaf_hdr)
  br label %exit
exit:
  ret void
}

define internal noalias ptr @tz.alloc(i64 %size) nounwind {
entry:
  %fits = icmp ule i64 %size, 16777184
  br i1 %fits, label %start, label %fail
start:
  %slab_eligible = icmp ule i64 %size, 64
  br i1 %slab_eligible, label %try_slab, label %block_alloc
try_slab:
  %nz = icmp ne i64 %size, 0
  %dec = sext i1 %nz to i64
  %adj = add i64 %size, %dec
  %scls64 = lshr i64 %adj, 4
  %scls = trunc i64 %scls64 to i32
  %sptr = call ptr @tz.slab.alloc(i32 %scls)
  %shit = icmp ne ptr %sptr, null
  br i1 %shit, label %slab_done, label %block_alloc
slab_done:
  ret ptr %sptr
block_alloc:
  %rounded = add i64 %size, 31
  %masked = and i64 %rounded, -16
  %short = icmp ult i64 %masked, 32
  %needed = select i1 %short, i64 32, i64 %masked
  %binned = icmp ule i64 %needed, 528
  br i1 %binned, label %cached, label %slow
cached:
  %fclass = lshr i64 %needed, 4
  %findex = sub i64 %fclass, 2
  %fslot = getelementptr [32 x i64], ptr @tz.heap.fast, i64 0, i64 %findex
  %fhead = load i64, ptr %fslot
  %hit = icmp ne i64 %fhead, 0
  br i1 %hit, label %pop, label %slow
pop:
  %fp = inttoptr i64 %fhead to ptr
  %fdata = getelementptr i8, ptr %fp, i64 16
  %fnext = load i64, ptr %fdata
  store i64 %fnext, ptr %fslot
  ret ptr %fdata
slow:
  %slowdata = call ptr @tz.heap.alloc_slow(i64 %needed)
  %missing = icmp eq ptr %slowdata, null
  br i1 %missing, label %fail, label %done
done:
  ret ptr %slowdata
fail:
  call void @llvm.trap()
  unreachable
}

define internal void @tz.free(ptr %pointer) nounwind {
entry:
  %null = icmp eq ptr %pointer, null
  br i1 %null, label %exit, label %start
start:
  %addr = ptrtoint ptr %pointer to i64
  %isslab = call i1 @tz.slab.is(i64 %addr)
  br i1 %isslab, label %slab_free, label %block_free
slab_free:
  %spage = and i64 %addr, -4096
  %spagep = inttoptr i64 %spage to ptr
  %inusep = getelementptr i8, ptr %spagep, i64 24
  %inuse = load i32, ptr %inusep
  %next_inuse = sub i32 %inuse, 1
  %emptied = icmp eq i32 %next_inuse, 0
  br i1 %emptied, label %slab_empty, label %slab_push
slab_empty:
  call void @tz.slab.release_empty(i64 %spage)
  br label %exit
slab_push:
  store i32 %next_inuse, ptr %inusep
  %fheadp = getelementptr i8, ptr %spagep, i64 32
  %fhead = load i64, ptr %fheadp
  %bumpp = getelementptr i8, ptr %spagep, i64 28
  %bump = load i32, ptr %bumpp
  %no_free = icmp eq i64 %fhead, 0
  %at_end = icmp eq i32 %bump, 4096
  %was_full = and i1 %no_free, %at_end
  store i64 %fhead, ptr %pointer
  store i64 %addr, ptr %fheadp
  br i1 %was_full, label %relink_partial, label %exit
relink_partial:
  %sclsp = getelementptr i8, ptr %spagep, i64 20
  %scls = load i32, ptr %sclsp
  %scls64 = zext i32 %scls to i64
  %sheadp = getelementptr [4 x i64], ptr @tz.slab.partial, i64 0, i64 %scls64
  %old_head = load i64, ptr %sheadp
  %snextp = getelementptr i8, ptr %spagep, i64 40
  store i64 %old_head, ptr %snextp
  %sprevp = getelementptr i8, ptr %spagep, i64 48
  store i64 0, ptr %sprevp
  store i64 %spage, ptr %sheadp
  %had_head = icmp ne i64 %old_head, 0
  br i1 %had_head, label %fix_old_head, label %exit
fix_old_head:
  %ohp = inttoptr i64 %old_head to ptr
  %ohprevp = getelementptr i8, ptr %ohp, i64 48
  store i64 %spage, ptr %ohprevp
  br label %exit
block_free:
  %header = getelementptr i8, ptr %pointer, i64 -16
  %flags = load i64, ptr %header
  %size = and i64 %flags, -16
  %binned = icmp ule i64 %size, 528
  br i1 %binned, label %cache, label %release
cache:
  %class = lshr i64 %size, 4
  %index = sub i64 %class, 2
  %slot = getelementptr [32 x i64], ptr @tz.heap.fast, i64 0, i64 %index
  %head = load i64, ptr %slot
  store i64 %head, ptr %pointer
  %block = ptrtoint ptr %header to i64
  store i64 %block, ptr %slot
  %fresh = icmp eq i64 %head, 0
  br i1 %fresh, label %mark, label %exit
mark:
  %mask = load i64, ptr @tz.heap.fastmask
  %bit = shl i64 1, %index
  %marked = or i64 %mask, %bit
  store i64 %marked, ptr @tz.heap.fastmask
  br label %exit
release:
  %address = ptrtoint ptr %header to i64
  call void @tz.heap.release(i64 %address)
  br label %exit
exit:
  ret void
}

define internal ptr @tz.realloc(ptr %old, i64 %old_size, i64 %new_size) nounwind {
entry:
  %zero = icmp eq i64 %new_size, 0
  br i1 %zero, label %release, label %check
release:
  call void @tz.free(ptr %old)
  ret ptr null
check:
  %fits = icmp ule i64 %new_size, 16777184
  br i1 %fits, label %nonnull, label %fail
nonnull:
  %null = icmp eq ptr %old, null
  br i1 %null, label %allocate, label %inspect
allocate:
  %fresh = call ptr @tz.alloc(i64 %new_size)
  ret ptr %fresh
inspect:
  %payload = ptrtoint ptr %old to i64
  %isslab = call i1 @tz.slab.is(i64 %payload)
  br i1 %isslab, label %slab_inspect, label %block_inspect
slab_inspect:
  %spage = and i64 %payload, -4096
  %spagep = inttoptr i64 %spage to ptr
  %scsizep = getelementptr i8, ptr %spagep, i64 16
  %scsize32 = load i32, ptr %scsizep
  %scsize = zext i32 %scsize32 to i64
  %sfits = icmp ule i64 %new_size, %scsize
  br i1 %sfits, label %reused, label %slab_move
slab_move:
  %srepl = call ptr @tz.alloc(i64 %new_size)
  %sbound = icmp ult i64 %old_size, %scsize
  %scopy = select i1 %sbound, i64 %old_size, i64 %scsize
  call void @llvm.memcpy.p0.p0.i64(ptr %srepl, ptr %old, i64 %scopy, i1 false)
  call void @tz.free(ptr %old)
  ret ptr %srepl
block_inspect:
  %rounded = add i64 %new_size, 31
  %masked = and i64 %rounded, -16
  %short = icmp ult i64 %masked, 32
  %needed = select i1 %short, i64 32, i64 %masked
  %block = sub i64 %payload, 16
  %header = inttoptr i64 %block to ptr
  br label %reread
reread:
  %flags = load i64, ptr %header
  %capacity = and i64 %flags, -16
  %enough = icmp ule i64 %needed, %capacity
  br i1 %enough, label %reused, label %adjacent
adjacent:
  %following = add i64 %block, %capacity
  %end = load i64, ptr @tz.heap.end
  %attop = icmp eq i64 %following, %end
  br i1 %attop, label %topgrow, label %neighbor
topgrow:
  %extra = sub i64 %needed, %capacity
  %extended = call i1 @tz.heap.extend(i64 %end, i64 %extra)
  br i1 %extended, label %topped, label %fallback
topped:
  %newend = add i64 %end, %extra
  store i64 %newend, ptr @tz.heap.end
  %topkept = and i64 %flags, 2
  %topsized = or i64 %needed, %topkept
  store i64 %topsized, ptr %header
  br label %reused
neighbor:
  %np = inttoptr i64 %following to ptr
  %nflags = load i64, ptr %np
  %nfree = and i64 %nflags, 1
  %isfree = icmp ne i64 %nfree, 0
  br i1 %isfree, label %combine, label %busy
combine:
  %nsize = and i64 %nflags, -16
  %combined = add i64 %capacity, %nsize
  %available = icmp uge i64 %combined, %needed
  br i1 %available, label %absorb, label %busy
busy:
  %pending = load i64, ptr @tz.heap.fastmask
  %stocked = icmp ne i64 %pending, 0
  br i1 %stocked, label %flushing, label %fallback
flushing:
  call void @tz.heap.flush()
  br label %reread
absorb:
  call void @tz.heap.unlink(i64 %following)
  %kept = and i64 %flags, 2
  %remaining = sub i64 %combined, %needed
  %split = icmp uge i64 %remaining, 32
  br i1 %split, label %split_block, label %whole
split_block:
  %shorter = or i64 %needed, %kept
  store i64 %shorter, ptr %header
  %rest = add i64 %block, %needed
  call void @tz.heap.insert(i64 %rest, i64 %remaining)
  br label %reused
whole:
  %longer = or i64 %combined, %kept
  store i64 %longer, ptr %header
  %after = add i64 %block, %combined
  %ap = inttoptr i64 %after to ptr
  %aflags = load i64, ptr %ap
  %cleared = and i64 %aflags, -3
  store i64 %cleared, ptr %ap
  br label %reused
reused:
  ret ptr %old
fallback:
  %replacement = call ptr @tz.alloc(i64 %new_size)
  %smaller = icmp ult i64 %old_size, %new_size
  %bytes = select i1 %smaller, i64 %old_size, i64 %new_size
  call void @llvm.memcpy.p0.p0.i64(ptr %replacement, ptr %old, i64 %bytes, i1 false)
  call void @tz.free(ptr %old)
  ret ptr %replacement
fail:
  call void @llvm.trap()
  unreachable
}
