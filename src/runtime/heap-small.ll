; Generated from heap-small.c by generate_heap.py. Do not edit.
%struct.tsuzuri_small_state = type { [16384 x ptr], ptr, i64, i32, [44 x i8], [32 x %struct.tsuzuri_small_class] }
%struct.tsuzuri_small_class = type { i32, i32, i64, i64, ptr, i64, i64, [16 x i8] }
%struct.tsuzuri_small_slot = type { ptr, i32, i32 }

@tsuzuri_small_own = internal global %struct.tsuzuri_small_state zeroinitializer, align 64
@tsuzuri_small_shared = weak hidden global ptr @tsuzuri_small_own, align 8
@tsuzuri_small_tc = internal thread_local unnamed_addr global ptr null, align 8

define internal noalias ptr @tsuzuri_small_alloc(i64 noundef %0) local_unnamed_addr nounwind noinline allockind("alloc,uninitialized") allocsize(0) "alloc-family"="tsuzuri_small" {
  %2 = icmp ugt i64 %0, 512
  br i1 %2, label %3, label %5

3:                                                ; preds = %1
  %4 = tail call ptr @malloc(i64 noundef %0) nounwind
  br label %25

5:                                                ; preds = %1
  %6 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %7 = load ptr, ptr %6, align 8
  %8 = icmp eq ptr %7, null
  br i1 %8, label %23, label %9

9:                                                ; preds = %5
  %10 = icmp ne i64 %0, 0
  %11 = sext i1 %10 to i64
  %12 = add i64 %0, %11
  %13 = lshr i64 %12, 4
  %14 = and i64 %13, 4294967295
  %15 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %7, i64 0, i64 %14
  %16 = load ptr, ptr %15, align 8
  %17 = icmp eq ptr %16, null
  br i1 %17, label %23, label %18

18:                                               ; preds = %9
  %19 = load ptr, ptr %16, align 8
  store ptr %19, ptr %15, align 8
  %20 = getelementptr inbounds i8, ptr %15, i64 8
  %21 = load i32, ptr %20, align 8
  %22 = add i32 %21, -1
  store i32 %22, ptr %20, align 8
  br label %25

23:                                               ; preds = %9, %5
  %24 = tail call fastcc ptr @tsuzuri_small_alloc_slow(i64 noundef %0) cold
  br label %25

25:                                               ; preds = %18, %23, %3
  %26 = phi ptr [ %4, %3 ], [ %24, %23 ], [ %16, %18 ]
  ret ptr %26
}

declare ptr @malloc(i64 noundef) local_unnamed_addr nounwind

declare nonnull ptr @llvm.threadlocal.address.p0(ptr nonnull)

