; --allocator small (PM05 Phase 2): @tz.alloc, @tz.free, and @tz.realloc over the size-class allocator of
; heap-small.ll, behaving as heap-native.ll does: a null result of the C library's allocator traps,
; a new size of 0 frees, and a null block is a new allocation. The old size is not needed; the block's class
; (or the C library) knows the size that is copied.
; The allocation attributes tell LLVM what it knows of malloc and free (an allocation that is freed unread is removed, the
; result aliases nothing); the generated entry points have the same ones.
define internal noalias ptr @tz.alloc(i64 %size) nounwind allockind("alloc,uninitialized") allocsize(0) "alloc-family"="tsuzuri_small" {
entry:
  %pointer = call ptr @tsuzuri_small_alloc(i64 %size)
  %failed = icmp eq ptr %pointer, null
  br i1 %failed, label %fail, label %ok
fail:
  call void @llvm.trap()
  unreachable
ok:
  ret ptr %pointer
}

; PR61: the slot of a moved value holds null, and the drops at the end of its scope pass that null here. Where LLVM inlines
; this function, such a drop is a compare and a branch, not a call that looks the address up and ends in the C library's free.
; It has no alwaysinline: at -O3 LLVM inlines it anyway, and the test in every caller made programs up to 13 % larger at -O0.
define internal void @tz.free(ptr allocptr %pointer) nounwind allockind("free") "alloc-family"="tsuzuri_small" {
entry:
  %null = icmp eq ptr %pointer, null
  br i1 %null, label %done, label %release
release:
  call void @tsuzuri_small_free(ptr %pointer)
  br label %done
done:
  ret void
}

define internal ptr @tz.realloc(ptr %old, i64 %old_size, i64 %new_size) nounwind {
entry:
  %zero = icmp eq i64 %new_size, 0
  br i1 %zero, label %release, label %resize
release:
  call void @tsuzuri_small_free(ptr %old)
  ret ptr null
resize:
  %pointer = call ptr @tsuzuri_small_realloc(ptr %old, i64 %new_size)
  %failed = icmp eq ptr %pointer, null
  br i1 %failed, label %fail, label %done
fail:
  call void @llvm.trap()
  unreachable
done:
  ret ptr %pointer
}

; PM11: cold slow path and inlineable thread-local free-list fast path for non-closure small
; allocations at -O1..-O3. Constant sizes <= 512 fold the size check and class index to a
; constant-offset slot load from @tsuzuri_small_tc (slot[32] starts at offset 0 of tsuzuri_small_cache),
; and LLVM CSEs @llvm.threadlocal.address across consecutive allocations in one function.
; In programs with tzroutine preemption or waiting Parallel.* helpers, llvm_preempt::thread_bound
; automatically marks @tz.alloc.fast noinline (TZ10/TZ14).
define internal noalias ptr @tz.alloc.slow(i64 %size) cold noinline nounwind {
entry:
  %pointer = call ptr @tsuzuri_small_alloc(i64 %size)
  %failed = icmp eq ptr %pointer, null
  br i1 %failed, label %fail, label %ok
fail:
  call void @llvm.trap()
  unreachable
ok:
  ret ptr %pointer
}

define internal noalias ptr @tz.alloc.fast(i64 %size) nounwind {
entry:
  %small = icmp ule i64 %size, 512
  br i1 %small, label %check_tc, label %slow
check_tc:
  %tc_addr = call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %cache = load ptr, ptr %tc_addr, align 8
  %has_cache = icmp ne ptr %cache, null
  br i1 %has_cache, label %pop_check, label %slow
pop_check:
  %nz = icmp ne i64 %size, 0
  %sub = sext i1 %nz to i64
  %adj = add i64 %size, %sub
  %cls = lshr i64 %adj, 4
  %slot = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %cache, i64 0, i64 %cls
  %block = load ptr, ptr %slot, align 8
  %has_block = icmp ne ptr %block, null
  br i1 %has_block, label %pop, label %slow
pop:
  %next = load ptr, ptr %block, align 8
  store ptr %next, ptr %slot, align 8
  %cnt_ptr = getelementptr inbounds i8, ptr %slot, i64 8
  %cnt = load i32, ptr %cnt_ptr, align 8
  %dec = add i32 %cnt, -1
  store i32 %dec, ptr %cnt_ptr, align 8
  ret ptr %block
slow:
  %p = call ptr @tz.alloc.slow(i64 %size)
  ret ptr %p
}
