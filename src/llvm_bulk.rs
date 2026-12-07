use super::*;

impl FunctionEmitter<'_, '_> {
    pub(super) fn string_buffer_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        let Type::Function(parameters, _) = signature else {
            unreachable!()
        };
        let result = signature.after_arguments(instance.builtin.scheme().parameters.len());
        if matches!(instance.builtin, StringCompare | Utf8StringCompare) {
            let Type::Reference(text, _) = &parameters[0] else {
                unreachable!()
            };
            let ty = self.ty(text);
            let left = self.value(format!("load {ty}, ptr %arg0"));
            let right = self.value(format!("load {ty}, ptr %arg1"));
            let order = self.value(format!(
                "call i32 @{}.compare({ty} {left}, {ty} {right})",
                &ty[1..]
            ));
            return self.value(format!("sext i32 {order} to i64"));
        }
        if instance.builtin == Utf8StringDecodeAt {
            // (offset, text): the text comes last.
            let text = self.value("load %tz.utf8string, ptr %arg1");
            let length = self.value(format!("extractvalue %tz.utf8string {text}, 1"));
            let valid = self.value(format!("icmp ult i64 %arg0, {length}"));
            self.guard(&valid, TrapKind::BoundsCheck);
            let data = self.value(format!("extractvalue %tz.utf8string {text}, 0"));
            return self.value(format!("call {{ i32, i64 }} @tz.string.decode_utf8(ptr {data}, i64 {length}, i64 %arg0, i1 false)"));
        }
        if instance.builtin == Utf8StringAsBytes {
            // The bytes of the text, lent as they are: the same pointer and length.
            let text = self.value("load %tz.utf8string, ptr %arg0");
            let data = self.value(format!("extractvalue %tz.utf8string {text}, 0"));
            let length = self.value(format!("extractvalue %tz.utf8string {text}, 1"));
            let view = self.value(format!(
                "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
            ));
            return self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"));
        }
        if instance.builtin == Utf8StringIsValid {
            let data = self.value("extractvalue %tz.array %arg0, 0");
            let length = self.value("extractvalue %tz.array %arg0, 1");
            return self.value(format!(
                "call i1 @tz.string.validate_utf8(ptr {data}, i64 {length})"
            ));
        }
        if matches!(
            instance.builtin,
            Utf8StringFromSlice | Utf8StringFromValidSlice
        ) {
            let (source, count) = if instance.builtin == Utf8StringFromSlice {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                // Invalid bytes give `None` before anything is allocated.
                self.return_none_unless_utf8(&result, &data, &length, false);
                (data, length)
            } else {
                // (first, last, text): the caller checked the character boundaries, and the range is checked here.
                let text = self.value("load %tz.utf8string, ptr %arg2");
                let length = self.value(format!("extractvalue %tz.utf8string {text}, 1"));
                // Unsigned comparisons reject a negative position as well as one past the end.
                let ordered = self.value("icmp ule i64 %arg0, %arg1");
                let inside = self.value(format!("icmp ule i64 %arg1, {length}"));
                let valid = self.value(format!("and i1 {ordered}, {inside}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value(format!("extractvalue %tz.utf8string {text}, 0"));
                let from = self.value(format!("getelementptr inbounds i8, ptr {data}, i64 %arg0"));
                let count = self.value("sub i64 %arg1, %arg0");
                (from, count)
            };
            // One block of exactly the bytes (none for an empty text), filled by one `llvm.memcpy`.
            let text = self.value(format!(
                "call %tz.utf8string @tz.utf8string.allocate(i64 {count})"
            ));
            let target = self.value(format!("extractvalue %tz.utf8string {text}, 0"));
            self.vector_copy_slots(&Type::Integer(8, false), &target, &source, &count, false);
            return if instance.builtin == Utf8StringFromSlice {
                self.integer_some(&result, &Type::Utf8String, &text)
            } else {
                text
            };
        }
        let input_type = self.ty(&parameters[0]);
        let mut input = "%arg0".to_owned();
        if instance.builtin == StringToCodeUnits && self.globals.strings == StringForm::Compact {
            // The array of units owns UTF-16 units: a Latin-1 string is widened first.
            input = self.value("call %tz.string @tz.string.to_utf16(%tz.string %arg0)");
        }
        let data = self.value(format!("extractvalue {input_type} {input}, 0"));
        let length = self.value(format!("extractvalue {input_type} {input}, 1"));
        if instance.builtin == StringFromCodeUnits {
            let valid = self.value(format!("icmp ule i64 {length}, 9007199254740991"));
            self.guard(&valid, TrapKind::AllocationSize);
            if self.globals.strings == StringForm::Compact {
                // Units that are all at most 0xFF become a Latin-1 string.
                return self.value(format!(
                    "call %tz.string @tz.string.from_units(ptr {data}, i64 {length})"
                ));
            }
        }
        if instance.builtin == Utf8StringFromBytes {
            // The validator of `is_valid` and `from_slice`; invalid bytes are freed.
            self.return_none_unless_utf8(&result, &data, &length, true);
        }
        let value_type = if instance.builtin == Utf8StringFromBytes {
            Type::Utf8String
        } else {
            result.clone()
        };
        let value = self.value(format!(
            "insertvalue {} zeroinitializer, ptr {data}, 0",
            self.ty(&value_type)
        ));
        let value = self.value(format!(
            "insertvalue {} {value}, i64 {length}, 1",
            self.ty(&value_type)
        ));
        if instance.builtin == Utf8StringFromBytes {
            self.integer_some(&result, &value_type, &value)
        } else {
            value
        }
    }

    /// D19: returns `None` (a `Maybe<utf8string>`) from the builtin unless the bytes are well-formed UTF-8, after
    /// freeing them when the builtin owns them (`Utf8String.from_bytes`); the PR05 validator, which every target and
    /// form of the runtime defines.
    fn return_none_unless_utf8(&mut self, result: &Type, data: &str, length: &str, owned: bool) {
        let valid = self.value(format!(
            "call i1 @tz.string.validate_utf8(ptr {data}, i64 {length})"
        ));
        let invalid = self.label();
        let done = self.label();
        self.branch(&valid, &done, &invalid);
        self.begin(&invalid);
        if owned {
            self.instruction(format!("call void @tz.free(ptr {data})"));
        }
        let Type::Union(id, _) = result else {
            unreachable!()
        };
        let none = self.module.unions[*id]
            .cases
            .iter()
            .position(|(name, _)| name == "None")
            .unwrap();
        let empty = self.construct_value(result, none, None);
        self.instruction(format!("ret {} {empty}", self.ty(result)));
        self.begin(&done);
    }

    /// NC11: the storage of numeric elements as bytes (`TensorCodec.__to_bytes`) and back
    /// (`TensorCodec.__of_bytes`), each one `llvm.memcpy` in the byte order of the target, and the shared slice
    /// of a read-only mapping (`TensorIO.__mmap_slice`), which allocates and copies nothing.
    pub(super) fn tensor_storage_builtin(&mut self, instance: &BuiltinInstance) -> String {
        let byte = Type::Integer(8, false);
        match instance.builtin {
            Builtin::TensorCodecToBytes => {
                let element = &instance.types[0];
                let source = self.value("extractvalue %tz.array %arg0, 0");
                let count = self.value("extractvalue %tz.array %arg0, 1");
                let bytes = self.allocation_size(&self.ty(element), &count);
                let (array, data) = self.allocate_array(&byte, &bytes);
                self.vector_copy_slots(&byte, &data, &source, &bytes, false);
                array
            }
            Builtin::TensorCodecOfBytes => {
                let element = &instance.types[0];
                let source = self.value("extractvalue %tz.array %arg2, 0");
                let length = self.value("extractvalue %tz.array %arg2, 1");
                // Unsigned comparisons reject a negative offset or count as well as a range past the end.
                let inside = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&inside, TrapKind::BoundsCheck);
                let bytes = self.allocation_size(&self.ty(element), "%arg1");
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let fits = self.value(format!("icmp ule i64 {bytes}, {rest}"));
                self.guard(&fits, TrapKind::BoundsCheck);
                let (array, data) = self.allocate_array(element, "%arg1");
                let from = self.value(format!(
                    "getelementptr inbounds i8, ptr {source}, i64 %arg0"
                ));
                self.vector_copy_slots(&byte, &data, &from, &bytes, false);
                array
            }
            _ => {
                let data = self.value("inttoptr i64 %arg0 to ptr");
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 %arg1, 1"))
            }
        }
    }