define internal fastcc ptr @tsuzuri_small_alloc_slow(i64 noundef %0) unnamed_addr cold noinline nounwind {
  %2 = icmp ne i64 %0, 0
  %3 = sext i1 %2 to i64
  %4 = add i64 %0, %3
  %5 = lshr i64 %4, 4
  %6 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %7 = load ptr, ptr %6, align 8
  %8 = icmp eq ptr %7, null
  br i1 %8, label %9, label %11

9:                                                ; preds = %1
  %10 = tail call fastcc ptr @tsuzuri_small_cache_new()
  br label %11

11:                                               ; preds = %1, %9
  %12 = phi ptr [ %10, %9 ], [ %7, %1 ]
  %13 = icmp eq ptr %12, null
  br i1 %13, label %117, label %14

14:                                               ; preds = %11
  %15 = load ptr, ptr @tsuzuri_small_shared, align 8
  %16 = getelementptr inbounds i8, ptr %15, i64 131136
  %17 = and i64 %5, 4294967295
  %18 = getelementptr inbounds [32 x %struct.tsuzuri_small_class], ptr %16, i64 0, i64 %17
  %19 = getelementptr inbounds i8, ptr %15, i64 131088
  %20 = load atomic i32, ptr %19 monotonic, align 16
  %21 = icmp eq i32 %20, 0
  br i1 %21, label %22, label %117

22:                                               ; preds = %14
  %23 = atomicrmw xchg ptr %18, i32 1 acquire, align 64
  %24 = icmp eq i32 %23, 0
  br i1 %24, label %25, label %117

25:                                               ; preds = %22
  %26 = getelementptr inbounds i8, ptr %18, i64 24
  %27 = load ptr, ptr %26, align 8
  %28 = icmp eq ptr %27, null
  br i1 %28, label %35, label %29

29:                                               ; preds = %25
  %30 = getelementptr inbounds i8, ptr %27, i64 8
  %31 = load ptr, ptr %30, align 8
  store ptr %31, ptr %26, align 8
  %32 = getelementptr inbounds i8, ptr %18, i64 32
  %33 = load i64, ptr %32, align 32
  %34 = add i64 %33, -1
  store i64 %34, ptr %32, align 32
  store atomic i32 0, ptr %18 release, align 64
  br label %117

35:                                               ; preds = %25
  %36 = getelementptr inbounds i8, ptr %18, i64 8
  %37 = load i64, ptr %36, align 8
  %38 = getelementptr inbounds i8, ptr %18, i64 16
  %39 = load i64, ptr %38, align 16
  %40 = icmp eq i64 %37, %39
  br i1 %40, label %41, label %95

41:                                               ; preds = %35
  %42 = tail call ptr @malloc(i64 noundef 2097152) nounwind
  %43 = icmp eq ptr %42, null
  br i1 %43, label %94, label %44

44:                                               ; preds = %41
  %45 = ptrtoint ptr %42 to i64
  %46 = add i64 %45, 1048575
  %47 = and i64 %46, -1048576
  %48 = add i64 %47, -281474975662081
  %49 = icmp ult i64 %48, -281474976710657
  br i1 %49, label %50, label %53

50:                                               ; preds = %44
  %51 = load ptr, ptr @tsuzuri_small_shared, align 8
  %52 = getelementptr inbounds i8, ptr %51, i64 131088
  store atomic i32 1, ptr %52 monotonic, align 16
  br label %93

53:                                               ; preds = %44
  %54 = lshr i64 %46, 20
  %55 = load ptr, ptr @tsuzuri_small_shared, align 8
  %56 = lshr i64 %46, 34
  %57 = getelementptr inbounds [16384 x ptr], ptr %55, i64 0, i64 %56
  %58 = load atomic i64, ptr %57 acquire, align 8
  %59 = inttoptr i64 %58 to ptr
  %60 = icmp eq i64 %58, 0
  br i1 %60, label %61, label %76

61:                                               ; preds = %53
  %62 = tail call ptr @malloc(i64 noundef 16384) nounwind
  %63 = icmp eq ptr %62, null
  br i1 %63, label %74, label %64

64:                                               ; preds = %61
  tail call void @llvm.memset.p0.i64(ptr noundef nonnull align 1 dereferenceable(16384) %62, i8 0, i64 16384, i1 false)
  %65 = ptrtoint ptr %62 to i64
  %66 = cmpxchg ptr %57, i64 %58, i64 %65 acq_rel acquire, align 8
  %67 = extractvalue { i64, i1 } %66, 1
  br i1 %67, label %68, label %71

68:                                               ; preds = %64
  %69 = getelementptr inbounds i8, ptr %55, i64 131080
  %70 = atomicrmw add ptr %69, i64 1 monotonic, align 8
  br label %74

71:                                               ; preds = %64
  %72 = extractvalue { i64, i1 } %66, 0
  %73 = inttoptr i64 %72 to ptr
  tail call void @free(ptr noundef nonnull %62) nounwind
  br label %74

74:                                               ; preds = %71, %68, %61
  %75 = phi ptr [ null, %61 ], [ %62, %68 ], [ %73, %71 ]
  br i1 %63, label %93, label %76

76:                                               ; preds = %74, %53
  %77 = phi ptr [ %59, %53 ], [ %75, %74 ]
  %78 = trunc i64 %5 to i8
  %79 = add i8 %78, 1
  %80 = and i64 %54, 16383
  %81 = getelementptr inbounds i8, ptr %77, i64 %80
  store i8 %79, ptr %81, align 1
  %82 = shl i64 %17, 4
  %83 = add i64 %82, 16
  %84 = udiv i64 4096, %83
  %85 = udiv i64 1048576, %83
  %86 = urem i64 %85, %84
  %87 = sub i64 %85, %86
  store i64 %47, ptr %36, align 8
  %88 = mul i64 %87, %83
  %89 = add i64 %88, %47
  store i64 %89, ptr %38, align 16
  %90 = getelementptr inbounds i8, ptr %18, i64 4
  %91 = load i32, ptr %90, align 4
  %92 = add i32 %91, 1
  store i32 %92, ptr %90, align 4
  br label %95

93:                                               ; preds = %74, %50
  tail call void @free(ptr noundef nonnull %42) nounwind
  br label %94

94:                                               ; preds = %93, %41
  store atomic i32 0, ptr %18 release, align 64
  br label %117

95:                                               ; preds = %76, %35
  %96 = shl i64 %17, 4
  %97 = add i64 %96, 16
  %98 = udiv i64 4096, %97
  %99 = trunc i64 %98 to i32
  %100 = load i64, ptr %36, align 8
  %101 = inttoptr i64 %100 to ptr
  %102 = mul i64 %98, %97
  %103 = add i64 %100, %102
  store i64 %103, ptr %36, align 8
  %104 = getelementptr inbounds i8, ptr %18, i64 40
  %105 = load i64, ptr %104, align 8
  %106 = add i64 %105, %98
  store i64 %106, ptr %104, align 8
  store atomic i32 0, ptr %18 release, align 64
  %107 = and i64 %4, 68719474688
  %108 = icmp eq i64 %107, 0
  br i1 %108, label %111, label %109

109:                                              ; preds = %111, %95
  %110 = phi ptr [ %101, %95 ], [ %114, %111 ]
  store ptr null, ptr %110, align 8
  br label %117

111:                                              ; preds = %95, %111
  %112 = phi i32 [ %115, %111 ], [ 1, %95 ]
  %113 = phi ptr [ %114, %111 ], [ %101, %95 ]
  %114 = getelementptr inbounds i8, ptr %113, i64 %97
  store ptr %114, ptr %113, align 8
  %115 = add i32 %112, 1
  %116 = icmp eq i32 %115, %99
  br i1 %116, label %109, label %111

117:                                              ; preds = %109, %94, %29, %22, %14, %11
  %118 = phi ptr [ null, %11 ], [ null, %22 ], [ null, %14 ], [ %27, %29 ], [ %101, %109 ], [ null, %94 ]
  %119 = icmp eq ptr %118, null
  br i1 %119, label %120, label %122

120:                                              ; preds = %117
  %121 = tail call ptr @malloc(i64 noundef %0) nounwind
  br label %131

122:                                              ; preds = %117
  %123 = and i64 %5, 4294967295
  %124 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %12, i64 0, i64 %123
  %125 = load ptr, ptr %118, align 8
  store ptr %125, ptr %124, align 8
  %126 = getelementptr inbounds i8, ptr %124, i64 12
  %127 = load i32, ptr %126, align 4
  %128 = lshr i32 %127, 1
  %129 = add i32 %128, -1
  %130 = getelementptr inbounds i8, ptr %124, i64 8
  store i32 %129, ptr %130, align 8
  br label %131

131:                                              ; preds = %122, %120
  %132 = phi ptr [ %118, %122 ], [ %121, %120 ]
  ret ptr %132
}

