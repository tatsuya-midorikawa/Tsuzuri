declare i64 @tsuzuri_cpu_utf8_to_utf16(ptr, i64, ptr)
declare i64 @tsuzuri_cpu_valid_utf8_count(ptr, i64)
declare i32 @tsuzuri_cpu_valid_utf8_write(ptr, i64, i64, ptr)
declare i32 @tsuzuri_cpu_utf8_validate(ptr, i64)
declare i64 @tsuzuri_cpu_utf8_detail(ptr, i64, ptr)

define internal { i64, i64 } @tz.utf8string.validate_detail(ptr %source, i64 %length) nounwind {
entry:
  %code_slot = alloca i64, align 8
  %large = icmp uge i64 %length, 32
  br i1 %large, label %cpu, label %portable
portable:
  %small = call { i64, i64 } @tz.utf8string.validate_detail.portable(ptr %source, i64 %length)
  ret { i64, i64 } %small
cpu:
  %up_to = call i64 @tsuzuri_cpu_utf8_detail(ptr %source, i64 %length, ptr %code_slot)
  %code = load i64, ptr %code_slot, align 8
  %r0 = insertvalue { i64, i64 } zeroinitializer, i64 %up_to, 0
  %r1 = insertvalue { i64, i64 } %r0, i64 %code, 1
  ret { i64, i64 } %r1
}

define internal i1 @tz.string.validate_utf8(ptr %source, i64 %length) nounwind {
entry:
  %large = icmp uge i64 %length, 32
  br i1 %large, label %cpu, label %portable
portable:
  %small = call i1 @tz.string.validate_utf8.portable(ptr %source, i64 %length)
  ret i1 %small
cpu:
  %valid = call i32 @tsuzuri_cpu_utf8_validate(ptr %source, i64 %length)
  %result = icmp ne i32 %valid, 0
  ret i1 %result
}

define internal %tz.string @tz.string.from_utf8(ptr %source, i64 %length) nounwind alwaysinline {
entry:
  %short = icmp ult i64 %length, 16
  br i1 %short, label %scalar, label %width
scalar:
  %original = call %tz.string @tz.string.from_utf8.short(ptr %source, i64 %length)
  ret %tz.string %original
width:
  %large = icmp uge i64 %length, 32
  br i1 %large, label %count, label %portable
portable:
  %small = call %tz.string @tz.string.from_utf8.portable(ptr %source, i64 %length)
  ret %tz.string %small
count:
  %units = call i64 @tsuzuri_cpu_utf8_to_utf16(ptr %source, i64 %length, ptr null)
  %valid = icmp sge i64 %units, 0
  br i1 %valid, label %allocate, label %fail
fail:
  %legacy = call %tz.string @tz.string.from_utf8.portable(ptr %source, i64 %length)
  ret %tz.string %legacy
allocate:
  %result = call %tz.string @tz.string.allocate(i64 %units)
  %data = extractvalue %tz.string %result, 0
  %written = call i64 @tsuzuri_cpu_utf8_to_utf16(ptr %source, i64 %length, ptr %data)
  ret %tz.string %result
}

define internal %tz.string @tz.string.from_valid_utf8(ptr %source, i64 %length) nounwind alwaysinline {
entry:
  %short = icmp ult i64 %length, 16
  br i1 %short, label %scalar, label %width
scalar:
  %original = call %tz.string @tz.string.from_valid_utf8.short(ptr %source, i64 %length)
  ret %tz.string %original
width:
  %large = icmp uge i64 %length, 32
  br i1 %large, label %count, label %portable
portable:
  %small = call %tz.string @tz.string.from_valid_utf8.portable(ptr %source, i64 %length)
  ret %tz.string %small
count:
  %units = call i64 @tsuzuri_cpu_valid_utf8_count(ptr %source, i64 %length)
  %valid = icmp sge i64 %units, 0
  br i1 %valid, label %allocate, label %fail
fail:
  call void @llvm.trap()
  unreachable
allocate:
  %result = call %tz.string @tz.string.allocate(i64 %units)
  %data = extractvalue %tz.string %result, 0
  %written = call i32 @tsuzuri_cpu_valid_utf8_write(ptr %source, i64 %length, i64 %units, ptr %data)
  ret %tz.string %result
}

define internal %tz.string @tz.string.try_from_utf8(ptr %source, i64 %length) nounwind alwaysinline {
entry:
  %short = icmp ult i64 %length, 16
  br i1 %short, label %scalar, label %width
scalar:
  %original = call %tz.string @tz.string.try_from_utf8.short(ptr %source, i64 %length)
  ret %tz.string %original
width:
  %large = icmp uge i64 %length, 32
  br i1 %large, label %count, label %portable
portable:
  %small = call %tz.string @tz.string.try_from_utf8.portable(ptr %source, i64 %length)
  ret %tz.string %small
count:
  %units = call i64 @tsuzuri_cpu_utf8_to_utf16(ptr %source, i64 %length, ptr null)
  %valid = icmp sge i64 %units, 0
  br i1 %valid, label %allocate, label %fail
fail:
  ret %tz.string { ptr null, i64 -1 }
allocate:
  %result = call %tz.string @tz.string.allocate(i64 %units)
  %data = extractvalue %tz.string %result, 0
  %written = call i32 @tsuzuri_cpu_valid_utf8_write(ptr %source, i64 %length, i64 %units, ptr %data)
  ret %tz.string %result
}