    pub(super) fn make_vector(&mut self, data: &str, length: &str, capacity: &str) -> String {
        let value = self.value(format!(
            "insertvalue %tz.vec zeroinitializer, ptr {data}, 0"
        ));
        let value = self.value(format!("insertvalue %tz.vec {value}, i64 {length}, 1"));
        self.value(format!("insertvalue %tz.vec {value}, i64 {capacity}, 2"))
    }

    fn vector_buffer(&mut self, element: &Type, capacity: &str) -> String {
        let size = self.allocation_size(&self.ty(element), capacity);
        let zero = self.value(format!("icmp eq i64 {capacity}, 0"));
        let empty = self.label();
        let allocate = self.label();
        let done = self.label();
        self.branch(&zero, &empty, &allocate);
        self.begin(&empty);
        self.jump(&done);
        self.begin(&allocate);
        let pointer = self.value(format!("call ptr @tz.alloc(i64 {size})"));
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi ptr [ null, %{empty} ], [ {pointer}, %{allocate} ]"
        ))
    }

    /// A copy of the vector with the capacity of `source`: the implicit copy that a closure environment makes of a vector
    /// it captured, which has to behave as the original does, spare capacity included.
    pub(super) fn clone_vector(&mut self, element: &Type, source: &str) -> String {
        self.copy_vector(element, source, false)
    }

    /// A copy of the vector whose capacity is its length, as `new List<T>(list)` of .NET makes one: `Vec.clone`.
    fn clone_vector_exactly(&mut self, element: &Type, source: &str) -> String {
        self.copy_vector(element, source, true)
    }

    fn copy_vector(&mut self, element: &Type, source: &str, exactly: bool) -> String {
        let data = self.value(format!("extractvalue %tz.vec {source}, 0"));
        let length = self.value(format!("extractvalue %tz.vec {source}, 1"));
        let capacity = if exactly {
            length.clone()
        } else {
            self.value(format!("extractvalue %tz.vec {source}, 2"))
        };
        let output = self.vector_buffer(element, &capacity);
        self.clone_slots(element, &output, &data, &length);
        self.make_vector(&output, &length, &capacity)
    }

    /// Whether an element of `element` is plain bytes (C13, PR12): it owns nothing and holds no loan, so its copy is
    /// the same bytes and an overwritten element drops nothing.
    pub(super) fn plain_element(&self, element: &Type) -> bool {
        let types = self.module.types();
        !element.needs_drop(&types) && !element.carries_loans(&types)
    }

    /// Copies `count` elements of `element` from `source` into the fresh slots from `target` (PR12): a plain element
    /// as bytes with `llvm.memcpy`, any other element by cloning it in a loop. The two ranges do not overlap.
    pub(super) fn clone_slots(&mut self, element: &Type, target: &str, source: &str, count: &str) {
        if self.plain_element(element) {
            return self.vector_copy_slots(element, target, source, count, false);
        }
        self.array_loop(count, |emitter, index| {
            let from = emitter.element_pointer(element, source, index);
            let value = emitter.value(format!("load {}, ptr {from}", emitter.ty(element)));
            let copy = emitter.clone_value(element, &value);
            let to = emitter.element_pointer(element, target, index);
            emitter.instruction(format!("store {} {copy}, ptr {to}", emitter.ty(element)));
        });
    }

    pub(super) fn vector_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        use Builtin::*;
        let element = &instance.types[0];
        match instance.builtin {
            VecEmpty => "zeroinitializer".into(),
            VecWithCapacity => {
                let data = self.vector_buffer(element, "%arg0");
                self.make_vector(&data, "0", "%arg0")
            }
            VecLength | VecCapacity | VecIsEmpty => {
                let value = self.value("load %tz.vec, ptr %arg0");
                let part = if instance.builtin == VecCapacity {
                    2
                } else {
                    1
                };
                let size = self.value(format!("extractvalue %tz.vec {value}, {part}"));
                if instance.builtin == VecLength {
                    self.assume_length(&size);
                }
                if instance.builtin == VecIsEmpty {
                    self.value(format!("icmp eq i64 {size}, 0"))
                } else {
                    size
                }
            }
            VecClone => {
                let value = self.value("load %tz.vec, ptr %arg0");
                self.clone_vector_exactly(element, &value)
            }
            VecReserve => self.reserve_vector(element, "%arg1", "%arg0"),
            VecPush | VecPushMut => {
                let vector = if instance.builtin == VecPushMut {
                    self.value("load %tz.vec, ptr %arg1")
                } else {
                    "%arg1".into()
                };
                let value = self.reserve_vector(element, &vector, "1");
                let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let pointer = self.element_pointer(element, &data, &length);
                self.instruction(format!("store {} %arg0, ptr {pointer}", self.ty(element)));
                let length = self.value(format!("add i64 {length}, 1"));
                let result = self.value(format!("insertvalue %tz.vec {value}, i64 {length}, 1"));
                if instance.builtin == VecPushMut {
                    self.instruction(format!("store %tz.vec {result}, ptr %arg1"));
                    "0".into()
                } else {
                    result
                }
            }
            VecToArray => {
                let data = self.value("extractvalue %tz.vec %arg0, 0");
                let length = self.value("extractvalue %tz.vec %arg0, 1");
                let value = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {value}, i64 {length}, 1"))
            }
            VecOfArray => {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let nonempty = self.label();
                let done = self.label();
                self.branch(&zero, &empty, &nonempty);
                self.begin(&empty);
                self.instruction(format!("call void @tz.free(ptr {data})"));
                self.jump(&done);
                self.begin(&nonempty);
                let value = self.make_vector(&data, &length, &length);
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.vec [ zeroinitializer, %{empty} ], [ {value}, %{nonempty} ]"
                ))
            }
            VecSet | VecSwap | VecAt | VecGet => {
                // The index (and for `Swap` the second index, for `Set` the item) come first, the vector last.
                let value = match instance.builtin {
                    VecAt | VecGet => self.value("load %tz.vec, ptr %arg1"),
                    _ => "%arg2".into(),
                };
                let vector = Type::Vec(Box::new(element.clone()));
                let result_type =
                    signature.after_arguments(instance.builtin.scheme().parameters.len());
                if instance.builtin == VecGet {
                    let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                    let invalid = self.value(format!("icmp uge i64 %arg0, {length}"));
                    self.integer_none_on(&result_type, &invalid);
                }
                let pointer = self.checked_element_pointer(&vector, &value, "%arg0");
                if instance.builtin == VecAt {
                    return self.borrowed_element(element, &pointer);
                }
                let previous = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                match instance.builtin {
                    VecGet => {
                        let cloned = self.clone_value(element, &previous);
                        self.integer_some(&result_type, element, &cloned)
                    }
                    VecSet => {
                        self.drop_value(element, &previous);
                        self.instruction(format!(
                            "store {} %arg1, ptr {pointer}",
                            self.ty(element)
                        ));
                        value
                    }
                    VecSwap => {
                        let other = self.checked_element_pointer(&vector, &value, "%arg1");
                        let second = self.value(format!("load {}, ptr {other}", self.ty(element)));
                        self.instruction(format!(
                            "store {} {second}, ptr {pointer}",
                            self.ty(element)
                        ));
                        self.instruction(format!(
                            "store {} {previous}, ptr {other}",
                            self.ty(element)
                        ));
                        value
                    }
                    _ => unreachable!(),
                }
            }
            VecTruncate | VecClear => {
                let (requested, vector) = if instance.builtin == VecClear {
                    ("0", "%arg0")
                } else {
                    ("%arg0", "%arg1")
                };
                let valid = self.value(format!("icmp sge i64 {requested}, 0"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let data = self.value(format!("extractvalue %tz.vec {vector}, 0"));
                let length = self.value(format!("extractvalue %tz.vec {vector}, 1"));
                let shorter = self.value(format!("icmp ult i64 {requested}, {length}"));
                let next_length = self.value(format!(
                    "select i1 {shorter}, i64 {requested}, i64 {length}"
                ));
                let count = self.value(format!("sub i64 {length}, {next_length}"));
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count, |emitter, index| {
                        let index = emitter.value(format!("add i64 {next_length}, {index}"));
                        let pointer = emitter.element_pointer(element, &data, &index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.drop_value(element, &value);
                        emitter.instruction(format!(
                            "store {} zeroinitializer, ptr {pointer}",
                            emitter.ty(element)
                        ));
                    });
                }
                self.value(format!(
                    "insertvalue %tz.vec {vector}, i64 {next_length}, 1"
                ))
            }
            // An exclusive or a shared slice of the initialized elements: the same pointer and length.
            VecView | VecAsSlice => {
                let value = self.value("load %tz.vec, ptr %arg0");
                let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let view = self.value(format!(
                    "insertvalue %tz.array zeroinitializer, ptr {data}, 0"
                ));
                self.value(format!("insertvalue %tz.array {view}, i64 {length}, 1"))
            }
            // The element's slot itself: a `ref mut` is a pointer whatever the element type.
            VecAtMut => {
                let value = self.value("load %tz.vec, ptr %arg1");
                let vector = Type::Vec(Box::new(element.clone()));
                self.checked_element_pointer(&vector, &value, "%arg0")
            }
            VecExtendFromWithin => {
                // (start, count, vector): one check that [start, start + count) lies inside the elements, before
                // anything changes. Unsigned, so a negative start or count fails too, and the sum is never formed.
                let value = self.value("load %tz.vec, ptr %arg2");
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                let starts = self.value(format!("icmp ule i64 %arg0, {length}"));
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let fits = self.value(format!("icmp ule i64 %arg1, {rest}"));
                let valid = self.value(format!("and i1 {starts}, {fits}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                // `count <= length`; a sum past `i64::MAX` exceeds every capacity, and the growth traps on it.
                let next_length = self.value(format!("add i64 {length}, %arg1"));
                let grown = self.grow_vector(element, &value, &next_length);
                // Both ends come from the buffer after the growth, which may have moved it. The source
                // [start, start + count) and the target [length, length + count) never overlap.
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let source = self.element_pointer(element, &data, "%arg0");
                let slot = self.element_pointer(element, &data, &length);
                if element.needs_drop(&self.module.types()) {
                    self.clone_slots(element, &slot, &source, "%arg1");
                } else {
                    self.vector_copy_slots(element, &slot, &source, "%arg1", false);
                }
                let result =
                    self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
                self.instruction(format!("store %tz.vec {result}, ptr %arg2"));
                "0".into()
            }
            VecExtendSlice | VecInsertSlice => {
                // The slice comes before the vector, and the index of `__insert_slice` before both.
                let (index, items, target) = if instance.builtin == VecInsertSlice {
                    (Some("%arg0"), "%arg1", "%arg2")
                } else {
                    (None, "%arg0", "%arg1")
                };
                let value = self.value(format!("load %tz.vec, ptr {target}"));
                let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
                if let Some(index) = index {
                    let valid = self.value(format!("icmp ule i64 {index}, {length}"));
                    self.guard(&valid, TrapKind::BoundsCheck);
                }
                let source = self.value(format!("extractvalue %tz.array {items}, 0"));
                let count = self.value(format!("extractvalue %tz.array {items}, 1"));
                let room = self.value(format!("sub i64 9223372036854775807, {length}"));
                let fits = self.value(format!("icmp ule i64 {count}, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_length = self.value(format!("add i64 {length}, {count}"));
                let grown = self.grow_vector(element, &value, &next_length);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let at = index.map_or_else(|| length.clone(), str::to_owned);
                let slot = self.element_pointer(element, &data, &at);
                if let Some(index) = index {
                    let above = self.value(format!("add i64 {index}, {count}"));
                    let moved = self.element_pointer(element, &data, &above);
                    let tail = self.value(format!("sub i64 {length}, {index}"));
                    self.vector_copy_slots(element, &moved, &slot, &tail, true);
                }
                // The borrow check keeps the slice out of the vector, so the two never overlap.
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&count, |emitter, offset| {
                        let from = emitter.element_pointer(element, &source, offset);
                        let item =
                            emitter.value(format!("load {}, ptr {from}", emitter.ty(element)));
                        let copy = emitter.clone_value(element, &item);
                        let position = emitter.value(format!("add i64 {at}, {offset}"));
                        let to = emitter.element_pointer(element, &data, &position);
                        emitter
                            .instruction(format!("store {} {copy}, ptr {to}", emitter.ty(element)));
                    });
                } else {
                    self.vector_copy_slots(element, &slot, &source, &count, false);
                }
                let result =
                    self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"));
                self.instruction(format!("store %tz.vec {result}, ptr {target}"));
                "0".into()
            }
            VecSetCapacity => {
                let length = self.value("extractvalue %tz.vec %arg1, 1");
                let capacity = self.value("extractvalue %tz.vec %arg1, 2");
                let valid = self.value(format!("icmp sge i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let same = self.value(format!("icmp eq i64 %arg0, {capacity}"));
                let unchanged = self.label();
                let resize = self.label();
                let done = self.label();
                self.branch(&same, &unchanged, &resize);
                self.begin(&unchanged);
                self.jump(&done);
                self.begin(&resize);
                let data = self.value("extractvalue %tz.vec %arg1, 0");
                let old_size = self.allocation_size(&self.ty(element), &capacity);
                let new_size = self.allocation_size(&self.ty(element), "%arg0");
                let data = self.value(format!(
                    "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
                ));
                let resized = self.make_vector(&data, &length, "%arg0");
                let resized_block = self.block.clone();
                self.jump(&done);
                self.begin(&done);
                self.value(format!(
                    "phi %tz.vec [ %arg1, %{unchanged} ], [ {resized}, %{resized_block} ]"
                ))
            }
            VecInsert => {
                let length = self.value("extractvalue %tz.vec %arg2, 1");
                let valid = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let room = self.value(format!("icmp ult i64 {length}, 9223372036854775807"));
                self.guard(&room, TrapKind::AllocationSize);
                let required = self.value(format!("add i64 {length}, 1"));
                let grown = self.grow_vector(element, "%arg2", &required);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let slot = self.element_pointer(element, &data, "%arg0");
                let above = self.value("add i64 %arg0, 1");
                let target = self.element_pointer(element, &data, &above);
                let tail = self.value(format!("sub i64 {length}, %arg0"));
                self.vector_copy_slots(element, &target, &slot, &tail, true);
                self.instruction(format!("store {} %arg1, ptr {slot}", self.ty(element)));
                self.value(format!("insertvalue %tz.vec {grown}, i64 {required}, 1"))
            }
            VecSplice => {
                let length = self.value("extractvalue %tz.vec %arg3, 1");
                let valid = self.value(format!("icmp ule i64 %arg0, {length}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let rest = self.value(format!("sub i64 {length}, %arg0"));
                let valid = self.value(format!("icmp ule i64 %arg1, {rest}"));
                self.guard(&valid, TrapKind::BoundsCheck);
                let items = self.value("extractvalue %tz.array %arg2, 0");
                let count = self.value("extractvalue %tz.array %arg2, 1");
                let kept = self.value(format!("sub i64 {length}, %arg1"));
                let room = self.value(format!("sub i64 9223372036854775807, {kept}"));
                let fits = self.value(format!("icmp ule i64 {count}, {room}"));
                self.guard(&fits, TrapKind::AllocationSize);
                let next_length = self.value(format!("add i64 {kept}, {count}"));
                if element.needs_drop(&self.module.types()) {
                    let data = self.value("extractvalue %tz.vec %arg3, 0");
                    self.array_loop("%arg1", |emitter, index| {
                        let index = emitter.value(format!("add i64 %arg0, {index}"));
                        let pointer = emitter.element_pointer(element, &data, &index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        emitter.drop_value(element, &value);
                    });
                }
                let grown = self.grow_vector(element, "%arg3", &next_length);
                let data = self.value(format!("extractvalue %tz.vec {grown}, 0"));
                let from = self.value("add i64 %arg0, %arg1");
                let source = self.element_pointer(element, &data, &from);
                let to = self.value(format!("add i64 %arg0, {count}"));
                let target = self.element_pointer(element, &data, &to);
                let tail = self.value(format!("sub i64 {rest}, %arg1"));
                self.vector_copy_slots(element, &target, &source, &tail, true);
                let slot = self.element_pointer(element, &data, "%arg0");
                self.vector_copy_slots(element, &slot, &items, &count, false);
                self.instruction(format!("call void @tz.free(ptr {items})"));
                self.value(format!("insertvalue %tz.vec {grown}, i64 {next_length}, 1"))
            }
            VecPop => {
                let result = signature.after_arguments(1);
                let Type::Tuple(fields) = &result else {
                    unreachable!()
                };
                let option = &fields[1];
                let length = self.value("extractvalue %tz.vec %arg0, 1");
                let zero = self.value(format!("icmp eq i64 {length}, 0"));
                let empty = self.label();
                let populated = self.label();
                self.branch(&zero, &empty, &populated);
                self.begin(&empty);
                let Type::Union(id, _) = option else {
                    unreachable!()
                };
                let none = self.module.unions[*id]
                    .cases
                    .iter()
                    .position(|(name, _)| name == "None")
                    .unwrap();
                let none = self.construct_value(option, none, None);
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec %arg0, 0",
                    self.ty(&result)
                ));
                let tuple = self.value(format!(
                    "insertvalue {} {tuple}, {} {none}, 1",
                    self.ty(&result),
                    self.ty(option)
                ));
                self.instruction(format!("ret {} {tuple}", self.ty(&result)));
                self.begin(&populated);
                let index = self.value(format!("sub i64 {length}, 1"));
                let data = self.value("extractvalue %tz.vec %arg0, 0");
                let pointer = self.element_pointer(element, &data, &index);
                let value = self.value(format!("load {}, ptr {pointer}", self.ty(element)));
                self.instruction(format!(
                    "store {} zeroinitializer, ptr {pointer}",
                    self.ty(element)
                ));
                let option_value = self.integer_some(option, element, &value);
                let vector = self.value(format!("insertvalue %tz.vec %arg0, i64 {index}, 1"));
                let tuple = self.value(format!(
                    "insertvalue {} zeroinitializer, %tz.vec {vector}, 0",
                    self.ty(&result)
                ));
                self.value(format!(
                    "insertvalue {} {tuple}, {} {option_value}, 1",
                    self.ty(&result),
                    self.ty(option)
                ))
            }
            _ => unreachable!("vector builtins only"),
        }
    }

    fn reserve_vector(&mut self, element: &Type, value: &str, additional: &str) -> String {
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let available = self.value(format!("sub i64 9223372036854775807, {length}"));
        let valid = self.value(format!("icmp ule i64 {additional}, {available}"));
        self.guard(&valid, TrapKind::AllocationSize);
        let required = self.value(format!("add i64 {length}, {additional}"));
        let enough = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let unchanged = self.label();
        let grow = self.label();
        let test = self.label();
        let double = self.label();
        let resize = self.label();
        let done = self.label();
        self.branch(&enough, &unchanged, &grow);
        self.begin(&unchanged);
        self.jump(&done);
        self.begin(&grow);
        let empty = self.value(format!("icmp eq i64 {capacity}, 0"));
        let initial = self.value(format!("select i1 {empty}, i64 4, i64 {capacity}"));
        let slot = self.spill(&Type::I64, &initial);
        self.jump(&test);
        self.begin(&test);
        let next_capacity = self.value(format!("load i64, ptr {slot}"));
        let enough = self.value(format!("icmp uge i64 {next_capacity}, {required}"));
        self.branch(&enough, &resize, &double);
        self.begin(&double);
        let fits = self.value(format!("icmp ule i64 {next_capacity}, 4611686018427387903"));
        self.guard(&fits, TrapKind::AllocationSize);
        let doubled = self.value(format!("mul i64 {next_capacity}, 2"));
        self.instruction(format!("store i64 {doubled}, ptr {slot}"));
        self.jump(&test);
        self.begin(&resize);
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let old_size = self.allocation_size(&self.ty(element), &capacity);
        let new_size = self.allocation_size(&self.ty(element), &next_capacity);
        let data = self.value(format!(
            "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
        ));
        let resized = self.make_vector(&data, &length, &next_capacity);
        let resized_block = self.block.clone();
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi %tz.vec [ {value}, %{unchanged} ], [ {resized}, %{resized_block} ]"
        ))
    }

    /// Grows the buffer of the vector `value` to hold at least `required` elements by the rule of .NET's `List<T>`:
    /// twice the capacity (4 for an empty vector), or `required` when that is more. The length stays.
    fn grow_vector(&mut self, element: &Type, value: &str, required: &str) -> String {
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let enough = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let unchanged = self.label();
        let grow = self.label();
        let done = self.label();
        self.branch(&enough, &unchanged, &grow);
        self.begin(&unchanged);
        self.jump(&done);
        self.begin(&grow);
        let resized = self.reallocate_vector(element, value, &length, &capacity, required);
        let resized_block = self.block.clone();
        self.jump(&done);
        self.begin(&done);
        self.value(format!(
            "phi %tz.vec [ {value}, %{unchanged} ], [ {resized}, %{resized_block} ]"
        ))
    }

    /// The vector `value`, of `length` and `capacity`, in a buffer of the next capacity for `required` elements, which
    /// is more than `capacity`: twice the capacity (4 for an empty vector), or `required` when that is more. A
    /// `required` past `i64::MAX` is more as an unsigned number and fails the size check of the allocation.
    fn reallocate_vector(
        &mut self,
        element: &Type,
        value: &str,
        length: &str,
        capacity: &str,
        required: &str,
    ) -> String {
        let empty = self.value(format!("icmp eq i64 {capacity}, 0"));
        let doubled = self.value(format!("mul i64 {capacity}, 2"));
        let next = self.value(format!("select i1 {empty}, i64 4, i64 {doubled}"));
        let doubles = self.value(format!("icmp ule i64 {capacity}, 4611686018427387903"));
        let next = self.value(format!("select i1 {doubles}, i64 {next}, i64 {required}"));
        let larger = self.value(format!("icmp ugt i64 {required}, {next}"));
        let next_capacity = self.value(format!("select i1 {larger}, i64 {required}, i64 {next}"));
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let old_size = self.allocation_size(&self.ty(element), capacity);
        let new_size = self.allocation_size(&self.ty(element), &next_capacity);
        let data = self.value(format!(
            "call ptr @tz.realloc(ptr {data}, i64 {old_size}, i64 {new_size})"
        ));
        self.make_vector(&data, length, &next_capacity)
    }

    /// `Bytes.push_*` (C16): appends the `W` bytes of the word to the `Vec<ubyte>` in place. With room for them
    /// (`length + W <= capacity`, which `Vec.with_capacity` of the final size gives every push) this is one
    /// comparison, one unaligned store of the word and one store of the length; only otherwise does the buffer grow
    /// first, by the rule of `Vec.extend_slice`. A length past `i64::MAX` exceeds every capacity, and the growth traps
    /// on it. As for `Bytes.store_*`, every target is little-endian, so only a big-endian word goes through
    /// `llvm.bswap`.
    pub(super) fn bytes_push(&mut self, builtin: Builtin) -> String {
        let (bits, big_endian) = builtin.bytes_push().expect("a Bytes push builtin");
        let value = self.value("load %tz.vec, ptr %arg1");
        let data = self.value(format!("extractvalue %tz.vec {value}, 0"));
        let length = self.value(format!("extractvalue %tz.vec {value}, 1"));
        let capacity = self.value(format!("extractvalue %tz.vec {value}, 2"));
        let required = self.value(format!("add i64 {length}, {}", bits / 8));
        let room = self.value(format!("icmp ule i64 {required}, {capacity}"));
        let ready = self.block.clone();
        let grow = self.label();
        let append = self.label();
        self.branch(&room, &append, &grow);
        self.begin(&grow);
        let byte = Type::Integer(8, false);
        let grown = self.reallocate_vector(&byte, &value, &length, &capacity, &required);
        self.instruction(format!("store %tz.vec {grown}, ptr %arg1"));
        let moved = self.value(format!("extractvalue %tz.vec {grown}, 0"));
        let grown_block = self.block.clone();
        self.jump(&append);
        self.begin(&append);
        let buffer = self.value(format!(
            "phi ptr [ {data}, %{ready} ], [ {moved}, %{grown_block} ]"
        ));
        let slot = self.value(format!(
            "getelementptr inbounds i8, ptr {buffer}, i64 {length}"
        ));
        let ty = format!("i{bits}");
        let word = if big_endian {
            let swap = format!("@llvm.bswap.{ty}");
            self.intrinsics.insert(format!("declare {ty} {swap}({ty})"));
            self.value(format!("call {ty} {swap}({ty} %arg0)"))
        } else {
            "%arg0".to_owned()
        };
        self.instruction(format!("store {ty} {word}, ptr {slot}, align 1"));
        let field = self.value("getelementptr inbounds %tz.vec, ptr %arg1, i32 0, i32 1");
        self.instruction(format!("store i64 {required}, ptr {field}"));
        "0".into()
    }

    /// Copies `count` slots of `element` from `source` to `target` as bytes: with `llvm.memmove` when the two may
    /// overlap, else with `llvm.memcpy`. Nothing is read or written for no bytes, so the pointers may be null then.
    pub(super) fn vector_copy_slots(
        &mut self,
        element: &Type,
        target: &str,
        source: &str,
        count: &str,
        overlapping: bool,
    ) {
        let ty = self.ty(element);
        let bytes = self.value(format!(
            "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
        ));
        let some = self.value(format!("icmp ne i64 {bytes}, 0"));
        let copy = self.label();
        let done = self.label();
        self.branch(&some, &copy, &done);
        self.begin(&copy);
        // The buffers exist, so the byte count fits the pointer width of a 32-bit target.
        let (width, bytes) = if self.globals.wasm && !self.globals.memory64 {
            ("i32", self.value(format!("trunc i64 {bytes} to i32")))
        } else {
            ("i64", bytes)
        };
        if overlapping {
            self.intrinsics.insert(format!(
                "declare void @llvm.memmove.p0.p0.{width}(ptr writeonly, ptr readonly, {width}, i1 immarg)"
            ));
            self.instruction(format!(
                "call void @llvm.memmove.p0.p0.{width}(ptr {target}, ptr {source}, {width} {bytes}, i1 false)"
            ));
        } else {
            self.intrinsics.insert(format!(
                "declare void @llvm.memcpy.p0.p0.{width}(ptr noalias writeonly, ptr noalias readonly, {width}, i1 immarg)"
            ));
            self.instruction(format!(
                "call void @llvm.memcpy.p0.p0.{width}(ptr {target}, ptr {source}, {width} {bytes}, i1 false)"
            ));
        }
        self.jump(&done);
        self.begin(&done);
    }

    /// Stores `value` into `count` slots of `element` from `target` (C13): with `llvm.memset` when every byte of
    /// the slots is the same (a one-byte element, or a number whose bits are all zero), else with a store loop.
    /// `element` owns nothing, so no old slot needs a drop.
    pub(super) fn fill_slots(&mut self, element: &Type, target: &str, value: &str, count: &str) {
        let ty = self.ty(element);
        let stores = |emitter: &mut Self| {
            emitter.array_loop(count, |emitter, index| {
                let slot = emitter.element_pointer(element, target, index);
                emitter.instruction(format!("store {ty} {value}, ptr {slot}"));
            });
        };
        // The bits of a float compare with zero, so -0.0 and NaN keep their stores.
        let bits = match ty.as_str() {
            "i8" => {
                self.memset_bytes(target, value, count);
                return;
            }
            "i16" | "i32" | "i64" | "i128" => value.to_owned(),
            "float" => self.value(format!("bitcast float {value} to i32")),
            "double" => self.value(format!("bitcast double {value} to i64")),
            _ => return stores(self),
        };
        let width = match ty.as_str() {
            "float" => "i32",
            "double" => "i64",
            integer => integer,
        };
        let zero = self.value(format!("icmp eq {width} {bits}, 0"));
        let clear = self.label();
        let store = self.label();
        let done = self.label();
        self.branch(&zero, &clear, &store);
        self.begin(&clear);
        let bytes = self.value(format!(
            "mul i64 {count}, ptrtoint (ptr getelementptr ({ty}, ptr null, i32 1) to i64)"
        ));
        self.memset_bytes(target, "0", &bytes);
        self.jump(&done);
        self.begin(&store);
        stores(self);
        self.jump(&done);
        self.begin(&done);
    }

    /// `llvm.memset` of `bytes` (an `i64` that fits the target's pointer width, as the size of memory that exists
    /// does) bytes from `target` to `byte`, an `i8`.
    pub(super) fn memset_bytes(&mut self, target: &str, byte: &str, bytes: &str) {
        let (width, bytes) = if self.globals.wasm && !self.globals.memory64 {
            ("i32", self.value(format!("trunc i64 {bytes} to i32")))
        } else {
            ("i64", bytes.to_owned())
        };
        self.intrinsics.insert(format!(
            "declare void @llvm.memset.p0.{width}(ptr writeonly, i8, {width}, i1 immarg)"
        ));
        self.instruction(format!(
            "call void @llvm.memset.p0.{width}(ptr {target}, i8 {byte}, {width} {bytes}, i1 false)"
        ));
    }

    /// The bulk paths of the std `Array.blit`, `fill` and `copy_within` (C13). Both ranges are checked first
    /// (`BoundsCheck`): `copy_within` has no other check, and the path stays inside the arrays whatever its caller
    /// checked before (`blit` and `fill` assert first, so the check never fails for them). An element type that
    /// owns nothing and holds no loan is plain bytes: its copy is the same bytes and an overwritten element drops
    /// nothing, so the elements move with `llvm.memcpy`, `llvm.memmove` or `fill_slots` and the result is true. Any
    /// other element type writes nothing and returns false: the std function then clones and drops element by
    /// element, and the borrow check follows the loans through that loop's `Array.write` (A31).
    pub(super) fn array_bulk_write(&mut self, builtin: Builtin, element: &Type) -> String {
        // (source index, target index, count, source, slice), (start, count, value, slice) or (source index,
        // target index, count, slice).
        let (start, count, view) = match builtin {
            Builtin::ArrayBlit => ("%arg1", "%arg2", "%arg4"),
            Builtin::ArrayFill => ("%arg0", "%arg1", "%arg3"),
            _ => ("%arg1", "%arg2", "%arg3"),
        };
        let source = match builtin {
            Builtin::ArrayBlit => Some("%arg3"),
            Builtin::ArrayCopyWithin => Some(view),
            _ => None,
        };
        // `count <= length` and `start <= length - count` as unsigned numbers: both are non-negative and the range
        // ends inside, and the subtraction cannot wrap once `count <= length`.
        let inside = |emitter: &mut Self, start: &str, array: &str| {
            let length = emitter.value(format!("extractvalue %tz.array {array}, 1"));
            let fits = emitter.value(format!("icmp ule i64 {count}, {length}"));
            let room = emitter.value(format!("sub i64 {length}, {count}"));
            let from = emitter.value(format!("icmp ule i64 {start}, {room}"));
            emitter.value(format!("and i1 {fits}, {from}"))
        };
        let mut valid = inside(self, start, view);
        if let Some(array) = source {
            let read = inside(self, "%arg0", array);
            valid = self.value(format!("and i1 {valid}, {read}"));
        }
        self.guard(&valid, TrapKind::BoundsCheck);
        if !self.plain_element(element) {
            return "false".to_owned();
        }
        let data = self.value(format!("extractvalue %tz.array {view}, 0"));
        let target = self.element_pointer(element, &data, start);
        match source {
            Some(array) => {
                let data = self.value(format!("extractvalue %tz.array {array}, 0"));
                let from = self.element_pointer(element, &data, "%arg0");
                self.vector_copy_slots(
                    element,
                    &target,
                    &from,
                    count,
                    builtin == Builtin::ArrayCopyWithin,
                );
            }
            None => {
                let value = self.value(format!("load {}, ptr %arg2", self.ty(element)));
                self.fill_slots(element, &target, &value, count);
            }
        }
        "true".to_owned()
    }

    pub(super) fn borrowed_element(&mut self, element: &Type, pointer: &str) -> String {
        if matches!(element, Type::Array(_)) {
            self.value(format!("load %tz.array, ptr {pointer}"))
        } else {
            pointer.to_owned()
        }
    }

    pub(super) fn bulk_collection_builtin(
        &mut self,
        instance: &BuiltinInstance,
        signature: &Type,
    ) -> String {
        let Type::Function(parameters, _) = signature else {
            unreachable!()
        };
        // The instance types follow the order in which the scheme first names its variables, and
        // `List.foldr` names its state before the element, so its element comes from the list.
        let element = match (instance.builtin, parameters.get(2)) {
            (Builtin::ListFoldRef, Some(Type::Reference(list, false))) => match list.as_ref() {
                Type::List(element) => element.as_ref(),
                _ => unreachable!("List.foldr reads a borrowed list"),
            },
            _ => &instance.types[0],
        };
        match instance.builtin {
            Builtin::ArrayConcat => {
                let rows = self.value("extractvalue %tz.array %arg0, 0");
                let count = self.value("extractvalue %tz.array %arg0, 1");
                let total = self.spill(&Type::I64, "0");
                self.array_loop(&count, |emitter, index| {
                    let pointer = emitter.element_pointer(
                        &Type::Array(Box::new(element.clone())),
                        &rows,
                        index,
                    );
                    let row = emitter.value(format!("load %tz.array, ptr {pointer}"));
                    let length = emitter.value(format!("extractvalue %tz.array {row}, 1"));
                    let before = emitter.value(format!("load i64, ptr {total}"));
                    let available = emitter.value(format!("sub i64 9223372036854775807, {before}"));
                    let valid = emitter.value(format!("icmp ule i64 {length}, {available}"));
                    emitter.guard(&valid, TrapKind::AllocationSize);
                    let after = emitter.value(format!("add i64 {before}, {length}"));
                    emitter.instruction(format!("store i64 {after}, ptr {total}"));
                });
                let length = self.value(format!("load i64, ptr {total}"));
                let (result, output) = self.allocate_array(element, &length);
                let offset = self.spill(&Type::I64, "0");
                self.array_loop(&count, |emitter, index| {
                    let pointer = emitter.element_pointer(
                        &Type::Array(Box::new(element.clone())),
                        &rows,
                        index,
                    );
                    let row = emitter.value(format!("load %tz.array, ptr {pointer}"));
                    let data = emitter.value(format!("extractvalue %tz.array {row}, 0"));
                    let length = emitter.value(format!("extractvalue %tz.array {row}, 1"));
                    let start = emitter.value(format!("load i64, ptr {offset}"));
                    let target = emitter.element_pointer(element, &output, &start);
                    emitter.clone_slots(element, &target, &data, &length);
                    let next = emitter.value(format!("add i64 {start}, {length}"));
                    emitter.instruction(format!("store i64 {next}, ptr {offset}"));
                });
                result
            }
            // PR12: the std `Array.append` asserts first that the total length is an `i64`.
            Builtin::ArrayAppend => {
                let (left, right) = ("%arg0", "%arg1");
                let left_data = self.value(format!("extractvalue %tz.array {left}, 0"));
                let left_length = self.value(format!("extractvalue %tz.array {left}, 1"));
                let right_data = self.value(format!("extractvalue %tz.array {right}, 0"));
                let right_length = self.value(format!("extractvalue %tz.array {right}, 1"));
                let length = self.value(format!("add i64 {left_length}, {right_length}"));
                let (result, output) = self.allocate_array(element, &length);
                self.clone_slots(element, &output, &left_data, &left_length);
                let target = self.element_pointer(element, &output, &left_length);
                self.clone_slots(element, &target, &right_data, &right_length);
                result
            }
            Builtin::ArrayToList => {
                let data = self.value("extractvalue %tz.array %arg0, 0");
                let length = self.value("extractvalue %tz.array %arg0, 1");
                let builder = self.list_builder(element, &length);
                if element.needs_drop(&self.module.types()) {
                    self.array_loop(&length, |emitter, index| {
                        let pointer = emitter.element_pointer(element, &data, index);
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        let value = emitter.clone_value(element, &value);
                        emitter.list_append(element, &builder, index, &value);
                    });
                } else {
                    self.list_copy_in(element, &builder, &data, &length);
                }
                self.list_finish(element, &builder, &length)
            }
            Builtin::ArraySortBy => self.stable_array_sort(element, &parameters[0]),
            Builtin::ListMap
            | Builtin::ListMapRef
            | Builtin::ListReverse
            | Builtin::ListToArray
            | Builtin::ListFoldRef => {
                // Callbacks come first, as in `List.map f xs` and `List.foldr f state xs`.
                let source = match instance.builtin {
                    Builtin::ListMap | Builtin::ListMapRef => "%arg1",
                    Builtin::ListFoldRef => "%arg2",
                    _ => "%arg0",
                };
                let list = self.value(format!("load %tz.list, ptr {source}"));
                let head = self.value(format!("extractvalue %tz.list {list}, 0"));
                let length = self.value(format!("extractvalue %tz.list {list}, 1"));
                if instance.builtin == Builtin::ListToArray {
                    let (array, data) = self.allocate_array(element, &length);
                    if element.needs_drop(&self.module.types()) {
                        let index = self.spill(&Type::I64, "0");
                        self.list_each(element, &head, &length, |emitter, pointer| {
                            let value = emitter
                                .value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                            let value = emitter.clone_value(element, &value);
                            let offset = emitter.value(format!("load i64, ptr {index}"));
                            let output = emitter.element_pointer(element, &data, &offset);
                            emitter.instruction(format!(
                                "store {} {value}, ptr {output}",
                                emitter.ty(element)
                            ));
                            let next = emitter.value(format!("add i64 {offset}, 1"));
                            emitter.instruction(format!("store i64 {next}, ptr {index}"));
                        });
                    } else {
                        self.list_copy_out(element, &head, &length, &data);
                    }
                    return array;
                }
                if instance.builtin == Builtin::ListFoldRef {
                    let state_type = &parameters[1];
                    let state = self.spill(state_type, "%arg1");
                    self.list_each(element, &head, &length, |emitter, pointer| {
                        let borrowed = emitter.borrowed_element(element, pointer);
                        let previous =
                            emitter.value(format!("load {}, ptr {state}", emitter.ty(state_type)));
                        let (partial, rest) = emitter.apply_value(
                            "%arg0",
                            &parameters[0],
                            Some((state_type, &previous)),
                            true,
                        );
                        let borrowed_type = Type::Reference(Box::new(element.clone()), false);
                        let next = emitter
                            .apply_value(&partial, &rest, Some((&borrowed_type, &borrowed)), false)
                            .0;
                        emitter.instruction(format!(
                            "store {} {next}, ptr {state}",
                            emitter.ty(state_type)
                        ));
                    });
                    self.drop_value(&parameters[0], "%arg0");
                    return self.value(format!("load {}, ptr {state}", self.ty(state_type)));
                }
                let output_element =
                    if matches!(instance.builtin, Builtin::ListMap | Builtin::ListMapRef) {
                        &instance.types[1]
                    } else {
                        element
                    };
                let builder = self.list_builder(output_element, &length);
                self.list_loop(element, &head, &length, |emitter, pointer, index| {
                    let value = if instance.builtin == Builtin::ListMapRef {
                        let borrowed = emitter.borrowed_element(element, pointer);
                        let borrowed_type = Type::Reference(Box::new(element.clone()), false);
                        emitter
                            .apply_value(
                                "%arg0",
                                &parameters[0],
                                Some((&borrowed_type, &borrowed)),
                                true,
                            )
                            .0
                    } else {
                        let value =
                            emitter.value(format!("load {}, ptr {pointer}", emitter.ty(element)));
                        let value = emitter.clone_value(element, &value);
                        if instance.builtin == Builtin::ListMap {
                            emitter
                                .apply_value("%arg0", &parameters[0], Some((element, &value)), true)
                                .0
                        } else {
                            value
                        }
                    };
                    if instance.builtin == Builtin::ListReverse {
                        emitter.list_prepend(output_element, &builder, index, &length, &value);
                    } else {
                        emitter.list_append(output_element, &builder, index, &value);
                    }
                });
                if matches!(instance.builtin, Builtin::ListMap | Builtin::ListMapRef) {
                    self.drop_value(&parameters[0], "%arg0");
                }
                self.list_finish(output_element, &builder, &length)
            }
            _ => unreachable!("bulk collection builtins only"),
        }
    }

    fn stable_array_sort(&mut self, element: &Type, comparator: &Type) -> String {
        let array_type = Type::Array(Box::new(element.clone()));
        let copied = self.clone_value(&array_type, "%arg1");
        let data = self.value(format!("extractvalue %tz.array {copied}, 0"));
        let length = self.value("extractvalue %tz.array %arg1, 1");
        let (_, scratch) = self.allocate_array(element, &length);
        let pointer_type = Type::Reference(Box::new(Type::Unit), false);
        let source_slot = self.spill(&pointer_type, &data);
        let target_slot = self.spill(&pointer_type, &scratch);
        let width_slot = self.spill(&Type::I64, "1");
        let base_slot = self.spill(&Type::I64, "0");
        let left_slot = self.slot(&Type::I64);
        let right_slot = self.slot(&Type::I64);
        let output_slot = self.slot(&Type::I64);
        let pass = self.label();
        let runs = self.label();
        let merge = self.label();
        let choose = self.label();
        let tails = self.label();
        let next_run = self.label();
        let next_pass = self.label();
        let done = self.label();
        self.jump(&pass);
        self.begin(&pass);
        let width = self.value(format!("load i64, ptr {width_slot}"));
        let more = self.value(format!("icmp ult i64 {width}, {length}"));
        self.branch(&more, &runs, &done);
        self.begin(&runs);
        let source = self.value(format!("load ptr, ptr {source_slot}"));
        let target = self.value(format!("load ptr, ptr {target_slot}"));
        let base = self.value(format!("load i64, ptr {base_slot}"));
        let remaining = self.value(format!("sub i64 {length}, {base}"));
        let short = self.value(format!("icmp ult i64 {remaining}, {width}"));
        let count = self.value(format!("select i1 {short}, i64 {remaining}, i64 {width}"));
        let middle = self.value(format!("add i64 {base}, {count}"));
        let remaining = self.value(format!("sub i64 {length}, {middle}"));
        let short = self.value(format!("icmp ult i64 {remaining}, {width}"));
        let count = self.value(format!("select i1 {short}, i64 {remaining}, i64 {width}"));
        let finish = self.value(format!("add i64 {middle}, {count}"));
        self.instruction(format!("store i64 {base}, ptr {left_slot}"));
        self.instruction(format!("store i64 {middle}, ptr {right_slot}"));
        self.instruction(format!("store i64 {base}, ptr {output_slot}"));
        self.jump(&merge);
        self.begin(&merge);
        let left = self.value(format!("load i64, ptr {left_slot}"));
        let right = self.value(format!("load i64, ptr {right_slot}"));
        let output = self.value(format!("load i64, ptr {output_slot}"));
        let has_left = self.value(format!("icmp ult i64 {left}, {middle}"));
        let has_right = self.value(format!("icmp ult i64 {right}, {finish}"));
        let both = self.value(format!("and i1 {has_left}, {has_right}"));
        self.branch(&both, &choose, &tails);
        self.begin(&choose);
        let left_pointer = self.element_pointer(element, &source, &left);
        let right_pointer = self.element_pointer(element, &source, &right);
        let left_borrow = self.borrowed_element(element, &left_pointer);
        let right_borrow = self.borrowed_element(element, &right_pointer);
        let borrowed_type = Type::Reference(Box::new(element.clone()), false);
        let (partial, rest) = self.apply_value(
            "%arg0",
            comparator,
            Some((&borrowed_type, &left_borrow)),
            true,
        );
        let comparison = self
            .apply_value(
                &partial,
                &rest,
                Some((&borrowed_type, &right_borrow)),
                false,
            )
            .0;
        let mut take_right = self.value(format!("icmp sgt i64 {comparison}, 0"));
        if matches!(element, Type::Binary(32 | 64)) {
            let left_value = self.value(format!("load {}, ptr {left_pointer}", self.ty(element)));
            let right_value = self.value(format!("load {}, ptr {right_pointer}", self.ty(element)));
            let left_nan = self.value(format!(
                "fcmp uno {} {left_value}, {left_value}",
                self.ty(element)
            ));
            let right_nan = self.value(format!(
                "fcmp uno {} {right_value}, {right_value}",
                self.ty(element)
            ));
            let unordered = self.value(format!("or i1 {left_nan}, {right_nan}"));
            let right_number = self.value(format!("xor i1 {right_nan}, true"));
            let nan_order = self.value(format!("and i1 {left_nan}, {right_number}"));
            take_right = self.value(format!(
                "select i1 {unordered}, i1 {nan_order}, i1 {take_right}"
            ));
        }
        let selected = self.value(format!(
            "select i1 {take_right}, ptr {right_pointer}, ptr {left_pointer}"
        ));
        let value = self.value(format!("load {}, ptr {selected}", self.ty(element)));
        let output_pointer = self.element_pointer(element, &target, &output);
        self.instruction(format!(
            "store {} {value}, ptr {output_pointer}",
            self.ty(element)
        ));
        self.instruction(format!(
            "store {} zeroinitializer, ptr {selected}",
            self.ty(element)
        ));
        let advanced_left = self.value(format!("add i64 {left}, 1"));
        let advanced_right = self.value(format!("add i64 {right}, 1"));
        let next_left = self.value(format!(
            "select i1 {take_right}, i64 {left}, i64 {advanced_left}"
        ));
        let next_right = self.value(format!(
            "select i1 {take_right}, i64 {advanced_right}, i64 {right}"
        ));
        let next_output = self.value(format!("add i64 {output}, 1"));
        self.instruction(format!("store i64 {next_left}, ptr {left_slot}"));
        self.instruction(format!("store i64 {next_right}, ptr {right_slot}"));
        self.instruction(format!("store i64 {next_output}, ptr {output_slot}"));
        self.jump(&merge);
        self.begin(&tails);
        self.move_array_run(element, &source, &target, &left, &middle, &output);
        let remaining_left = self.value(format!("sub i64 {middle}, {left}"));
        let right_output = self.value(format!("add i64 {output}, {remaining_left}"));
        self.move_array_run(element, &source, &target, &right, &finish, &right_output);
        self.jump(&next_run);
        self.begin(&next_run);
        self.instruction(format!("store i64 {finish}, ptr {base_slot}"));
        let more = self.value(format!("icmp ult i64 {finish}, {length}"));
        self.branch(&more, &runs, &next_pass);
        self.begin(&next_pass);
        self.instruction(format!("store ptr {target}, ptr {source_slot}"));
        self.instruction(format!("store ptr {source}, ptr {target_slot}"));
        let remaining = self.value(format!("sub i64 {length}, {width}"));
        let last = self.value(format!("icmp uge i64 {width}, {remaining}"));
        let doubled = self.value(format!("add i64 {width}, {width}"));
        let width = self.value(format!("select i1 {last}, i64 {length}, i64 {doubled}"));
        self.instruction(format!("store i64 {width}, ptr {width_slot}"));
        self.instruction(format!("store i64 0, ptr {base_slot}"));
        self.jump(&pass);
        self.begin(&done);
        let final_data = self.value(format!("load ptr, ptr {source_slot}"));
        let empty_data = self.value(format!("load ptr, ptr {target_slot}"));
        self.instruction(format!("call void @tz.free(ptr {empty_data})"));
        self.drop_value(comparator, "%arg0");
        self.value(format!(
            "insertvalue %tz.array {copied}, ptr {final_data}, 0"
        ))
    }

    fn move_array_run(
        &mut self,
        element: &Type,
        source: &str,
        target: &str,
        start: &str,
        finish: &str,
        output: &str,
    ) {
        let count = self.value(format!("sub i64 {finish}, {start}"));
        self.array_loop(&count, |emitter, index| {
            let from = emitter.value(format!("add i64 {start}, {index}"));
            let to = emitter.value(format!("add i64 {output}, {index}"));
            let source = emitter.element_pointer(element, source, &from);
            let target = emitter.element_pointer(element, target, &to);
            let value = emitter.value(format!("load {}, ptr {source}", emitter.ty(element)));
            emitter.instruction(format!(
                "store {} {value}, ptr {target}",
                emitter.ty(element)
            ));
            emitter.instruction(format!(
                "store {} zeroinitializer, ptr {source}",
                emitter.ty(element)
            ));
        });
    }
}