define internal void @tsuzuri_small_free(ptr noundef allocptr %0) local_unnamed_addr nounwind noinline allockind("free") "alloc-family"="tsuzuri_small" {
  %2 = ptrtoint ptr %0 to i64
  %3 = icmp ult ptr %0, inttoptr (i64 281474976710656 to ptr)
  br i1 %3, label %4, label %17

4:                                                ; preds = %1
  %5 = load ptr, ptr @tsuzuri_small_shared, align 8
  %6 = lshr i64 %2, 34
  %7 = getelementptr inbounds [16384 x ptr], ptr %5, i64 0, i64 %6
  %8 = load atomic i64, ptr %7 acquire, align 8
  %9 = icmp eq i64 %8, 0
  br i1 %9, label %17, label %10

10:                                               ; preds = %4
  %11 = inttoptr i64 %8 to ptr
  %12 = lshr i64 %2, 20
  %13 = and i64 %12, 16383
  %14 = getelementptr inbounds i8, ptr %11, i64 %13
  %15 = load i8, ptr %14, align 1
  %16 = zext i8 %15 to i32
  br label %17

17:                                               ; preds = %1, %4, %10
  %18 = phi i32 [ 0, %1 ], [ %16, %10 ], [ 0, %4 ]
  %19 = icmp eq i32 %18, 0
  br i1 %19, label %20, label %21

20:                                               ; preds = %17
  tail call void @free(ptr noundef %0) nounwind
  br label %38

21:                                               ; preds = %17
  %22 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %23 = load ptr, ptr %22, align 8
  %24 = icmp eq ptr %23, null
  %25 = add i32 %18, -1
  br i1 %24, label %26, label %27

26:                                               ; preds = %21
  tail call fastcc void @tsuzuri_small_free_slow(ptr noundef %0, i32 noundef %25) cold
  br label %38

27:                                               ; preds = %21
  %28 = zext i32 %25 to i64
  %29 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %23, i64 0, i64 %28
  %30 = load ptr, ptr %29, align 8
  store ptr %30, ptr %0, align 8
  store ptr %0, ptr %29, align 8
  %31 = getelementptr inbounds i8, ptr %29, i64 8
  %32 = load i32, ptr %31, align 8
  %33 = add i32 %32, 1
  store i32 %33, ptr %31, align 8
  %34 = getelementptr inbounds i8, ptr %29, i64 12
  %35 = load i32, ptr %34, align 4
  %36 = icmp ugt i32 %33, %35
  br i1 %36, label %37, label %38

37:                                               ; preds = %27
  tail call fastcc void @tsuzuri_small_flush(ptr noundef %29, i32 noundef %25) cold
  br label %38

38:                                               ; preds = %26, %37, %27, %20
  ret void
}

