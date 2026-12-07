; Standalone WASM has no host thread imports: `Parallel.*` runs its chunks in index order.
define internal void @tsuzuri_task_parallel(ptr %run, ptr %context, i64 %length) nounwind {
entry:
  br label %loop
loop:
  %index = phi i64 [ 0, %entry ], [ %next, %body ]
  %done = icmp eq i64 %index, %length
  br i1 %done, label %exit, label %body
body:
  call void %run(ptr %context, i64 %index)
  %next = add i64 %index, 1
  br label %loop
exit:
  ret void
}

; Standalone WASM runs `Parallel.init_with_worker` with one worker reusing its state across all indices.
define internal void @tsuzuri_task_parallel_worker(ptr %run, ptr %context, i64 %length) nounwind {
entry:
  %empty = icmp eq i64 %length, 0
  br i1 %empty, label %exit, label %run_one
run_one:
  call void %run(ptr %context, i64 0)
  br label %exit
exit:
  ret void
}