declare void @free(ptr noundef) local_unnamed_addr nounwind

define internal fastcc void @tsuzuri_small_free_slow(ptr noundef %0, i32 noundef %1) unnamed_addr cold noinline nounwind {
  %3 = tail call fastcc ptr @tsuzuri_small_cache_new()
  %4 = icmp eq ptr %3, null
  br i1 %4, label %9, label %5

5:                                                ; preds = %2
  %6 = zext i32 %1 to i64
  %7 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %3, i64 0, i64 %6
  store ptr null, ptr %0, align 8
  store ptr %0, ptr %7, align 8
  %8 = getelementptr inbounds i8, ptr %7, i64 8
  store i32 1, ptr %8, align 8
  br label %9

9:                                                ; preds = %2, %5
  ret void
}

define internal fastcc void @tsuzuri_small_flush(ptr noundef nonnull %0, i32 noundef %1) unnamed_addr cold noinline nounwind {
  %3 = load ptr, ptr @tsuzuri_small_shared, align 8
  %4 = getelementptr inbounds i8, ptr %3, i64 131136
  %5 = zext i32 %1 to i64
  %6 = getelementptr inbounds [32 x %struct.tsuzuri_small_class], ptr %4, i64 0, i64 %5
  %7 = atomicrmw xchg ptr %6, i32 1 acquire, align 64
  %8 = icmp eq i32 %7, 0
  br i1 %8, label %9, label %33

9:                                                ; preds = %2
  %10 = getelementptr inbounds i8, ptr %0, i64 12
  %11 = load i32, ptr %10, align 4
  %12 = lshr i32 %11, 1
  %13 = load ptr, ptr %0, align 8
  %14 = icmp ugt i32 %11, 3
  br i1 %14, label %27, label %15

15:                                               ; preds = %27, %9
  %16 = phi ptr [ %13, %9 ], [ %30, %27 ]
  %17 = load ptr, ptr %16, align 8
  store ptr %17, ptr %0, align 8
  %18 = getelementptr inbounds i8, ptr %0, i64 8
  %19 = load i32, ptr %18, align 8
  %20 = sub i32 %19, %12
  store i32 %20, ptr %18, align 8
  store ptr null, ptr %16, align 8
  %21 = getelementptr inbounds i8, ptr %6, i64 24
  %22 = load ptr, ptr %21, align 8
  %23 = getelementptr inbounds i8, ptr %13, i64 8
  store ptr %22, ptr %23, align 8
  store ptr %13, ptr %21, align 8
  %24 = getelementptr inbounds i8, ptr %6, i64 32
  %25 = load i64, ptr %24, align 32
  %26 = add i64 %25, 1
  store i64 %26, ptr %24, align 32
  store atomic i32 0, ptr %6 release, align 64
  br label %33

27:                                               ; preds = %9, %27
  %28 = phi i32 [ %31, %27 ], [ 1, %9 ]
  %29 = phi ptr [ %30, %27 ], [ %13, %9 ]
  %30 = load ptr, ptr %29, align 8
  %31 = add i32 %28, 1
  %32 = icmp eq i32 %31, %12
  br i1 %32, label %15, label %27

33:                                               ; preds = %2, %15
  ret void
}

define internal ptr @tsuzuri_small_realloc(ptr noundef %0, i64 noundef %1) local_unnamed_addr nounwind {
  %3 = icmp eq ptr %0, null
  br i1 %3, label %4, label %28

4:                                                ; preds = %2
  %5 = icmp ugt i64 %1, 512
  br i1 %5, label %6, label %8

6:                                                ; preds = %4
  %7 = tail call ptr @malloc(i64 noundef %1) nounwind
  br label %159

8:                                                ; preds = %4
  %9 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %10 = load ptr, ptr %9, align 8
  %11 = icmp eq ptr %10, null
  br i1 %11, label %26, label %12

12:                                               ; preds = %8
  %13 = icmp ne i64 %1, 0
  %14 = sext i1 %13 to i64
  %15 = add i64 %1, %14
  %16 = lshr i64 %15, 4
  %17 = and i64 %16, 4294967295
  %18 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %10, i64 0, i64 %17
  %19 = load ptr, ptr %18, align 8
  %20 = icmp eq ptr %19, null
  br i1 %20, label %26, label %21

21:                                               ; preds = %12
  %22 = load ptr, ptr %19, align 8
  store ptr %22, ptr %18, align 8
  %23 = getelementptr inbounds i8, ptr %18, i64 8
  %24 = load i32, ptr %23, align 8
  %25 = add i32 %24, -1
  store i32 %25, ptr %23, align 8
  br label %159

26:                                               ; preds = %12, %8
  %27 = tail call fastcc ptr @tsuzuri_small_alloc_slow(i64 noundef %1) cold
  br label %159

28:                                               ; preds = %2
  %29 = icmp eq i64 %1, 0
  %30 = ptrtoint ptr %0 to i64
  %31 = icmp ult ptr %0, inttoptr (i64 281474976710656 to ptr)
  br i1 %29, label %32, label %67

32:                                               ; preds = %28
  br i1 %31, label %33, label %46

33:                                               ; preds = %32
  %34 = load ptr, ptr @tsuzuri_small_shared, align 8
  %35 = lshr i64 %30, 34
  %36 = getelementptr inbounds [16384 x ptr], ptr %34, i64 0, i64 %35
  %37 = load atomic i64, ptr %36 acquire, align 8
  %38 = icmp eq i64 %37, 0
  br i1 %38, label %46, label %39

39:                                               ; preds = %33
  %40 = inttoptr i64 %37 to ptr
  %41 = lshr i64 %30, 20
  %42 = and i64 %41, 16383
  %43 = getelementptr inbounds i8, ptr %40, i64 %42
  %44 = load i8, ptr %43, align 1
  %45 = zext i8 %44 to i32
  br label %46

46:                                               ; preds = %39, %33, %32
  %47 = phi i32 [ 0, %32 ], [ %45, %39 ], [ 0, %33 ]
  %48 = icmp eq i32 %47, 0
  br i1 %48, label %49, label %50

49:                                               ; preds = %46
  tail call void @free(ptr noundef nonnull %0) nounwind
  br label %159

50:                                               ; preds = %46
  %51 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %52 = load ptr, ptr %51, align 8
  %53 = icmp eq ptr %52, null
  %54 = add i32 %47, -1
  br i1 %53, label %55, label %56

55:                                               ; preds = %50
  tail call fastcc void @tsuzuri_small_free_slow(ptr noundef nonnull %0, i32 noundef %54) cold
  br label %159

56:                                               ; preds = %50
  %57 = zext i32 %54 to i64
  %58 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %52, i64 0, i64 %57
  %59 = load ptr, ptr %58, align 8
  store ptr %59, ptr %0, align 8
  store ptr %0, ptr %58, align 8
  %60 = getelementptr inbounds i8, ptr %58, i64 8
  %61 = load i32, ptr %60, align 8
  %62 = add i32 %61, 1
  store i32 %62, ptr %60, align 8
  %63 = getelementptr inbounds i8, ptr %58, i64 12
  %64 = load i32, ptr %63, align 4
  %65 = icmp ugt i32 %62, %64
  br i1 %65, label %66, label %159

66:                                               ; preds = %56
  tail call fastcc void @tsuzuri_small_flush(ptr noundef %58, i32 noundef %54) cold
  br label %159

67:                                               ; preds = %28
  br i1 %31, label %68, label %81

68:                                               ; preds = %67
  %69 = load ptr, ptr @tsuzuri_small_shared, align 8
  %70 = lshr i64 %30, 34
  %71 = getelementptr inbounds [16384 x ptr], ptr %69, i64 0, i64 %70
  %72 = load atomic i64, ptr %71 acquire, align 8
  %73 = icmp eq i64 %72, 0
  br i1 %73, label %81, label %74

74:                                               ; preds = %68
  %75 = inttoptr i64 %72 to ptr
  %76 = lshr i64 %30, 20
  %77 = and i64 %76, 16383
  %78 = getelementptr inbounds i8, ptr %75, i64 %77
  %79 = load i8, ptr %78, align 1
  %80 = zext i8 %79 to i32
  br label %81

81:                                               ; preds = %67, %68, %74
  %82 = phi i32 [ 0, %67 ], [ %80, %74 ], [ 0, %68 ]
  %83 = icmp eq i32 %82, 0
  br i1 %83, label %84, label %86

84:                                               ; preds = %81
  %85 = tail call ptr @realloc(ptr noundef nonnull %0, i64 noundef %1) nounwind
  br label %159

86:                                               ; preds = %81
  %87 = icmp ult i64 %1, 513
  br i1 %87, label %88, label %94

88:                                               ; preds = %86
  %89 = add i64 %1, 68719476735
  %90 = lshr i64 %89, 4
  %91 = trunc i64 %90 to i32
  %92 = add i32 %82, -1
  %93 = icmp eq i32 %92, %91
  br i1 %93, label %159, label %94

94:                                               ; preds = %88, %86
  %95 = icmp ugt i64 %1, 512
  br i1 %95, label %96, label %98

96:                                               ; preds = %94
  %97 = tail call ptr @malloc(i64 noundef %1) nounwind
  br label %116

98:                                               ; preds = %94
  %99 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %100 = load ptr, ptr %99, align 8
  %101 = icmp eq ptr %100, null
  br i1 %101, label %114, label %102

102:                                              ; preds = %98
  %103 = add i64 %1, 68719476735
  %104 = lshr i64 %103, 4
  %105 = and i64 %104, 4294967295
  %106 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %100, i64 0, i64 %105
  %107 = load ptr, ptr %106, align 8
  %108 = icmp eq ptr %107, null
  br i1 %108, label %114, label %109

109:                                              ; preds = %102
  %110 = load ptr, ptr %107, align 8
  store ptr %110, ptr %106, align 8
  %111 = getelementptr inbounds i8, ptr %106, i64 8
  %112 = load i32, ptr %111, align 8
  %113 = add i32 %112, -1
  store i32 %113, ptr %111, align 8
  br label %116

114:                                              ; preds = %102, %98
  %115 = tail call fastcc ptr @tsuzuri_small_alloc_slow(i64 noundef %1) cold
  br label %116

116:                                              ; preds = %96, %109, %114
  %117 = phi ptr [ %97, %96 ], [ %115, %114 ], [ %107, %109 ]
  %118 = icmp eq ptr %117, null
  br i1 %118, label %159, label %119

119:                                              ; preds = %116
  %120 = add i32 %82, -1
  %121 = zext i32 %120 to i64
  %122 = shl i64 %121, 4
  %123 = add i64 %122, 16
  %124 = tail call i64 @llvm.umin.i64(i64 %123, i64 %1)
  tail call void @llvm.memcpy.p0.p0.i64(ptr nonnull align 1 %117, ptr nonnull align 1 %0, i64 %124, i1 false)
  br i1 %31, label %125, label %138

125:                                              ; preds = %119
  %126 = load ptr, ptr @tsuzuri_small_shared, align 8
  %127 = lshr i64 %30, 34
  %128 = getelementptr inbounds [16384 x ptr], ptr %126, i64 0, i64 %127
  %129 = load atomic i64, ptr %128 acquire, align 8
  %130 = icmp eq i64 %129, 0
  br i1 %130, label %138, label %131

131:                                              ; preds = %125
  %132 = inttoptr i64 %129 to ptr
  %133 = lshr i64 %30, 20
  %134 = and i64 %133, 16383
  %135 = getelementptr inbounds i8, ptr %132, i64 %134
  %136 = load i8, ptr %135, align 1
  %137 = zext i8 %136 to i32
  br label %138

138:                                              ; preds = %131, %125, %119
  %139 = phi i32 [ 0, %119 ], [ %137, %131 ], [ 0, %125 ]
  %140 = icmp eq i32 %139, 0
  br i1 %140, label %141, label %142

141:                                              ; preds = %138
  tail call void @free(ptr noundef nonnull %0) nounwind
  br label %159

142:                                              ; preds = %138
  %143 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  %144 = load ptr, ptr %143, align 8
  %145 = icmp eq ptr %144, null
  %146 = add i32 %139, -1
  br i1 %145, label %147, label %148

147:                                              ; preds = %142
  tail call fastcc void @tsuzuri_small_free_slow(ptr noundef nonnull %0, i32 noundef %146) cold
  br label %159

148:                                              ; preds = %142
  %149 = zext i32 %146 to i64
  %150 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %144, i64 0, i64 %149
  %151 = load ptr, ptr %150, align 8
  store ptr %151, ptr %0, align 8
  store ptr %0, ptr %150, align 8
  %152 = getelementptr inbounds i8, ptr %150, i64 8
  %153 = load i32, ptr %152, align 8
  %154 = add i32 %153, 1
  store i32 %154, ptr %152, align 8
  %155 = getelementptr inbounds i8, ptr %150, i64 12
  %156 = load i32, ptr %155, align 4
  %157 = icmp ugt i32 %154, %156
  br i1 %157, label %158, label %159

158:                                              ; preds = %148
  tail call fastcc void @tsuzuri_small_flush(ptr noundef %150, i32 noundef %146) cold
  br label %159

159:                                              ; preds = %158, %148, %147, %141, %66, %56, %55, %49, %26, %21, %6, %84, %88, %116
  %160 = phi ptr [ %85, %84 ], [ %0, %88 ], [ null, %116 ], [ %7, %6 ], [ %27, %26 ], [ %19, %21 ], [ null, %49 ], [ null, %55 ], [ null, %56 ], [ null, %66 ], [ %117, %141 ], [ %117, %147 ], [ %117, %148 ], [ %117, %158 ]
  ret ptr %160
}

declare ptr @realloc(ptr noundef, i64 noundef) local_unnamed_addr nounwind

declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly, ptr noalias readonly, i64, i1 immarg)

define weak hidden void @tsuzuri_small_stats(ptr noundef writeonly %0) local_unnamed_addr nounwind {
  %2 = load ptr, ptr @tsuzuri_small_shared, align 8
  %3 = getelementptr inbounds i8, ptr %2, i64 131136
  br label %10

4:                                                ; preds = %19
  %5 = getelementptr inbounds i8, ptr %2, i64 131072
  %6 = load atomic i64, ptr %5 acquire, align 64
  %7 = icmp eq i64 %6, 0
  br i1 %7, label %38, label %8

8:                                                ; preds = %4
  %9 = inttoptr i64 %6 to ptr
  br label %52

10:                                               ; preds = %1, %19
  %11 = phi i64 [ 0, %1 ], [ %36, %19 ]
  %12 = phi i64 [ 0, %1 ], [ %25, %19 ]
  %13 = phi i64 [ 0, %1 ], [ %31, %19 ]
  %14 = phi i64 [ 0, %1 ], [ %35, %19 ]
  %15 = getelementptr inbounds [32 x %struct.tsuzuri_small_class], ptr %3, i64 0, i64 %11
  br label %16

16:                                               ; preds = %16, %10
  %17 = atomicrmw xchg ptr %15, i32 1 acquire, align 64
  %18 = icmp eq i32 %17, 0
  br i1 %18, label %19, label %16

19:                                               ; preds = %16
  %20 = shl i64 %11, 4
  %21 = add i64 %20, 16
  %22 = getelementptr inbounds i8, ptr %15, i64 40
  %23 = load i64, ptr %22, align 8
  %24 = mul i64 %23, %21
  %25 = add i64 %24, %12
  %26 = getelementptr inbounds i8, ptr %15, i64 32
  %27 = load i64, ptr %26, align 32
  %28 = udiv i64 4096, %21
  %29 = mul i64 %27, %21
  %30 = mul i64 %29, %28
  %31 = add i64 %30, %13
  %32 = getelementptr inbounds i8, ptr %15, i64 4
  %33 = load i32, ptr %32, align 4
  %34 = zext i32 %33 to i64
  %35 = add i64 %14, %34
  store atomic i32 0, ptr %15 release, align 64
  %36 = add i64 %11, 1
  %37 = icmp eq i64 %36, 32
  br i1 %37, label %4, label %10

38:                                               ; preds = %56, %4
  %39 = phi i64 [ 0, %4 ], [ %57, %56 ]
  %40 = phi i64 [ %31, %4 ], [ %70, %56 ]
  store i64 %25, ptr %0, align 8
  %41 = getelementptr inbounds i8, ptr %0, i64 8
  store i64 %40, ptr %41, align 8
  %42 = getelementptr inbounds i8, ptr %0, i64 16
  store i64 %35, ptr %42, align 8
  %43 = getelementptr inbounds i8, ptr %0, i64 24
  store i64 %39, ptr %43, align 8
  %44 = shl i64 %35, 21
  %45 = getelementptr inbounds i8, ptr %2, i64 131080
  %46 = load atomic i64, ptr %45 monotonic, align 8
  %47 = shl i64 %46, 14
  %48 = mul i64 %39, 520
  %49 = add i64 %48, %44
  %50 = add i64 %49, %47
  %51 = getelementptr inbounds i8, ptr %0, i64 32
  store i64 %50, ptr %51, align 8
  ret void

52:                                               ; preds = %8, %56
  %53 = phi i64 [ %70, %56 ], [ %31, %8 ]
  %54 = phi ptr [ %59, %56 ], [ %9, %8 ]
  %55 = phi i64 [ %57, %56 ], [ 0, %8 ]
  br label %61

56:                                               ; preds = %61
  %57 = add i64 %55, 1
  %58 = getelementptr inbounds i8, ptr %54, i64 512
  %59 = load ptr, ptr %58, align 8
  %60 = icmp eq ptr %59, null
  br i1 %60, label %38, label %52

61:                                               ; preds = %52, %61
  %62 = phi i64 [ 0, %52 ], [ %71, %61 ]
  %63 = phi i64 [ %53, %52 ], [ %70, %61 ]
  %64 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %54, i64 0, i64 %62, i32 1
  %65 = load i32, ptr %64, align 8
  %66 = zext i32 %65 to i64
  %67 = shl i64 %62, 4
  %68 = add i64 %67, 16
  %69 = mul i64 %68, %66
  %70 = add i64 %69, %63
  %71 = add i64 %62, 1
  %72 = icmp eq i64 %71, 32
  br i1 %72, label %56, label %61
}

define internal fastcc ptr @tsuzuri_small_cache_new() unnamed_addr nounwind {
  %1 = tail call ptr @malloc(i64 noundef 520) nounwind
  %2 = icmp eq ptr %1, null
  br i1 %2, label %29, label %3

3:                                                ; preds = %0
  tail call void @llvm.memset.p0.i64(ptr noundef nonnull align 8 dereferenceable(520) %1, i8 0, i64 520, i1 false)
  br label %12

4:                                                ; preds = %12
  %5 = load ptr, ptr @tsuzuri_small_shared, align 8
  %6 = getelementptr inbounds i8, ptr %5, i64 131072
  %7 = getelementptr inbounds i8, ptr %1, i64 512
  %8 = ptrtoint ptr %1 to i64
  %9 = load i64, ptr %7, align 8
  %10 = cmpxchg weak ptr %6, i64 %9, i64 %8 release monotonic, align 64
  %11 = extractvalue { i64, i1 } %10, 1
  br i1 %11, label %27, label %22

12:                                               ; preds = %3, %12
  %13 = phi i64 [ 0, %3 ], [ %20, %12 ]
  %14 = trunc i64 %13 to i32
  %15 = shl i32 %14, 4
  %16 = add i32 %15, 16
  %17 = udiv i32 4096, %16
  %18 = shl i32 %17, 1
  %19 = getelementptr inbounds [32 x %struct.tsuzuri_small_slot], ptr %1, i64 0, i64 %13, i32 2
  store i32 %18, ptr %19, align 4
  %20 = add i64 %13, 1
  %21 = icmp eq i64 %20, 32
  br i1 %21, label %4, label %12

22:                                               ; preds = %4, %22
  %23 = phi { i64, i1 } [ %25, %22 ], [ %10, %4 ]
  %24 = extractvalue { i64, i1 } %23, 0
  store i64 %24, ptr %7, align 8
  %25 = cmpxchg weak ptr %6, i64 %24, i64 %8 release monotonic, align 64
  %26 = extractvalue { i64, i1 } %25, 1
  br i1 %26, label %27, label %22

27:                                               ; preds = %22, %4
  %28 = tail call align 8 ptr @llvm.threadlocal.address.p0(ptr align 8 @tsuzuri_small_tc)
  store ptr %1, ptr %28, align 8
  br label %29

29:                                               ; preds = %0, %27
  %30 = phi ptr [ %1, %27 ], [ null, %0 ]
  ret ptr %30
}

declare void @llvm.memset.p0.i64(ptr writeonly, i8, i64, i1 immarg)

declare i64 @llvm.umin.i64(i64, i64)
